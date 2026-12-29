use tauri::{Emitter, State};
use uuid::Uuid;

use crate::models::{
    AppError, AppErrorDto, CameraProtocol, CameraSource, PtzPose,
};
#[cfg(test)]
use crate::services::CameraManager;
use crate::state::{AppState, ManualPtzOverride};

type CmdResult<T> = Result<T, AppErrorDto>;

/// Build a transport for the active camera's control settings.
/// Does **not** require Connected status — active camera + valid control is enough.
async fn create_transport_for_active_camera(
    state: &State<'_, AppState>,
) -> Result<
    (
        Box<dyn crate::transports::CameraTransport>,
        String,
        uuid::Uuid,
    ),
    AppErrorDto,
> {
    let (control, name, camera_id) = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        let camera = mgr
            .get_active_camera()
            .cloned()
            .ok_or_else(|| AppErrorDto::from(AppError::NoActiveCamera))?;
        let control = camera.control.clone().with_uvc_identity(&camera.uvc);
        (control, camera.source_name, camera.id)
    };

    if matches!(control.protocol, CameraProtocol::None) {
        return Err(AppErrorDto::from(AppError::Internal(
            "No control configured for active camera".to_string(),
        )));
    }

    // Apply default ports when form left port at 0 (same as connect probe).
    let mut control = control;
    if control.port == 0 {
        control.port = match control.protocol {
            CameraProtocol::ViscaUdp => 52381,
            CameraProtocol::ObsbotOsc => 16284,
            _ => control.port,
        };
    }

    match control.protocol {
        CameraProtocol::ViscaUdp | CameraProtocol::ObsbotOsc
            if control.ip_address.trim().is_empty() =>
        {
            return Err(AppErrorDto::from(AppError::Internal(format!(
                "Camera '{name}' has no control IP address"
            ))));
        }
        CameraProtocol::Ndi
            if control.ip_address.trim().is_empty() && control.serial_port.trim().is_empty() =>
        {
            return Err(AppErrorDto::from(AppError::Internal(format!(
                "Camera '{name}' has no NDI source name for control"
            ))));
        }
        CameraProtocol::ViscaSerial if control.serial_port.trim().is_empty() => {
            return Err(AppErrorDto::from(AppError::Internal(format!(
                "Camera '{name}' has no serial port configured"
            ))));
        }
        CameraProtocol::Uvc
            if control.uvc_device_name.trim().is_empty() && control.uvc_device_index == 0 =>
        {
            // Index 0 + empty name is still valid (first device). Allow.
        }
        _ => {}
    }

    let factory = {
        let registry = state
            .transport_registry
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        registry.get_factory(&control.protocol).ok_or_else(|| {
            AppErrorDto::from(AppError::ProtocolNotSupported(control.protocol.clone()))
        })?
    };

    let transport = factory(control).await.map_err(|e| {
        AppErrorDto::from(AppError::TransportError {
            camera: name.clone(),
            message: e.to_string(),
        })
    })?;

    // Continue OBSBOT (and similar) software pose from last known for this camera.
    state.seed_transport_pose(&camera_id, transport.as_ref());

    Ok((transport, name, camera_id))
}

/// Last software-tracked pose for a camera (or active camera if id omitted/empty).
#[tauri::command]
pub async fn get_last_ptz_pose(
    state: State<'_, AppState>,
    camera_id: Option<String>,
) -> CmdResult<Option<PtzPose>> {
    let id = if let Some(raw) = camera_id.filter(|s| !s.trim().is_empty()) {
        Uuid::parse_str(&raw)
            .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {raw}"))))?
    } else {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        mgr.get_active_camera_id()
            .ok_or_else(|| AppErrorDto::from(AppError::NoActiveCamera))?
    };
    Ok(state.get_last_pose(&id))
}

/// Main Cameras "Speed" slider — **default** mult for pan/tilt & zoom (not camera max speed).
/// Controller speed axes replace this only when above dead zone.
#[tauri::command]
pub async fn set_ui_ptz_speed_scale(state: State<'_, AppState>, scale: f64) -> CmdResult<()> {
    let s = scale.clamp(0.05, 1.0);
    if let Ok(mut slot) = state.ui_ptz_speed_scale.write() {
        *slot = s;
    }
    Ok(())
}

#[tauri::command]
pub async fn get_ui_ptz_speed_scale(state: State<'_, AppState>) -> CmdResult<f64> {
    Ok(state
        .ui_ptz_speed_scale
        .read()
        .map(|s| *s)
        .unwrap_or(0.5)
        .clamp(0.05, 1.0))
}

/// Arm/disarm stick + discrete camera control (Main Cameras only; off in Remap / other nav).
#[tauri::command]
pub async fn set_ptz_input_armed(state: State<'_, AppState>, armed: bool) -> CmdResult<()> {
    let was = state.is_ptz_input_armed();
    state.set_ptz_input_armed(armed);
    if was && !armed {
        // Drop UI override so we do not resume motion when re-arming mid-drag.
        if let Ok(mut slot) = state.manual_ptz_override.write() {
            *slot = None;
        }
    }
    Ok(())
}

/// Continuous mouse/keyboard **axes** for the PTZ loop (speed comes from `ui_ptz_speed_scale`).
#[tauri::command]
pub async fn set_manual_ptz_axes(
    state: State<'_, AppState>,
    pan: f64,
    tilt: f64,
    zoom: f64,
) -> CmdResult<()> {
    let ov = ManualPtzOverride {
        pan: pan.clamp(-1.0, 1.0),
        tilt: tilt.clamp(-1.0, 1.0),
        zoom: zoom.clamp(-1.0, 1.0),
    };
    if let Ok(mut slot) = state.manual_ptz_override.write() {
        *slot = Some(ov);
    }
    Ok(())
}

/// Clear mouse/keyboard override so HID controller axes drive the loop again.
#[tauri::command]
pub async fn clear_manual_ptz_axes(state: State<'_, AppState>) -> CmdResult<()> {
    if let Ok(mut slot) = state.manual_ptz_override.write() {
        *slot = None;
    }
    Ok(())
}

/// Clamp `requested` into `0.05..=1.0` and store it when that differs from `slot`.
/// `Some(clamped)` is the value written; `None` means the stored scale is unchanged.
fn apply_ui_ptz_speed_scale(slot: &mut f64, requested: f64) -> Option<f64> {
    let next = requested.clamp(0.05, 1.0);
    if next == *slot {
        return None;
    }
    *slot = next;
    Some(next)
}

/// One-shot PTZ (rarely needed). Prefer `set_manual_ptz_axes` for continuous drag.
/// Still used as a fallback when the control loop is not running.
#[tauri::command]
pub async fn send_ptz_one_shot(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    pan: f64,
    tilt: f64,
    zoom: f64,
    speed: f64,
) -> CmdResult<()> {
    // Prefer loop path when it is already running — update override only.
    let loop_running = state
        .ptz_controller
        .read()
        .map(|c| c.is_running())
        .unwrap_or(false);
    if loop_running {
        // Update default mult + axes; loop applies mult × camera defaults.
        // Emit only when the stored scale changes. `set_ui_ptz_speed_scale` does not
        // emit — the UI slider is the source of that write.
        let changed = {
            let Ok(mut slot) = state.ui_ptz_speed_scale.write() else {
                return set_manual_ptz_axes(state, pan, tilt, zoom).await;
            };
            apply_ui_ptz_speed_scale(&mut slot, speed)
        };
        if let Some(scale) = changed {
            let _ = app.emit(crate::events::UI_PTZ_SPEED_CHANGED, scale);
        }
        return set_manual_ptz_axes(state, pan, tilt, zoom).await;
    }

    let (transport, name, camera_id) = create_transport_for_active_camera(&state).await?;
    let camera_name = name.clone();

    transport
        .send_pan_tilt_relative(pan, tilt, speed)
        .await
        .map_err(|e| {
            AppErrorDto::from(AppError::TransportError {
                camera: camera_name.clone(),
                message: e.to_string(),
            })
        })?;

    if zoom.abs() > 0.01 {
        transport
            .send_zoom_relative(zoom, speed)
            .await
            .map_err(|e| {
                AppErrorDto::from(AppError::TransportError {
                    camera: name,
                    message: e.to_string(),
                })
            })?;
    }

    state.record_transport_pose(camera_id, transport.as_ref());
    Ok(())
}

#[tauri::command]
pub async fn send_ptz_stop(state: State<'_, AppState>) -> CmdResult<()> {
    // Always clear UI override first so the loop stops driving axes.
    if let Ok(mut slot) = state.manual_ptz_override.write() {
        *slot = None;
    }

    let loop_running = state
        .ptz_controller
        .read()
        .map(|c| c.is_running())
        .unwrap_or(false);
    if loop_running {
        // Loop will see zero controller axes and send stop on its cached transport.
        return Ok(());
    }

    let (transport, name, camera_id) = create_transport_for_active_camera(&state).await?;

    transport
        .send_pan_tilt_relative(0.0, 0.0, 0.0)
        .await
        .map_err(|e| {
            AppErrorDto::from(AppError::TransportError {
                camera: name,
                message: e.to_string(),
            })
        })?;

    state.record_transport_pose(camera_id, transport.as_ref());
    Ok(())
}

/// Fire a Controller Remap action by exact name (`DEFAULT_ACTIONS` / combo-resolved names).
/// Shared path for UI buttons and HID remap → same OBSBOT/VISCA handlers.
#[tauri::command]
pub async fn dispatch_button_action(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    action: String,
) -> CmdResult<()> {
    crate::services::button_action_service::execute_action(&app, &state, action.trim())
        .await
        .map_err(AppErrorDto::from)
}

#[tauri::command]
pub async fn recall_preset(
    state: State<'_, AppState>,
    camera_id: String,
    preset_number: u32,
) -> CmdResult<()> {
    crate::commands::preset_commands::recall_preset_with_offset(&state, &camera_id, preset_number)
        .await
}

#[tauri::command]
pub async fn send_raw_command(state: State<'_, AppState>, command: Vec<u8>) -> CmdResult<()> {
    let (transport, name, _id) = create_transport_for_active_camera(&state).await?;

    transport.send_command(command).await.map_err(|e| {
        AppErrorDto::from(AppError::TransportError {
            camera: name,
            message: e.to_string(),
        })
    })?;

    Ok(())
}

#[tauri::command]
pub async fn export_cameras(state: State<'_, AppState>) -> CmdResult<String> {
    let cameras = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        mgr.get_cameras()
    };

    serde_json::to_string_pretty(&cameras)
        .map_err(|e| AppErrorDto::from(AppError::Internal(format!("Failed to serialize: {e}"))))
}

#[tauri::command]
pub async fn start_ptz_control(
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<()> {
    let controller = state
        .ptz_controller
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    controller.start(app_handle);
    Ok(())
}

#[tauri::command]
pub async fn stop_ptz_control(state: State<'_, AppState>) -> CmdResult<()> {
    let controller = state
        .ptz_controller
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    controller.stop();
    Ok(())
}

#[tauri::command]
pub async fn import_cameras(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    json: String,
) -> CmdResult<usize> {
    let (added, report) = import_cameras_in(&state, &json).await?;
    if let Some(report) = report {
        crate::commands::camera_commands::emit_persist_report(&app, &report);
    }
    Ok(added)
}

async fn import_cameras_in(
    state: &AppState,
    json: &str,
) -> CmdResult<(usize, Option<crate::services::PersistReport>)> {
    let sources: Vec<CameraSource> = serde_json::from_str(json)
        .map_err(|e| AppErrorDto::from(AppError::Internal(format!("Failed to parse: {e}"))))?;
    let (added, snapshot) = {
        let mut mgr = state
            .camera_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        mgr.add_cameras_deferred(sources)
    };
    let report = match snapshot {
        Some(snapshot) => Some(snapshot.save_blocking().await?),
        None => None,
    };
    Ok((added, report))
}

#[cfg(test)]
fn import_cameras_json(mgr: &mut CameraManager, json: &str) -> CmdResult<usize> {
    let sources: Vec<CameraSource> = serde_json::from_str(json)
        .map_err(|e| AppErrorDto::from(AppError::Internal(format!("Failed to parse: {e}"))))?;
    let (added, snapshot) = mgr.add_cameras_deferred(sources);
    if let Some(snapshot) = snapshot {
        snapshot.save();
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        CameraConnectionStatus, ControlConnectionSettings, UvcSettings, VideoConnectionSettings,
    };

    fn create_test_source(name: &str) -> CameraSource {
        CameraSource {
            id: Uuid::new_v4(),
            source_name: name.to_string(),
            video: VideoConnectionSettings::default(),
            control: ControlConnectionSettings::default(),
            uvc: UvcSettings::default(),
            presets: Vec::new(),
            preset_offset: (0.0, 0.0, 0.0),
            status: CameraConnectionStatus::Disconnected,
            is_active: false,
            uvc_image: None,
        }
    }

    fn create_manager() -> (CameraManager, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let manager =
            CameraManager::load(dir.path().to_path_buf()).expect("Failed to load manager");
        (manager, dir)
    }

    fn to_json(sources: &[CameraSource]) -> String {
        serde_json::to_string(sources).expect("Failed to serialize sources")
    }

    #[test]
    fn apply_ui_ptz_speed_scale_clamps_and_skips_unchanged() {
        let mut slot = 0.5;
        assert_eq!(apply_ui_ptz_speed_scale(&mut slot, 0.0), Some(0.05));
        assert_eq!(slot, 0.05);
        assert_eq!(apply_ui_ptz_speed_scale(&mut slot, -10.0), None);
        assert_eq!(slot, 0.05);

        assert_eq!(apply_ui_ptz_speed_scale(&mut slot, 2.0), Some(1.0));
        assert_eq!(slot, 1.0);
        assert_eq!(apply_ui_ptz_speed_scale(&mut slot, 1.5), None);
        assert_eq!(slot, 1.0);

        assert_eq!(apply_ui_ptz_speed_scale(&mut slot, 0.05), Some(0.05));
        assert_eq!(slot, 0.05);
        assert_eq!(apply_ui_ptz_speed_scale(&mut slot, 1.0), Some(1.0));
        assert_eq!(slot, 1.0);

        slot = 0.4;
        assert_eq!(apply_ui_ptz_speed_scale(&mut slot, 0.4), None);
        assert_eq!(slot, 0.4);
        assert_eq!(apply_ui_ptz_speed_scale(&mut slot, 0.75), Some(0.75));
        assert_eq!(slot, 0.75);
    }

    #[tokio::test]
    async fn ptz_import_saves_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let (mut mgr, dir) = create_manager();
        let writes = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&writes);
        let state = Arc::new(AppState::default());
        let weak = Arc::downgrade(&state);
        mgr.set_save_writer(move |path, content| {
            let state = weak.upgrade().unwrap();
            assert!(state.camera_manager.try_read().is_ok());
            count.fetch_add(1, Ordering::SeqCst);
            crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
        });
        *state.camera_manager.write().unwrap() = mgr;

        let a = create_test_source("Camera A");
        let b = create_test_source("Camera B");
        let json = to_json(&[a.clone(), b]);
        let (added, report) = import_cameras_in(&state, &json).await.unwrap();
        assert_eq!(added, 2);
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        assert!(matches!(
            report,
            Some(crate::services::PersistReport::Saved)
        ));
        assert_eq!(
            CameraManager::load(dir.path().to_path_buf())
                .unwrap()
                .camera_count(),
            2
        );

        let (added, report) = import_cameras_in(&state, &to_json(&[a])).await.unwrap();
        assert_eq!(added, 0);
        assert!(report.is_none());
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn test_import_two_distinct_sources() {
        let (mut mgr, _dir) = create_manager();
        let a = create_test_source("Camera A");
        let b = create_test_source("Camera B");
        let (a_id, b_id) = (a.id, b.id);
        let json = to_json(&[a, b]);

        assert_eq!(import_cameras_json(&mut mgr, &json).unwrap(), 2);
        assert_eq!(mgr.camera_count(), 2);
        assert!(mgr.get_camera(&a_id).is_some());
        assert!(mgr.get_camera(&b_id).is_some());
    }

    #[test]
    fn test_reimport_already_present_returns_zero() {
        let (mut mgr, _dir) = create_manager();
        let a = create_test_source("Camera A");
        let b = create_test_source("Camera B");
        let json = to_json(&[a, b]);

        assert_eq!(import_cameras_json(&mut mgr, &json).unwrap(), 2);
        assert_eq!(mgr.camera_count(), 2);

        assert_eq!(import_cameras_json(&mut mgr, &json).unwrap(), 0);
        assert_eq!(mgr.camera_count(), 2);
    }

    #[test]
    fn test_mixed_import_counts_only_new_sources() {
        let (mut mgr, _dir) = create_manager();
        let a = create_test_source("Camera A");
        let b = create_test_source("Camera B");
        let (a_id, b_id) = (a.id, b.id);
        mgr.add_camera(a).unwrap();

        let json = to_json(&[
            CameraSource {
                id: a_id,
                ..create_test_source("Camera A")
            },
            b,
        ]);

        assert_eq!(import_cameras_json(&mut mgr, &json).unwrap(), 1);
        assert_eq!(mgr.camera_count(), 2);
        assert!(mgr.get_camera(&b_id).is_some());
    }

    #[test]
    fn test_parse_errors_do_not_mutate_manager() {
        let (mut mgr, _dir) = create_manager();
        mgr.add_camera(create_test_source("Existing")).unwrap();
        assert_eq!(mgr.camera_count(), 1);

        for json in ["not json", "{}", "123"] {
            let err = import_cameras_json(&mut mgr, json).expect_err("expected parse error");
            assert!(
                err.message.contains("Failed to parse"),
                "unexpected message: {}",
                err.message
            );
            assert_eq!(mgr.camera_count(), 1);
        }
    }

    #[test]
    fn import_clears_is_active_on_imported_cameras() {
        let (mut mgr, _dir) = create_manager();
        let mut imported = create_test_source("Imported");
        imported.is_active = true;
        let id = imported.id;

        assert_eq!(
            import_cameras_json(&mut mgr, &to_json(&[imported])).unwrap(),
            1
        );
        assert!(!mgr.get_camera(&id).unwrap().is_active);
    }

    #[test]
    fn import_resets_imported_status_to_disconnected() {
        let (mut mgr, _dir) = create_manager();
        let mut streaming = create_test_source("Streaming");
        streaming.status = CameraConnectionStatus::Streaming;
        let mut connected = create_test_source("Connected");
        connected.status = CameraConnectionStatus::Connected;
        let (s_id, c_id) = (streaming.id, connected.id);

        assert_eq!(
            import_cameras_json(&mut mgr, &to_json(&[streaming, connected])).unwrap(),
            2
        );
        assert!(matches!(
            mgr.get_camera(&s_id).unwrap().status,
            CameraConnectionStatus::Disconnected
        ));
        assert!(matches!(
            mgr.get_camera(&c_id).unwrap().status,
            CameraConnectionStatus::Disconnected
        ));
    }

    #[test]
    fn import_does_not_change_the_active_camera() {
        let (mut mgr, _dir) = create_manager();
        let active = create_test_source("Active");
        let a_id = active.id;
        mgr.add_camera(active).unwrap();
        mgr.set_active_camera(a_id).unwrap();

        let mut imported = create_test_source("Imported");
        imported.is_active = true;
        imported.status = CameraConnectionStatus::Streaming;
        let b_id = imported.id;

        assert_eq!(
            import_cameras_json(&mut mgr, &to_json(&[imported])).unwrap(),
            1
        );
        assert_eq!(mgr.get_active_camera_id(), Some(a_id));
        assert!(mgr.get_camera(&a_id).unwrap().is_active);
        assert!(!mgr.get_camera(&b_id).unwrap().is_active);
        assert!(matches!(
            mgr.get_camera(&b_id).unwrap().status,
            CameraConnectionStatus::Disconnected
        ));
    }

    #[test]
    fn import_keeps_presets_and_offset() {
        let (mut mgr, _dir) = create_manager();
        let mut imported = create_test_source("Imported");
        imported.is_active = true;
        imported.presets = vec![crate::models::CameraPreset {
            id: Uuid::new_v4(),
            number: 1,
            name: "P1".to_string(),
            pan: 1.0,
            tilt: 2.0,
            zoom: 3.0,
            focus: 4.0,
        }];
        imported.preset_offset = (1.5, -2.0, 0.5);
        let id = imported.id;
        let expected_presets = serde_json::to_value(&imported.presets).unwrap();

        assert_eq!(
            import_cameras_json(&mut mgr, &to_json(&[imported])).unwrap(),
            1
        );
        let stored = mgr.get_camera(&id).unwrap();
        assert_eq!(stored.id, id);
        assert_eq!(stored.source_name, "Imported");
        assert_eq!(
            serde_json::to_value(&stored.presets).unwrap(),
            expected_presets
        );
        assert_eq!(stored.preset_offset, (1.5, -2.0, 0.5));
    }
}
