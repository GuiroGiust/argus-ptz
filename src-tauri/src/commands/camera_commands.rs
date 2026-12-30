use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

use crate::models::PtzPose;
use crate::models::{
    AppError, AppErrorDto, CameraConnectionStatus, CameraPreset, CameraProtocol, CameraSource,
    ControlConnectionSettings, UvcSettings,
};
use crate::services::PersistReport;
use crate::state::AppState;
use crate::transports::traits::CameraTransport;

type CmdResult<T> = Result<T, AppErrorDto>;

/// Normalize video protocol strings to canonical PascalCase (US-004-4.1 SSOT).
pub fn normalize_video_protocol(p: &str) -> String {
    let t = p.trim();
    if t.is_empty() {
        return "Uvc".to_string();
    }
    match t.to_lowercase().as_str() {
        "uvc" | "usb" | "webcam" => "Uvc".to_string(),
        "ndi" => "Ndi".to_string(),
        "rtmp" => "Rtmp".to_string(),
        "none" => "None".to_string(),
        _ => t.to_string(),
    }
}

#[cfg(test)]
mod protocol_tests {
    use super::normalize_video_protocol;

    #[test]
    fn normalizes_uvc_aliases() {
        assert_eq!(normalize_video_protocol("UVC"), "Uvc");
        assert_eq!(normalize_video_protocol("uvc"), "Uvc");
        assert_eq!(normalize_video_protocol(""), "Uvc");
        assert_eq!(normalize_video_protocol("Ndi"), "Ndi");
        assert_eq!(normalize_video_protocol("NDI"), "Ndi");
    }

    #[test]
    fn normalizes_usb_webcam_rtmp_none_and_unknown() {
        assert_eq!(normalize_video_protocol(" usb "), "Uvc");
        assert_eq!(normalize_video_protocol("USB"), "Uvc");
        assert_eq!(normalize_video_protocol("WEBCAM"), "Uvc");
        assert_eq!(normalize_video_protocol(" Webcam "), "Uvc");
        assert_eq!(normalize_video_protocol("rtmp"), "Rtmp");
        assert_eq!(normalize_video_protocol(" RTMP "), "Rtmp");
        assert_eq!(normalize_video_protocol("none"), "None");
        assert_eq!(normalize_video_protocol("NONE"), "None");
        // Unknown tokens keep their trimmed spelling.
        assert_eq!(normalize_video_protocol("Foo"), "Foo");
        assert_eq!(normalize_video_protocol("  Foo  "), "Foo");
    }

    #[test]
    fn whitespace_only_collapses_to_uvc() {
        assert_eq!(normalize_video_protocol("   "), "Uvc");
        assert_eq!(normalize_video_protocol("\t"), "Uvc");
        assert_eq!(normalize_video_protocol(" \n "), "Uvc");
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_control_settings;
    use crate::models::{CameraProtocol, ControlConnectionSettings};

    fn sample(protocol: CameraProtocol, port: u16) -> ControlConnectionSettings {
        ControlConnectionSettings {
            protocol,
            ip_address: "10.1.2.3".into(),
            port,
            serial_port: "COM4".into(),
            default_pan_tilt_speed: 0.42,
            default_zoom_speed: 0.77,
            uvc_device_name: "Face Cam".into(),
            uvc_device_index: 3,
        }
    }

    fn assert_only_port_may_change(input: &ControlConnectionSettings, port: u16) {
        let out = resolve_control_settings(input);
        assert_eq!(out.protocol, input.protocol);
        assert_eq!(out.ip_address, input.ip_address);
        assert_eq!(out.serial_port, input.serial_port);
        assert_eq!(
            out.default_pan_tilt_speed.to_bits(),
            input.default_pan_tilt_speed.to_bits()
        );
        assert_eq!(
            out.default_zoom_speed.to_bits(),
            input.default_zoom_speed.to_bits()
        );
        assert_eq!(out.uvc_device_name, input.uvc_device_name);
        assert_eq!(out.uvc_device_index, input.uvc_device_index);
        assert_eq!(out.port, port);
    }

    #[test]
    fn port_zero_visca_udp_defaults_to_52381() {
        assert_only_port_may_change(&sample(CameraProtocol::ViscaUdp, 0), 52381);
    }

    #[test]
    fn port_zero_obsbot_osc_defaults_to_16284() {
        assert_only_port_may_change(&sample(CameraProtocol::ObsbotOsc, 0), 16284);
    }

    #[test]
    fn port_zero_uvc_and_none_stay_zero() {
        assert_only_port_may_change(&sample(CameraProtocol::Uvc, 0), 0);
        assert_only_port_may_change(&sample(CameraProtocol::None, 0), 0);
    }

    #[test]
    fn nonzero_port_is_kept() {
        assert_only_port_may_change(&sample(CameraProtocol::ViscaUdp, 1259), 1259);
        assert_only_port_may_change(&sample(CameraProtocol::ObsbotOsc, 9000), 9000);
        assert_only_port_may_change(&sample(CameraProtocol::Uvc, 1), 1);
        assert_only_port_may_change(&sample(CameraProtocol::None, 80), 80);
    }
}

#[tauri::command]
pub async fn get_cameras(state: State<'_, AppState>) -> CmdResult<Vec<CameraSource>> {
    let mgr = state
        .camera_manager
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    // Legacy configs may still say "UVC"; surface canonical form to the UI.
    Ok(mgr
        .get_cameras()
        .into_iter()
        .map(|mut c| {
            c.video.protocol = normalize_video_protocol(&c.video.protocol);
            c
        })
        .collect())
}

#[tauri::command]
pub async fn get_camera(state: State<'_, AppState>, id: String) -> CmdResult<CameraSource> {
    let uuid = Uuid::parse_str(&id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {id}"))))?;
    let mgr = state
        .camera_manager
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    mgr.get_camera(&uuid)
        .cloned()
        .ok_or_else(|| AppErrorDto::from(AppError::CameraNotFound(id)))
}

#[tauri::command]
pub async fn add_camera(
    app: AppHandle,
    state: State<'_, AppState>,
    mut source: CameraSource,
) -> CmdResult<CameraSource> {
    // Always assign a fresh id for adds (ignore client-side nil/garbage ids).
    source.id = Uuid::new_v4();
    source.video.protocol = normalize_video_protocol(&source.video.protocol);
    source.video.source_name = source.video.source_name.trim().to_string();
    if source.video.source_name.is_empty() {
        source.video.source_name = source.source_name.trim().to_string();
    }
    source.source_name = source.source_name.trim().to_string();
    if source.source_name.is_empty() {
        source.source_name = if source.video.source_name.is_empty() {
            "Camera".to_string()
        } else {
            source.video.source_name.clone()
        };
    }
    source.status = CameraConnectionStatus::Disconnected;
    source.is_active = false;
    // New cameras never carry presets from a stale form draft.
    source.presets.clear();
    source.preset_offset = (0.0, 0.0, 0.0);

    // Clamp UVC fields (NaN/negative from JS would otherwise serialize oddly).
    source.uvc.device_index = source.uvc.device_index.min(256);
    source.uvc.width = source.uvc.width.clamp(160, 7680);
    source.uvc.height = source.uvc.height.clamp(120, 4320);
    source.uvc.frame_rate = source.uvc.frame_rate.clamp(1, 120);

    tracing::info!(
        name = %source.source_name,
        video = %source.video.protocol,
        control = ?source.control.protocol,
        device_index = source.uvc.device_index,
        "add_camera: inserting"
    );

    let snapshot = {
        let mut mgr = state
            .camera_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        mgr.add_camera_deferred(source.clone()).map_err(AppErrorDto::from)?
    };
    let report = snapshot.save_blocking().await?;

    emit_camera_mutation(&app, crate::events::CAMERA_ADDED, &source, &report);
    tracing::info!(id = %source.id, "add_camera: ok");
    Ok(source)
}

/// Config-dialog save. The dialog sends its open-time snapshot, so it must never own
/// `preset_offset`, `presets`, `status`, or `is_active` (New Center / Reset / preset
/// Save, the reconnect loop, and controller Select/Next may have changed them while it
/// was open). Offset, presets, and status come from the stored camera. `is_active` is
/// whether this id is the live active camera. Every other field saves from the payload.
/// Unknown id -> CameraNotFound, as before.
fn merge_dialog_update(
    mgr: &crate::services::CameraManager,
    mut source: CameraSource,
) -> CameraSource {
    source.video.protocol = normalize_video_protocol(&source.video.protocol);
    if let Some(stored) = mgr.get_camera(&source.id) {
        source.preset_offset = stored.preset_offset;
        source.presets = stored.presets.clone();
        source.status = stored.status.clone();
    }
    source.is_active = mgr.get_active_camera_id() == Some(source.id);
    source
}

#[cfg(test)]
pub(crate) fn apply_dialog_update(
    mgr: &mut crate::services::CameraManager,
    source: CameraSource,
) -> Result<CameraSource, AppError> {
    let source = merge_dialog_update(mgr, source);
    mgr.update_camera(source.clone())?;
    Ok(source)
}

/// Take the camera's video session out of the manager (no-op if none). The caller stops it after dropping all locks.
fn take_video_session(
    vm: &mut crate::video::VideoManager,
    id: &str,
) -> Option<crate::video::VideoSession> {
    vm.remove(id)
}

/// Stop a taken session outside all locks (source.stop may block on the capture thread).
fn stop_taken_session(session: Option<crate::video::VideoSession>) {
    if let Some(mut session) = session {
        session.cancel_all();
        let _ = session.source.stop();
    }
}

/// True when the fields that select the video source differ. Compare protocol via normalize_video_protocol on both sides.
fn video_identity_changed(prev: &CameraSource, next: &CameraSource) -> bool {
    normalize_video_protocol(&prev.video.protocol)
        != normalize_video_protocol(&next.video.protocol)
        || prev.video.source_name != next.video.source_name
        || prev.video.url != next.video.url
        || prev.uvc.device_index != next.uvc.device_index
        || prev.uvc.device_name != next.uvc.device_name
}

/// Body of remove_camera (testable without AppHandle).
fn remove_camera_in(state: &AppState, uuid: Uuid) -> Result<PersistReport, AppErrorDto> {
    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    let session = take_video_session(&mut vm, &uuid.to_string());

    // Keep vm held through the removal so an in-flight start_video cannot insert a
    // session for the removed camera in between.
    let result = {
        let mut cm = state
            .camera_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        cm.mark_user_disconnected(&uuid);
        cm.remove_camera_deferred(&uuid)
            .map(|(_removed, snapshot)| snapshot)
            .map_err(AppErrorDto::from)
    };
    drop(vm);
    let result = result.map(|snapshot| snapshot.save());
    stop_taken_session(session);
    result
}

/// Body of update_camera (testable without AppHandle).
fn update_camera_in(
    state: &AppState,
    source: CameraSource,
) -> Result<(CameraSource, PersistReport), AppErrorDto> {
    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;

    let (saved, report, session) = {
        let mut cm = state
            .camera_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        let prev = cm.get_camera(&source.id).cloned();
        let mut saved = merge_dialog_update(&cm, source);
        let snapshot = cm
            .update_camera_deferred(saved.clone())
            .map_err(AppErrorDto::from)?;
        let mut session = None;
        if let Some(prev) = prev {
            if video_identity_changed(&prev, &saved) {
                session = take_video_session(&mut vm, &saved.id.to_string());
                cm.mark_user_disconnected(&saved.id);
                saved = cm.get_camera(&saved.id).cloned().unwrap_or(saved);
            }
        }
        (saved, snapshot, session)
    };
    drop(vm);
    let report = report.save();
    stop_taken_session(session);
    Ok((saved, report))
}

#[tauri::command]
pub async fn update_camera(
    app: AppHandle,
    state: State<'_, AppState>,
    source: CameraSource,
) -> CmdResult<()> {
    let _ = state;
    let app_for_update = app.clone();
    let (saved, report) = tokio::task::spawn_blocking(move || {
        let state = app_for_update.state::<AppState>();
        update_camera_in(&state, source)
    })
    .await
    .map_err(|e| AppErrorDto::from(AppError::Internal(format!("update task failed: {e}"))))??;
    emit_camera_mutation(&app, crate::events::CAMERA_UPDATED, &saved, &report);
    Ok(())
}

#[tauri::command]
pub async fn remove_camera(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<()> {
    let uuid = Uuid::parse_str(&id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {id}"))))?;

    let _ = state;
    let app_for_remove = app.clone();
    let report = tokio::task::spawn_blocking(move || {
        let state = app_for_remove.state::<AppState>();
        remove_camera_in(&state, uuid)
    })
    .await
    .map_err(|e| AppErrorDto::from(AppError::Internal(format!("remove task failed: {e}"))))??;

    emit_camera_mutation(&app, crate::events::CAMERA_REMOVED, &id, &report);

    Ok(())
}

type SelectorSaveFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<PersistReport, AppErrorDto>> + Send>>;

pub(crate) fn begin_selector_camera_selection(
    state: &AppState,
    uuid: Uuid,
) -> Result<(String, u64, SelectorSaveFuture), AppErrorDto> {
    let mut mgr = state
        .camera_manager
        .write()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    let snapshot = mgr
        .set_active_camera_deferred(uuid)
        .map_err(AppErrorDto::from)?;
    let generation = state.obs_service.begin_camera_selection();
    let name = mgr
        .get_camera(&uuid)
        .map(|c| c.source_name.clone())
        .unwrap_or_default();
    Ok((name, generation, Box::pin(snapshot.save_blocking())))
}

#[tauri::command]
pub async fn select_active_camera(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<()> {
    let uuid = Uuid::parse_str(&id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {id}"))))?;

    let (camera_name, generation, save) = begin_selector_camera_selection(&state, uuid)?;
    let report = save.await?;

    emit_camera_mutation(&app, crate::events::CAMERA_SELECTED, &id, &report);

    spawn_obs_scene_switch(
        &state,
        id,
        camera_name,
        generation,
        ObsSwitchSource::Selector,
    );

    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum ObsSwitchSource {
    Selector,
    Controller,
}

/// Fire-and-forget OBS scene switch when enabled + mapped.
/// Shared by the in-app selector and controller camera selection.
pub(crate) fn spawn_obs_scene_switch(
    state: &AppState,
    cam_id: String,
    camera_name: String,
    generation: u64,
    source: ObsSwitchSource,
) -> tauri::async_runtime::JoinHandle<()> {
    let obs = state.obs_service.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = obs
            .on_camera_selected_with_generation(&cam_id, &camera_name, generation)
            .await
        {
            match source {
                ObsSwitchSource::Selector => {
                    tracing::debug!(error = %e, "OBS scene switch skipped/failed");
                }
                ObsSwitchSource::Controller => {
                    tracing::warn!(error = %e, "OBS scene switch skipped/failed");
                }
            }
        }
    })
}

#[tauri::command]
pub async fn clear_active_camera(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let cleared = {
        let mut mgr = state
            .camera_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        mgr.clear_active_camera_deferred()
    };

    if let Some((id, snapshot)) = cleared {
        let report = snapshot.save_blocking().await?;
        emit_camera_mutation(
            &app,
            crate::events::CAMERA_DESELECTED,
            &id.to_string(),
            &report,
        );
    }

    Ok(())
}

#[tauri::command]
pub async fn get_active_camera(state: State<'_, AppState>) -> CmdResult<Option<CameraSource>> {
    let mgr = state
        .camera_manager
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    Ok(mgr.get_active_camera().cloned())
}

fn emit_camera_status(app: &AppHandle, id: &str, status: &str) {
    let _ = app.emit(
        crate::events::CAMERA_STATUS_CHANGED,
        serde_json::json!({
            "id": id,
            "status": status,
        }),
    );
}

/// Event names a camera mutation emits. The camera event is always first so the UI
/// matches memory even when the disk write failed. Persist events follow.
pub(crate) fn mutation_event_names(
    camera_event: &'static str,
    report: &PersistReport,
) -> Vec<&'static str> {
    let mut names = vec![camera_event];
    match report {
        PersistReport::Failed { .. } => names.push(crate::events::CAMERA_PERSIST_FAILED),
        PersistReport::Recovered => names.push(crate::events::CAMERA_PERSIST_RECOVERED),
        PersistReport::Saved => {}
    }
    names
}

pub(crate) fn emit_persist_report<R: tauri::Runtime>(app: &AppHandle<R>, report: &PersistReport) {
    match report {
        PersistReport::Failed { message } => {
            let _ = app.emit(
                crate::events::CAMERA_PERSIST_FAILED,
                &crate::events::CameraPersistFailedPayload {
                    message: message.clone(),
                },
            );
        }
        PersistReport::Recovered => {
            let _ = app.emit(crate::events::CAMERA_PERSIST_RECOVERED, ());
        }
        PersistReport::Saved => {}
    }
}

/// Camera event, then the persist notice from [`mutation_event_names`].
pub(crate) fn emit_camera_mutation<R, S>(
    app: &AppHandle<R>,
    camera_event: &'static str,
    payload: &S,
    report: &PersistReport,
) where
    R: tauri::Runtime,
    S: serde::Serialize + Clone,
{
    for event in mutation_event_names(camera_event, report) {
        if event == crate::events::CAMERA_PERSIST_FAILED {
            if let PersistReport::Failed { message } = report {
                let _ = app.emit(
                    event,
                    &crate::events::CameraPersistFailedPayload {
                        message: message.clone(),
                    },
                );
            }
        } else if event == crate::events::CAMERA_PERSIST_RECOVERED {
            let _ = app.emit(event, ());
        } else {
            let _ = app.emit(event, payload);
        }
    }
    // The pop-out title follows every camera mutation from here, not from each caller.
    crate::commands::window_commands::refresh_popout_title_after_camera_event(app);
}

const DEFAULT_VISCA_UDP_PORT: u16 = 52381;
const DEFAULT_OBSBOT_OSC_PORT: u16 = 16284;

/// Resolve default control ports when the form left port at 0.
fn resolve_control_settings(settings: &ControlConnectionSettings) -> ControlConnectionSettings {
    let mut s = settings.clone();
    if s.port == 0 {
        s.port = match s.protocol {
            CameraProtocol::ViscaUdp => DEFAULT_VISCA_UDP_PORT,
            CameraProtocol::ObsbotOsc => DEFAULT_OBSBOT_OSC_PORT,
            _ => s.port,
        };
    }
    s
}

/// Probe a control transport with a safe no-op. Drops the transport after success/fail.
/// Shared by `test_control_connection` and `connect_camera`.
///
/// For `CameraProtocol::Uvc`, pass sibling `UvcSettings` (or pre-fill
/// `settings.uvc_device_name` / `uvc_device_index`).
pub async fn probe_control_connection(
    settings: &ControlConnectionSettings,
) -> Result<String, AppError> {
    probe_control_connection_with_uvc(settings, None).await
}

pub async fn probe_control_connection_with_uvc(
    settings: &ControlConnectionSettings,
    uvc: Option<&UvcSettings>,
) -> Result<String, AppError> {
    let mut settings = resolve_control_settings(settings);
    if matches!(settings.protocol, CameraProtocol::Uvc) {
        if let Some(u) = uvc {
            settings = settings.with_uvc_identity(u);
        }
    }

    match settings.protocol {
        CameraProtocol::None => Ok("No control configured".to_string()),
        CameraProtocol::ViscaUdp => {
            use crate::transports::traits::CameraTransport;
            use crate::transports::visca_commands::build_pan_tilt_stop;
            use crate::transports::visca_udp::ViscaUdpTransport;

            if settings.ip_address.trim().is_empty() {
                return Err(AppError::Internal(
                    "VISCA UDP requires an IP address".to_string(),
                ));
            }

            let addr: std::net::SocketAddr =
                format!("{}:{}", settings.ip_address.trim(), settings.port)
                    .parse()
                    .map_err(|_| {
                        AppError::Internal(format!(
                            "Invalid address: {}:{}",
                            settings.ip_address, settings.port
                        ))
                    })?;

            let bind: std::net::SocketAddr = "0.0.0.0:0".parse().unwrap();
            let transport = ViscaUdpTransport::new(bind, addr).await?;
            transport
                .send_async(build_pan_tilt_stop(), 0)
                .await
                .map_err(|e| AppError::Internal(format!("Probe failed: {e}")))?;

            Ok(format!(
                "OK — VISCA UDP reachable at {}:{}",
                settings.ip_address.trim(),
                settings.port
            ))
        }
        CameraProtocol::ViscaSerial => {
            use crate::transports::traits::CameraTransport;
            use crate::transports::visca_commands::build_pan_tilt_stop;
            use crate::transports::visca_serial::ViscaSerialTransport;

            if settings.serial_port.trim().is_empty() {
                return Err(AppError::Internal(
                    "VISCA Serial requires a COM port".to_string(),
                ));
            }

            let transport = ViscaSerialTransport::new(settings.serial_port.trim()).await?;
            transport
                .send_async(build_pan_tilt_stop(), 0)
                .await
                .map_err(|e| AppError::Internal(format!("Probe failed: {e}")))?;

            Ok(format!(
                "OK — VISCA Serial open on {}",
                settings.serial_port.trim()
            ))
        }
        CameraProtocol::ObsbotOsc => {
            use crate::transports::obsbot_osc::{
                build_connect, build_wake_sleep, ObsbotOscTransport,
            };
            use crate::transports::traits::CameraTransport;

            if settings.ip_address.trim().is_empty() {
                return Err(AppError::Internal(
                    "OBSBOT OSC requires an IP address".to_string(),
                ));
            }

            let transport = ObsbotOscTransport::from_settings(&settings)
                .await
                .map_err(|e| AppError::Internal(format!("OBSBOT open failed: {e}")))?;

            // Real session open: Connected + Wake (same as C# EnsureConnectedAsync).
            // Do **not** send absolute (0,0) — that recenters the head on every connect/probe
            // (e.g. remounting Cameras after Controller nav → fetchCameras → connect).
            transport
                .send_async(build_connect(0), 10)
                .await
                .map_err(|e| AppError::Internal(format!("OBSBOT Connected probe failed: {e}")))?;
            transport
                .send_async(build_wake_sleep(0, true), 20)
                .await
                .map_err(|e| AppError::Internal(format!("OBSBOT Wake probe failed: {e}")))?;

            Ok(format!(
                "OK — OBSBOT OSC at {}:{} (WebCam General protocol)",
                settings.ip_address.trim(),
                settings.port
            ))
        }
        CameraProtocol::Uvc => {
            use crate::transports::uvc_control::UvcControlTransport;
            let transport = UvcControlTransport::from_settings(&settings).await?;
            transport.probe().await
        }
        CameraProtocol::Ndi => {
            #[cfg(windows)]
            {
                use crate::transports::ndi_control::NdiControlTransport;
                use crate::transports::traits::CameraTransport;
                let name = if !settings.ip_address.trim().is_empty() {
                    settings.ip_address.trim().to_string()
                } else {
                    settings.serial_port.trim().to_string()
                };
                if name.is_empty() {
                    return Err(AppError::Internal(
                        "NDI control requires source name (IP field)".into(),
                    ));
                }
                // Prefer active video receiver; else ephemeral connect.
                if let Some(h) = crate::video::ndi_registry::lookup_by_source(&name) {
                    let guard = h
                        .lock()
                        .map_err(|_| AppError::Internal("NDI lock poisoned".into()))?;
                    let supported = guard.receiver.ptz_is_supported();
                    return Ok(if supported {
                        format!("OK — NDI PTZ supported on live source '{name}'")
                    } else {
                        format!(
                            "OK — NDI source '{name}' connected (video live) but PTZ not advertised"
                        )
                    });
                }
                let t = NdiControlTransport::from_settings(&settings).await?;
                // Light relative zero as connectivity probe.
                t.send_pan_tilt_relative(0.0, 0.0, 0.1)
                    .await
                    .map_err(|e| AppError::Internal(format!("NDI PTZ probe: {e}")))?;
                Ok(format!("OK — NDI control path open for '{name}'"))
            }
            #[cfg(not(windows))]
            {
                Err(AppError::Internal(
                    "NDI control is only supported on Windows".into(),
                ))
            }
        }
        other => Err(AppError::ProtocolNotSupported(other)),
    }
}

fn release_flight_and_spawn_image_apply<F, Fut>(
    flight: crate::state::InFlight<'_>,
    connected: bool,
    apply: F,
) where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    drop(flight);
    if connected {
        tokio::spawn(apply());
    }
}

#[tauri::command]
pub async fn connect_camera(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<()> {
    let uuid = Uuid::parse_str(&id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {id}"))))?;

    // Snapshot control settings (+ UVC identity) and whether video is already streaming.
    let (control, was_streaming, already_ready) = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        let camera = mgr
            .get_camera(&uuid)
            .ok_or_else(|| AppErrorDto::from(AppError::CameraNotFound(id.clone())))?;
        let streaming = matches!(camera.status, CameraConnectionStatus::Streaming);
        let ready = matches!(
            camera.status,
            CameraConnectionStatus::Connected | CameraConnectionStatus::Streaming
        );
        let control = camera.control.clone().with_uvc_identity(&camera.uvc);
        (control, streaming, ready)
    };

    // Skip invasive probe when already connected (avoids OBSBOT recentering / dual-open churn
    // when CameraGrid remounts and re-fetches cameras).
    // Still re-emit status so FE optimistic "Connecting" cannot get stuck.
    if already_ready {
        let status_str = if was_streaming {
            "Streaming"
        } else {
            "Connected"
        };
        state.reconnect_gate.set_auto_reconnect(uuid, true);
        emit_camera_status(&app, &id, status_str);
        tracing::debug!(id = %id, %status_str, "connect_camera: already ready — re-emit, skip probe");
        return Ok(());
    }

    // Single-flight with the §8.4 reconnect loop: one connect/probe per camera at a time.
    let Some(flight) = state.reconnect_gate.try_begin(uuid) else {
        tracing::debug!(id = %id, "connect_camera: connect/probe already in flight");
        return Err(AppErrorDto::from(AppError::Internal(
            "Connect already in progress".into(),
        )));
    };

    {
        let mut mgr = state
            .camera_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        mgr.mark_control_connecting(&uuid);
    }
    emit_camera_status(&app, &id, "Connecting");

    // Protocol None: control-ready without a transport (video-only).
    if matches!(control.protocol, CameraProtocol::None) {
        let status = {
            let mut mgr = state
                .camera_manager
                .write()
                .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
            mgr.mark_control_connected(&uuid)
        };
        state.reconnect_gate.set_auto_reconnect(uuid, true);
        let connected = status.is_some();
        if let Some(status) = status {
            emit_camera_status(&app, &id, &format!("{status:?}"));
        }
        tracing::info!(id = %id, "connect_camera: protocol None — Connected (no transport)");
        release_flight_and_spawn_image_apply(flight, connected, {
            let app = app.clone();
            move || async move {
                let state = app.state::<AppState>();
                super::uvc_image_commands::apply_saved_uvc_image(&state, uuid).await;
            }
        });
        return Ok(());
    }

    match probe_control_connection(&control).await {
        Ok(msg) => {
            // Preserve a CURRENT Streaming (start_video may finish during the probe).
            let status = {
                let mut mgr = state
                    .camera_manager
                    .write()
                    .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
                mgr.mark_control_connected(&uuid)
            };
            state.reconnect_gate.set_auto_reconnect(uuid, true);
            let connected = status.is_some();
            if let Some(status) = status {
                emit_camera_status(&app, &id, &format!("{status:?}"));
            }
            tracing::info!(id = %id, %msg, "connect_camera: ok");
            release_flight_and_spawn_image_apply(flight, connected, {
                let app = app.clone();
                move || async move {
                    let state = app.state::<AppState>();
                    super::uvc_image_commands::apply_saved_uvc_image(&state, uuid).await;
                }
            });
            Ok(())
        }
        Err(e) => {
            {
                let mut mgr = state
                    .camera_manager
                    .write()
                    .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
                mgr.update_camera_status(&uuid, CameraConnectionStatus::Error);
            }
            emit_camera_status(&app, &id, "Error");
            tracing::warn!(id = %id, error = %e, "connect_camera: probe failed");
            Err(AppErrorDto::from(e))
        }
    }
}

/// User Disconnect: stop video, stay Disconnected (no auto-reconnect), drop the cached pose.
/// The pre-disconnect pose is not valid for a later New Center.
pub(crate) fn apply_user_disconnect(state: &AppState, id: &str) -> Result<(), AppErrorDto> {
    let uuid = Uuid::parse_str(id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {id}"))))?;

    // Stop any live video session so the grid cannot keep streaming after disconnect.
    // Lock order video_manager -> camera_manager; the disconnect epoch is bumped under the
    // video guard so a start_video retaking it after its UVC resolve sees it (never opens).
    // source.stop runs after both locks drop (it may join the capture thread).
    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    let _busy = crate::commands::video_commands::VideoBusyGuard::acquire(id);
    let session = take_video_session(&mut vm, id);
    if let Some(taken) = &session {
        taken.cancel_all();
    }

    let mut mgr = state
        .camera_manager
        .write()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;

    if mgr.get_camera(&uuid).is_none() {
        drop(mgr);
        drop(vm);
        crate::commands::video_commands::stop_taken_session(session);
        return Err(AppErrorDto::from(AppError::CameraNotFound(id.to_string())));
    }

    // User Disconnect: never auto-reconnect (cleared under the manager write lock so an
    // in-flight reconnect probe cannot write Connected over it).
    state.reconnect_gate.set_auto_reconnect(uuid, false);
    mgr.mark_user_disconnected(&uuid);
    drop(mgr);
    drop(vm);
    crate::commands::video_commands::stop_taken_session(session);
    state.clear_last_pose(&uuid);
    Ok(())
}

#[tauri::command]
pub async fn disconnect_camera(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<()> {
    let _ = state;
    let app_for_stop = app.clone();
    let id_for_stop = id.clone();
    tokio::task::spawn_blocking(move || {
        let state = app_for_stop.state::<AppState>();
        apply_user_disconnect(&state, &id_for_stop)
    })
    .await
    .map_err(|e| AppErrorDto::from(AppError::Internal(format!("disconnect task failed: {e}"))))??;
    emit_camera_status(&app, &id, "Disconnected");
    Ok(())
}

/// Reconnect loop saw a new link state. `Connected` follows a drop; `Error` is a failed
/// probe. The cached pose is from before that link and must not seed New Center.
pub(crate) fn on_reconnect_status(state: &AppState, id: Uuid, status: &CameraConnectionStatus) {
    if matches!(
        status,
        CameraConnectionStatus::Connected | CameraConnectionStatus::Error
    ) {
        state.clear_last_pose(&id);
    }
}

/// Ask the camera's transport for its hardware pose (any protocol that implements
/// `query_pose`). On success the pose also becomes the camera's software truth.
pub(crate) async fn capture_live_pose(state: &AppState, uuid: &Uuid) -> Option<PtzPose> {
    let mut control = {
        let mgr = state.camera_manager.read().ok()?;
        mgr.get_camera(uuid).map(|c| c.control.clone())?
    };
    if control.port == 0 && matches!(control.protocol, CameraProtocol::ViscaUdp) {
        control.port = 52381;
    }
    let factory = {
        let registry = state.transport_registry.read().ok()?;
        registry.get_factory(&control.protocol)?
    };
    let transport = match factory(control).await {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(camera = %uuid, error = %e, "pose readback: could not open transport");
            return None;
        }
    };
    let pose = read_transport_pose(transport.as_ref(), uuid).await?;
    state.set_last_pose(*uuid, pose);
    Some(pose)
}

/// `query_pose` with errors logged and folded into `None` (caller falls back to software pose).
pub(crate) async fn read_transport_pose(
    transport: &dyn CameraTransport,
    uuid: &Uuid,
) -> Option<PtzPose> {
    match transport.query_pose().await {
        Ok(Some((pan, tilt, zoom))) => Some(PtzPose { pan, tilt, zoom }),
        Ok(None) => None,
        Err(e) => {
            tracing::warn!(camera = %uuid, error = %e, "pose readback failed — using software pose");
            None
        }
    }
}

#[tauri::command]
pub async fn save_preset(
    app: AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
    preset: CameraPreset,
) -> CmdResult<()> {
    let (camera, preset, report) =
        crate::commands::preset_commands::save_preset_core(&state, &camera_id, preset).await?;
    emit_camera_mutation(&app, crate::events::CAMERA_UPDATED, &camera, &report);
    let _ = app.emit(
        "preset-saved",
        &serde_json::json!({
            "camera_id": camera_id,
            "preset_number": preset.number,
        }),
    );
    Ok(())
}

#[tauri::command]
pub async fn delete_preset(
    app: AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
    preset_number: u32,
) -> CmdResult<()> {
    let uuid = Uuid::parse_str(&camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;

    let snapshot = {
        let mut mgr = state
            .camera_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;

        let mut camera = mgr
            .get_camera(&uuid)
            .cloned()
            .ok_or_else(|| AppErrorDto::from(AppError::CameraNotFound(camera_id.clone())))?;

        camera.presets.retain(|p| p.number != preset_number);
        Ok::<_, AppErrorDto>(mgr.update_camera_deferred(camera)?)
    }?;
    let report = snapshot.save_blocking().await?;
    emit_persist_report(&app, &report);

    let _ = app.emit(
        "preset-deleted",
        &serde_json::json!({
            "camera_id": camera_id,
            "preset_number": preset_number,
        }),
    );
    Ok(())
}

/// Probe a control transport with a safe no-op command.
/// Returns Ok(status_message) on success, Err on connection failure.
///
/// Optional `uvc` supplies device identity when `settings.protocol` is `Uvc`.
#[tauri::command]
pub async fn test_control_connection(
    settings: ControlConnectionSettings,
    uvc: Option<UvcSettings>,
) -> CmdResult<String> {
    probe_control_connection_with_uvc(&settings, uvc.as_ref())
        .await
        .map_err(AppErrorDto::from)
}

#[cfg(test)]
mod live_pose_tests {
    use super::*;
    use crate::services::CameraManager;
    use crate::transports::traits::TransportResult;
    use crate::video::traits::VideoSource;
    use crate::video::{FramePacket, RingBuffer1, VideoSession};
    use async_trait::async_trait;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, RwLock};
    use std::time::Duration;

    /// Hardware that reports a fixed pose, like a UVC head after the user jogged it.
    #[derive(Debug)]
    struct PosedTransport((f64, f64, f64));

    #[async_trait]
    impl CameraTransport for PosedTransport {
        async fn send_async(&self, _c: Vec<u8>, _d: u64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_relative(&self, _p: f64, _t: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_relative(&self, _z: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_absolute(&self, _p: f64, _t: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_absolute(&self, _z: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn recall_preset(&self, _p: f64, _t: f64, _z: f64, _f: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_command(&self, _c: Vec<u8>) -> TransportResult<()> {
            Ok(())
        }
        async fn query_pose(&self) -> TransportResult<Option<(f64, f64, f64)>> {
            Ok(Some(self.0))
        }
    }

    /// Inquiry unsupported (OBSBOT OSC `query_pose` is `Ok(None)`).
    #[derive(Debug)]
    struct SilentTransport;

    #[async_trait]
    impl CameraTransport for SilentTransport {
        async fn send_async(&self, _c: Vec<u8>, _d: u64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_relative(&self, _p: f64, _t: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_relative(&self, _z: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_absolute(&self, _p: f64, _t: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_absolute(&self, _z: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn recall_preset(&self, _p: f64, _t: f64, _z: f64, _f: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_command(&self, _c: Vec<u8>) -> TransportResult<()> {
            Ok(())
        }
        async fn query_pose(&self) -> TransportResult<Option<(f64, f64, f64)>> {
            Ok(None)
        }
    }

    #[derive(Debug)]
    struct IdleSource;

    impl VideoSource for IdleSource {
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

    fn pre_loss_pose() -> PtzPose {
        PtzPose {
            pan: 0.33,
            tilt: -0.22,
            zoom: 0.15,
        }
    }

    fn uvc_state() -> (Arc<AppState>, Uuid, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(AppState {
            camera_manager: Arc::new(RwLock::new(CameraManager::new(dir.path().to_path_buf()))),
            ..Default::default()
        });
        let uuid = Uuid::new_v4();
        state
            .camera_manager
            .write()
            .unwrap()
            .add_camera(CameraSource {
                id: uuid,
                control: ControlConnectionSettings {
                    protocol: CameraProtocol::Uvc,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
        (state, uuid, dir)
    }

    fn cam_status(state: &AppState, id: &Uuid) -> String {
        format!(
            "{:?}",
            state
                .camera_manager
                .read()
                .unwrap()
                .get_camera(id)
                .unwrap()
                .status
        )
    }

    fn arm_streaming(state: &AppState, uuid: Uuid) -> Arc<RingBuffer1<FramePacket>> {
        let ring = Arc::new(RingBuffer1::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let session = VideoSession::new(Box::new(IdleSource), ring.clone(), cancel);
        state
            .video_manager
            .write()
            .unwrap()
            .insert(uuid.to_string(), session);
        crate::commands::video_commands::commit_streaming(
            &state.camera_manager,
            &state.reconnect_gate,
            &uuid,
        );
        ring
    }

    fn register_silent(state: &AppState) {
        state.transport_registry.write().unwrap().register(
            CameraProtocol::Uvc,
            Arc::new(|_s| {
                Box::pin(async { Ok(Box::new(SilentTransport) as Box<dyn CameraTransport>) })
            }),
        );
    }

    /// Same callback `lib.rs` passes to the reconnect loop; the UVC device counts as present
    /// (the real presence gate enumerates Media Foundation, which linux lacks).
    async fn drive_reconnect(state: &Arc<AppState>) {
        let cb = Arc::clone(state);
        let handle = tokio::spawn(CameraManager::reconnect_loop_with_video(
            Arc::clone(&state.camera_manager),
            Arc::clone(&state.reconnect_gate),
            |_settings| async { Ok::<String, AppError>("ok".to_string()) },
            |_name, _index| async { true },
            move |id, status| {
                super::on_reconnect_status(&cb, id, &status);
            },
        ));
        tokio::time::sleep(Duration::from_millis(5_100)).await;
        handle.abort();
    }

    #[tokio::test]
    async fn uvc_save_captures_transport_readback() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState {
            camera_manager: Arc::new(RwLock::new(CameraManager::new(dir.path().to_path_buf()))),
            ..Default::default()
        };
        let cam = CameraSource {
            id: Uuid::new_v4(),
            control: ControlConnectionSettings {
                protocol: CameraProtocol::Uvc,
                ..Default::default()
            },
            ..Default::default()
        };
        let uuid = cam.id;
        state
            .camera_manager
            .write()
            .unwrap()
            .add_camera(cam)
            .unwrap();

        let readback = (0.25, -0.5, 0.75);
        state.transport_registry.write().unwrap().register(
            CameraProtocol::Uvc,
            Arc::new(move |_s| {
                Box::pin(async move {
                    Ok(Box::new(PosedTransport(readback)) as Box<dyn CameraTransport>)
                })
            }),
        );

        let pose = capture_live_pose(&state, &uuid).await.expect("live pose");
        assert_eq!((pose.pan, pose.tilt, pose.zoom), readback);
        let tracked = state.get_last_pose(&uuid).expect("software pose updated");
        assert_eq!((tracked.pan, tracked.tilt, tracked.zoom), readback);
    }

    /// NC-LIVE: joystick moved a UVC head away from the last save pose; New Center
    /// must capture where the camera is now, not the stale tracked pose.
    #[tokio::test]
    async fn new_center_uses_live_pose_over_stale_tracked() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState {
            camera_manager: Arc::new(RwLock::new(CameraManager::new(dir.path().to_path_buf()))),
            ..Default::default()
        };
        let cam = CameraSource {
            id: Uuid::new_v4(),
            control: ControlConnectionSettings {
                protocol: CameraProtocol::Uvc,
                ..Default::default()
            },
            ..Default::default()
        };
        let uuid = cam.id;
        state
            .camera_manager
            .write()
            .unwrap()
            .add_camera(cam)
            .unwrap();
        state.set_last_pose(
            uuid,
            PtzPose {
                pan: -0.31,
                tilt: -0.30,
                zoom: 0.0,
            },
        );
        let live = (-0.46, -0.45, 0.0);
        state.transport_registry.write().unwrap().register(
            CameraProtocol::Uvc,
            Arc::new(move |_s| {
                Box::pin(
                    async move { Ok(Box::new(PosedTransport(live)) as Box<dyn CameraTransport>) },
                )
            }),
        );

        let pose = crate::commands::preset_commands::new_center_pose(&state, &uuid)
            .await
            .expect("pose");
        assert_eq!((pose.pan, pose.tilt, pose.zoom), live);
    }

    /// Link never dropped and inquiry is unsupported: tracked pose stays the fallback.
    #[tokio::test]
    async fn new_center_uses_tracked_pose_when_inquiry_unsupported() {
        let (state, uuid, _dir) = uvc_state();
        state
            .camera_manager
            .write()
            .unwrap()
            .update_camera_status(&uuid, CameraConnectionStatus::Connected);
        let tracked = pre_loss_pose();
        state.set_last_pose(uuid, tracked);
        register_silent(&state);

        let pose = crate::commands::preset_commands::new_center_pose(&state, &uuid)
            .await
            .expect("tracked fallback");
        assert_eq!(
            (pose.pan, pose.tilt, pose.zoom),
            (tracked.pan, tracked.tilt, tracked.zoom)
        );
    }

    /// NEWCENTER-STALE (a): loss left the old pose in cache; reconnect's status hook
    /// drops it, then New Center reads the live head.
    #[tokio::test(start_paused = true)]
    async fn new_center_after_reconnect_uses_live_pose_not_pre_loss_cache() {
        let (state, uuid, _dir) = uvc_state();
        state
            .camera_manager
            .write()
            .unwrap()
            .update_camera_status(&uuid, CameraConnectionStatus::Error);
        state.reconnect_gate.set_auto_reconnect(uuid, true);
        let old = pre_loss_pose();
        state.set_last_pose(uuid, old);

        drive_reconnect(&state).await;

        assert_eq!(cam_status(&state, &uuid), "Connected");
        assert!(
            state.get_last_pose(&uuid).is_none(),
            "reconnect hook dropped the pre-loss pose"
        );

        let live = (-0.55, 0.12, 0.4);
        state.transport_registry.write().unwrap().register(
            CameraProtocol::Uvc,
            Arc::new(move |_s| {
                Box::pin(
                    async move { Ok(Box::new(PosedTransport(live)) as Box<dyn CameraTransport>) },
                )
            }),
        );

        let pose = crate::commands::preset_commands::new_center_pose(&state, &uuid)
            .await
            .expect("live pose");
        assert_eq!((pose.pan, pose.tilt, pose.zoom), live);
        assert_ne!(
            (pose.pan, pose.tilt, pose.zoom),
            (old.pan, old.tilt, old.zoom)
        );
    }

    /// NEWCENTER-STALE (b): capture loss clears the cache; after reconnect an inquiry
    /// miss (`Ok(None)`) must not bring the pre-unplug coordinates back.
    #[tokio::test(start_paused = true)]
    async fn new_center_after_loss_without_live_pose_is_none() {
        let (state, uuid, _dir) = uvc_state();
        let ring = arm_streaming(&state, uuid);
        state.set_last_pose(uuid, pre_loss_pose());

        assert!(crate::commands::video_commands::on_capture_failure(
            &state,
            &uuid.to_string(),
            &ring,
        ));
        assert!(
            state.get_last_pose(&uuid).is_none(),
            "capture failure dropped the pre-loss pose"
        );
        assert_eq!(cam_status(&state, &uuid), "Error");

        drive_reconnect(&state).await;

        assert_eq!(cam_status(&state, &uuid), "Connected");
        assert!(state.get_last_pose(&uuid).is_none());
        register_silent(&state);

        assert!(
            crate::commands::preset_commands::new_center_pose(&state, &uuid)
                .await
                .is_none(),
            "failed inquiry after loss must not reuse the pre-unplug pose"
        );
        assert!(state.get_last_pose(&uuid).is_none());
    }

    #[test]
    fn user_disconnect_drops_only_that_cached_pose() {
        let (state, dropped, _dir) = uvc_state();
        let kept = Uuid::new_v4();
        state
            .camera_manager
            .write()
            .unwrap()
            .add_camera(CameraSource {
                id: kept,
                control: ControlConnectionSettings {
                    protocol: CameraProtocol::Uvc,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
        state.reconnect_gate.set_auto_reconnect(dropped, true);
        state.set_last_pose(dropped, pre_loss_pose());
        state.set_last_pose(
            kept,
            PtzPose {
                pan: 0.1,
                tilt: 0.2,
                zoom: 0.3,
            },
        );

        super::apply_user_disconnect(&state, &dropped.to_string()).unwrap();

        assert!(state.get_last_pose(&dropped).is_none());
        let still = state.get_last_pose(&kept).expect("other camera stays");
        assert_eq!((still.pan, still.tilt, still.zoom), (0.1, 0.2, 0.3));
        assert!(!state.reconnect_gate.auto_reconnect(&dropped));
        assert_eq!(cam_status(&state, &dropped), "Disconnected");
    }

    #[test]
    fn user_disconnect_cancels_a_start_that_captured_the_old_epoch() {
        let (state, uuid, _dir) = uvc_state();
        let epoch = state
            .camera_manager
            .read()
            .unwrap()
            .user_disconnect_epoch(&uuid);
        let cm = &state.camera_manager;
        assert!(!crate::commands::video_commands::start_cancelled(
            cm, &uuid, epoch
        ));

        super::apply_user_disconnect(&state, &uuid.to_string()).unwrap();

        assert!(crate::commands::video_commands::start_cancelled(
            cm, &uuid, epoch
        ));
        assert_eq!(cam_status(&state, &uuid), "Disconnected");
    }

    #[test]
    fn stale_capture_failure_keeps_cached_pose() {
        let (state, uuid, _dir) = uvc_state();
        let _current = arm_streaming(&state, uuid);
        let stale = Arc::new(RingBuffer1::new());
        let old = pre_loss_pose();
        state.set_last_pose(uuid, old);

        assert!(!crate::commands::video_commands::on_capture_failure(
            &state,
            &uuid.to_string(),
            &stale,
        ));
        let kept = state
            .get_last_pose(&uuid)
            .expect("stale failure does not clear");
        assert_eq!(
            (kept.pan, kept.tilt, kept.zoom),
            (old.pan, old.tilt, old.zoom)
        );
    }

    /// SAVE-N-LIVE: controller "Preset Save N" after a UVC joystick jog must store
    /// live - offset (B-032 frame), not the stale tracked pose.
    #[tokio::test]
    async fn save_n_stores_live_pose_minus_offset() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState {
            camera_manager: Arc::new(RwLock::new(CameraManager::new(dir.path().to_path_buf()))),
            ..Default::default()
        };
        let cam = CameraSource {
            id: Uuid::new_v4(),
            control: ControlConnectionSettings {
                protocol: CameraProtocol::Uvc,
                ..Default::default()
            },
            preset_offset: (0.10, -0.05, 0.0),
            ..Default::default()
        };
        let uuid = cam.id;
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.add_camera(cam).unwrap();
            mgr.set_active_camera(uuid).unwrap();
        }
        state.set_last_pose(
            uuid,
            PtzPose {
                pan: -0.31,
                tilt: -0.30,
                zoom: 0.0,
            },
        );
        let live = (-0.46, -0.45, 0.0);
        state.transport_registry.write().unwrap().register(
            CameraProtocol::Uvc,
            Arc::new(move |_s| {
                Box::pin(
                    async move { Ok(Box::new(PosedTransport(live)) as Box<dyn CameraTransport>) },
                )
            }),
        );

        crate::services::button_action_service::save_preset_for_active(&state, 3)
            .await
            .unwrap();
        let mgr = state.camera_manager.read().unwrap();
        let p = mgr
            .get_camera(&uuid)
            .unwrap()
            .presets
            .iter()
            .find(|p| p.number == 3)
            .unwrap();
        let want =
            crate::services::preset_math::preset_from_pose(-0.46, -0.45, 0.0, (0.10, -0.05, 0.0));
        assert_eq!((p.pan, p.tilt, p.zoom), want);
    }

    #[tokio::test]
    async fn no_factory_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState {
            camera_manager: Arc::new(RwLock::new(CameraManager::new(dir.path().to_path_buf()))),
            ..Default::default()
        };
        assert!(capture_live_pose(&state, &Uuid::new_v4()).await.is_none());
    }
}

#[cfg(test)]
mod dialog_update_tests {
    use super::*;
    use crate::services::CameraManager;

    #[test]
    fn dialog_save_keeps_stored_offset_and_presets() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());

        let stored = CameraSource {
            id: Uuid::new_v4(),
            source_name: "Old".into(),
            preset_offset: (0.1, -0.2, 0.3),
            presets: vec![CameraPreset {
                id: Uuid::new_v4(),
                number: 1,
                name: "P1".into(),
                pan: 0.5,
                tilt: 0.25,
                zoom: 0.4,
                focus: 0.0,
            }],
            ..Default::default()
        };
        mgr.add_camera(stored.clone()).unwrap();

        let payload = CameraSource {
            source_name: "New".into(),
            preset_offset: (0.0, 0.0, 0.0),
            presets: vec![CameraPreset {
                id: Uuid::new_v4(),
                number: 1,
                name: "P0".into(),
                pan: -0.9,
                tilt: 0.9,
                zoom: 0.0,
                focus: 0.0,
            }],
            ..stored.clone()
        };

        let saved = apply_dialog_update(&mut mgr, payload).unwrap();
        let got = mgr.get_camera(&stored.id).unwrap();
        assert_eq!(got.source_name, "New");
        assert_eq!(got.preset_offset, (0.1, -0.2, 0.3));
        assert_eq!(got.presets.len(), 1);
        assert_eq!(got.presets[0].name, "P1");
        assert_eq!(got.presets[0].pan, 0.5);
        assert_eq!(got.presets[0].tilt, 0.25);

        // The emitted payload keeps the stored offset/presets too.
        assert_eq!(saved.preset_offset, (0.1, -0.2, 0.3));
        assert_eq!(saved.presets.len(), 1);
        assert_eq!(saved.presets[0].name, "P1");

        // Reload from disk: CameraManager::new does not read, so use load().
        let reloaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        let got = reloaded.get_camera(&stored.id).unwrap();
        assert_eq!(got.source_name, "New");
        assert_eq!(got.preset_offset, (0.1, -0.2, 0.3));
        assert_eq!(got.presets.len(), 1);
        assert_eq!(got.presets[0].name, "P1");
    }

    #[test]
    fn dialog_save_keeps_stored_status() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());

        let stored = CameraSource {
            id: Uuid::new_v4(),
            source_name: "Live".into(),
            status: CameraConnectionStatus::Streaming,
            ..Default::default()
        };
        mgr.add_camera(stored.clone()).unwrap();
        // add_camera resets runtime status; the live status comes from the runtime path.
        mgr.update_camera_status(&stored.id, CameraConnectionStatus::Streaming);

        let payload = CameraSource {
            source_name: "Renamed".into(),
            status: CameraConnectionStatus::Disconnected,
            ..stored.clone()
        };

        let saved = apply_dialog_update(&mut mgr, payload).unwrap();
        assert!(matches!(saved.status, CameraConnectionStatus::Streaming));
        assert_eq!(saved.source_name, "Renamed");
        let got = mgr.get_camera(&stored.id).unwrap();
        assert!(matches!(got.status, CameraConnectionStatus::Streaming));
        assert_eq!(got.source_name, "Renamed");

        // load() forces Disconnected, so read the file the save just wrote.
        let raw = std::fs::read_to_string(dir.path().join("CameraSources.json")).unwrap();
        // CameraSource no longer deserializes status, so check the raw JSON.
        let on_disk: Vec<serde_json::Value> = serde_json::from_str(&raw).unwrap();
        let disk = on_disk
            .iter()
            .find(|c| c["id"] == stored.id.to_string())
            .unwrap();
        assert_eq!(disk["status"], "Streaming");
    }

    #[test]
    fn dialog_save_does_not_activate_camera_that_is_not_live() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());

        let a = CameraSource {
            id: Uuid::new_v4(),
            source_name: "A".into(),
            ..Default::default()
        };
        let b = CameraSource {
            id: Uuid::new_v4(),
            source_name: "B".into(),
            ..Default::default()
        };
        mgr.add_camera(a.clone()).unwrap();
        mgr.add_camera(b.clone()).unwrap();
        mgr.set_active_camera(b.id).unwrap();

        let payload = CameraSource {
            is_active: true,
            ..a.clone()
        };
        let saved = apply_dialog_update(&mut mgr, payload).unwrap();
        assert!(!saved.is_active);
        assert!(!mgr.get_camera(&a.id).unwrap().is_active);
        assert!(mgr.get_camera(&b.id).unwrap().is_active);
        assert_eq!(mgr.get_active_camera_id(), Some(b.id));

        let reloaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert!(!reloaded.get_camera(&a.id).unwrap().is_active);
        assert!(reloaded.get_camera(&b.id).unwrap().is_active);
        assert_eq!(reloaded.get_active_camera_id(), Some(b.id));
    }

    #[test]
    fn dialog_save_keeps_the_live_camera_active() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());

        let a = CameraSource {
            id: Uuid::new_v4(),
            source_name: "A".into(),
            is_active: true,
            ..Default::default()
        };
        mgr.add_camera(a.clone()).unwrap();
        mgr.set_active_camera(a.id).unwrap();

        let payload = CameraSource {
            is_active: false,
            source_name: "A renamed".into(),
            ..a
        };
        let saved = apply_dialog_update(&mut mgr, payload).unwrap();
        assert!(saved.is_active);
        assert_eq!(saved.source_name, "A renamed");
        assert!(mgr.get_camera(&saved.id).unwrap().is_active);
        assert_eq!(mgr.get_active_camera_id(), Some(saved.id));

        let reloaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert!(reloaded.get_camera(&saved.id).unwrap().is_active);
        assert_eq!(reloaded.get_active_camera_id(), Some(saved.id));
    }

    #[test]
    fn dialog_save_unknown_camera_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());
        let cam = CameraSource {
            id: Uuid::new_v4(),
            ..Default::default()
        };
        let err = apply_dialog_update(&mut mgr, cam).unwrap_err();
        assert!(matches!(err, AppError::CameraNotFound(_)));
    }
}

#[cfg(test)]
mod persist_emit_tests {
    use super::{mutation_event_names, PersistReport};
    use crate::models::CameraSource;
    use crate::services::CameraManager;
    use uuid::Uuid;

    #[test]
    fn camera_event_still_emitted_on_persist_failure() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());
        mgr.set_save_writer(|_, _| Err("read-only".into()));
        let id = Uuid::new_v4();
        mgr.add_camera(CameraSource {
            id,
            source_name: "Kept".into(),
            ..Default::default()
        })
        .expect("persist failure must not fail the add");

        assert!(mgr.get_camera(&id).is_some());
        assert!(matches!(mgr.persist_report(), PersistReport::Failed { .. }));
        assert_eq!(
            mutation_event_names(crate::events::CAMERA_ADDED, &mgr.persist_report()),
            vec![
                crate::events::CAMERA_ADDED,
                crate::events::CAMERA_PERSIST_FAILED,
            ]
        );
        assert_eq!(
            mutation_event_names(crate::events::CAMERA_UPDATED, &PersistReport::Saved),
            vec![crate::events::CAMERA_UPDATED]
        );
        assert_eq!(
            mutation_event_names(crate::events::CAMERA_REMOVED, &PersistReport::Recovered),
            vec![
                crate::events::CAMERA_REMOVED,
                crate::events::CAMERA_PERSIST_RECOVERED,
            ]
        );
    }
}

#[cfg(test)]
mod camera_lifecycle_tests {
    use super::{remove_camera_in, update_camera_in};
    use crate::models::{
        AppError, CameraProtocol, CameraSource, ControlConnectionSettings, UvcSettings,
        VideoConnectionSettings,
    };
    use crate::services::CameraManager;
    use crate::state::AppState;
    use crate::video::traits::VideoSource;
    use crate::video::{RingBuffer1, VideoSession};
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, RwLock};
    use uuid::Uuid;

    #[derive(Debug)]
    struct IdleSource;

    impl VideoSource for IdleSource {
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

    fn new_state() -> (AppState, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState {
            camera_manager: Arc::new(RwLock::new(CameraManager::new(dir.path().to_path_buf()))),
            ..Default::default()
        };
        (state, dir)
    }

    fn add_camera(state: &AppState, source: CameraSource) {
        state
            .camera_manager
            .write()
            .unwrap()
            .add_camera(source)
            .unwrap();
    }

    fn arm_session(state: &AppState, uuid: Uuid) {
        let session = VideoSession::new(
            Box::new(IdleSource),
            Arc::new(RingBuffer1::new()),
            Arc::new(AtomicBool::new(false)),
        );
        state
            .video_manager
            .write()
            .unwrap()
            .insert(uuid.to_string(), session);
    }

    fn session_present(state: &AppState, uuid: &Uuid) -> bool {
        state
            .video_manager
            .read()
            .unwrap()
            .contains(&uuid.to_string())
    }

    fn epoch(state: &AppState, uuid: &Uuid) -> u64 {
        state
            .camera_manager
            .read()
            .unwrap()
            .user_disconnect_epoch(uuid)
    }

    fn uvc_camera() -> CameraSource {
        CameraSource {
            id: Uuid::new_v4(),
            source_name: "Cam".into(),
            video: VideoConnectionSettings {
                protocol: "Uvc".into(),
                source_name: "Cam".into(),
                url: String::new(),
            },
            control: ControlConnectionSettings {
                protocol: CameraProtocol::Uvc,
                ..Default::default()
            },
            uvc: UvcSettings {
                device_name: "Cam".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn armed_uvc() -> (AppState, tempfile::TempDir, CameraSource) {
        let (state, dir) = new_state();
        let cam = uvc_camera();
        add_camera(&state, cam.clone());
        arm_session(&state, cam.id);
        (state, dir, cam)
    }

    #[test]
    fn remove_stops_and_removes_session() {
        let (state, _dir, cam) = armed_uvc();
        let before = epoch(&state, &cam.id);
        assert!(session_present(&state, &cam.id));

        remove_camera_in(&state, cam.id).unwrap();

        assert!(!session_present(&state, &cam.id));
        assert_eq!(epoch(&state, &cam.id), before + 1);
    }

    #[test]
    fn remove_unknown_id_is_not_found() {
        let (state, _dir) = new_state();
        let err = remove_camera_in(&state, Uuid::new_v4()).unwrap_err();
        assert_eq!(err.code, "CameraNotFound");
    }

    #[test]
    fn update_changed_uvc_device_name_stops_session() {
        let (state, _dir, cam) = armed_uvc();
        state
            .camera_manager
            .write()
            .unwrap()
            .update_camera_status(&cam.id, crate::models::CameraConnectionStatus::Streaming);
        let before = epoch(&state, &cam.id);
        let mut payload = cam.clone();
        payload.uvc.device_name = "Other Cam".into();

        let (saved, _) = update_camera_in(&state, payload).unwrap();

        assert!(matches!(saved.status, crate::models::CameraConnectionStatus::Disconnected));
        assert!(!session_present(&state, &cam.id));
        assert_eq!(epoch(&state, &cam.id), before + 1);
    }

    #[test]
    fn update_changed_video_protocol_stops_session() {
        let (state, _dir, cam) = armed_uvc();
        state
            .camera_manager
            .write()
            .unwrap()
            .update_camera_status(&cam.id, crate::models::CameraConnectionStatus::Streaming);
        let before = epoch(&state, &cam.id);
        let mut payload = cam.clone();
        payload.video.protocol = "Ndi".into();

        let (saved, _) = update_camera_in(&state, payload).unwrap();

        assert!(matches!(saved.status, crate::models::CameraConnectionStatus::Disconnected));
        assert!(!session_present(&state, &cam.id));
        assert_eq!(epoch(&state, &cam.id), before + 1);
    }

    #[test]
    fn update_changed_video_source_name_stops_session() {
        let (state, _dir, cam) = armed_uvc();
        state
            .camera_manager
            .write()
            .unwrap()
            .update_camera_status(&cam.id, crate::models::CameraConnectionStatus::Streaming);
        let before = epoch(&state, &cam.id);
        let mut payload = cam.clone();
        payload.video.source_name = "Other Source".into();

        let (saved, _) = update_camera_in(&state, payload).unwrap();

        assert!(matches!(saved.status, crate::models::CameraConnectionStatus::Disconnected));
        assert!(!session_present(&state, &cam.id));
        assert_eq!(epoch(&state, &cam.id), before + 1);
    }

    #[test]
    fn update_non_video_fields_keep_session_and_epoch() {
        let (state, _dir, cam) = armed_uvc();
        state
            .camera_manager
            .write()
            .unwrap()
            .update_camera_status(&cam.id, crate::models::CameraConnectionStatus::Streaming);
        let before = epoch(&state, &cam.id);
        let mut payload = cam.clone();
        payload.source_name = "Renamed".into();
        payload.control.ip_address = "10.0.0.42".into();
        payload.control.port = 1234;

        let (saved, _) = update_camera_in(&state, payload).unwrap();

        assert!(matches!(saved.status, crate::models::CameraConnectionStatus::Streaming));
        assert!(session_present(&state, &cam.id));
        assert_eq!(epoch(&state, &cam.id), before);
    }

    #[test]
    fn update_protocol_alias_keeps_session() {
        let (state, _dir, cam) = armed_uvc();
        let before = epoch(&state, &cam.id);
        let mut payload = cam.clone();
        payload.video.protocol = "uvc".into();

        update_camera_in(&state, payload).unwrap();

        assert!(session_present(&state, &cam.id));
        assert_eq!(epoch(&state, &cam.id), before);
    }

    #[test]
    fn camera_crud_save_runs_without_manager_lock() {
        use std::sync::{mpsc, Mutex};
        use std::time::Duration;
        let timeout = Duration::from_secs(5);
        for remove in [false, true] {
            let (state, _dir, mut cam) = armed_uvc();
            let state = Arc::new(state);
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel::<()>();
            let entered_tx = Mutex::new(entered_tx);
            let release_rx = Mutex::new(release_rx);
            state
                .camera_manager
                .write()
                .unwrap()
                .set_save_writer(move |_, _| {
                    let _ = entered_tx.lock().unwrap().send(());
                    let _ = release_rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
                    Ok(())
                });
            cam.source_name = "Renamed".into();
            let worker = {
                let state = Arc::clone(&state);
                let cam = cam.clone();
                std::thread::spawn(move || {
                    if remove {
                        remove_camera_in(&state, cam.id).unwrap()
                    } else {
                        update_camera_in(&state, cam).unwrap().1
                    }
                })
            };
            let entered = entered_rx.recv_timeout(timeout);
            let readable = state.camera_manager.try_read().is_ok();
            let video_readable = state.video_manager.try_read().is_ok();
            let _ = release_tx.send(());
            let report = worker.join().unwrap();
            assert!(entered.is_ok(), "save did not start");
            assert!(readable, "manager locked during save");
            assert!(video_readable, "video manager locked during save");
            assert!(matches!(report, crate::services::PersistReport::Saved));
        }
    }

    #[test]
    fn update_unknown_id_is_not_found() {
        let (state, _dir) = new_state();
        let err = update_camera_in(&state, uvc_camera()).unwrap_err();
        assert_eq!(err.code, "CameraNotFound");
    }
}

#[cfg(test)]
mod apply_on_connect_tests {
    use super::release_flight_and_spawn_image_apply;
    use crate::state::ReconnectGate;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::oneshot;
    use uuid::Uuid;

    #[tokio::test]
    async fn connect_does_not_wait_for_image_apply() {
        let gate = Arc::new(ReconnectGate::default());
        let id = Uuid::new_v4();
        let flight = gate.try_begin(id).expect("slot starts free");

        let (started_tx, started_rx) = oneshot::channel::<()>();
        let (release_tx, release_rx) = oneshot::channel::<()>();
        let (done_tx, mut done_rx) = oneshot::channel::<()>();

        release_flight_and_spawn_image_apply(flight, true, {
            let gate = Arc::clone(&gate);
            move || {
                let guard = gate
                    .try_begin(id)
                    .expect("gate slot must be free before apply is invoked");
                drop(guard);
                async move {
                    let _ = started_tx.send(());
                    let _ = release_rx.await;
                    let _ = done_tx.send(());
                }
            }
        });

        assert!(
            done_rx.try_recv().is_err(),
            "helper must return before apply completes"
        );
        let guard = gate
            .try_begin(id)
            .expect("gate is free after helper returns");
        drop(guard);

        tokio::time::timeout(Duration::from_secs(1), started_rx)
            .await
            .expect("apply should start")
            .expect("started signal");
        let guard = gate
            .try_begin(id)
            .expect("gate stays free while apply is blocked");
        drop(guard);

        release_tx.send(()).expect("release apply");
        tokio::time::timeout(Duration::from_secs(1), done_rx)
            .await
            .expect("apply should finish")
            .expect("done signal");

        let called = Arc::new(AtomicBool::new(false));
        let called_for_apply = Arc::clone(&called);
        let flight = gate.try_begin(id).expect("slot is free again");
        release_flight_and_spawn_image_apply(flight, false, move || {
            called_for_apply.store(true, Ordering::SeqCst);
            async {}
        });
        assert!(!called.load(Ordering::SeqCst), "apply must not run");
        let guard = gate
            .try_begin(id)
            .expect("gate is released when disconnected");
        drop(guard);
    }
}

#[cfg(test)]
mod obs_spawn_tests {
    use super::{begin_selector_camera_selection, spawn_obs_scene_switch, ObsSwitchSource};
    use crate::models::CameraSource;
    use crate::services::obs_service::ObsSettings;
    use crate::services::CameraManager;
    use crate::state::AppState;
    use std::time::Duration;
    use uuid::Uuid;

    #[tokio::test]
    async fn spawn_obs_scene_switch_takes_generation_before_spawn() {
        let state = AppState::default();
        let mut settings = ObsSettings::default_local();
        settings.enabled = true;
        settings.port = 0;
        settings
            .scene_by_camera
            .insert("cam-a".into(), "Scene A".into());
        settings
            .scene_by_camera
            .insert("cam-b".into(), "Scene B".into());
        state
            .obs_service
            .set_settings(settings)
            .await
            .expect("settings");

        let before = state.obs_service.selection_seq_for_test();
        let settings_guard = state.obs_service.lock_settings_for_test().await;
        let generation_a = state.obs_service.begin_camera_selection();
        let generation_b = state.obs_service.begin_camera_selection();
        assert_eq!(
            (generation_a, generation_b),
            (before + 1, before + 2),
            "each selection allocates before spawning"
        );

        let handle_a = spawn_obs_scene_switch(
            &state,
            "cam-a".into(),
            "Cam A".into(),
            generation_a,
            ObsSwitchSource::Selector,
        );
        let handle_b = spawn_obs_scene_switch(
            &state,
            "cam-b".into(),
            "Cam B".into(),
            generation_b,
            ObsSwitchSource::Controller,
        );

        assert_eq!(
            state.obs_service.selection_seq_for_test(),
            before + 2,
            "spawning must not allocate another generation"
        );

        drop(settings_guard);

        tokio::time::timeout(Duration::from_secs(3), handle_a)
            .await
            .expect("cam-a switch hung")
            .expect("cam-a task");
        tokio::time::timeout(Duration::from_secs(3), handle_b)
            .await
            .expect("cam-b switch hung")
            .expect("cam-b task");
    }

    #[tokio::test]
    async fn selector_scene_follows_newest_selection_when_completed_first() {
        let state = AppState::default();
        let tmpdir = tempfile::tempdir().expect("tempdir");
        let cameras = ["Camera 2", "Camera 3"].map(|name| CameraSource {
            id: Uuid::new_v4(),
            source_name: name.into(),
            ..Default::default()
        });
        {
            let mut mgr = state.camera_manager.write().expect("manager");
            *mgr = CameraManager::load(tmpdir.path().to_path_buf()).expect("load");
            for camera in &cameras {
                mgr.add_camera(camera.clone()).expect("add camera");
            }
        }
        let (port, scenes) = crate::services::obs_service::tests::spawn_mock_obs().await;
        let mut settings = ObsSettings::default_local();
        settings.enabled = true;
        settings.port = port;
        for camera in &cameras {
            settings.scene_by_camera.insert(
                camera.source_name.clone(),
                format!("Scene {}", camera.source_name),
            );
        }
        state
            .obs_service
            .set_settings(settings)
            .await
            .expect("settings");

        let (name_a, generation_a, save_a) =
            begin_selector_camera_selection(&state, cameras[0].id).expect("select A");
        let (name_b, generation_b, save_b) =
            begin_selector_camera_selection(&state, cameras[1].id).expect("select B");
        assert_eq!(generation_b, generation_a + 1);

        let before_failed_select = state.obs_service.selection_seq_for_test();
        assert!(begin_selector_camera_selection(&state, Uuid::new_v4()).is_err());
        assert_eq!(
            state.obs_service.selection_seq_for_test(),
            before_failed_select,
            "a failed camera selection must not allocate a generation"
        );

        save_b.await.expect("save B");
        let handle_b = spawn_obs_scene_switch(
            &state,
            cameras[1].id.to_string(),
            name_b,
            generation_b,
            ObsSwitchSource::Selector,
        );
        tokio::time::timeout(Duration::from_secs(3), handle_b)
            .await
            .expect("B switch hung")
            .expect("B task");

        save_a.await.expect("save A");
        let handle_a = spawn_obs_scene_switch(
            &state,
            cameras[0].id.to_string(),
            name_a,
            generation_a,
            ObsSwitchSource::Selector,
        );
        tokio::time::timeout(Duration::from_secs(3), handle_a)
            .await
            .expect("A switch hung")
            .expect("A task");

        assert_eq!(
            state.obs_service.selection_seq_for_test(),
            generation_b,
            "selector switching must not allocate another generation"
        );
        assert_eq!(
            state.camera_manager.read().unwrap().get_active_camera_id(),
            Some(cameras[1].id)
        );
        let recorded = scenes.lock().await.clone();
        assert_eq!(recorded, vec!["Scene Camera 3".to_string()]);
    }
}
