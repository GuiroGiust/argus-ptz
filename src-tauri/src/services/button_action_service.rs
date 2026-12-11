#[cfg(target_os = "windows")]
use std::collections::HashSet;

#[cfg(target_os = "windows")]
use tauri::Manager;
use tauri::{AppHandle, Emitter};

#[cfg(target_os = "windows")]
use crate::models::ControllerProfile;
use crate::models::{AppError, CameraProtocol, CameraSource};
use crate::services::camera_manager::PersistReport;
use crate::state::AppState;
use crate::transports::obsbot_osc::ObsbotOscTransport;
use crate::transports::traits::CameraTransport;

/// Normalize control names for matching (L1, LT, DPAD_UP, …).
///
/// Collapses any whitespace run to a single `_`, matching TS `normalizeControlName`.
#[cfg(any(target_os = "windows", test))]
pub fn normalize_control_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join("_")
        .to_uppercase()
}

/// Dispatches controller button presses to application actions based on the
/// active profile's button mappings.
pub struct ButtonActionService {
    #[cfg(target_os = "windows")]
    app_handle: AppHandle,
}

impl ButtonActionService {
    pub fn new(app_handle: AppHandle) -> Self {
        #[cfg(target_os = "windows")]
        {
            Self { app_handle }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = app_handle;
            Self {}
        }
    }

    #[cfg(target_os = "windows")]
    /// Resolve and fire the action for the **current** pressed set after a change.
    ///
    /// - 1 button → solo mapping (`primary` only)
    /// - 2 buttons → combo (`primary`+`secondary`, either order)
    /// - 0 or >2 buttons → ignore (no dispatch)
    pub fn dispatch_pressed_set(
        &self,
        pressed: &HashSet<String>,
        active_profile: &ControllerProfile,
    ) {
        let normalized: HashSet<String> = pressed
            .iter()
            .map(|b| normalize_control_name(b))
            .filter(|b| !b.is_empty())
            .collect();

        if normalized.is_empty() || normalized.len() > 2 {
            return;
        }

        // Skip "Combination Button N" rows — those only define modifiers, not fireable actions.
        let is_fireable = |action: &str| !action.starts_with("Combination Button");

        let action = if normalized.len() == 1 {
            let b = normalized.iter().next().unwrap();
            active_profile.mappings.iter().find_map(|m| {
                if !is_fireable(&m.action) {
                    return None;
                }
                let p = normalize_control_name(&m.primary_button);
                let has_secondary = m
                    .secondary_button
                    .as_ref()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if p == *b && !has_secondary {
                    Some(m.action.clone())
                } else {
                    None
                }
            })
        } else {
            let mut it = normalized.iter();
            let a = it.next().unwrap();
            let b = it.next().unwrap();
            active_profile.mappings.iter().find_map(|m| {
                if !is_fireable(&m.action) {
                    return None;
                }
                let sec = m.secondary_button.as_ref()?;
                if sec.trim().is_empty() {
                    return None;
                }
                let p = normalize_control_name(&m.primary_button);
                let s = normalize_control_name(sec);
                if (p == *a && s == *b) || (p == *b && s == *a) {
                    Some(m.action.clone())
                } else {
                    None
                }
            })
        };

        let Some(action) = action else {
            return;
        };

        let app_handle = self.app_handle.clone();
        tauri::async_runtime::spawn(async move {
            let state = app_handle.state::<AppState>();
            if let Err(e) = execute_action(&app_handle, &state, &action).await {
                tracing::warn!("ButtonActionService: action '{action}' failed: {e}");
            }
        });
    }
}

/// Seam for the `camera-updated` event so box tests can observe it without a running Tauri app.
pub(crate) trait CameraUpdatedSink {
    fn camera_updated(&self, camera: &CameraSource);
    fn persist_notice(&self, _report: &PersistReport) {}
}

impl<R: tauri::Runtime> CameraUpdatedSink for AppHandle<R> {
    fn camera_updated(&self, camera: &CameraSource) {
        let _ = self.emit(crate::events::CAMERA_UPDATED, camera);
    }

    fn persist_notice(&self, report: &PersistReport) {
        crate::commands::camera_commands::emit_persist_report(self, report);
    }
}

fn emit_selected(app: &AppHandle, id: &str, report: &PersistReport) {
    crate::commands::camera_commands::emit_camera_mutation(
        app,
        crate::events::CAMERA_SELECTED,
        &id,
        report,
    );
}

/// Execute a Controller Remap action name (same strings as `DEFAULT_ACTIONS` in TS).
/// Used by HID remap dispatch and the `dispatch_button_action` Tauri command (UI).
pub async fn execute_action(
    app_handle: &AppHandle,
    state: &AppState,
    action: &str,
) -> Result<(), AppError> {
    // Camera motion / discrete control only on Main Cameras (and not while Remap is open).
    // FE sets `ptz_input_armed` from activeNav + remapDialogOpen.
    if !state.is_ptz_input_armed() {
        tracing::debug!(%action, "ButtonActionService: PTZ input disarmed — ignore");
        return Ok(());
    }

    match action {
        // ── Camera selection ──────────────────────────────────────────────
        a if a.starts_with("Select Camera ") => {
            let num: u32 = a
                .trim_start_matches("Select Camera ")
                .parse()
                .map_err(|_| AppError::Internal(format!("Invalid camera number in action: {a}")))?;
            let cameras = {
                let mgr = state
                    .camera_manager
                    .read()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                mgr.get_cameras()
            };
            if let Some(camera) = cameras.get((num as usize).saturating_sub(1)) {
                let id = camera.id.to_string();
                let report = {
                    let mut mgr = state
                        .camera_manager
                        .write()
                        .map_err(|e| AppError::Internal(e.to_string()))?;
                    mgr.set_active_camera(camera.id)
                        .map_err(|e| AppError::Internal(e.to_string()))?;
                    mgr.persist_report()
                };
                emit_selected(app_handle, &id, &report);
                crate::commands::window_commands::refresh_popout_title(app_handle, state);
            }
        }

        "Camera Next" => {
            let next_id = {
                let mgr = state
                    .camera_manager
                    .read()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let cameras = mgr.get_cameras();
                if cameras.is_empty() {
                    return Ok(());
                }
                let active = mgr.get_active_camera_id();
                let idx = active
                    .and_then(|id| cameras.iter().position(|c| c.id == id))
                    .unwrap_or(0);
                cameras[(idx + 1) % cameras.len()].id
            };
            let report = {
                let mut mgr = state
                    .camera_manager
                    .write()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                mgr.set_active_camera(next_id)
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                mgr.persist_report()
            };
            emit_selected(app_handle, &next_id.to_string(), &report);
            crate::commands::window_commands::refresh_popout_title(app_handle, state);
        }

        "Camera Previous" => {
            let prev_id = {
                let mgr = state
                    .camera_manager
                    .read()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let cameras = mgr.get_cameras();
                if cameras.is_empty() {
                    return Ok(());
                }
                let active = mgr.get_active_camera_id();
                let idx = active
                    .and_then(|id| cameras.iter().position(|c| c.id == id))
                    .unwrap_or(0);
                cameras[(idx + cameras.len() - 1) % cameras.len()].id
            };
            let report = {
                let mut mgr = state
                    .camera_manager
                    .write()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                mgr.set_active_camera(prev_id)
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                mgr.persist_report()
            };
            emit_selected(app_handle, &prev_id.to_string(), &report);
            crate::commands::window_commands::refresh_popout_title(app_handle, state);
        }

        // ── Presets ───────────────────────────────────────────────────────
        a if a.starts_with("Preset Load ") => {
            let num: u32 = a
                .trim_start_matches("Preset Load ")
                .parse()
                .map_err(|_| AppError::Internal(format!("Invalid preset number in action: {a}")))?;
            load_preset_for_active(state, num).await?;
        }

        a if a.starts_with("Preset Save ") => {
            preset_save_action(state, a, app_handle).await?;
        }

        // ── Camera control (OBSBOT OSC + shared names) ────────────────────
        "Focus Near"
        | "Focus Far"
        | "Auto Focus"
        | "Exposure Up"
        | "Exposure Down"
        | "Auto Exposure"
        | "White Balance One Shot"
        | "Reset Camera Position"
        | "AI Mode Off"
        | "AI Mode Normal Tracking"
        | "AI Mode Human Tracking"
        | "AI Mode Upper Body"
        | "AI Mode Group"
        | "Tracking Mode Headroom"
        | "Tracking Mode Standard"
        | "Tracking Mode Motion"
        | "AI Lock On"
        | "AI Lock Off" => {
            dispatch_camera_control_action(state, action).await?;
        }
        // Manual Kelvin WB: "White Balance 3200K" etc. (not "One Shot").
        other if other.starts_with("White Balance ") && other != "White Balance One Shot" => {
            dispatch_camera_control_action(state, other).await?;
        }

        // Camera-level base speeds (Settings / CameraSource.control) — not the UI Speed bar.
        "Default Speed Up" => {
            bump_camera_axis_speeds(app_handle, state, AxisSpeedBump::PanTilt, 1.15)?;
        }
        "Default Speed Down" => {
            bump_camera_axis_speeds(app_handle, state, AxisSpeedBump::PanTilt, 1.0 / 1.15)?;
        }
        "Zoom Speed Up" => {
            bump_camera_axis_speeds(app_handle, state, AxisSpeedBump::Zoom, 1.15)?;
        }
        "Zoom Speed Down" => {
            bump_camera_axis_speeds(app_handle, state, AxisSpeedBump::Zoom, 1.0 / 1.15)?;
        }

        other => {
            tracing::debug!("ButtonActionService: unhandled action '{other}'");
        }
    }
    Ok(())
}

/// `Preset Save N`: store the active camera pose as preset N via
/// [`save_preset_for_active`] (SAVE-N-LIVE: live readback, New Center frame), then
/// emit `camera-updated` with the full camera (presets included). No emit on failure
/// or when there is no active camera.
pub(crate) async fn preset_save_action(
    state: &AppState,
    action: &str,
    sink: &impl CameraUpdatedSink,
) -> Result<(), AppError> {
    let num: u32 = action
        .trim_start_matches("Preset Save ")
        .parse()
        .map_err(|_| AppError::Internal(format!("Invalid preset number in action: {action}")))?;
    if let Some((camera, report)) = save_preset_for_active(state, num).await? {
        sink.camera_updated(&camera);
        sink.persist_notice(&report);
    }
    Ok(())
}

enum AxisSpeedBump {
    PanTilt,
    Zoom,
}

/// Scale active camera `default_pan_tilt_speed` and/or `default_zoom_speed` (persisted).
fn bump_camera_axis_speeds(
    app_handle: &AppHandle,
    state: &AppState,
    which: AxisSpeedBump,
    factor: f32,
) -> Result<(), AppError> {
    let mut mgr = state
        .camera_manager
        .write()
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let Some(mut cam) = mgr.get_active_camera().cloned() else {
        return Ok(());
    };
    match which {
        AxisSpeedBump::PanTilt => {
            cam.control.default_pan_tilt_speed =
                (cam.control.default_pan_tilt_speed * factor).clamp(0.05, 1.0);
        }
        AxisSpeedBump::Zoom => {
            cam.control.default_zoom_speed =
                (cam.control.default_zoom_speed * factor).clamp(0.05, 1.0);
        }
    }
    mgr.update_camera(cam.clone())?;
    let report = mgr.persist_report();
    drop(mgr);
    crate::commands::camera_commands::emit_camera_mutation(
        app_handle,
        crate::events::CAMERA_UPDATED,
        &cam,
        &report,
    );
    Ok(())
}

async fn create_active_transport(
    state: &AppState,
) -> Result<
    (
        Box<dyn crate::transports::CameraTransport>,
        CameraProtocol,
        String,
        uuid::Uuid,
    ),
    AppError,
> {
    let (control, name, id, protocol) = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let camera = mgr
            .get_active_camera()
            .cloned()
            .ok_or(AppError::NoActiveCamera)?;
        let control = camera.control.clone().with_uvc_identity(&camera.uvc);
        (
            control,
            camera.source_name,
            camera.id,
            camera.control.protocol.clone(),
        )
    };

    if matches!(protocol, CameraProtocol::None) {
        return Err(AppError::Internal(
            "No control configured for active camera".into(),
        ));
    }

    let mut control = control;
    if control.port == 0 {
        control.port = match control.protocol {
            CameraProtocol::ViscaUdp => 52381,
            CameraProtocol::ObsbotOsc => 16284,
            _ => control.port,
        };
    }

    let factory = {
        let registry = state
            .transport_registry
            .read()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        registry
            .get_factory(&control.protocol)
            .ok_or_else(|| AppError::ProtocolNotSupported(control.protocol.clone()))?
    };

    let transport = factory(control)
        .await
        .map_err(|e| AppError::TransportError {
            camera: name.clone(),
            message: e.to_string(),
        })?;

    state.seed_transport_pose(&id, transport.as_ref());
    Ok((transport, protocol, name, id))
}

async fn dispatch_camera_control_action(state: &AppState, action: &str) -> Result<(), AppError> {
    let (transport, protocol, name, camera_id) = create_active_transport(state).await?;

    match protocol {
        CameraProtocol::ObsbotOsc => {
            // Rebuild typed transport for named OSC actions (factory returns trait object).
            let settings = {
                let mgr = state
                    .camera_manager
                    .read()
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                let cam = mgr
                    .get_active_camera()
                    .cloned()
                    .ok_or(AppError::NoActiveCamera)?;
                cam.control.with_uvc_identity(&cam.uvc)
            };
            let mut settings = settings;
            if settings.port == 0 {
                settings.port = 16284;
            }
            let seed = state.get_last_pose(&camera_id);
            drop(transport);
            let obs = ObsbotOscTransport::from_settings(&settings)
                .await
                .map_err(|e| AppError::TransportError {
                    camera: name.clone(),
                    message: e.to_string(),
                })?;
            if let Some(pose) = seed {
                CameraTransport::seed_pose(&obs, pose.pan, pose.tilt, pose.zoom);
            }
            obs.apply_controller_action(action)
                .await
                .map_err(|e| AppError::TransportError {
                    camera: name,
                    message: e.to_string(),
                })?;
            state.record_transport_pose(camera_id, &obs);
        }
        CameraProtocol::ViscaUdp | CameraProtocol::ViscaSerial | CameraProtocol::Uvc => {
            // Shared names: only Reset has a portable meaning without protocol-specific codes.
            if action == "Reset Camera Position" {
                transport
                    .send_pan_tilt_absolute(0.0, 0.0, 0.5)
                    .await
                    .map_err(|e| AppError::TransportError {
                        camera: name.clone(),
                        message: e.to_string(),
                    })?;
                let _ = transport.send_zoom_absolute(0.0, 0.5).await;
                state.record_transport_pose(camera_id, transport.as_ref());
            } else {
                tracing::debug!(
                    %action,
                    ?protocol,
                    "Camera control action not implemented for this protocol"
                );
            }
        }
        other => {
            tracing::debug!(?other, %action, "No camera control dispatch");
        }
    }
    Ok(())
}

/// Controller "Preset Save N" on the active camera (B-032: stored in the New Center frame).
/// Returns the saved camera and the persist outcome of that save, or None when there is no active camera.
pub(crate) async fn save_preset_for_active(
    state: &AppState,
    num: u32,
) -> Result<Option<(CameraSource, PersistReport)>, AppError> {
    let active = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        mgr.get_active_camera_id()
    };
    let Some(id) = active else {
        return Ok(None);
    };
    // Live readback first (UVC jogs never update the tracked pose), tracked pose fallback.
    // Opens a transport, so it runs before the camera_manager write lock.
    let pose = crate::commands::preset_commands::new_center_pose(state, &id).await;
    let mut mgr = state
        .camera_manager
        .write()
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let Some(cam) = mgr.get_camera(&id).cloned() else {
        return Ok(None);
    };
    let mut camera = cam;
    let (pan, tilt, zoom) = pose
        .map(|p| {
            // B-032: store in the New Center frame; recall adds the offset back.
            crate::services::preset_math::preset_from_pose(
                p.pan,
                p.tilt,
                p.zoom,
                camera.preset_offset,
            )
        })
        .unwrap_or((0.0, 0.0, 0.0));
    let preset = crate::models::CameraPreset {
        id: uuid::Uuid::new_v4(),
        number: num,
        name: format!("Preset {num}"),
        pan,
        tilt,
        zoom,
        // Software row: no OBSBOT hw-slot hint (focus 1..8 made UI recall hit slot N-1).
        focus: 0.0,
    };
    if let Some(existing) = camera.presets.iter_mut().find(|p| p.number == num) {
        existing.pan = pan;
        existing.tilt = tilt;
        existing.zoom = zoom;
        existing.focus = 0.0;
        existing.name = preset.name.clone();
    } else {
        camera.presets.push(preset);
        camera.presets.sort_by_key(|p| p.number);
    }
    mgr.update_camera(camera.clone())?;
    // Same lock hold as the save, so a concurrent save cannot swap in its report.
    let report = mgr.persist_report();
    Ok(Some((camera, report)))
}

async fn load_preset_for_active(state: &AppState, preset_number: u32) -> Result<(), AppError> {
    // Snapshot under lock, then await without holding the guard (Send).
    let snapshot = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let camera = mgr
            .get_active_camera()
            .cloned()
            .ok_or(AppError::NoActiveCamera)?;
        let protocol = camera.control.protocol.clone();
        let control = camera.control.clone().with_uvc_identity(&camera.uvc);
        let preset = camera
            .presets
            .iter()
            .find(|p| p.number == preset_number)
            .cloned();
        (
            protocol,
            control,
            camera.source_name,
            camera.id,
            camera.preset_offset,
            preset,
        )
    };

    let (protocol, control, name, camera_id, offset, preset_opt) = snapshot;

    // OBSBOT without an app-saved row: fall back to hardware Tiny TriggerPreset (slot N-1).
    // When a software preset exists, use absolute pan/tilt/zoom like the UI "Go" path so
    // controller "Preset Load N" matches PresetGrid recall (not a different hardware bank).
    if matches!(protocol, CameraProtocol::ObsbotOsc) && preset_opt.is_none() {
        return load_obsbot_hardware_preset(state, control, name, camera_id, preset_number).await;
    }

    let preset = preset_opt
        .ok_or_else(|| AppError::Internal(format!("Preset {preset_number} not found")))?;

    // Same rule as the UI Go path (preset_commands::recall_preset_with_offset).
    let (pan, tilt, zoom, focus) = crate::services::preset_math::recall_command(
        (preset.pan, preset.tilt, preset.zoom),
        preset.focus,
        offset,
        matches!(protocol, CameraProtocol::ObsbotOsc),
    );

    let mut control = control;
    if control.port == 0 {
        control.port = match protocol {
            CameraProtocol::ViscaUdp => 52381,
            CameraProtocol::ObsbotOsc => 16284,
            _ => control.port,
        };
    }

    let factory = {
        let registry = state
            .transport_registry
            .read()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        registry
            .get_factory(&control.protocol)
            .ok_or_else(|| AppError::ProtocolNotSupported(control.protocol.clone()))?
    };

    let transport = factory(control)
        .await
        .map_err(|e| AppError::TransportError {
            camera: name.clone(),
            message: e.to_string(),
        })?;

    state.seed_transport_pose(&camera_id, transport.as_ref());

    transport
        .recall_preset(pan, tilt, zoom, focus)
        .await
        .map_err(|e| AppError::TransportError {
            camera: name,
            message: e.to_string(),
        })?;
    state.record_transport_pose(camera_id, transport.as_ref());
    Ok(())
}

async fn load_obsbot_hardware_preset(
    state: &AppState,
    mut control: crate::models::ControlConnectionSettings,
    name: String,
    camera_id: uuid::Uuid,
    preset_number: u32,
) -> Result<(), AppError> {
    if control.port == 0 {
        control.port = 16284;
    }
    let obs = ObsbotOscTransport::from_settings(&control)
        .await
        .map_err(|e| AppError::TransportError {
            camera: name.clone(),
            message: e.to_string(),
        })?;
    state.seed_transport_pose(&camera_id, &obs);
    // Remap "Preset Load N" → Tiny slot N-1
    let slot = preset_number.saturating_sub(1) as i32;
    obs.trigger_preset_slot(slot)
        .await
        .map_err(|e| AppError::TransportError {
            camera: name,
            message: e.to_string(),
        })?;
    state.record_transport_pose(camera_id, &obs);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        CameraConnectionStatus, ControlConnectionSettings, PtzPose, UvcSettings,
        VideoConnectionSettings,
    };
    use crate::services::camera_manager::CameraManager;

    struct Recorder {
        cameras: std::sync::Mutex<Vec<CameraSource>>,
        persists: std::sync::Mutex<Vec<PersistReport>>,
    }

    impl Recorder {
        fn new() -> Self {
            Self {
                cameras: std::sync::Mutex::new(Vec::new()),
                persists: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    impl CameraUpdatedSink for Recorder {
        fn camera_updated(&self, camera: &CameraSource) {
            self.cameras.lock().unwrap().push(camera.clone());
        }

        fn persist_notice(&self, report: &PersistReport) {
            self.persists.lock().unwrap().push(report.clone());
        }
    }

    fn state_with_active_camera() -> (AppState, tempfile::TempDir, uuid::Uuid) {
        let state = AppState::default();
        let tmpdir = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4();
        let camera = CameraSource {
            id,
            source_name: "Camera 1".to_string(),
            video: VideoConnectionSettings::default(),
            control: ControlConnectionSettings::default(),
            uvc: UvcSettings::default(),
            presets: Vec::new(),
            preset_offset: (0.0, 0.0, 0.0),
            status: CameraConnectionStatus::Disconnected,
            is_active: false,
        };
        {
            let mut mgr = state.camera_manager.write().unwrap();
            *mgr = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
            mgr.add_camera(camera).unwrap();
            mgr.set_active_camera(id).unwrap();
        }
        state.set_last_pose(
            id,
            PtzPose {
                pan: 0.25,
                tilt: -0.5,
                zoom: 0.1,
            },
        );
        (state, tmpdir, id)
    }

    fn approx_eq(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn normalize_uppercases() {
        assert_eq!(normalize_control_name("l1"), "L1");
        assert_eq!(normalize_control_name("lt"), "LT");
        assert_eq!(normalize_control_name(" dpad up "), "DPAD_UP");
        assert_eq!(normalize_control_name("DPAD  UP"), "DPAD_UP");
        assert_eq!(normalize_control_name("dpad\tup"), "DPAD_UP");
        assert_eq!(normalize_control_name(""), "");
        assert_eq!(normalize_control_name("DPAD_UP"), "DPAD_UP");
        assert_eq!(normalize_control_name("dpad_up"), "DPAD_UP");
        assert_eq!(normalize_control_name("  x  "), "X");
    }

    #[tokio::test]
    async fn preset_save_emits_one_camera_updated_with_preset() {
        let (state, _tmpdir, id) = state_with_active_camera();
        let rec = Recorder::new();

        preset_save_action(&state, "Preset Save 3", &rec)
            .await
            .unwrap();

        let payloads = rec.cameras.lock().unwrap();
        assert_eq!(payloads.len(), 1);
        let payload = &payloads[0];
        assert_eq!(payload.id, id);
        let preset = payload
            .presets
            .iter()
            .find(|p| p.number == 3)
            .expect("preset 3 present");
        assert_eq!(preset.name, "Preset 3");
        assert!(approx_eq(preset.pan, 0.25));
        assert!(approx_eq(preset.tilt, -0.5));
        assert!(approx_eq(preset.zoom, 0.1));

        let mgr = state.camera_manager.read().unwrap();
        let stored = mgr.get_camera(&id).unwrap();
        assert_eq!(stored.presets.len(), payload.presets.len());
        let stored_numbers: Vec<u32> = stored.presets.iter().map(|p| p.number).collect();
        let payload_numbers: Vec<u32> = payload.presets.iter().map(|p| p.number).collect();
        assert_eq!(stored_numbers, payload_numbers);
    }

    #[tokio::test]
    async fn preset_save_persist_failure_still_emits_and_reports() {
        let (state, tmpdir, id) = state_with_active_camera();
        // A directory where the atomic temp file should be makes the write fail.
        std::fs::create_dir(tmpdir.path().join("CameraSources.json.tmp")).unwrap();
        let rec = Recorder::new();

        let result = preset_save_action(&state, "Preset Save 3", &rec).await;

        assert!(
            result.is_ok(),
            "a disk failure must not fail the preset save"
        );
        let payloads = rec.cameras.lock().unwrap();
        assert_eq!(payloads.len(), 1, "the UI still hears camera-updated");
        assert_eq!(payloads[0].id, id);
        assert!(payloads[0].presets.iter().any(|p| p.number == 3));
        drop(payloads);
        let notices = rec.persists.lock().unwrap();
        assert!(
            matches!(notices.as_slice(), [PersistReport::Failed { .. }]),
            "persist failure is reported once: {notices:?}"
        );
        assert!(state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .presets
            .iter()
            .any(|p| p.number == 3));
    }

    #[tokio::test]
    async fn preset_save_without_active_camera_does_not_emit() {
        let state = AppState::default();
        let tmpdir = tempfile::tempdir().unwrap();
        {
            let mut mgr = state.camera_manager.write().unwrap();
            *mgr = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
        }
        let rec = Recorder::new();

        preset_save_action(&state, "Preset Save 3", &rec)
            .await
            .unwrap();

        assert!(rec.cameras.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn preset_save_invalid_number_does_not_emit() {
        let (state, _tmpdir, _id) = state_with_active_camera();
        let rec = Recorder::new();

        let result = preset_save_action(&state, "Preset Save x", &rec).await;

        assert!(result.is_err());
        assert!(rec.cameras.lock().unwrap().is_empty());
    }

    // ---- PRESET-CONTROLLER-VS-UI: controller and UI paths agree on the recall target ----

    type Recalls = std::sync::Arc<std::sync::Mutex<Vec<(f64, f64, f64, f64)>>>;
    type Live = std::sync::Arc<std::sync::Mutex<(f64, f64, f64)>>;

    /// OBSBOT stand-in: reports a live pose and records every recall_preset call.
    #[derive(Debug)]
    struct RecallRecorder {
        live: Live,
        recalls: Recalls,
    }

    #[async_trait::async_trait]
    impl CameraTransport for RecallRecorder {
        async fn send_async(
            &self,
            _c: Vec<u8>,
            _d: u64,
        ) -> crate::transports::traits::TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_relative(
            &self,
            _p: f64,
            _t: f64,
            _s: f64,
        ) -> crate::transports::traits::TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_relative(
            &self,
            _z: f64,
            _s: f64,
        ) -> crate::transports::traits::TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_absolute(
            &self,
            _p: f64,
            _t: f64,
            _s: f64,
        ) -> crate::transports::traits::TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_absolute(
            &self,
            _z: f64,
            _s: f64,
        ) -> crate::transports::traits::TransportResult<()> {
            Ok(())
        }
        async fn recall_preset(
            &self,
            p: f64,
            t: f64,
            z: f64,
            f: f64,
        ) -> crate::transports::traits::TransportResult<()> {
            self.recalls.lock().unwrap().push((p, t, z, f));
            Ok(())
        }
        async fn send_command(
            &self,
            _c: Vec<u8>,
        ) -> crate::transports::traits::TransportResult<()> {
            Ok(())
        }
        async fn query_pose(
            &self,
        ) -> crate::transports::traits::TransportResult<Option<(f64, f64, f64)>> {
            Ok(Some(*self.live.lock().unwrap()))
        }
    }

    fn obsbot_state(
        offset: (f64, f64, f64),
    ) -> (AppState, tempfile::TempDir, uuid::Uuid, Live, Recalls) {
        let (state, tmpdir, id) = state_with_active_camera();
        {
            let mut mgr = state.camera_manager.write().unwrap();
            let mut cam = mgr.get_camera(&id).cloned().unwrap();
            cam.control.protocol = CameraProtocol::ObsbotOsc;
            cam.preset_offset = offset;
            mgr.update_camera(cam).unwrap();
        }
        let live: Live = Default::default();
        let recalls: Recalls = Default::default();
        let (l, r) = (live.clone(), recalls.clone());
        state.transport_registry.write().unwrap().register(
            CameraProtocol::ObsbotOsc,
            std::sync::Arc::new(move |_s| {
                let (live, recalls) = (l.clone(), r.clone());
                Box::pin(async move {
                    Ok(Box::new(RecallRecorder { live, recalls }) as Box<dyn CameraTransport>)
                })
            }),
        );
        (state, tmpdir, id, live, recalls)
    }

    fn set_offset(state: &AppState, id: &uuid::Uuid, offset: (f64, f64, f64)) {
        let mut mgr = state.camera_manager.write().unwrap();
        crate::commands::preset_commands::set_offset_only(&mut mgr, id, "test", offset).unwrap();
    }

    /// For each center (incl. 0 after Reset), recall preset `num` via the controller and
    /// via the UI; both must send stored + offset as an absolute move (focus 0).
    async fn assert_paths_agree(state: &AppState, id: &uuid::Uuid, recalls: &Recalls, num: u32) {
        let stored = {
            let mgr = state.camera_manager.read().unwrap();
            let p = mgr
                .get_camera(id)
                .unwrap()
                .presets
                .iter()
                .find(|p| p.number == num)
                .cloned()
                .unwrap();
            (p.pan, p.tilt, p.zoom)
        };
        for offset in [(-0.2, 0.1, 0.0), (0.0, 0.0, 0.0), (0.15, -0.05, 0.1)] {
            set_offset(state, id, offset);
            load_preset_for_active(state, num).await.unwrap();
            crate::commands::preset_commands::recall_preset_with_offset(
                state,
                &id.to_string(),
                num,
            )
            .await
            .unwrap();
            let r = recalls.lock().unwrap();
            let (ctrl, ui) = (r[r.len() - 2], r[r.len() - 1]);
            assert_eq!(
                ctrl, ui,
                "controller vs UI recall differ at offset {offset:?}"
            );
            assert_eq!(
                ui.3, 0.0,
                "OBSBOT software row sent as hw slot at offset {offset:?}"
            );
            let want = (
                stored.0 + offset.0,
                stored.1 + offset.1,
                stored.2 + offset.2,
            );
            assert!(
                approx_eq(ui.0, want.0) && approx_eq(ui.1, want.1) && approx_eq(ui.2, want.2),
                "target {ui:?} != stored + offset {want:?}"
            );
        }
    }

    #[tokio::test]
    async fn controller_saved_preset_recalls_same_target_via_ui() {
        let c1 = (0.1, 0.05, 0.0);
        let (state, _tmp, id, live, recalls) = obsbot_state(c1);
        *live.lock().unwrap() = (0.3, -0.2, 0.4);

        save_preset_for_active(&state, 3).await.unwrap().unwrap();
        {
            let mgr = state.camera_manager.read().unwrap();
            let p = &mgr.get_camera(&id).unwrap().presets[0];
            assert!(approx_eq(p.pan, 0.2) && approx_eq(p.tilt, -0.25) && approx_eq(p.zoom, 0.4));
        }
        assert_paths_agree(&state, &id, &recalls, 3).await;
    }

    #[tokio::test]
    async fn ui_save_over_controller_slot_recalls_same_target_via_controller() {
        let (state, _tmp, id, live, recalls) = obsbot_state((0.1, 0.05, 0.0));
        *live.lock().unwrap() = (0.3, -0.2, 0.4);
        save_preset_for_active(&state, 3).await.unwrap().unwrap();

        // UI re-saves slot 3 after controller use; preset-grid sends `existing.focus`,
        // which a pre-fix controller save left at 3 (still on disk for old rows).
        set_offset(&state, &id, (-0.2, 0.1, 0.0));
        *live.lock().unwrap() = (-0.1, 0.3, 0.2);
        let preset = crate::models::CameraPreset {
            id: uuid::Uuid::nil(),
            number: 3,
            name: "Preset 3".into(),
            pan: 0.0,
            tilt: 0.0,
            zoom: 0.0,
            focus: 3.0,
        };
        crate::commands::preset_commands::save_preset_core(&state, &id.to_string(), preset)
            .await
            .unwrap();
        assert_paths_agree(&state, &id, &recalls, 3).await;
    }
}
