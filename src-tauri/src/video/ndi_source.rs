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

#[cfg(any(windows, test))]
use image::codecs::jpeg::JpegEncoder;
#[cfg(any(windows, test))]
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

#[cfg(any(windows, test))]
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

#[cfg(any(windows, test))]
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

#[cfg(test)]
mod tests {
    use super::{bgra_to_jpeg, downscale_bgra};
    use image::codecs::jpeg::JpegDecoder;
    use image::ImageDecoder;
    use std::collections::HashSet;
    use std::io::Cursor;

    fn solid(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
        px.repeat((w * h) as usize)
    }

    #[test]
    fn downscale_none_when_width_within_max() {
        let bgra = solid(320, 180, [1, 2, 3, 255]);
        assert!(downscale_bgra(&bgra, 320, 180, 320).is_none());
        assert!(downscale_bgra(&bgra, 319, 180, 320).is_none());
    }

    #[test]
    fn downscale_1280x720_is_320x180() {
        let bgra = solid(1280, 720, [8, 16, 32, 255]);
        let (nw, nh, out) = downscale_bgra(&bgra, 1280, 720, 320).expect("wider than max");
        assert_eq!((nw, nh), (320, 180));
        assert_eq!(out.len(), (320 * 180 * 4) as usize);
        assert!(out.chunks_exact(4).all(|px| px == [8, 16, 32, 255]));
    }

    #[test]
    fn downscale_1920x1440_is_320x240() {
        let bgra = vec![0u8; (1920 * 1440 * 4) as usize];
        let (nw, nh, out) = downscale_bgra(&bgra, 1920, 1440, 320).expect("wider than max");
        assert_eq!((nw, nh), (320, 240));
        assert_eq!(out.len(), (nw * nh * 4) as usize);
    }

    #[test]
    fn downscale_4000x1_keeps_height_at_least_one() {
        let bgra = solid(4000, 1, [9, 9, 9, 255]);
        let (nw, nh, out) = downscale_bgra(&bgra, 4000, 1, 320).expect("wider than max");
        assert_eq!(nw, 320);
        assert!(nh >= 1);
        assert_eq!(out.len(), (nw * nh * 4) as usize);
    }

    #[test]
    fn downscale_copies_a_source_pixel() {
        let w = 80u32;
        let h = 45u32;
        let max_w = 20u32;
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let mut source = HashSet::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let id = y * w + x;
                let px = id.to_le_bytes();
                let i = (id * 4) as usize;
                bgra[i..i + 4].copy_from_slice(&px);
                source.insert(id);
            }
        }

        let (nw, nh, out) = downscale_bgra(&bgra, w, h, max_w).expect("wider than max");
        assert!(nw < w && nh >= 1);
        let scale = max_w as f32 / w as f32;
        for y in 0..nh {
            let sy = ((y as f32 / scale) as u32).min(h - 1);
            for x in 0..nw {
                let sx = ((x as f32 / scale) as u32).min(w - 1);
                let di = ((y * nw + x) * 4) as usize;
                let copied = u32::from_le_bytes(out[di..di + 4].try_into().unwrap());
                assert!(
                    source.contains(&copied),
                    "output pixel is not a source pixel"
                );
                assert_eq!(copied, sy * w + sx);
            }
        }
    }

    #[test]
    fn bgra_to_jpeg_2x2_swaps_blue_and_red() {
        // Flat 2×2 so 4:2:0 chroma has nothing to average across pixels.
        let (b, g, r) = (20u8, 140u8, 230u8);
        let bgra = solid(2, 2, [b, g, r, 255]);
        let jpeg = bgra_to_jpeg(&bgra, 2, 2, 95).expect("encode");

        let decoder = JpegDecoder::new(Cursor::new(jpeg)).expect("jpeg decoder");
        assert_eq!(decoder.dimensions(), (2, 2));
        assert_eq!(decoder.color_type(), image::ColorType::Rgb8);
        let mut rgb = vec![0u8; decoder.total_bytes() as usize];
        decoder.read_image(&mut rgb).expect("decode");
        assert_eq!(rgb.len(), 2 * 2 * 3);

        const TOLERANCE: i16 = 3;
        for px in rgb.chunks_exact(3) {
            assert!((px[0] as i16 - r as i16).abs() <= TOLERANCE, "R {}", px[0]);
            assert!((px[1] as i16 - g as i16).abs() <= TOLERANCE, "G {}", px[1]);
            assert!((px[2] as i16 - b as i16).abs() <= TOLERANCE, "B {}", px[2]);
        }
    }
}
