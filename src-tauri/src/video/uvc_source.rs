use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use nokhwa::utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};
use nokhwa::Camera;
use tauri::Emitter;

use crate::events;
use crate::models::{AppError, UvcSettings, VideoSourceConfig};

use super::frame::{FramePacket, PixelFormat, RingBuffer1};
use super::scale::{fit_inside, needs_software_scale, scale_rgba};
use super::traits::{CaptureMode, VideoSource};

/// Device capture modes MediaFoundation / UVC typically support.
/// Cell CSS sizes (e.g. 448×252) must NOT be sent to the driver — use software scale instead.
const CAPTURE_MODES: &[(u32, u32)] = &[
    (320, 240),
    (640, 360),
    (640, 480),
    (1280, 720),
    (1920, 1080),
];

/// Snap a desired display size to the smallest standard capture mode that covers it
/// (or the largest mode if none is large enough).
fn snap_capture_mode(w: u32, h: u32) -> (u32, u32) {
    let need = (w as u64).saturating_mul(h as u64);
    let mut best = CAPTURE_MODES[0];
    for &(mw, mh) in CAPTURE_MODES {
        let area = (mw as u64).saturating_mul(mh as u64);
        if area >= need {
            return (mw, mh);
        }
        best = (mw, mh);
    }
    best
}

/// Sort key after the preferred/snapped size.
/// Prefer 720p/1080p before 640×* — some PTZ webcams (e.g. OBSBOT Tiny) reject low Closest modes via MF.
fn resilient_fallback_priority(w: u32, h: u32) -> u32 {
    match (w, h) {
        (1280, 720) => 1,
        (1920, 1080) => 2,
        (640, 480) => 3,
        (640, 360) => 4,
        (320, 240) => 5,
        _ => 10 + w / 100,
    }
}

/// Ordered list of (width, height) to try for resilient open (snapped preferred first).
fn open_candidates(prefer_w: u32, prefer_h: u32) -> Vec<(u32, u32)> {
    let snapped = snap_capture_mode(prefer_w, prefer_h);
    let mut candidates: Vec<(u32, u32)> = Vec::with_capacity(CAPTURE_MODES.len() + 1);
    candidates.push(snapped);
    for &m in CAPTURE_MODES {
        if m != snapped {
            candidates.push(m);
        }
    }
    candidates.sort_by_key(|&(w, h)| {
        if (w, h) == snapped {
            0u32
        } else {
            resilient_fallback_priority(w, h)
        }
    });
    candidates
}

/// Try to open the device at Closest to each candidate size until one works.
fn open_camera_resilient(
    device_index: u32,
    prefer_w: u32,
    prefer_h: u32,
    fps: u32,
) -> Result<(Camera, u32, u32), AppError> {
    let candidates = open_candidates(prefer_w, prefer_h);

    let mut last_err = String::new();
    for (w, h) in candidates {
        let camera_format = CameraFormat::new(Resolution::new(w, h), FrameFormat::MJPEG, fps);
        let requested = RequestedFormat::with_formats(
            RequestedFormatType::Closest(camera_format),
            &[FrameFormat::MJPEG],
        );
        match Camera::new(CameraIndex::Index(device_index), requested) {
            Ok(mut cam) => match cam.open_stream() {
                Ok(()) => {
                    // Read back actual negotiated size if available after first frame later;
                    // for now store requested snap as baseline.
                    tracing::info!(
                        "UVC open ok device={device_index} requested={w}x{h}@{fps}"
                    );
                    return Ok((cam, w, h));
                }
                Err(e) => {
                    last_err = format!("open_stream {w}x{h}: {e}");
                    tracing::debug!("UVC open_stream failed {w}x{h}: {e}");
                }
            },
            Err(e) => {
                last_err = format!("Camera::new {w}x{h}: {e}");
                tracing::debug!("UVC Camera::new failed {w}x{h}: {e}");
            }
        }
    }
    Err(AppError::VideoError(format!(
        "Failed to open camera index {device_index}: {last_err}"
    )))
}

pub struct UvcVideoSource {
    camera_id: String,
    app_handle: Option<tauri::AppHandle>,
    device_index: u32,
    device_name: String,
    width: u32,
    height: u32,
    fps: u32,
    desired_w: Arc<AtomicU32>,
    desired_h: Arc<AtomicU32>,
    user_desired_w: Arc<AtomicU32>,
    user_desired_h: Arc<AtomicU32>,
    thumbnail_active: Arc<AtomicBool>,
    _mode: CaptureMode,
    running: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    ring: Arc<RingBuffer1<FramePacket>>,
}

impl UvcVideoSource {
    pub fn new(
        camera_id: String,
        app_handle: Option<tauri::AppHandle>,
        uvc: UvcSettings,
        ring: Arc<RingBuffer1<FramePacket>>,
    ) -> Self {
        Self {
            camera_id,
            app_handle,
            device_index: uvc.device_index,
            device_name: uvc.device_name,
            width: uvc.width,
            height: uvc.height,
            fps: uvc.frame_rate,
            desired_w: Arc::new(AtomicU32::new(uvc.width)),
            desired_h: Arc::new(AtomicU32::new(uvc.height)),
            user_desired_w: Arc::new(AtomicU32::new(uvc.width)),
            user_desired_h: Arc::new(AtomicU32::new(uvc.height)),
            thumbnail_active: Arc::new(AtomicBool::new(false)),
            _mode: CaptureMode::Live,
            running: Arc::new(AtomicBool::new(false)),
            join: None,
            ring,
        }
    }
}

impl VideoSource for UvcVideoSource {
    fn start(&mut self) -> Result<(), AppError> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }

        // Resolve by device_name first (stable); index is only a fallback/hint.
        let (resolved_index, resolved_name) =
            super::uvc_resolve::resolve_uvc_device(&self.device_name, self.device_index)?;
        self.device_index = resolved_index;
        if self.device_name.trim().is_empty() {
            self.device_name = resolved_name.clone();
        }

        self.running.store(true, Ordering::SeqCst);

        let running = self.running.clone();
        let ring = self.ring.clone();
        let cam_id = self.camera_id.clone();
        let app_handle = self.app_handle.clone();
        let thread_name = format!("uvc-{cam_id}");
        let device_index = resolved_index;
        let device_name = resolved_name;
        let width = self.width;
        let height = self.height;
        let fps = self.fps;
        let desired_w = self.desired_w.clone();
        let desired_h = self.desired_h.clone();
        let thumbnail_active = self.thumbnail_active.clone();
        let device_gate = super::uvc_device_gate::gate_for(&device_name, device_index);

        let (tx, rx) = mpsc::channel();

        let join = thread::Builder::new()
            .name(thread_name.clone())
            .spawn(move || {
                // Open once at a standard mode. Do NOT re-open on every ResizeObserver
                // cell size (e.g. 448×252) — MediaFoundation often fails and leaves the
                // device unusable. Cell sizing is handled via software scale below.
                // May temporarily release for UVC PTZ control (dual-open gate).
                let (cam0, open_w, open_h) =
                    match open_camera_resilient(device_index, width, height, fps) {
                        Ok(v) => v,
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            return;
                        }
                    };
                let mut camera: Option<Camera> = Some(cam0);
                device_gate.set_video_holding(true);

                tracing::info!(
                    "[{thread_name}] stream open device='{device_name}' index={device_index} ~{open_w}x{open_h} (profile {width}x{height})"
                );
                let _ = tx.send(Ok(()));

                let mut consecutive_errors = 0u32;
                const MAX_ERRORS: u32 = 30;
                let _ = (open_w, open_h); // negotiated open size for logs only

                // Capture stays at the mode opened above for the whole session.
                // ResizeObserver / thumbnail desired sizes are applied via software
                // scale only — re-opening the MF device mid-stream breaks many webcams.
                // Exception: yield to UVC control when dual-open bind fails.

                while running.load(Ordering::SeqCst) {
                    // ── Yield device for IAMCameraControl PTZ ───────────────
                    if device_gate.should_yield() {
                        tracing::debug!("[{thread_name}] yielding UVC device for control");
                        camera = None;
                        device_gate.set_video_holding(false);
                        while running.load(Ordering::SeqCst) && device_gate.should_yield() {
                            thread::sleep(Duration::from_millis(10));
                        }
                        if !running.load(Ordering::SeqCst) {
                            break;
                        }
                        match open_camera_resilient(device_index, width, height, fps) {
                            Ok((c, _, _)) => {
                                camera = Some(c);
                                device_gate.set_video_holding(true);
                                consecutive_errors = 0;
                                tracing::debug!("[{thread_name}] UVC capture resumed after control yield");
                            }
                            Err(e) => {
                                tracing::error!("[{thread_name}] reopen after yield failed: {e}");
                                thread::sleep(Duration::from_millis(200));
                                while running.load(Ordering::SeqCst) {
                                    if device_gate.should_yield() {
                                        thread::sleep(Duration::from_millis(10));
                                        continue;
                                    }
                                    if let Ok((c, _, _)) =
                                        open_camera_resilient(device_index, width, height, fps)
                                    {
                                        camera = Some(c);
                                        device_gate.set_video_holding(true);
                                        break;
                                    }
                                    thread::sleep(Duration::from_millis(300));
                                }
                            }
                        }
                        continue;
                    }

                    let Some(ref mut cam) = camera else {
                        // No device — wait for reopen path above.
                        thread::sleep(Duration::from_millis(20));
                        continue;
                    };

                    match cam.frame() {
                        Ok(buf) => {
                            consecutive_errors = 0;
                            let fw = buf.resolution().width();
                            let fh = buf.resolution().height();
                            let dw = desired_w.load(Ordering::Relaxed);
                            let dh = desired_h.load(Ordering::Relaxed);
                            let jpeg = buf.buffer().to_vec();
                            let ts = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis() as u64;

                            // Prefer software scale to cell size over device re-open.
                            let packet = if dw > 0 && dh > 0 && needs_software_scale(fw, fh, dw, dh)
                            {
                                match image::load_from_memory_with_format(
                                    &jpeg,
                                    image::ImageFormat::Jpeg,
                                ) {
                                    Ok(dyn_img) => {
                                        let rgba = dyn_img.to_rgba8();
                                        let (tw, th) = fit_inside(fw, fh, dw, dh);
                                        let scaled = scale_rgba(rgba.as_raw(), fw, fh, tw, th);
                                        FramePacket {
                                            camera_id: cam_id.clone(),
                                            width: tw,
                                            height: th,
                                            format: PixelFormat::Rgba8,
                                            timestamp_ms: ts,
                                            data: scaled,
                                        }
                                    }
                                    Err(_) => FramePacket {
                                        camera_id: cam_id.clone(),
                                        width: fw,
                                        height: fh,
                                        format: PixelFormat::Jpeg,
                                        timestamp_ms: ts,
                                        data: jpeg,
                                    },
                                }
                            } else {
                                FramePacket {
                                    camera_id: cam_id.clone(),
                                    width: fw,
                                    height: fh,
                                    format: PixelFormat::Jpeg,
                                    timestamp_ms: ts,
                                    data: jpeg,
                                }
                            };
                            ring.push(packet);

                            if thumbnail_active.load(Ordering::Relaxed) {
                                thread::sleep(Duration::from_millis(500));
                            }
                        }
                        Err(e) => {
                            consecutive_errors += 1;
                            tracing::error!(
                                "[{thread_name}] Frame error #{consecutive_errors}: {e}"
                            );
                            if consecutive_errors >= MAX_ERRORS {
                                tracing::error!(
                                    "[{thread_name}] Exiting after {MAX_ERRORS} consecutive errors"
                                );
                                if let Some(ref ah) = app_handle {
                                    let msg = format!(
                                        "{MAX_ERRORS} consecutive frame errors"
                                    );
                                    let _ = ah.emit(
                                        events::VIDEO_ERROR,
                                        events::VideoErrorPayload {
                                            camera_id: cam_id.clone(),
                                            message: msg.clone(),
                                        },
                                    );
                                    // Keep store/UI status in sync with fatal capture failure.
                                    let _ = ah.emit(
                                        events::CAMERA_STATUS_CHANGED,
                                        events::CameraStatusPayload {
                                            id: cam_id.clone(),
                                            status: "Error".to_string(),
                                        },
                                    );
                                }
                                break;
                            }
                            thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
                device_gate.set_video_holding(false);
            })
            .map_err(|e| AppError::VideoError(format!("Failed to spawn thread: {e}")))?;

        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {
                self.join = Some(join);
                Ok(())
            }
            Ok(Err(e)) => {
                self.running.store(false, Ordering::SeqCst);
                Err(e)
            }
            Err(_) => {
                self.running.store(false, Ordering::SeqCst);
                Err(AppError::VideoError(
                    "Timeout waiting for camera to open".into(),
                ))
            }
        }
    }

    fn stop(&mut self) -> Result<(), AppError> {
        self.running.store(false, Ordering::SeqCst);

        if let Some(join) = self.join.take() {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !join.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            if !join.is_finished() {
                tracing::warn!(
                    "[uvc-{}] Capture thread did not finish within 3s",
                    self.camera_id
                );
            }
        }
        Ok(())
    }

    fn configure(&mut self, _config: VideoSourceConfig) -> Result<(), AppError> {
        Ok(())
    }

    fn set_desired_resolution(&mut self, width: u32, height: u32) -> Result<(), AppError> {
        self.user_desired_w.store(width, Ordering::Relaxed);
        self.user_desired_h.store(height, Ordering::Relaxed);
        if !self.thumbnail_active.load(Ordering::Relaxed) {
            self.desired_w.store(width, Ordering::Relaxed);
            self.desired_h.store(height, Ordering::Relaxed);
        }
        Ok(())
    }

    fn set_mode(&mut self, mode: CaptureMode) -> Result<(), AppError> {
        match mode {
            CaptureMode::Thumbnail => {
                self.thumbnail_active.store(true, Ordering::Relaxed);
                self.desired_w.store(320, Ordering::Relaxed);
                self.desired_h.store(180, Ordering::Relaxed);
            }
            CaptureMode::Live => {
                self.thumbnail_active.store(false, Ordering::Relaxed);
                let w = self.user_desired_w.load(Ordering::Relaxed);
                let h = self.user_desired_h.load(Ordering::Relaxed);
                self.desired_w.store(w, Ordering::Relaxed);
                self.desired_h.store(h, Ordering::Relaxed);
            }
        }
        Ok(())
    }
}

impl Drop for UvcVideoSource {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_invalid_index_returns_err() {
        let ring = Arc::new(RingBuffer1::new());
        let uvc = UvcSettings {
            device_index: 9999,
            device_name: "___no_such_device___".into(),
            width: 640,
            height: 480,
            frame_rate: 30,
        };
        let mut source = UvcVideoSource::new("test-cam".into(), None, uvc, ring);
        let result = source.start();
        assert!(result.is_err());
    }

    #[test]
    fn stop_idempotent() {
        let ring = Arc::new(RingBuffer1::new());
        let uvc = UvcSettings {
            device_index: 9999,
            device_name: String::new(),
            width: 640,
            height: 480,
            frame_rate: 30,
        };
        let mut source = UvcVideoSource::new("test-cam".into(), None, uvc, ring);
        assert!(source.stop().is_ok());
        assert!(source.stop().is_ok());
    }

    #[test]
    fn snap_never_returns_odd_cell_size() {
        // CSS cell 448×252 must not be requested from the driver.
        assert_ne!(snap_capture_mode(448, 252), (448, 252));
        let (w, h) = snap_capture_mode(448, 252);
        assert!(CAPTURE_MODES.contains(&(w, h)));
        assert!(w * h >= 448 * 252 || (w, h) == *CAPTURE_MODES.last().unwrap());
    }

    #[test]
    fn open_candidates_prefers_hd_before_vga_after_snap() {
        let c = open_candidates(320, 180);
        // First is snapped (covers 320×180).
        assert_eq!(c[0], snap_capture_mode(320, 180));
        // Among fallbacks, 1280×720 must appear before 640×480 (OBSBOT Tiny MF).
        let i720 = c.iter().position(|&m| m == (1280, 720)).expect("720p");
        let i480 = c.iter().position(|&m| m == (640, 480)).expect("480p");
        assert!(
            i720 < i480,
            "expected 1280x720 before 640x480 in {c:?}"
        );
    }

    #[test]
    fn open_candidates_keeps_preferred_first() {
        let c = open_candidates(1280, 720);
        assert_eq!(c[0], (1280, 720));
    }
}
