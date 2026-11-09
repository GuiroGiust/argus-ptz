//! NDI video source — capture thread → ring buffer (JPEG), Windows Runtime FFI.
//! Reference: Argus_PTZ `PTZControl.NDI.Interop` (find + receiver + PTZ).

use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::Arc;
use std::thread::JoinHandle;
#[cfg(windows)]
use std::sync::atomic::Ordering;
#[cfg(windows)]
use std::sync::Mutex;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use image::codecs::jpeg::JpegEncoder;
#[cfg(windows)]
use image::{ExtendedColorType, ImageEncoder};

use crate::models::{AppError, VideoSourceConfig};

use super::frame::{FramePacket, RingBuffer1};
use super::traits::VideoSource;
#[cfg(windows)]
use super::frame::PixelFormat;
#[cfg(windows)]
use super::ndi_registry::{self, NdiHandle};
#[cfg(windows)]
use super::traits::CaptureMode;

#[cfg(windows)]
use super::ndi_ffi::{list_source_names, NdiReceiver};

// Fields are only read by the Windows NDI capture impl; the non-Windows stub just constructs it.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct NdiVideoSource {
    camera_id: String,
    source_name: String,
    ring: Arc<RingBuffer1<FramePacket>>,
    running: Arc<AtomicBool>,
    mode: Arc<AtomicU32>, // 0 live, 1 thumbnail
    join: Option<JoinHandle<()>>,
    /// Shared with PTZ control while streaming.
    #[cfg(windows)]
    handle: Option<Arc<Mutex<NdiHandle>>>,
}

impl NdiVideoSource {
    pub fn new(
        camera_id: String,
        source_name: String,
        ring: Arc<RingBuffer1<FramePacket>>,
    ) -> Self {
        Self {
            camera_id,
            source_name,
            ring,
            running: Arc::new(AtomicBool::new(false)),
            mode: Arc::new(AtomicU32::new(0)),
            join: None,
            #[cfg(windows)]
            handle: None,
        }
    }
}

#[cfg(windows)]
impl VideoSource for NdiVideoSource {
    fn start(&mut self) -> Result<(), AppError> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        let name = self.source_name.trim().to_string();
        if name.is_empty() {
            return Err(AppError::VideoError(
                "NDI source name is empty — set video.source_name to an NDI source".into(),
            ));
        }

        let sources = list_source_names().unwrap_or_default();
        if !sources.is_empty()
            && !sources
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&name) || s.contains(&name))
        {
            tracing::warn!(
                requested = %name,
                available = ?sources,
                "NDI source not in current find list — connecting anyway"
            );
        }

        let receiver = NdiReceiver::connect(&name)?;
        let handle = Arc::new(Mutex::new(NdiHandle {
            camera_id: self.camera_id.clone(),
            source_name: name.clone(),
            receiver,
        }));
        ndi_registry::register(&self.camera_id, &name, handle.clone());
        self.handle = Some(handle.clone());

        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let ring = self.ring.clone();
        let camera_id = self.camera_id.clone();
        let mode = self.mode.clone();

        self.join = Some(
            thread::Builder::new()
                .name(format!("ndi-{}", &camera_id[..8.min(camera_id.len())]))
                .spawn(move || {
                    capture_loop(handle, running, ring, camera_id, mode);
                })
                .map_err(|e| AppError::VideoError(format!("NDI thread spawn failed: {e}")))?,
        );

        Ok(())
    }

    fn stop(&mut self) -> Result<(), AppError> {
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
        ndi_registry::unregister(&self.camera_id, &self.source_name);
        self.handle = None;
        Ok(())
    }

    fn configure(&mut self, config: VideoSourceConfig) -> Result<(), AppError> {
        if !config.source_name.trim().is_empty() {
            self.source_name = config.source_name;
        } else if !config.url.trim().is_empty() {
            self.source_name = config.url;
        }
        Ok(())
    }

    fn set_mode(&mut self, mode: CaptureMode) -> Result<(), AppError> {
        let v = match mode {
            CaptureMode::Live => 0,
            CaptureMode::Thumbnail => 1,
        };
        self.mode.store(v, Ordering::SeqCst);
        Ok(())
    }
}

#[cfg(not(windows))]
impl VideoSource for NdiVideoSource {
    fn start(&mut self) -> Result<(), AppError> {
        Err(AppError::VideoError(
            "NDI video is only supported on Windows in this build".into(),
        ))
    }
    fn stop(&mut self) -> Result<(), AppError> {
        Ok(())
    }
    fn configure(&mut self, _config: VideoSourceConfig) -> Result<(), AppError> {
        Ok(())
    }
}

#[cfg(windows)]
fn capture_loop(
    handle: Arc<Mutex<NdiHandle>>,
    running: Arc<AtomicBool>,
    ring: Arc<RingBuffer1<FramePacket>>,
    camera_id: String,
    mode: Arc<AtomicU32>,
) {
    let mut last_push = Instant::now() - Duration::from_secs(1);
    while running.load(Ordering::SeqCst) {
        let thumbnail = mode.load(Ordering::Relaxed) != 0;
        let min_interval = if thumbnail {
            Duration::from_millis(500)
        } else {
            Duration::from_millis(0)
        };
        if last_push.elapsed() < min_interval {
            thread::sleep(Duration::from_millis(10));
            continue;
        }

        let frame = {
            let guard = match handle.lock() {
                Ok(g) => g,
                Err(_) => break,
            };
            guard.receiver.capture_bgra(100)
        };

        match frame {
            Ok(Some((w, h, bgra))) => {
                let (fw, fh, pixels) = if thumbnail && w > 320 {
                    match downscale_bgra(&bgra, w, h, 320) {
                        Some(v) => v,
                        None => (w, h, bgra),
                    }
                } else {
                    (w, h, bgra)
                };

                match bgra_to_jpeg(&pixels, fw, fh, if thumbnail { 60 } else { 80 }) {
                    Ok(jpeg) => {
                        let ts = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        ring.push(FramePacket {
                            camera_id: camera_id.clone(),
                            width: fw,
                            height: fh,
                            format: PixelFormat::Jpeg,
                            timestamp_ms: ts,
                            data: jpeg,
                        });
                        last_push = Instant::now();
                    }
                    Err(e) => tracing::warn!(%e, "NDI JPEG encode failed"),
                }
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(error = %e, "NDI capture error");
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

#[cfg(windows)]
fn bgra_to_jpeg(bgra: &[u8], w: u32, h: u32, quality: u8) -> Result<Vec<u8>, String> {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for px in bgra.chunks_exact(4) {
        rgb.push(px[2]);
        rgb.push(px[1]);
        rgb.push(px[0]);
    }
    let mut out = Vec::new();
    let enc = JpegEncoder::new_with_quality(&mut out, quality);
    enc.write_image(&rgb, w, h, ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(windows)]
fn downscale_bgra(bgra: &[u8], w: u32, h: u32, max_w: u32) -> Option<(u32, u32, Vec<u8>)> {
    if w <= max_w {
        return None;
    }
    let scale = max_w as f32 / w as f32;
    let nw = max_w;
    let nh = ((h as f32 * scale).round() as u32).max(1);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        let sy = ((y as f32 / scale) as u32).min(h - 1);
        for x in 0..nw {
            let sx = ((x as f32 / scale) as u32).min(w - 1);
            let si = ((sy * w + sx) * 4) as usize;
            let di = ((y * nw + x) * 4) as usize;
            out[di..di + 4].copy_from_slice(&bgra[si..si + 4]);
        }
    }
    Some((nw, nh, out))
}

#[cfg(windows)]
pub fn list_ndi_sources() -> Result<Vec<String>, AppError> {
    list_source_names()
}

#[cfg(not(windows))]
pub fn list_ndi_sources() -> Result<Vec<String>, AppError> {
    Ok(Vec::new())
}
