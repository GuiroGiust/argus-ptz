use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;

use crate::events;
use crate::models::{AppError, AppErrorDto};
use crate::state::AppState;
use crate::video::{
    list_ndi_sources, CaptureMode, FramePacket, NdiVideoSource, RingBuffer1, UvcVideoSource,
    VideoSession,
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
        drop(vm);

        if let Ok(mut cm) = state.camera_manager.write() {
            cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Streaming);
        }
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
        drop(vm);
        if let Ok(mut cm) = state.camera_manager.write() {
            cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Streaming);
        }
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
        drop(vm);
        if let Ok(mut cm) = state.camera_manager.write() {
            cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Streaming);
        }
        emit_status(&app, &camera_id, "Streaming");
        return Ok(());
    }

    // ── UVC path ──
    // Resolve UVC identity before open: name first, then index.
    let t_resolve = std::time::Instant::now();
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
    tracing::info!(
        target: "argus_ptz_lat",
        stage = "cold_open_resolve",
        camera_id = %camera_id,
        t_resolve_ms = t_resolve.elapsed().as_millis() as u64,
        "UVC resolve before open"
    );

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
    .with_resolved_device();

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
    drop(vm);

    // Streaming only after open succeeded.
    if let Ok(mut cm) = state.camera_manager.write() {
        cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Streaming);
    }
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
    _state: State<'_, AppState>,
    camera_id: String,
) -> CmdResult<()> {
    // Soft-stop: wait briefly so a remounting CameraFeed can reattach without
    // reopening the UVC device (PiP active-camera switch).
    cancel_pending_stop(&camera_id);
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
                {
                    let mut vm = match state.video_manager.write() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                    if let Some(mut session) = vm.remove(&cam_id) {
                        session.cancel.store(true, Ordering::SeqCst);
                        let _ = session.source.stop();
                        tracing::debug!(camera_id = %cam_id, "soft-stop completed");
                    }
                }

                if let Ok(uuid) = uuid::Uuid::parse_str(&cam_id) {
                    if let Ok(mut cm) = state.camera_manager.write() {
                        cm.update_camera_status(
                            &uuid,
                            crate::models::CameraConnectionStatus::Connected,
                        );
                    }
                    let _ = app2.emit(
                        events::CAMERA_STATUS_CHANGED,
                        events::CameraStatusPayload {
                            id: cam_id,
                            status: "Connected".to_string(),
                        },
                    );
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
