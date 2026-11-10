use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;

use crate::events;
use crate::models::{AppError, AppErrorDto, CameraConnectionStatus};
use crate::services::CameraManager;
use crate::state::{AppState, ReconnectGate};
use crate::video::uvc_source::CaptureFailureSink;
use crate::video::{
    list_ndi_sources, CaptureMode, FramePacket, NdiVideoSource, RingBuffer1, UvcVideoSource,
    VideoManager, VideoSession,
};

type CmdResult<T> = Result<T, AppErrorDto>;

#[derive(Debug, Clone, Serialize)]
pub struct WebcamDeviceInfo {
    pub index: u32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolutionInfo {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

fn emit_status(app: &AppHandle, id: &str, status: &str) {
    let _ = app.emit(
        events::CAMERA_STATUS_CHANGED,
        events::CameraStatusPayload {
            id: id.to_string(),
            status: status.to_string(),
        },
    );
}

fn emit_video_error(app: &AppHandle, camera_id: &str, message: String) {
    let _ = app.emit(
        events::VIDEO_ERROR,
        events::VideoErrorPayload {
            camera_id: camera_id.to_string(),
            message,
        },
    );
}

// ── Session ownership (§8.4 recovery). Lock order everywhere: video_manager -> camera_manager.
// A session's identity is its frame ring (`latest`, unique per open, kept on reattach);
// its forwarder identity is `cancel` (swapped on every reattach).

/// A camera session is committed as live: Streaming + eligible for §8.4 auto-reconnect.
/// Call with the VideoManager write guard still held so a capture failure or soft-stop
/// for this session is ordered after it. Preview never calls this.
pub(crate) fn commit_streaming(cm: &RwLock<CameraManager>, gate: &ReconnectGate, uuid: &uuid::Uuid) {
    if let Ok(mut cm) = cm.write() {
        cm.update_camera_status(uuid, CameraConnectionStatus::Streaming);
    }
    gate.set_auto_reconnect(*uuid, true);
}

/// Fatal capture failure reported by the session whose ring is `ring`. Only the CURRENT
/// session may act: a stopped (removed) or replaced (other ring) session is stale and
/// ignored. The dead session is removed (so the next start_video reopens rather than
/// reattaching to it) and status set to Error, both under the vm guard. Returns true when
/// the caller should emit. Preview ids are not UUIDs, so preview never reaches here.
pub(crate) fn apply_capture_failure(
    vm: &RwLock<VideoManager>,
    cm: &RwLock<CameraManager>,
    camera_id: &str,
    ring: &Arc<RingBuffer1<FramePacket>>,
) -> bool {
    let Ok(uuid) = uuid::Uuid::parse_str(camera_id) else {
        return false;
    };
    let Ok(mut vm) = vm.write() else {
        return false;
    };
    let current = vm
        .get_mut(camera_id)
        .is_some_and(|s| Arc::ptr_eq(&s.latest, ring));
    if !current {
        return false;
    }
    let dead = vm.remove(camera_id);
    if let Some(dead) = &dead {
        dead.cancel.store(true, Ordering::SeqCst);
    }
    if let Ok(mut cm) = cm.write() {
        cm.update_camera_status(&uuid, CameraConnectionStatus::Error);
    }
    drop(vm);
    drop(dead);
    true
}

/// Soft-stop grace expired: remove the session only if its forwarder is still the one
/// stop_video saw (`stopped_cancel`; a reattach swaps it), then demote a CURRENT
/// Streaming to Connected. A user Disconnect or capture failure (session already gone)
/// and a newer reattached session are left alone. Returns true when the caller should emit.
pub(crate) fn finish_soft_stop(
    vm: &RwLock<VideoManager>,
    cm: &RwLock<CameraManager>,
    camera_id: &str,
    stopped_cancel: &Arc<AtomicBool>,
) -> bool {
    let Ok(mut vm) = vm.write() else {
        return false;
    };
    let owned = vm
        .get_mut(camera_id)
        .is_some_and(|s| Arc::ptr_eq(&s.cancel, stopped_cancel));
    if !owned {
        return false;
    }
    if let Some(mut session) = vm.remove(camera_id) {
        session.cancel.store(true, Ordering::SeqCst);
        let _ = session.source.stop();
    }
    let Ok(uuid) = uuid::Uuid::parse_str(camera_id) else {
        return false;
    };
    let Ok(mut cm) = cm.write() else {
        return false;
    };
    match cm.get_camera(&uuid).map(|c| c.status.clone()) {
        Some(CameraConnectionStatus::Streaming) => {
            cm.update_camera_status(&uuid, CameraConnectionStatus::Connected);
            true
        }
        _ => false,
    }
}

/// Failure sink for a start_video UVC session; runs on the capture std::thread.
fn capture_failure_sink(
    app: &AppHandle,
    camera_id: &str,
    ring: &Arc<RingBuffer1<FramePacket>>,
) -> CaptureFailureSink {
    let app = app.clone();
    let camera_id = camera_id.to_string();
    let ring = ring.clone();
    Arc::new(move |message: &str| {
        let state = app.state::<AppState>();
        if apply_capture_failure(&state.video_manager, &state.camera_manager, &camera_id, &ring) {
            tracing::warn!(camera_id = %camera_id, %message, "capture failure: session dropped, status Error");
            emit_video_error(&app, &camera_id, message.to_string());
            emit_status(&app, &camera_id, "Error");
        } else {
            tracing::debug!(camera_id = %camera_id, "capture failure from stale session ignored");
        }
    })
}

/// Poll ring → IPC Channel (packed binary frames). Exits when `cancel` or channel closes.
fn spawn_frame_forwarder(
    ring: Arc<RingBuffer1<FramePacket>>,
    cancel: Arc<AtomicBool>,
    on_frame: Channel<Vec<u8>>,
    camera_id: String,
) {
    tokio::spawn(async move {
        loop {
            // ~120 Hz poll — low enough for CPU, fast enough for <200 ms switch paint
            tokio::time::sleep(Duration::from_millis(4)).await;
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if let Some(packet) = ring.take() {
                if packet.camera_id != camera_id {
                    tracing::warn!(
                        expected = %camera_id,
                        got = %packet.camera_id,
                        "dropping frame with mismatched camera_id"
                    );
                    continue;
                }
                if on_frame.send(packet.to_binary_wire()).is_err() {
                    break;
                }
            }
        }
        tracing::debug!(camera_id = %camera_id, "video forwarder exit");
    });
}

/// Pending soft-stops: unmount calls stop_video, but a remount within the grace
/// window (camera switch) reattaches instead of reopening UVC.
fn pending_stops() -> &'static Mutex<HashMap<String, oneshot::Sender<()>>> {
    static MAP: OnceLock<Mutex<HashMap<String, oneshot::Sender<()>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cancel_pending_stop(camera_id: &str) {
    if let Ok(mut map) = pending_stops().lock() {
        if let Some(tx) = map.remove(camera_id) {
            let _ = tx.send(());
            tracing::debug!(camera_id, "cancelled pending soft-stop");
        }
    }
}

/// Soft-stop grace period for React remount / PiP role switch.
const STOP_GRACE: Duration = Duration::from_millis(350);

#[tauri::command]
pub async fn start_video(
    app: AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
    on_frame: Channel<Vec<u8>>,
) -> CmdResult<()> {
    let uuid = uuid::Uuid::parse_str(&camera_id)
        .map_err(|_| AppError::Internal(format!("Invalid UUID: {camera_id}")).to_dto())?;

    // Resolve camera from CameraManager.
    let camera = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;
        mgr.get_camera(&uuid)
            .cloned()
            .ok_or_else(|| AppError::CameraNotFound(camera_id.clone()).to_dto())?
    };

    let proto = camera.video.protocol.to_ascii_lowercase();
    let is_uvc = proto == "uvc" || proto.is_empty();
    let is_ndi = proto == "ndi";
    if !is_uvc && !is_ndi {
        let msg = format!("Unsupported video protocol: {}", camera.video.protocol);
        emit_status(&app, &camera_id, "Error");
        emit_video_error(&app, &camera_id, msg.clone());
        return Err(AppError::VideoError(msg).to_dto());
    }

    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;

    // Cancel a soft-stop from a simultaneous unmount (role switch).
    cancel_pending_stop(&camera_id);

    // ── Fast path: session already running → reattach channel only (no reopen).
    // Critical for PiP camera switch <200 ms: thumbnail → hero reuses the open device.
    if let Some(session) = vm.get_mut(&camera_id) {
        session.cancel.store(true, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        session.cancel = cancel.clone();
        let ring = session.latest.clone();
        spawn_frame_forwarder(ring, cancel, on_frame, camera_id.clone());
        commit_streaming(&state.camera_manager, &state.reconnect_gate, &uuid);
        drop(vm);
        emit_status(&app, &camera_id, "Streaming");
        tracing::debug!(camera_id = %camera_id, "start_video: reattached to existing session");
        return Ok(());
    }

    // Mark connecting before open (UI: amber / no green yet).
    if let Ok(mut cm) = state.camera_manager.write() {
        cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Connecting);
    }
    emit_status(&app, &camera_id, "Connecting");

    let cancel = Arc::new(AtomicBool::new(false));
    let ring: Arc<RingBuffer1<FramePacket>> = Arc::new(RingBuffer1::new());

    // e2e only (feature e2e-mock-video): a UVC camera whose video.url is http://
    // streams MJPEG over HTTP instead of opening a device.
    #[cfg(feature = "e2e-mock-video")]
    if is_uvc && crate::video::mjpeg_source::is_mock_url(&camera.video.url) {
        let source = crate::video::mjpeg_source::MjpegHttpSource::new(
            camera_id.clone(),
            camera.video.url.trim().to_string(),
            ring.clone(),
        );
        let mut session = VideoSession::new(Box::new(source), ring.clone(), cancel.clone());
        if let Err(e) = session.source.start() {
            drop(vm);
            let msg = e.to_string();
            if let Ok(mut cm) = state.camera_manager.write() {
                cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Error);
            }
            emit_status(&app, &camera_id, "Error");
            emit_video_error(&app, &camera_id, msg.clone());
            return Err(to_dto(e));
        }
        spawn_frame_forwarder(ring, cancel, on_frame, camera_id.clone());
        vm.insert(camera_id.clone(), session);
        commit_streaming(&state.camera_manager, &state.reconnect_gate, &uuid);
        drop(vm);
        emit_status(&app, &camera_id, "Streaming");
        return Ok(());
    }

    if is_ndi {
        let ndi_name = if !camera.video.source_name.trim().is_empty() {
            camera.video.source_name.clone()
        } else {
            camera.video.url.clone()
        };
        let source = NdiVideoSource::new(camera_id.clone(), ndi_name, ring.clone());
        let mut session = VideoSession::new(Box::new(source), ring.clone(), cancel.clone());
        if let Err(e) = session.source.start() {
            drop(vm);
            let msg = e.to_string();
            if let Ok(mut cm) = state.camera_manager.write() {
                cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Error);
            }
            emit_status(&app, &camera_id, "Error");
            emit_video_error(&app, &camera_id, msg.clone());
            return Err(to_dto(e));
        }
        spawn_frame_forwarder(ring, cancel, on_frame, camera_id.clone());
        vm.insert(camera_id.clone(), session);
        commit_streaming(&state.camera_manager, &state.reconnect_gate, &uuid);
        drop(vm);
        emit_status(&app, &camera_id, "Streaming");
        return Ok(());
    }

    // ── UVC path ──
    // Resolve UVC identity before open: name first, then index.
    let (resolved_index, resolved_name) = crate::video::resolve_uvc_device(
        &camera.uvc.device_name,
        camera.uvc.device_index,
    )
    .map_err(|e| {
        let msg = e.to_string();
        emit_status(&app, &camera_id, "Error");
        emit_video_error(&app, &camera_id, msg.clone());
        to_dto(e)
    })?;

    // Persist resolved name/index so next boot still finds the right device.
    let mut camera = camera;
    camera.uvc.device_index = resolved_index;
    camera.uvc.device_name = resolved_name.clone();
    if let Ok(mut cm) = state.camera_manager.write() {
        let _ = cm.update_camera(camera.clone());
    }

    // Prefer stable name for conflict checks (index can renumber).
    let device_name = camera.uvc.device_name.clone();
    let device_index = camera.uvc.device_index;
    {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;
        for other in mgr.get_cameras() {
            if other.id == uuid || !other.video.protocol.eq_ignore_ascii_case("uvc") {
                continue;
            }
            if !vm.contains(&other.id.to_string()) {
                continue;
            }
            let same_name = !device_name.trim().is_empty()
                && !other.uvc.device_name.trim().is_empty()
                && crate::video::uvc_resolve::normalize_device_label(&device_name)
                    .eq_ignore_ascii_case(&crate::video::uvc_resolve::normalize_device_label(
                        &other.uvc.device_name,
                    ));
            let same_index =
                device_name.trim().is_empty() && other.uvc.device_index == device_index;
            if same_name || same_index {
                let msg = format!(
                    "UVC device already in use by '{}'. Use a different webcam or free that camera.",
                    other.source_name
                );
                drop(mgr);
                drop(vm);
                if let Ok(mut cm) = state.camera_manager.write() {
                    cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Error);
                }
                emit_status(&app, &camera_id, "Error");
                emit_video_error(&app, &camera_id, msg.clone());
                return Err(AppError::VideoError(msg).to_dto());
            }
        }
    }

    let source = UvcVideoSource::new(
        camera_id.clone(),
        Some(app.clone()),
        camera.uvc,
        ring.clone(),
    )
    .with_failure_sink(capture_failure_sink(&app, &camera_id, &ring));

    let mut session = VideoSession::new(Box::new(source), ring.clone(), cancel.clone());
    if let Err(e) = session.source.start() {
        drop(vm);
        let msg = e.to_string();
        if let Ok(mut cm) = state.camera_manager.write() {
            cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Error);
        }
        emit_status(&app, &camera_id, "Error");
        emit_video_error(&app, &camera_id, msg.clone());
        return Err(to_dto(e));
    }

    spawn_frame_forwarder(ring, cancel, on_frame, camera_id.clone());

    vm.insert(camera_id.clone(), session);
    commit_streaming(&state.camera_manager, &state.reconnect_gate, &uuid);
    drop(vm);
    emit_status(&app, &camera_id, "Streaming");
    Ok(())
}

#[tauri::command]
pub async fn list_ndi_sources_cmd() -> CmdResult<Vec<String>> {
    list_ndi_sources().map_err(to_dto)
}

#[tauri::command]
pub async fn stop_video(
    app: AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
) -> CmdResult<()> {
    // Soft-stop: wait briefly so a remounting CameraFeed can reattach without
    // reopening the UVC device (PiP active-camera switch).
    cancel_pending_stop(&camera_id);
    // Forwarder identity being stopped: a late grace expiry must not tear down a session
    // that was reattached (new `cancel`) or replace a user Disconnect / Error status.
    let stopped_cancel = match state.video_manager.write() {
        Ok(mut vm) => vm.get_mut(&camera_id).map(|s| s.cancel.clone()),
        Err(_) => None,
    };
    let Some(stopped_cancel) = stopped_cancel else {
        return Ok(());
    };
    let (tx, rx) = oneshot::channel::<()>();
    if let Ok(mut map) = pending_stops().lock() {
        map.insert(camera_id.clone(), tx);
    }

    let app2 = app.clone();
    let cam_id = camera_id.clone();
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = rx => {
                // start_video reattached — keep session
                tracing::debug!(camera_id = %cam_id, "soft-stop aborted (reattached)");
            }
            _ = tokio::time::sleep(STOP_GRACE) => {
                if let Ok(mut map) = pending_stops().lock() {
                    map.remove(&cam_id);
                }
                let state = app2.state::<AppState>();
                if finish_soft_stop(&state.video_manager, &state.camera_manager, &cam_id, &stopped_cancel) {
                    tracing::debug!(camera_id = %cam_id, "soft-stop completed");
                    emit_status(&app2, &cam_id, "Connected");
                }
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn list_webcam_devices() -> CmdResult<Vec<WebcamDeviceInfo>> {
    let devices = crate::video::list_uvc_devices().map_err(to_dto)?;
    Ok(devices
        .into_iter()
        .map(|(index, name)| WebcamDeviceInfo { index, name })
        .collect())
}

#[tauri::command]
pub async fn get_webcam_resolutions(index: u32) -> CmdResult<Vec<ResolutionInfo>> {
    let fallback = || {
        Ok(vec![
            ResolutionInfo { width: 1920, height: 1080, fps: 30 },
            ResolutionInfo { width: 1280, height: 720, fps: 30 },
            ResolutionInfo { width: 640, height: 480, fps: 30 },
            ResolutionInfo { width: 320, height: 240, fps: 30 },
        ])
    };

    let formats = {
        let any_fmt = nokhwa::utils::RequestedFormat::with_formats(
            nokhwa::utils::RequestedFormatType::AbsoluteHighestResolution,
            &[nokhwa::utils::FrameFormat::MJPEG],
        );
        let mut cam = match nokhwa::Camera::new(nokhwa::utils::CameraIndex::Index(index), any_fmt) {
            Ok(cam) => cam,
            Err(e) => {
                tracing::warn!("get_webcam_resolutions({index}): cannot open camera: {e}, using fallback");
                return fallback();
            }
        };
        match cam.compatible_camera_formats() {
            Ok(fmts) => fmts,
            Err(e) => {
                tracing::warn!("get_webcam_resolutions({index}): compatible_camera_formats failed: {e}, using fallback");
                return fallback();
            }
        }
    };

    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for fmt in formats {
        let key = (fmt.width(), fmt.height(), fmt.frame_rate());
        if seen.insert(key) {
            out.push(ResolutionInfo {
                width: fmt.width(),
                height: fmt.height(),
                fps: fmt.frame_rate(),
            });
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn set_camera_desired_resolution(
    state: State<'_, AppState>,
    camera_id: String,
    width: u32,
    height: u32,
) -> CmdResult<()> {
    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;

    if let Some(session) = vm.get_mut(&camera_id) {
        session
            .source
            .set_desired_resolution(width, height)
            .map_err(to_dto)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn set_camera_capture_mode(
    state: State<'_, AppState>,
    camera_id: String,
    mode: String,
) -> CmdResult<()> {
    let mode_enum = match mode.as_str() {
        "Thumbnail" => CaptureMode::Thumbnail,
        _ => CaptureMode::Live,
    };

    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;

    if let Some(session) = vm.get_mut(&camera_id) {
        session.source.set_mode(mode_enum).map_err(to_dto)?;
    }
    Ok(())
}

fn to_dto(e: AppError) -> AppErrorDto {
    e.to_dto()
}

/// Config-panel Test Video (US-004-5): short-lived low-res UVC preview.
/// Synthetic session id `"preview"` — never collides with camera UUIDs.
const PREVIEW_SESSION_ID: &str = "preview";
const PREVIEW_MAX_W: u32 = 320;
const PREVIEW_MAX_H: u32 = 180;
const PREVIEW_MAX_FPS: u32 = 10;
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(15);

// Tauri command args are the IPC payload keys (UI contract); bundling them would change the invoke shape.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn start_video_preview(
    app: AppHandle,
    state: State<'_, AppState>,
    device_index: u32,
    device_name: Option<String>,
    width: u32,
    height: u32,
    frame_rate: u32,
    on_frame: Channel<Vec<u8>>,
) -> CmdResult<()> {
    let preview_id = PREVIEW_SESSION_ID.to_string();

    // Always thumbnail-class budget regardless of form 1080p fields.
    let w = width.clamp(160, PREVIEW_MAX_W);
    let h = height.clamp(120, PREVIEW_MAX_H);
    let fps = frame_rate.clamp(1, PREVIEW_MAX_FPS);

    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;

    // Cancel any existing preview session (hard stop — not soft-stop).
    if let Some(mut old) = vm.remove(&preview_id) {
        old.cancel.store(true, Ordering::SeqCst);
        let _ = old.source.stop();
    }
    // Also abort a pending soft-stop if something used the same id.
    cancel_pending_stop(&preview_id);

    let cancel = Arc::new(AtomicBool::new(false));
    let ring: Arc<RingBuffer1<FramePacket>> = Arc::new(RingBuffer1::new());
    let uvc_settings = crate::models::UvcSettings {
        device_index,
        device_name: device_name.unwrap_or_default(),
        width: w,
        height: h,
        frame_rate: fps,
    };
    let source = UvcVideoSource::new(
        preview_id.clone(),
        Some(app.clone()),
        uvc_settings,
        ring.clone(),
    );

    let mut session = VideoSession::new(Box::new(source), ring.clone(), cancel.clone());
    session.source.start().map_err(|e| {
        let msg = e.to_string();
        tracing::warn!(device_index, "start_video_preview open failed: {msg}");
        to_dto(e)
    })?;
    // Thumbnail pacing + 320×180 desired (same as grid idle tiles).
    let _ = session.source.set_mode(CaptureMode::Thumbnail);
    let _ = session.source.set_desired_resolution(w, h);

    // Forwarder: exit on cancel, channel close, or 15s timeout.
    let fwd_ring = ring.clone();
    let fwd_cancel = cancel.clone();
    let fwd_channel = on_frame;
    let fwd_id = preview_id.clone();
    tokio::spawn(async move {
        let start = std::time::Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(8)).await;
            if fwd_cancel.load(Ordering::Relaxed) || start.elapsed() > PREVIEW_TIMEOUT {
                break;
            }
            if let Some(packet) = fwd_ring.take() {
                if fwd_channel.send(packet.to_binary_wire()).is_err() {
                    break;
                }
            }
        }
        tracing::debug!(preview_id = %fwd_id, "video preview forwarder exit");
    });

    vm.insert(preview_id, session);
    Ok(())
}

/// Stop the video preview session (hard stop — settings panel only).
#[tauri::command]
pub async fn stop_video_preview(state: State<'_, AppState>) -> CmdResult<()> {
    let preview_id = PREVIEW_SESSION_ID.to_string();
    cancel_pending_stop(&preview_id);

    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;

    if let Some(mut session) = vm.remove(&preview_id) {
        session.cancel.store(true, Ordering::SeqCst);
        session.source.stop().map_err(to_dto)?;
    }
    Ok(())
}

#[cfg(test)]
mod reconnect_lifecycle_tests {
    use super::*;
    use crate::models::{CameraProtocol, CameraSource};
    use crate::video::traits::VideoSource;
    use std::sync::atomic::AtomicUsize;

    struct MockSource;

    impl VideoSource for MockSource {
        fn start(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn stop(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn configure(&mut self, _config: crate::models::VideoSourceConfig) -> Result<(), AppError> {
            Ok(())
        }
    }

    fn session() -> (VideoSession, Arc<RingBuffer1<FramePacket>>, Arc<AtomicBool>) {
        let ring = Arc::new(RingBuffer1::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let session = VideoSession::new(Box::new(MockSource), ring.clone(), cancel.clone());
        (session, ring, cancel)
    }

    type Setup = (
        Arc<RwLock<CameraManager>>,
        Arc<RwLock<VideoManager>>,
        Arc<ReconnectGate>,
        uuid::Uuid,
        tempfile::TempDir,
    );

    fn setup(status: CameraConnectionStatus) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());
        let control = crate::models::ControlConnectionSettings {
            protocol: CameraProtocol::ViscaUdp,
            ..Default::default()
        };
        let src = CameraSource {
            id: uuid::Uuid::new_v4(),
            source_name: "Cam".into(),
            control,
            ..Default::default()
        };
        let id = src.id;
        mgr.add_camera(src).unwrap();
        mgr.update_camera_status(&id, status);
        let vm = VideoManager::new();
        let gate = ReconnectGate::default();
        (
            Arc::new(RwLock::new(mgr)),
            Arc::new(RwLock::new(vm)),
            Arc::new(gate),
            id,
            dir,
        )
    }

    fn status(cm: &Arc<RwLock<CameraManager>>, id: &uuid::Uuid) -> String {
        format!("{:?}", cm.read().unwrap().get_camera(id).unwrap().status)
    }

    fn spawn_loop(
        cm: Arc<RwLock<CameraManager>>,
        gate: Arc<ReconnectGate>,
    ) -> (tokio::task::JoinHandle<()>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let probe_calls = calls.clone();
        let handle = tokio::spawn(CameraManager::reconnect_loop(
            cm,
            gate,
            move |_settings| {
                probe_calls.fetch_add(1, Ordering::SeqCst);
                async { Ok::<String, AppError>("ok".to_string()) }
            },
            |_id, _st| {},
        ));
        (handle, calls)
    }

    #[test]
    fn grid_video_arms_recovery() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        assert!(!gate.auto_reconnect(&id));
        let id_str = id.to_string();
        let (s, _ring, _cancel) = session();
        vm.write().unwrap().insert(id_str, s);
        commit_streaming(&cm, &gate, &id);
        assert_eq!(status(&cm, &id), "Streaming");
        assert!(gate.auto_reconnect(&id));
    }

    #[tokio::test(start_paused = true)]
    async fn capture_failure_observed_by_loop() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let id_str = id.to_string();
        let (s, ring, cancel) = session();
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);
        let (handle, calls) = spawn_loop(cm.clone(), gate.clone());
        assert!(apply_capture_failure(&vm, &cm, &id_str, &ring));
        assert_eq!(status(&cm, &id), "Error");
        assert!(!vm.read().unwrap().contains(&id_str));
        assert!(cancel.load(Ordering::SeqCst));
        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(status(&cm, &id), "Connected");
        handle.abort();
    }

    #[test]
    fn stale_capture_failure_ignored() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let id_str = id.to_string();
        let (old, ring_old, _old_cancel) = session();
        vm.write().unwrap().insert(id_str.clone(), old);
        let (new, ring_new, _new_cancel) = session();
        vm.write().unwrap().insert(id_str.clone(), new);
        commit_streaming(&cm, &gate, &id);
        assert!(!apply_capture_failure(&vm, &cm, &id_str, &ring_old));
        assert_eq!(status(&cm, &id), "Streaming");
        assert!(vm.read().unwrap().contains(&id_str));
        vm.write().unwrap().remove(&id_str);
        assert!(!apply_capture_failure(&vm, &cm, &id_str, &ring_new));
        assert_eq!(status(&cm, &id), "Streaming");
    }

    #[tokio::test(start_paused = true)]
    async fn user_disconnect_wins_over_late_callbacks() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let id_str = id.to_string();
        let (s, ring, cancel) = session();
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);
        if let Some(removed) = vm.write().unwrap().remove(&id_str) {
            removed.cancel.store(true, Ordering::SeqCst);
        }
        {
            let mut m = cm.write().unwrap();
            gate.set_auto_reconnect(id, false);
            m.update_camera_status(&id, CameraConnectionStatus::Disconnected);
        }
        assert!(!apply_capture_failure(&vm, &cm, &id_str, &ring));
        assert!(!finish_soft_stop(&vm, &cm, &id_str, &cancel));
        assert_eq!(status(&cm, &id), "Disconnected");
        let (handle, calls) = spawn_loop(cm.clone(), gate.clone());
        tokio::time::sleep(Duration::from_millis(15_100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(status(&cm, &id), "Disconnected");
        handle.abort();
    }

    #[test]
    fn soft_stop_spares_reattached_session() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let id_str = id.to_string();
        let (s, _ring, cancel_old) = session();
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);
        let new_cancel = Arc::new(AtomicBool::new(false));
        vm.write().unwrap().get_mut(&id_str).unwrap().cancel = new_cancel.clone();
        assert!(!finish_soft_stop(&vm, &cm, &id_str, &cancel_old));
        assert!(vm.read().unwrap().contains(&id_str));
        assert_eq!(status(&cm, &id), "Streaming");
        assert!(finish_soft_stop(&vm, &cm, &id_str, &new_cancel));
        assert!(!vm.read().unwrap().contains(&id_str));
        assert_eq!(status(&cm, &id), "Connected");
    }

    #[test]
    fn connect_completion_keeps_current_streaming() {
        let (cm, _vm, _gate, id, _dir) = setup(CameraConnectionStatus::Streaming);
        {
            let mut m = cm.write().unwrap();
            m.mark_control_connecting(&id);
        }
        assert_eq!(status(&cm, &id), "Streaming");
        let st = cm.write().unwrap().mark_control_connected(&id);
        assert_eq!(format!("{:?}", st.unwrap()), "Streaming");
        assert_eq!(status(&cm, &id), "Streaming");

        let (cm2, _vm2, _gate2, id2, _dir2) = setup(CameraConnectionStatus::Disconnected);
        cm2.write().unwrap().mark_control_connecting(&id2);
        assert_eq!(status(&cm2, &id2), "Connecting");
        let st2 = cm2.write().unwrap().mark_control_connected(&id2);
        assert_eq!(format!("{:?}", st2.unwrap()), "Connected");
        assert_eq!(status(&cm2, &id2), "Connected");
    }

    #[test]
    fn preview_excluded_from_recovery() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let (s, ring, _cancel) = session();
        vm.write().unwrap().insert(PREVIEW_SESSION_ID.to_string(), s);
        assert!(!apply_capture_failure(&vm, &cm, PREVIEW_SESSION_ID, &ring));
        assert!(vm.read().unwrap().contains(PREVIEW_SESSION_ID));
        assert_eq!(status(&cm, &id), "Disconnected");
        assert!(!gate.auto_reconnect(&id));
    }
}
