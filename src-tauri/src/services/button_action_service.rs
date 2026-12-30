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
use crate::transports::uvc_image::{ImageResult, UvcImageCaps, UvcImageProp};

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
        crate::commands::window_commands::refresh_popout_title_after_camera_event(self);
    }

    fn persist_notice(&self, report: &PersistReport) {
        crate::commands::camera_commands::emit_persist_report(self, report);
    }
}

#[derive(Clone, Copy)]
enum ButtonCameraSelection {
    Direct(uuid::Uuid),
    Next,
    Previous,
}

async fn select_button_camera(
    state: &AppState,
    selection: ButtonCameraSelection,
) -> Result<Option<(uuid::Uuid, PersistReport, Option<u64>)>, AppError> {
    let switches_obs = state
        .obs_service
        .get_settings()
        .await
        .controller_select_switches_obs_scene;
    let (id, snapshot, generation) = {
        let mut mgr = state
            .camera_manager
            .write()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let id = match selection {
            ButtonCameraSelection::Direct(id) => id,
            ButtonCameraSelection::Next => {
                let cameras = mgr.get_cameras();
                if cameras.is_empty() {
                    return Ok(None);
                }
                let idx = mgr
                    .get_active_camera_id()
                    .and_then(|id| cameras.iter().position(|c| c.id == id));
                cameras[idx.map_or(0, |i| (i + 1) % cameras.len())].id
            }
            ButtonCameraSelection::Previous => {
                let cameras = mgr.get_cameras();
                if cameras.is_empty() {
                    return Ok(None);
                }
                let active = mgr.get_active_camera_id();
                let idx = active
                    .and_then(|id| cameras.iter().position(|c| c.id == id))
                    .unwrap_or(0);
                cameras[(idx + cameras.len() - 1) % cameras.len()].id
            }
        };
        let snapshot = mgr
            .set_active_camera_deferred(id)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let generation = switches_obs.then(|| state.obs_service.begin_camera_selection());
        (id, snapshot, generation)
    };
    let report = snapshot
        .save_blocking()
        .await
        .map_err(|e| AppError::Internal(e.message))?;
    Ok(Some((id, report, generation)))
}

fn emit_selected(app: &AppHandle, id: &str, report: &PersistReport) {
    crate::commands::camera_commands::emit_camera_mutation(
        app,
        crate::events::CAMERA_SELECTED,
        &id,
        report,
    );
}

fn is_camera_select_action(action: &str) -> bool {
    action.starts_with("Select Camera ") || matches!(action, "Camera Next" | "Camera Previous")
}

async fn finish_camera_selection(
    state: &AppState,
    selection: ButtonCameraSelection,
    emit: impl FnOnce(&str, &PersistReport),
) -> Result<Option<tauri::async_runtime::JoinHandle<()>>, AppError> {
    let Some((id, report, generation)) = select_button_camera(state, selection).await? else {
        return Ok(None);
    };
    emit(&id.to_string(), &report);

    let Some(generation) = generation else {
        return Ok(None);
    };
    if !state
        .obs_service
        .get_settings()
        .await
        .controller_select_switches_obs_scene
    {
        return Ok(None);
    }
    let camera_name = match state.camera_manager.read() {
        Ok(mgr) => mgr
            .get_camera(&id)
            .map(|c| c.source_name.clone())
            .unwrap_or_default(),
        Err(e) => {
            tracing::warn!(error = %e, "OBS scene switch skipped/failed");
            return Ok(None);
        }
    };
    Ok(Some(
        crate::commands::camera_commands::spawn_obs_scene_switch(
            state,
            id.to_string(),
            camera_name,
            generation,
            crate::commands::camera_commands::ObsSwitchSource::Controller,
        ),
    ))
}

async fn finish_camera_select(
    state: &AppState,
    id: uuid::Uuid,
    emit: impl FnOnce(&str, &PersistReport),
) -> Result<Option<tauri::async_runtime::JoinHandle<()>>, AppError> {
    finish_camera_selection(state, ButtonCameraSelection::Direct(id), emit).await
}

async fn execute_camera_select_action(
    state: &AppState,
    action: &str,
    emit: impl FnOnce(&str, &PersistReport),
) -> Result<Option<tauri::async_runtime::JoinHandle<()>>, AppError> {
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
                return finish_camera_select(state, camera.id, emit).await;
            }
            Ok(None)
        }

        "Camera Next" => finish_camera_selection(state, ButtonCameraSelection::Next, emit).await,

        "Camera Previous" => {
            finish_camera_selection(state, ButtonCameraSelection::Previous, emit).await
        }

        _ => Ok(None),
    }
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
        a if is_camera_select_action(a) => {
            execute_camera_select_action(state, a, |id, report| {
                emit_selected(app_handle, id, report)
            })
            .await?;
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
            bump_camera_axis_speeds(app_handle, state, AxisSpeedBump::PanTilt, 1.15).await?;
        }
        "Default Speed Down" => {
            bump_camera_axis_speeds(app_handle, state, AxisSpeedBump::PanTilt, 1.0 / 1.15).await?;
        }
        "Zoom Speed Up" => {
            bump_camera_axis_speeds(app_handle, state, AxisSpeedBump::Zoom, 1.15).await?;
        }
        "Zoom Speed Down" => {
            bump_camera_axis_speeds(app_handle, state, AxisSpeedBump::Zoom, 1.0 / 1.15).await?;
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
async fn bump_camera_axis_speeds(
    app_handle: &AppHandle,
    state: &AppState,
    which: AxisSpeedBump,
    factor: f32,
) -> Result<(), AppError> {
    let (cam, snapshot) = {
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
        let snapshot = mgr.update_camera_deferred(cam.clone())?;
        Ok::<_, AppError>((cam, snapshot))
    }?;
    let report = snapshot
        .save_blocking()
        .await
        .map_err(|e| AppError::Internal(e.message))?;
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
            } else if protocol == CameraProtocol::Uvc && is_uvc_image_action(action) {
                apply_uvc_image_action(state, camera_id, action).await?;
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

fn is_uvc_image_action(action: &str) -> bool {
    matches!(
        action,
        "Auto Exposure" | "Exposure Up" | "Exposure Down" | "White Balance One Shot"
    ) || action.starts_with("White Balance ")
}

fn uvc_exposure_step(caps: &UvcImageProp, current: i32, up: bool) -> i32 {
    let step = if caps.step > 0 { caps.step } else { 1 };
    let next = if up {
        current.saturating_add(step)
    } else {
        current.saturating_sub(step)
    };
    next.clamp(caps.min, caps.max)
}

#[derive(Clone, Copy)]
enum UvcImageCommand {
    AutoExposure,
    ExposureStep { up: bool },
    WhiteBalanceKelvin(i32),
    WhiteBalanceAuto,
}

fn parse_uvc_white_balance_kelvin(action: &str) -> Option<i32> {
    let rest = action.strip_prefix("White Balance ")?;
    let digits = rest.strip_suffix('K')?;
    digits.parse::<i32>().ok()
}

fn parse_uvc_image_action(action: &str) -> Option<UvcImageCommand> {
    match action {
        "Auto Exposure" => Some(UvcImageCommand::AutoExposure),
        "Exposure Up" => Some(UvcImageCommand::ExposureStep { up: true }),
        "Exposure Down" => Some(UvcImageCommand::ExposureStep { up: false }),
        "White Balance One Shot" => Some(UvcImageCommand::WhiteBalanceAuto),
        other => parse_uvc_white_balance_kelvin(other).map(UvcImageCommand::WhiteBalanceKelvin),
    }
}

async fn apply_uvc_image_action(
    state: &AppState,
    camera_id: uuid::Uuid,
    action: &str,
) -> Result<(), AppError> {
    apply_uvc_image_action_session(
        state,
        camera_id,
        action,
        crate::transports::uvc_image::open_image_session,
    )
    .await
}

async fn apply_uvc_image_action_session<D, O>(
    state: &AppState,
    camera_id: uuid::Uuid,
    action: &str,
    mut open: O,
) -> Result<(), AppError>
where
    D: crate::transports::uvc_image::ImageSessionDevice,
    O: FnMut(&str, u32) -> ImageResult<D> + Send + 'static,
{
    let (device_name, device_index) = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let cam = mgr
            .get_camera(&camera_id)
            .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()))?;
        let name = if !cam.uvc.device_name.trim().is_empty() {
            cam.uvc.device_name.clone()
        } else if !cam.control.uvc_device_name.trim().is_empty() {
            cam.control.uvc_device_name.clone()
        } else {
            cam.video.source_name.clone()
        };
        (name, cam.uvc.device_index)
    };
    let action = action.to_string();
    let manager = std::sync::Arc::clone(&state.camera_manager);
    tokio::task::spawn_blocking(move || {
        let lock = crate::transports::uvc_image::image_op_lock(camera_id);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let updated = if parse_uvc_image_action(&action).is_none() {
            tracing::debug!(%action, "Invalid UVC image action");
            None
        } else {
            crate::transports::uvc_image::with_image_session_using(
                &device_name,
                device_index,
                || open(&device_name, device_index),
                |device| {
                    let device = std::cell::RefCell::new(device);
                    apply_uvc_image_action_with(
                        &device_name,
                        device_index,
                        &action,
                        |_, _| device.borrow_mut().caps(),
                        |_, _, prop, value, auto| device.borrow_mut().set(prop, value, auto),
                    )
                },
            )?
        };
        record_uvc_image_action_blocking(&manager, camera_id, updated);
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("UVC image action join error: {e}")))?
}

#[cfg(test)]
async fn apply_uvc_image_action_injected<G, S>(
    state: &AppState,
    camera_id: uuid::Uuid,
    action: &str,
    get_caps: G,
    set_prop: S,
) -> Result<(), AppError>
where
    G: FnOnce(&str, u32) -> ImageResult<UvcImageCaps> + Send + 'static,
    S: FnMut(&str, u32, &str, i32, Option<bool>) -> ImageResult<UvcImageProp> + Send + 'static,
{
    struct Injected<G, S> {
        name: String,
        index: u32,
        get_caps: Option<G>,
        set_prop: S,
    }
    impl<G, S> crate::transports::uvc_image::BatchDevice for Injected<G, S>
    where
        S: FnMut(&str, u32, &str, i32, Option<bool>) -> ImageResult<UvcImageProp>,
    {
        fn set(&mut self, prop: &str, value: i32, auto: Option<bool>) -> ImageResult<UvcImageProp> {
            (self.set_prop)(&self.name, self.index, prop, value, auto)
        }
    }
    impl<G, S> crate::transports::uvc_image::ImageSessionDevice for Injected<G, S>
    where
        G: FnOnce(&str, u32) -> ImageResult<UvcImageCaps>,
        S: FnMut(&str, u32, &str, i32, Option<bool>) -> ImageResult<UvcImageProp>,
    {
        fn caps(&mut self) -> ImageResult<UvcImageCaps> {
            match self.get_caps.take() {
                Some(get_caps) => get_caps(&self.name, self.index),
                None => Err(AppError::Internal("caps already read".into())),
            }
        }
    }
    let mut injected = Some((get_caps, set_prop));
    apply_uvc_image_action_session(state, camera_id, action, move |name, index| {
        let (get_caps, set_prop) = injected
            .take()
            .ok_or_else(|| AppError::Internal("test device already opened".into()))?;
        Ok(Injected {
            name: name.to_string(),
            index,
            get_caps: Some(get_caps),
            set_prop,
        })
    })
    .await
}

fn record_uvc_image_action_blocking(
    manager: &std::sync::RwLock<crate::services::CameraManager>,
    camera_id: uuid::Uuid,
    updated: Option<UvcImageProp>,
) {
    let Some(updated) = updated else {
        return;
    };
    let snapshot = match manager.write() {
        Ok(mut mgr) => match mgr.record_uvc_image_prop(
            &camera_id,
            updated.id.clone(),
            updated.value,
            Some(updated.auto),
        ) {
            Ok(snapshot) => Some(snapshot),
            Err(e) => {
                tracing::warn!(error = %e, camera_id = %camera_id, "uvc image prop set on device but not recorded");
                None
            }
        },
        Err(e) => {
            tracing::warn!(error = %e, camera_id = %camera_id, "camera_manager lock poisoned; uvc image prop not recorded");
            None
        }
    };
    let Some(snapshot) = snapshot else {
        return;
    };
    if let crate::services::PersistReport::Failed { message } = snapshot.save() {
        tracing::warn!(error = %message, camera_id = %camera_id, "uvc image prop recorded but save failed");
    }
}

#[cfg(test)]
async fn record_uvc_image_action(
    state: &AppState,
    camera_id: uuid::Uuid,
    updated: Option<UvcImageProp>,
) {
    let manager = std::sync::Arc::clone(&state.camera_manager);
    tokio::task::spawn_blocking(move || {
        record_uvc_image_action_blocking(&manager, camera_id, updated)
    })
    .await
    .unwrap();
}

fn apply_uvc_image_action_with<G, S>(
    device_name: &str,
    device_index: u32,
    action: &str,
    get_caps: G,
    mut set_prop: S,
) -> Result<Option<UvcImageProp>, AppError>
where
    G: FnOnce(&str, u32) -> ImageResult<UvcImageCaps>,
    S: FnMut(&str, u32, &str, i32, Option<bool>) -> ImageResult<UvcImageProp>,
{
    let Some(command) = parse_uvc_image_action(action) else {
        tracing::debug!(%action, "Invalid UVC image action");
        return Ok(None);
    };
    let caps = get_caps(device_name, device_index)?;
    let prop_id = match command {
        UvcImageCommand::AutoExposure | UvcImageCommand::ExposureStep { .. } => "exposure",
        UvcImageCommand::WhiteBalanceKelvin(_) | UvcImageCommand::WhiteBalanceAuto => {
            "white_balance"
        }
    };
    let Some(prop) = caps.props.iter().find(|p| p.id == prop_id) else {
        tracing::debug!(%action, prop_id, "UVC image prop not present in caps");
        return Ok(None);
    };
    let (value, auto) = match command {
        UvcImageCommand::AutoExposure => {
            if !prop.supports_auto {
                tracing::debug!(%action, prop_id, "UVC image prop does not support auto");
                return Ok(None);
            }
            (prop.value, Some(true))
        }
        UvcImageCommand::ExposureStep { up } => {
            (uvc_exposure_step(prop, prop.value, up), Some(false))
        }
        UvcImageCommand::WhiteBalanceKelvin(kelvin) => {
            (kelvin.clamp(prop.min, prop.max), Some(false))
        }
        UvcImageCommand::WhiteBalanceAuto => {
            if !prop.supports_auto {
                tracing::debug!(%action, prop_id, "UVC image prop does not support auto");
                return Ok(None);
            }
            (prop.value, Some(true))
        }
    };
    let updated = set_prop(device_name, device_index, prop_id, value, auto)?;
    Ok(Some(updated))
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
    let (camera, snapshot) = {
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
        let snapshot = mgr.update_camera_deferred(camera.clone())?;
        Ok::<_, AppError>((camera, snapshot))
    }?;
    let report = snapshot
        .save_blocking()
        .await
        .map_err(|e| AppError::Internal(e.message))?;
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
            uvc_image: None,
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

    fn three_camera_state() -> (AppState, tempfile::TempDir, Vec<CameraSource>) {
        let (state, tmpdir, id) = state_with_active_camera();
        let cameras = {
            let mut mgr = state.camera_manager.write().unwrap();
            let first = mgr.get_camera(&id).unwrap().clone();
            for name in ["Camera 2", "Camera 3"] {
                let mut camera = first.clone();
                camera.id = uuid::Uuid::new_v4();
                camera.source_name = name.into();
                camera.is_active = false;
                mgr.add_camera(camera).unwrap();
            }
            mgr.get_cameras()
        };
        (state, tmpdir, cameras)
    }

    async fn obs_for(state: &AppState, port: u16, cameras: &[CameraSource], controller: bool) {
        let mut settings = crate::services::obs_service::ObsSettings::default_local();
        settings.enabled = true;
        settings.port = port;
        settings.controller_select_switches_obs_scene = controller;
        for camera in cameras {
            settings.scene_by_camera.insert(
                camera.source_name.clone(),
                format!("Scene {}", camera.source_name),
            );
        }
        state.obs_service.set_settings(settings).await.unwrap();
    }

    struct BlockingFirstSaveGate {
        state: std::sync::Mutex<BlockingFirstSaveState>,
        cv: std::sync::Condvar,
    }

    struct BlockingFirstSaveState {
        first_pending: bool,
        entered: bool,
        released: bool,
    }

    impl BlockingFirstSaveGate {
        fn new() -> Self {
            Self {
                state: std::sync::Mutex::new(BlockingFirstSaveState {
                    first_pending: true,
                    entered: false,
                    released: false,
                }),
                cv: std::sync::Condvar::new(),
            }
        }

        fn writer(
            self: &std::sync::Arc<Self>,
        ) -> impl Fn(&std::path::Path, &str) -> Result<(), String> + Send + Sync + 'static {
            let gate = std::sync::Arc::clone(self);
            move |_path, _content| {
                let mut state = gate.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.first_pending {
                    state.first_pending = false;
                    state.entered = true;
                    gate.cv.notify_all();
                    while !state.released {
                        state = gate.cv.wait(state).unwrap_or_else(|e| e.into_inner());
                    }
                }
                Ok(())
            }
        }

        fn wait_entered(&self, timeout: std::time::Duration) -> Result<(), String> {
            let deadline = std::time::Instant::now() + timeout;
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if state.entered {
                    return Ok(());
                }
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    return Err("first save writer did not enter before timeout".into());
                }
                let (guard, wait) = self
                    .cv
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|e| e.into_inner());
                state = guard;
                if wait.timed_out() && !state.entered {
                    return Err("first save writer did not enter before timeout".into());
                }
            }
        }

        fn release(&self) {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.released = true;
            self.cv.notify_all();
        }
    }

    struct SaveReleaseGuard(std::sync::Arc<BlockingFirstSaveGate>);

    impl Drop for SaveReleaseGuard {
        fn drop(&mut self) {
            self.0.release();
        }
    }

    async fn run_out_of_order_round(
        state: &AppState,
        cameras: &[CameraSource],
        scenes: &tokio::sync::Mutex<Vec<String>>,
    ) -> Result<(), String> {
        use std::future::Future;

        let gate = std::sync::Arc::new(BlockingFirstSaveGate::new());
        {
            let mut mgr = state.camera_manager.write().map_err(|e| e.to_string())?;
            mgr.set_save_writer(gate.writer());
        }
        let release_guard = SaveReleaseGuard(std::sync::Arc::clone(&gate));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());

        let mut a = Box::pin(finish_camera_select(state, cameras[1].id, |_, _| {}));
        if a.as_mut().poll(&mut cx).is_ready() {
            return Err("A finished before its save could block".into());
        }
        let active = state
            .camera_manager
            .read()
            .map_err(|e| e.to_string())?
            .get_active_camera_id();
        if active != Some(cameras[1].id) {
            return Err(format!(
                "active camera after polling A was {active:?}, not A"
            ));
        }
        gate.wait_entered(std::time::Duration::from_secs(5))?;

        let mut b = Box::pin(finish_camera_select(state, cameras[2].id, |_, _| {}));
        if b.as_mut().poll(&mut cx).is_ready() {
            return Err("B finished before A's save was released".into());
        }
        let active = state
            .camera_manager
            .read()
            .map_err(|e| e.to_string())?
            .get_active_camera_id();
        if active != Some(cameras[2].id) {
            return Err(format!(
                "active camera after polling B was {active:?}, not B"
            ));
        }
        drop(release_guard);

        let handle_b = b.await.map_err(|e| format!("B select failed: {e}"))?;
        let task_b = handle_b.ok_or_else(|| "B did not spawn an OBS task".to_string())?;
        tokio::time::timeout(std::time::Duration::from_secs(5), task_b)
            .await
            .map_err(|_| "B OBS task hung".to_string())?
            .map_err(|e| format!("B OBS task failed: {e}"))?;

        let handle_a = a.await.map_err(|e| format!("A select failed: {e}"))?;
        let task_a = handle_a.ok_or_else(|| "A did not spawn an OBS task".to_string())?;
        tokio::time::timeout(std::time::Duration::from_secs(5), task_a)
            .await
            .map_err(|_| "A OBS task hung".to_string())?
            .map_err(|e| format!("A OBS task failed: {e}"))?;

        let active = state
            .camera_manager
            .read()
            .map_err(|e| e.to_string())?
            .get_active_camera_id();
        if active != Some(cameras[2].id) {
            return Err(format!("final active camera was {active:?}, not B"));
        }
        let expected = format!("Scene {}", cameras[2].source_name);
        let recorded = scenes.lock().await.clone();
        if recorded.last().map(String::as_str) != Some(expected.as_str()) {
            return Err(format!(
                "final OBS scene was {recorded:?}, expected {expected:?}"
            ));
        }
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn obs_scene_follows_active_camera_when_saves_finish_out_of_order() {
        let (state, _tmpdir, cameras) = three_camera_state();
        let (port, scenes) = crate::services::obs_service::tests::spawn_mock_obs().await;
        obs_for(&state, port, &cameras, true).await;

        let mut failures = Vec::new();
        for round in 1..=300 {
            scenes.lock().await.clear();
            let result = run_out_of_order_round(&state, &cameras, &scenes).await;
            state.camera_manager.write().unwrap().clear_save_writer();
            if let Err(e) = result {
                failures.push(format!("round {round}: {e}"));
            }
        }
        println!(
            "obs_scene_follows_active_camera_when_saves_finish_out_of_order: 300 rounds, {} failures",
            failures.len()
        );
        for failure in &failures {
            println!("  {failure}");
        }
        assert!(failures.is_empty(), "failures: {}", failures.join("; "));
    }

    #[tokio::test]
    async fn controller_select_with_obs_toggle_off_preserves_pending_selector_scene() {
        let (state, _tmpdir, cameras) = three_camera_state();
        let (port, scenes) = crate::services::obs_service::tests::spawn_mock_obs().await;
        obs_for(&state, port, &cameras, false).await;

        let (name_a, generation_a, save_a) =
            crate::commands::camera_commands::begin_selector_camera_selection(
                &state,
                cameras[1].id,
            )
            .expect("select A");
        save_a.await.expect("save A");

        // A's OBS switch has not started when the controller selects B.
        let controller = finish_camera_select(&state, cameras[2].id, |_, _| {})
            .await
            .expect("controller select B");
        assert!(controller.is_none());
        assert_eq!(
            state.camera_manager.read().unwrap().get_active_camera_id(),
            Some(cameras[2].id)
        );
        assert!(scenes.lock().await.is_empty());

        let handle_a = crate::commands::camera_commands::spawn_obs_scene_switch(
            &state,
            cameras[1].id.to_string(),
            name_a,
            generation_a,
            crate::commands::camera_commands::ObsSwitchSource::Selector,
        );
        tokio::time::timeout(std::time::Duration::from_secs(5), handle_a)
            .await
            .expect("A switch hung")
            .expect("A task");

        assert_eq!(
            *scenes.lock().await,
            vec![format!("Scene {}", cameras[1].source_name)]
        );
        assert_eq!(state.obs_service.selection_seq_for_test(), generation_a);
    }

    #[tokio::test]
    async fn controller_camera_select_switches_obs_scene_only_when_enabled() {
        let (state, _tmpdir, cameras) = three_camera_state();
        let (port, scenes) = crate::services::obs_service::tests::spawn_mock_obs().await;

        // Active camera starts as Camera 1.
        for enabled in [false, true] {
            obs_for(&state, port, &cameras, enabled).await;
            let mut expected = Vec::new();
            for (action, idx) in [
                ("Select Camera 3", 2),
                ("Camera Next", 0),
                ("Camera Previous", 2),
            ] {
                let mut emitted = Vec::new();
                let task = execute_camera_select_action(&state, action, |id, _| {
                    emitted.push(id.to_string())
                })
                .await
                .unwrap();
                assert_eq!(
                    state.camera_manager.read().unwrap().get_active_camera_id(),
                    Some(cameras[idx].id),
                    "{action}"
                );
                assert_eq!(emitted, vec![cameras[idx].id.to_string()]);
                assert_eq!(task.is_some(), enabled, "{action}");
                if let Some(task) = task {
                    task.await.unwrap();
                    expected.push(format!("Scene {}", cameras[idx].source_name));
                }
                assert_eq!(*scenes.lock().await, expected, "{action}");
            }
        }
    }

    #[tokio::test]
    async fn controller_camera_select_succeeds_when_obs_fails() {
        let (state, _tmpdir, cameras) = three_camera_state();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                drop(sock);
            }
        });
        obs_for(&state, port, &cameras, true).await;

        for (action, idx) in [
            ("Select Camera 2", 1),
            ("Camera Next", 2),
            ("Camera Previous", 1),
        ] {
            let task = execute_camera_select_action(&state, action, |_, _| {})
                .await
                .expect("OBS failure must not fail the camera switch");
            assert_eq!(
                state.camera_manager.read().unwrap().get_active_camera_id(),
                Some(cameras[idx].id)
            );
            task.expect("scene switch spawned").await.unwrap();
        }
    }

    #[tokio::test]
    async fn camera_next_with_no_active_camera_selects_first() {
        let (state, _tmpdir, cameras) = three_camera_state();
        state.camera_manager.write().unwrap().clear_active_camera();
        assert_eq!(
            state.camera_manager.read().unwrap().get_active_camera_id(),
            None
        );

        execute_camera_select_action(&state, "Camera Next", |_, _| {})
            .await
            .unwrap();

        assert_eq!(
            state.camera_manager.read().unwrap().get_active_camera_id(),
            Some(cameras[0].id)
        );
    }

    #[tokio::test]
    async fn camera_previous_with_no_active_camera_selects_last() {
        let (state, _tmpdir, cameras) = three_camera_state();
        state.camera_manager.write().unwrap().clear_active_camera();
        assert_eq!(
            state.camera_manager.read().unwrap().get_active_camera_id(),
            None
        );

        execute_camera_select_action(&state, "Camera Previous", |_, _| {})
            .await
            .unwrap();

        assert_eq!(
            state.camera_manager.read().unwrap().get_active_camera_id(),
            Some(cameras[2].id)
        );
    }

    #[tokio::test]
    async fn camera_next_wraps_from_last_to_first() {
        let (state, _tmpdir, cameras) = three_camera_state();
        state
            .camera_manager
            .write()
            .unwrap()
            .set_active_camera(cameras[2].id)
            .unwrap();

        execute_camera_select_action(&state, "Camera Next", |_, _| {})
            .await
            .unwrap();

        assert_eq!(
            state.camera_manager.read().unwrap().get_active_camera_id(),
            Some(cameras[0].id)
        );
    }

    #[tokio::test]
    async fn overlapped_camera_next_prev_presses_move_two_steps() {
        use std::future::Future;
        use std::task::{Context, Poll, Waker};

        let (state, _tmpdir, cameras) = three_camera_state();
        state
            .camera_manager
            .write()
            .unwrap()
            .set_save_writer(|_, _| Ok(()));

        let mut total_failures = 0usize;
        for (action, expected_idx) in [("Camera Next", 2usize), ("Camera Previous", 1usize)] {
            for run in 1..=3 {
                let mut failures = 0usize;
                for round in 0..1000 {
                    state
                        .camera_manager
                        .write()
                        .unwrap()
                        .set_active_camera(cameras[0].id)
                        .unwrap();
                    let settings_guard = state.obs_service.lock_settings_for_test().await;
                    let mut a = Box::pin(execute_camera_select_action(&state, action, |_, _| {}));
                    let mut b = Box::pin(execute_camera_select_action(&state, action, |_, _| {}));
                    let mut cx = Context::from_waker(Waker::noop());
                    let pending = if round % 2 == 0 {
                        let a_pending = matches!(a.as_mut().poll(&mut cx), Poll::Pending);
                        let b_pending = matches!(b.as_mut().poll(&mut cx), Poll::Pending);
                        a_pending && b_pending
                    } else {
                        let b_pending = matches!(b.as_mut().poll(&mut cx), Poll::Pending);
                        let a_pending = matches!(a.as_mut().poll(&mut cx), Poll::Pending);
                        a_pending && b_pending
                    };
                    drop(settings_guard);
                    if !pending {
                        failures += 1;
                        continue;
                    }
                    let (ra, rb) = tokio::join!(a, b);
                    if ra.is_err() || rb.is_err() {
                        failures += 1;
                        continue;
                    }
                    let active = state.camera_manager.read().unwrap().get_active_camera_id();
                    if active != Some(cameras[expected_idx].id) {
                        failures += 1;
                    }
                }
                println!("{action} run {run}: 1000 rounds, {failures} failures");
                total_failures += failures;
            }
        }
        assert_eq!(total_failures, 0, "lost camera steps");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn parallel_camera_next_prev_presses_move_two_steps() {
        use std::sync::{Arc, Barrier};

        let (state, _tmpdir, cameras) = three_camera_state();
        state
            .camera_manager
            .write()
            .unwrap()
            .set_save_writer(|_, _| Ok(()));
        let state = Arc::new(state);
        let rounds = 300usize;
        let mut total_failures = 0usize;

        for (action, expected_idx) in [("Camera Next", 2usize), ("Camera Previous", 1usize)] {
            let handle = tokio::runtime::Handle::current();
            let action_failures = tokio::task::block_in_place(|| {
                let barrier = Barrier::new(3);
                let mut check_failures = 0usize;
                state
                    .camera_manager
                    .write()
                    .unwrap()
                    .set_active_camera(cameras[0].id)
                    .unwrap();
                let worker_failures: Vec<usize> = std::thread::scope(|scope| {
                    let mut handles = Vec::new();
                    for _ in 0..2 {
                        let state = Arc::clone(&state);
                        let handle = handle.clone();
                        let barrier = &barrier;
                        handles.push(scope.spawn(move || {
                            let mut failures = 0usize;
                            for _ in 0..rounds {
                                barrier.wait();
                                let result = handle.block_on(execute_camera_select_action(
                                    state.as_ref(),
                                    action,
                                    |_, _| {},
                                ));
                                if result.is_err() {
                                    failures += 1;
                                }
                                barrier.wait();
                            }
                            failures
                        }));
                    }
                    for _ in 0..rounds {
                        barrier.wait();
                        barrier.wait();
                        let active = state.camera_manager.read().unwrap().get_active_camera_id();
                        if active != Some(cameras[expected_idx].id) {
                            check_failures += 1;
                        }
                        state
                            .camera_manager
                            .write()
                            .unwrap()
                            .set_active_camera(cameras[0].id)
                            .unwrap();
                    }
                    handles.into_iter().map(|h| h.join().unwrap_or(1)).collect()
                });
                worker_failures.into_iter().sum::<usize>() + check_failures
            });
            println!("parallel {action}: {rounds} rounds, {action_failures} failures");
            total_failures += action_failures;
        }
        assert_eq!(
            total_failures, 0,
            "lost camera steps under parallel presses"
        );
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

    fn uvc_prop(
        id: &str,
        min: i32,
        max: i32,
        step: i32,
        value: i32,
        supports_auto: bool,
    ) -> UvcImageProp {
        UvcImageProp {
            id: id.to_string(),
            label: id.to_string(),
            min,
            max,
            step,
            default: value,
            value,
            supports_auto,
            auto: false,
            source: "camera_control".to_string(),
        }
    }

    type UvcSetCall = (String, i32, Option<bool>);

    fn run_uvc_with_caps(
        caps: UvcImageCaps,
        action: &str,
    ) -> (
        Result<Option<UvcImageProp>, AppError>,
        Vec<UvcSetCall>,
        usize,
    ) {
        let mut get_calls = 0usize;
        let mut calls: Vec<UvcSetCall> = Vec::new();
        let result = apply_uvc_image_action_with(
            "Test UVC",
            2,
            action,
            |_name, _index| {
                get_calls += 1;
                Ok(caps.clone())
            },
            |_name, _index, id, value, auto| {
                calls.push((id.to_string(), value, auto));
                let mut prop = uvc_prop(id, -100, 100, 1, value, true);
                prop.auto = auto.unwrap_or(false);
                Ok(prop)
            },
        );
        (result, calls, get_calls)
    }

    async fn run_and_record_uvc(
        state: &AppState,
        camera_id: uuid::Uuid,
        caps: UvcImageCaps,
        action: &str,
    ) -> (
        Result<Option<UvcImageProp>, AppError>,
        Vec<UvcSetCall>,
        usize,
    ) {
        let (result, calls, get_calls) = run_uvc_with_caps(caps, action);
        let updated = match &result {
            Ok(updated) => updated.clone(),
            Err(_) => None,
        };
        record_uvc_image_action(state, camera_id, updated).await;
        (result, calls, get_calls)
    }

    fn saved_uvc_prop(
        state: &AppState,
        id: &uuid::Uuid,
        prop_id: &str,
    ) -> Option<(i32, Option<bool>)> {
        let mgr = state.camera_manager.read().unwrap();
        let setting = mgr.get_camera(id)?.uvc_image.as_ref()?.get(prop_id)?;
        Some((setting.value, setting.auto))
    }

    #[test]
    fn uvc_exposure_step_moves_one_step_and_clamps_to_caps() {
        let exposure = uvc_prop("exposure", -13, 0, 2, -5, true);
        assert_eq!(uvc_exposure_step(&exposure, -5, true), -3);
        assert_eq!(uvc_exposure_step(&exposure, -5, false), -7);
        assert_eq!(uvc_exposure_step(&exposure, 0, true), 0);
        assert_eq!(uvc_exposure_step(&exposure, -13, false), -13);

        let zero_step = uvc_prop("exposure", -13, 0, 0, -5, true);
        assert_eq!(uvc_exposure_step(&zero_step, -5, true), -4);
        assert_eq!(uvc_exposure_step(&zero_step, -5, false), -6);
    }

    #[test]
    fn uvc_auto_exposure_sets_auto_on() {
        let caps = UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![uvc_prop("exposure", -13, 0, 1, -6, true)],
        };
        let (result, calls, get_calls) = run_uvc_with_caps(caps, "Auto Exposure");
        result.unwrap();
        assert_eq!(get_calls, 1);
        assert_eq!(calls, vec![("exposure".to_string(), -6, Some(true))]);
    }

    #[test]
    fn uvc_white_balance_kelvin_parses_and_sets_manual() {
        let caps = || UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![uvc_prop("white_balance", 2800, 6500, 50, 5000, true)],
        };

        let (result, calls, _) = run_uvc_with_caps(caps(), "White Balance 3200K");
        result.unwrap();
        assert_eq!(
            calls,
            vec![("white_balance".to_string(), 3200, Some(false))]
        );

        let (result, calls, _) = run_uvc_with_caps(caps(), "White Balance 9000K");
        result.unwrap();
        assert_eq!(
            calls,
            vec![("white_balance".to_string(), 6500, Some(false))]
        );

        let (result, calls, _) = run_uvc_with_caps(caps(), "White Balance 1000K");
        result.unwrap();
        assert_eq!(
            calls,
            vec![("white_balance".to_string(), 2800, Some(false))]
        );

        let (result, calls, _) = run_uvc_with_caps(caps(), "White Balance One Shot");
        result.unwrap();
        assert_eq!(calls, vec![("white_balance".to_string(), 5000, Some(true))]);

        for invalid in [
            "White Balance 3200",
            "White Balance abcK",
            "White Balance K",
        ] {
            let (result, calls, get_calls) = run_uvc_with_caps(caps(), invalid);
            assert!(result.is_ok(), "{invalid}: {result:?}");
            assert!(calls.is_empty(), "{invalid} must not set");
            assert_eq!(get_calls, 0, "{invalid} must not query the device");
        }
    }

    #[test]
    fn uvc_unsupported_prop_is_noop_ok() {
        let missing = UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![uvc_prop("brightness", 0, 255, 1, 100, false)],
        };
        for action in [
            "Auto Exposure",
            "Exposure Up",
            "Exposure Down",
            "White Balance 3200K",
            "White Balance One Shot",
        ] {
            let (result, calls, get_calls) = run_uvc_with_caps(missing.clone(), action);
            assert!(result.is_ok(), "{action}: {result:?}");
            assert_eq!(get_calls, 1);
            assert!(calls.is_empty(), "{action} must not set");
        }

        let no_auto = UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![
                uvc_prop("exposure", -13, 0, 1, -5, false),
                uvc_prop("white_balance", 2800, 6500, 50, 5000, false),
            ],
        };
        for action in ["Auto Exposure", "White Balance One Shot"] {
            let (result, calls, get_calls) = run_uvc_with_caps(no_auto.clone(), action);
            assert!(result.is_ok(), "{action}: {result:?}");
            assert_eq!(get_calls, 1);
            assert!(calls.is_empty(), "{action} must not set");
        }
    }

    #[tokio::test]
    async fn uvc_exposure_step_records_new_value_manual() {
        let (state, tmpdir, id) = state_with_active_camera();
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "exposure".to_string(), -6, Some(false))
                .unwrap();
        }
        let exposure_caps = |value| UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![uvc_prop("exposure", -13, 0, 1, value, true)],
        };

        let (result, calls, _) =
            run_and_record_uvc(&state, id, exposure_caps(-6), "Exposure Up").await;
        let updated = result.unwrap().expect("device set succeeds");
        assert_eq!(updated.id, "exposure");
        assert_eq!(updated.value, -5);
        assert!(!updated.auto);
        assert_eq!(calls, [("exposure".to_string(), -5, Some(false))]);
        assert_eq!(
            saved_uvc_prop(&state, &id, "exposure"),
            Some((-5, Some(false)))
        );

        let (result, calls, _) =
            run_and_record_uvc(&state, id, exposure_caps(-5), "Exposure Down").await;
        let updated = result.unwrap().expect("device set succeeds");
        assert_eq!(updated.value, -6);
        assert_eq!(calls, [("exposure".to_string(), -6, Some(false))]);
        assert_eq!(
            saved_uvc_prop(&state, &id, "exposure"),
            Some((-6, Some(false)))
        );

        let reloaded = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
        let stored = reloaded
            .get_camera(&id)
            .unwrap()
            .uvc_image
            .as_ref()
            .unwrap()
            .get("exposure")
            .unwrap();
        assert_eq!(stored.value, -6);
        assert_eq!(stored.auto, Some(false));
    }

    #[tokio::test]
    async fn uvc_auto_exposure_records_auto_on() {
        let (state, _tmpdir, id) = state_with_active_camera();
        let exposure_caps = UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![uvc_prop("exposure", -13, 0, 1, -6, true)],
        };
        let (result, calls, _) =
            run_and_record_uvc(&state, id, exposure_caps, "Auto Exposure").await;
        let updated = result.unwrap().expect("device set succeeds");
        assert!(updated.auto);
        assert_eq!(calls, [("exposure".to_string(), -6, Some(true))]);
        assert_eq!(
            saved_uvc_prop(&state, &id, "exposure"),
            Some((-6, Some(true)))
        );

        let white_balance_caps = UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![uvc_prop("white_balance", 2800, 6500, 50, 5000, true)],
        };
        let (result, calls, _) =
            run_and_record_uvc(&state, id, white_balance_caps, "White Balance One Shot").await;
        let updated = result.unwrap().expect("device set succeeds");
        assert!(updated.auto);
        assert_eq!(calls, [("white_balance".to_string(), 5000, Some(true))]);
        assert_eq!(
            saved_uvc_prop(&state, &id, "white_balance"),
            Some((5000, Some(true)))
        );
    }

    #[tokio::test]
    async fn uvc_white_balance_kelvin_records_manual_value() {
        let (state, _tmpdir, id) = state_with_active_camera();
        let caps = UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![uvc_prop("white_balance", 2800, 6500, 50, 5000, true)],
        };
        let (result, calls, _) = run_and_record_uvc(&state, id, caps, "White Balance 3200K").await;
        let updated = result.unwrap().expect("device set succeeds");
        assert_eq!(updated.id, "white_balance");
        assert_eq!(updated.value, 3200);
        assert!(!updated.auto);
        assert_eq!(calls, [("white_balance".to_string(), 3200, Some(false))]);
        assert_eq!(
            saved_uvc_prop(&state, &id, "white_balance"),
            Some((3200, Some(false)))
        );
    }

    #[tokio::test]
    async fn uvc_failed_set_records_nothing() {
        let (state, _tmpdir, id) = state_with_active_camera();
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "exposure".to_string(), -6, Some(false))
                .unwrap();
            mgr.record_uvc_image_prop(&id, "white_balance".to_string(), 5000, Some(false))
                .unwrap();
        }
        let assert_unchanged = || {
            assert_eq!(
                saved_uvc_prop(&state, &id, "exposure"),
                Some((-6, Some(false)))
            );
            assert_eq!(
                saved_uvc_prop(&state, &id, "white_balance"),
                Some((5000, Some(false)))
            );
        };
        let caps = || UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![
                uvc_prop("exposure", -13, 0, 1, -6, true),
                uvc_prop("white_balance", 2800, 6500, 50, 5000, true),
            ],
        };

        let mut set_calls = 0;
        let result = apply_uvc_image_action_with(
            "Test UVC",
            2,
            "Exposure Up",
            |_name, _index| Ok(caps()),
            |_name, _index, prop_id, value, auto| {
                set_calls += 1;
                assert_eq!(prop_id, "exposure");
                assert_eq!(value, -5);
                assert_eq!(auto, Some(false));
                Err(AppError::Internal("set failed".to_string()))
            },
        );
        assert!(result.is_err());
        assert_eq!(set_calls, 1);
        record_uvc_image_action(&state, id, result.ok().flatten()).await;
        assert_unchanged();

        let mut get_calls = 0;
        let result = apply_uvc_image_action_with(
            "Test UVC",
            2,
            "Exposure Up",
            |_name, _index| {
                get_calls += 1;
                Err(AppError::Internal("caps failed".to_string()))
            },
            |_name, _index, _prop_id, _value, _auto| panic!("setter must not run when caps fail"),
        );
        assert!(result.is_err());
        assert_eq!(get_calls, 1);
        record_uvc_image_action(&state, id, result.ok().flatten()).await;
        assert_unchanged();

        let missing_caps = UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![uvc_prop("brightness", 0, 255, 1, 100, false)],
        };
        let (result, calls, get_calls) =
            run_and_record_uvc(&state, id, missing_caps, "Exposure Up").await;
        assert!(result.unwrap().is_none());
        assert_eq!(get_calls, 1);
        assert!(calls.is_empty());
        assert_unchanged();

        let no_auto_caps = UvcImageCaps {
            device_name: "Test UVC".to_string(),
            props: vec![uvc_prop("exposure", -13, 0, 1, -6, false)],
        };
        let (result, calls, get_calls) =
            run_and_record_uvc(&state, id, no_auto_caps, "Auto Exposure").await;
        assert!(result.unwrap().is_none());
        assert_eq!(get_calls, 1);
        assert!(calls.is_empty());
        assert_unchanged();

        let (result, calls, get_calls) =
            run_and_record_uvc(&state, id, caps(), "Not A UVC Action").await;
        assert!(result.unwrap().is_none());
        assert_eq!(get_calls, 0);
        assert!(calls.is_empty());
        assert_unchanged();

        let result = apply_uvc_image_action_with(
            "Test UVC",
            2,
            "Exposure Up",
            |_name, _index| Ok(caps()),
            |_name, _index, prop_id, value, auto| {
                let mut prop = uvc_prop(prop_id, -13, 0, 1, value, true);
                prop.auto = auto.unwrap_or(false);
                Ok(prop)
            },
        );
        let updated = result.unwrap();
        state
            .camera_manager
            .write()
            .unwrap()
            .remove_camera(&id)
            .unwrap();
        record_uvc_image_action(&state, id, updated).await;
        assert!(state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .is_none());
    }

    #[tokio::test]
    async fn apply_action_records_after_successful_set() {
        let (state, tmpdir, id) = state_with_active_camera();
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "exposure".to_string(), -6, Some(false))
                .unwrap();
        }
        let caps = |_name: &str, _index: u32| -> ImageResult<UvcImageCaps> {
            Ok(UvcImageCaps {
                device_name: "Test UVC".to_string(),
                props: vec![
                    uvc_prop("exposure", -13, 0, 1, -6, true),
                    uvc_prop("white_balance", 2800, 6500, 50, 5000, true),
                ],
            })
        };
        let setter = |_name: &str, _index: u32, prop_id: &str, value: i32, auto: Option<bool>| {
            let mut prop = uvc_prop(prop_id, -13, 0, 1, value, true);
            prop.auto = auto.unwrap_or(false);
            Ok::<_, AppError>(prop)
        };

        apply_uvc_image_action_injected(&state, id, "Exposure Up", caps, setter)
            .await
            .unwrap();
        assert_eq!(
            saved_uvc_prop(&state, &id, "exposure"),
            Some((-5, Some(false)))
        );

        apply_uvc_image_action_injected(&state, id, "Auto Exposure", caps, setter)
            .await
            .unwrap();
        assert_eq!(
            saved_uvc_prop(&state, &id, "exposure"),
            Some((-6, Some(true)))
        );

        let reloaded = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
        let stored = reloaded
            .get_camera(&id)
            .unwrap()
            .uvc_image
            .as_ref()
            .unwrap()
            .get("exposure")
            .unwrap();
        assert_eq!(stored.value, -6);
        assert_eq!(stored.auto, Some(true));
    }

    #[tokio::test]
    async fn apply_action_failed_set_records_nothing() {
        let (state, tmpdir, id) = state_with_active_camera();
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "exposure".to_string(), -6, Some(false))
                .unwrap();
            mgr.record_uvc_image_prop(&id, "white_balance".to_string(), 5000, Some(false))
                .unwrap();
        }
        let caps = |_name: &str, _index: u32| -> ImageResult<UvcImageCaps> {
            Ok(UvcImageCaps {
                device_name: "Test UVC".to_string(),
                props: vec![
                    uvc_prop("exposure", -13, 0, 1, -6, true),
                    uvc_prop("white_balance", 2800, 6500, 50, 5000, true),
                ],
            })
        };
        let setter = |_name: &str, _index: u32, prop_id: &str, value: i32, auto: Option<bool>| {
            let mut prop = uvc_prop(prop_id, -13, 0, 1, value, true);
            prop.auto = auto.unwrap_or(false);
            Ok::<_, AppError>(prop)
        };

        apply_uvc_image_action_injected(&state, id, "White Balance 3200K", caps, setter)
            .await
            .unwrap();
        assert_eq!(
            saved_uvc_prop(&state, &id, "white_balance"),
            Some((3200, Some(false)))
        );

        let failing_setter =
            |_name: &str, _index: u32, _prop_id: &str, _value: i32, _auto: Option<bool>| {
                Err::<UvcImageProp, _>(AppError::Internal("set failed".to_string()))
            };
        let result =
            apply_uvc_image_action_injected(&state, id, "Exposure Up", caps, failing_setter).await;
        assert!(result.is_err());

        let assert_unchanged = || {
            assert_eq!(
                saved_uvc_prop(&state, &id, "exposure"),
                Some((-6, Some(false)))
            );
            assert_eq!(
                saved_uvc_prop(&state, &id, "white_balance"),
                Some((3200, Some(false)))
            );
        };
        assert_unchanged();

        let reloaded = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
        let stored = reloaded
            .get_camera(&id)
            .unwrap()
            .uvc_image
            .as_ref()
            .unwrap();
        assert_eq!(stored.get("exposure").unwrap().value, -6);
        assert_eq!(stored.get("exposure").unwrap().auto, Some(false));
        assert_eq!(stored.get("white_balance").unwrap().value, 3200);
        assert_eq!(stored.get("white_balance").unwrap().auto, Some(false));
    }

    #[tokio::test]
    async fn apply_action_records_device_readback_not_request() {
        let (state, tmpdir, id) = state_with_active_camera();
        let caps = |_name: &str, _index: u32| -> ImageResult<UvcImageCaps> {
            Ok(UvcImageCaps {
                device_name: "Test UVC".to_string(),
                props: vec![
                    uvc_prop("exposure", -13, 0, 1, -6, true),
                    uvc_prop("white_balance", 2800, 6500, 50, 5000, true),
                ],
            })
        };
        let requests: std::sync::Arc<std::sync::Mutex<Vec<UvcSetCall>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let setter =
            move |_name: &str, _index: u32, prop_id: &str, value: i32, auto: Option<bool>| {
                recorded
                    .lock()
                    .unwrap()
                    .push((prop_id.to_string(), value, auto));
                let (min, max, step, readback) = match prop_id {
                    "exposure" => (-13, 0, 1, -4),
                    "white_balance" => (2800, 6500, 50, 3250),
                    other => panic!("unexpected prop {other}"),
                };
                let mut prop = uvc_prop(prop_id, min, max, step, readback, true);
                prop.auto = auto.unwrap_or(false);
                Ok::<_, AppError>(prop)
            };

        apply_uvc_image_action_injected(&state, id, "Exposure Up", caps, setter.clone())
            .await
            .unwrap();
        assert_eq!(
            *requests.lock().unwrap(),
            vec![("exposure".to_string(), -5, Some(false))]
        );
        assert_eq!(
            saved_uvc_prop(&state, &id, "exposure"),
            Some((-4, Some(false)))
        );

        apply_uvc_image_action_injected(&state, id, "White Balance 3200K", caps, setter)
            .await
            .unwrap();
        assert_eq!(
            *requests.lock().unwrap(),
            vec![
                ("exposure".to_string(), -5, Some(false)),
                ("white_balance".to_string(), 3200, Some(false)),
            ]
        );
        assert_eq!(
            saved_uvc_prop(&state, &id, "white_balance"),
            Some((3250, Some(false)))
        );

        let reloaded = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
        let stored = reloaded
            .get_camera(&id)
            .unwrap()
            .uvc_image
            .as_ref()
            .unwrap();
        assert_eq!(stored.get("exposure").unwrap().value, -4);
        assert_eq!(stored.get("exposure").unwrap().auto, Some(false));
        assert_eq!(stored.get("white_balance").unwrap().value, 3250);
        assert_eq!(stored.get("white_balance").unwrap().auto, Some(false));
    }

    #[tokio::test]
    async fn apply_action_records_device_auto_readback() {
        let (state, tmpdir, id) = state_with_active_camera();
        let caps = |_name: &str, _index: u32| -> ImageResult<UvcImageCaps> {
            Ok(UvcImageCaps {
                device_name: "Test UVC".to_string(),
                props: vec![
                    uvc_prop("exposure", -13, 0, 1, -6, true),
                    uvc_prop("white_balance", 2800, 6500, 50, 5000, true),
                ],
            })
        };
        let setter = |_name: &str, _index: u32, prop_id: &str, value: i32, _auto: Option<bool>| {
            let (min, max, step, readback_auto) = match prop_id {
                "exposure" => (-13, 0, 1, false),
                "white_balance" => (2800, 6500, 50, true),
                other => panic!("unexpected prop {other}"),
            };
            let mut prop = uvc_prop(prop_id, min, max, step, value, true);
            prop.auto = readback_auto;
            Ok::<_, AppError>(prop)
        };

        apply_uvc_image_action_injected(&state, id, "Auto Exposure", caps, setter)
            .await
            .unwrap();
        assert_eq!(
            saved_uvc_prop(&state, &id, "exposure"),
            Some((-6, Some(false)))
        );

        apply_uvc_image_action_injected(&state, id, "White Balance 3200K", caps, setter)
            .await
            .unwrap();
        assert_eq!(
            saved_uvc_prop(&state, &id, "white_balance"),
            Some((3200, Some(true)))
        );

        let reloaded = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
        let stored = reloaded
            .get_camera(&id)
            .unwrap()
            .uvc_image
            .as_ref()
            .unwrap();
        assert_eq!(stored.get("exposure").unwrap().auto, Some(false));
        assert_eq!(stored.get("white_balance").unwrap().value, 3200);
        assert_eq!(stored.get("white_balance").unwrap().auto, Some(true));
    }

    fn register_fake_transport(
        state: &AppState,
        protocol: CameraProtocol,
        live: &Live,
        recalls: &Recalls,
    ) {
        let (live, recalls) = (live.clone(), recalls.clone());
        state.transport_registry.write().unwrap().register(
            protocol,
            std::sync::Arc::new(move |_s| {
                let (live, recalls) = (live.clone(), recalls.clone());
                Box::pin(async move {
                    Ok(Box::new(RecallRecorder { live, recalls }) as Box<dyn CameraTransport>)
                })
            }),
        );
    }

    #[tokio::test]
    async fn visca_exposure_action_stays_noop() {
        let live: Live = Default::default();
        let recalls: Recalls = Default::default();
        for protocol in [CameraProtocol::ViscaUdp, CameraProtocol::ViscaSerial] {
            let (state, _tmpdir, id) = state_with_active_camera();
            {
                let mut mgr = state.camera_manager.write().unwrap();
                let mut cam = mgr.get_camera(&id).cloned().unwrap();
                cam.control.protocol = protocol.clone();
                mgr.update_camera(cam).unwrap();
            }
            register_fake_transport(&state, protocol.clone(), &live, &recalls);

            for action in [
                "Auto Exposure",
                "Exposure Up",
                "Exposure Down",
                "White Balance 3200K",
                "White Balance One Shot",
            ] {
                let result = dispatch_camera_control_action(&state, action).await;
                assert!(result.is_ok(), "{protocol:?} {action} failed: {result:?}");
            }
        }
        assert!(recalls.lock().unwrap().is_empty());
    }

    #[cfg(not(windows))]
    #[tokio::test]
    async fn uvc_image_action_reaches_device_path_on_non_windows() {
        let (state, _tmpdir, id) = state_with_active_camera();
        {
            let mut mgr = state.camera_manager.write().unwrap();
            let mut cam = mgr.get_camera(&id).cloned().unwrap();
            cam.control.protocol = CameraProtocol::Uvc;
            cam.uvc.device_name = "Test UVC".to_string();
            cam.uvc.device_index = 2;
            mgr.update_camera(cam).unwrap();
        }
        let live: Live = Default::default();
        let recalls: Recalls = Default::default();
        register_fake_transport(&state, CameraProtocol::Uvc, &live, &recalls);

        let err = dispatch_camera_control_action(&state, "Exposure Up")
            .await
            .expect_err("non-windows UVC image controls must fail");
        assert!(
            err.to_string()
                .contains("UVC image controls are only supported on Windows"),
            "unexpected error: {err}"
        );
    }
    #[tokio::test]
    async fn record_uvc_image_prop_persists_without_blocking_worker() {
        use std::sync::{Arc, Mutex};

        let (state, tmpdir, id) = state_with_active_camera();
        let path = tmpdir.path().join("CameraSources.json");
        let before = std::fs::read(&path).unwrap();
        let snapshot = state
            .camera_manager
            .write()
            .unwrap()
            .record_uvc_image_prop(&id, "exposure".into(), -3, Some(false))
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        drop(snapshot);

        let worker = std::thread::current().id();
        let observations = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&observations);
        let manager = Arc::downgrade(&state.camera_manager);
        state
            .camera_manager
            .write()
            .unwrap()
            .set_save_writer(move |path, content| {
                let manager = manager.upgrade().unwrap();
                let free = manager.try_write().is_ok();
                seen.lock()
                    .unwrap()
                    .push((std::thread::current().id() != worker, free));
                crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
            });

        record_uvc_image_action(&state, id, Some(uvc_prop("exposure", -13, 0, 1, -5, true))).await;

        assert_eq!(*observations.lock().unwrap(), [(true, true)]);
        let loaded = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
        assert_eq!(
            loaded.get_camera(&id).unwrap().uvc_image.as_ref().unwrap()["exposure"].value,
            -5
        );
    }
    struct SessionTestDevice {
        state: std::sync::Arc<AppState>,
        id: uuid::Uuid,
        events: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        value: std::sync::Arc<std::sync::Mutex<i32>>,
    }

    impl crate::transports::uvc_image::BatchDevice for SessionTestDevice {
        fn set(&mut self, prop: &str, value: i32, auto: Option<bool>) -> ImageResult<UvcImageProp> {
            check_session_locks(&self.state, self.id, &self.events, "set");
            *self.value.lock().unwrap() = value;
            let mut result = uvc_prop(prop, -13, 0, 1, value, true);
            result.auto = auto.unwrap_or(false);
            Ok(result)
        }
    }

    impl crate::transports::uvc_image::ImageSessionDevice for SessionTestDevice {
        fn caps(&mut self) -> ImageResult<UvcImageCaps> {
            check_session_locks(&self.state, self.id, &self.events, "caps");
            let value = *self.value.lock().unwrap();
            Ok(UvcImageCaps {
                device_name: "Button session".into(),
                props: vec![uvc_prop("exposure", -13, 0, 1, value, true)],
            })
        }
    }

    fn check_session_locks(
        state: &AppState,
        id: uuid::Uuid,
        events: &std::sync::Mutex<Vec<String>>,
        event: &str,
    ) {
        let lock = crate::transports::uvc_image::image_op_lock(id);
        let held = lock.try_lock().is_err();
        let free = state.camera_manager.try_write().is_ok();
        events
            .lock()
            .unwrap()
            .push(format!("{event}:{held}:{free}"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn button_press_opens_device_once() {
        use std::sync::{Arc, Mutex};
        let (state, dir, id) = state_with_active_camera();
        let state = Arc::new(state);
        let events = Arc::new(Mutex::new(Vec::new()));
        let value = Arc::new(Mutex::new(-6));
        {
            let state2 = Arc::downgrade(&state);
            let events = Arc::clone(&events);
            state
                .camera_manager
                .write()
                .unwrap()
                .set_save_writer(move |path, content| {
                    let state = state2.upgrade().unwrap();
                    check_session_locks(&state, id, &events, "save");
                    crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
                });
        }
        let (s, e, v) = (Arc::clone(&state), Arc::clone(&events), Arc::clone(&value));
        apply_uvc_image_action_session(&state, id, "Exposure Up", move |_, _| {
            e.lock().unwrap().push("open".into());
            Ok(SessionTestDevice {
                state: Arc::clone(&s),
                id,
                events: Arc::clone(&e),
                value: Arc::clone(&v),
            })
        })
        .await
        .unwrap();
        assert_eq!(
            *events.lock().unwrap(),
            ["open", "caps:true:true", "set:true:true", "save:true:true"]
        );
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            loaded.get_camera(&id).unwrap().uvc_image.as_ref().unwrap()["exposure"].value,
            -5
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn button_set_during_restore_not_overwritten() {
        use std::sync::{mpsc, Arc, Mutex};
        use std::time::Duration;
        let (state, dir, id) = state_with_active_camera();
        let state = Arc::new(state);
        let events = Arc::new(Mutex::new(Vec::new()));
        let value = Arc::new(Mutex::new(-6));

        {
            let mut mgr = state.camera_manager.write().unwrap();
            let mut cam = mgr.get_camera(&id).unwrap().clone();
            cam.video.protocol = "Uvc".into();
            cam.uvc.device_name = format!("restore-{id}");
            mgr.update_camera(cam).unwrap();
            mgr.mark_control_connected(&id);
        }
        let snapshot = state
            .camera_manager
            .write()
            .unwrap()
            .record_uvc_image_prop(&id, "exposure".into(), -8, Some(false))
            .unwrap();
        snapshot.save();

        let (locked_tx, locked_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (e, v) = (Arc::clone(&events), Arc::clone(&value));
        let restore_state = Arc::clone(&state);
        let restore = tokio::spawn(async move {
            crate::commands::uvc_image_commands::apply_saved_uvc_image_with(
                &restore_state,
                id,
                move |_, _, prop, restored, _| {
                    assert_eq!(prop, "exposure");
                    locked_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                    *v.lock().unwrap() = restored;
                    e.lock().unwrap().push("restore".into());
                    Ok(())
                },
            )
            .await;
        });
        locked_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        // Move the camera to another device gate so only the per-camera image-op lock
        // can keep the button from interleaving with this restore.
        {
            let mut mgr = state.camera_manager.write().unwrap();
            let mut cam = mgr.get_camera(&id).unwrap().clone();
            cam.uvc.device_name = format!("button-{id}");
            mgr.update_camera(cam).unwrap();
        }

        let (s, e, v) = (Arc::clone(&state), Arc::clone(&events), Arc::clone(&value));
        let button_state = Arc::clone(&state);
        let button = tokio::spawn(async move {
            apply_uvc_image_action_session(&button_state, id, "Exposure Up", move |_, _| {
                Ok(SessionTestDevice {
                    state: Arc::clone(&s),
                    id,
                    events: Arc::clone(&e),
                    value: Arc::clone(&v),
                })
            })
            .await
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let during = events.lock().unwrap().clone();
        release_tx.send(()).unwrap();
        restore.await.unwrap();
        button.await.unwrap().unwrap();

        assert!(during.is_empty());
        assert_eq!(
            *events.lock().unwrap(),
            ["restore", "caps:true:true", "set:true:true"]
        );
        assert_eq!(*value.lock().unwrap(), -7);
        assert_eq!(
            saved_uvc_prop(&state, &id, "exposure"),
            Some((-7, Some(false)))
        );
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            loaded.get_camera(&id).unwrap().uvc_image.as_ref().unwrap()["exposure"].value,
            -7
        );
    }
}
