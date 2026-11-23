use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

use crate::models::PtzPose;
use crate::models::{AppError, AppErrorDto, CameraPreset};
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

/// Set pan/tilt/zoom calibration offset for a camera (stored on CameraSource).
#[tauri::command]
pub async fn apply_preset_offset(
    app: AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
    pan: f64,
    tilt: f64,
    zoom: f64,
) -> CmdResult<()> {
    let uuid = Uuid::parse_str(&camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;

    write_preset_offset(&app, &state, uuid, camera_id, (pan, tilt, zoom)).await
}

/// Capture current pose (live readback, else tracked) as the calibration offset ("New Center").
/// On recall: `target = stored_preset + offset` (clamped).
#[tauri::command]
pub async fn set_preset_offset_from_current(
    app: AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
) -> CmdResult<(f64, f64, f64)> {
    let uuid = Uuid::parse_str(&camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;

    let pose = new_center_pose(&state, &uuid).await.ok_or_else(|| {
        AppErrorDto::from(AppError::Internal(
            "No tracked position yet — move the camera first, then set New Center".into(),
        ))
    })?;

    let offset = (
        pose.pan.clamp(-1.0, 1.0),
        pose.tilt.clamp(-1.0, 1.0),
        pose.zoom.clamp(-1.0, 1.0),
    );
    write_preset_offset(&app, &state, uuid, camera_id, offset).await?;
    tracing::info!(
        pan = offset.0,
        tilt = offset.1,
        zoom = offset.2,
        "preset offset set from current pose (New Center)"
    );
    Ok(offset)
}

/// Pose New Center captures: hardware readback first (UVC joystick motion never updates
/// the tracked pose, so it is stale), tracked pose only when readback is unavailable.
pub(crate) async fn new_center_pose(state: &AppState, uuid: &Uuid) -> Option<PtzPose> {
    let live = crate::commands::camera_commands::capture_live_pose(state, uuid).await;
    live.or_else(|| state.get_last_pose(uuid))
}

/// Clear calibration offset to (0, 0, 0).
#[tauri::command]
pub async fn clear_preset_offset(
    app: AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
) -> CmdResult<()> {
    let uuid = Uuid::parse_str(&camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;
    write_preset_offset(&app, &state, uuid, camera_id, (0.0, 0.0, 0.0)).await
}

/// Set the camera's preset offset (clamped to [-1, 1]); New Center / Reset / manual offset.
/// PRESET-CENTER-MODEL: stored presets are relative to the center and are NOT rewritten,
/// so every preset moves with the center. Persists via update_camera; returns the camera.
pub(crate) fn set_offset_only(
    mgr: &mut crate::services::CameraManager,
    uuid: &Uuid,
    camera_id: &str,
    offset: (f64, f64, f64),
) -> Result<crate::models::CameraSource, AppError> {
    let mut camera = mgr
        .get_camera(uuid)
        .cloned()
        .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()))?;
    camera.preset_offset = (
        offset.0.clamp(-1.0, 1.0),
        offset.1.clamp(-1.0, 1.0),
        offset.2.clamp(-1.0, 1.0),
    );
    mgr.update_camera(camera.clone())?;
    Ok(camera)
}

/// Persist the offset only (presets untouched) and emit one CAMERA_UPDATED.
/// **Must not** create transports or send PTZ (config, not motion).
async fn write_preset_offset(
    app: &AppHandle,
    state: &State<'_, AppState>,
    uuid: Uuid,
    camera_id: String,
    offset: (f64, f64, f64),
) -> CmdResult<()> {
    let camera = {
        let mut mgr = state
            .camera_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        set_offset_only(&mut mgr, &uuid, &camera_id, offset).map_err(AppErrorDto::from)?
    };

    let _ = app.emit(crate::events::CAMERA_UPDATED, &camera);
    Ok(())
}

/// Recall a preset with offset applied (used by UI and patrol).
pub async fn recall_preset_with_offset(
    state: &AppState,
    camera_id: &str,
    preset_number: u32,
) -> CmdResult<()> {
    let uuid = Uuid::parse_str(camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;

    let (preset, offset, control, name) = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        let camera = mgr
            .get_camera(&uuid)
            .cloned()
            .ok_or_else(|| AppErrorDto::from(AppError::CameraNotFound(camera_id.to_string())))?;
        let preset = camera
            .presets
            .iter()
            .find(|p| p.number == preset_number)
            .cloned()
            .ok_or_else(|| {
                AppErrorDto::from(AppError::Internal(format!(
                    "Preset {preset_number} not found for camera {}",
                    camera.source_name
                )))
            })?;
        let control = camera.control.clone().with_uvc_identity(&camera.uvc);
        (preset, camera.preset_offset, control, camera.source_name)
    };

    // Same rule as controller Preset Load N and patrol (PRESET-CONTROLLER-VS-UI).
    let (pan, tilt, zoom, focus) = crate::services::preset_math::recall_command(
        (preset.pan, preset.tilt, preset.zoom),
        preset.focus,
        offset,
        matches!(control.protocol, crate::models::CameraProtocol::ObsbotOsc),
    );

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

    state.seed_transport_pose(&uuid, transport.as_ref());

    transport
        .recall_preset(pan, tilt, zoom, focus)
        .await
        .map_err(|e| {
            AppErrorDto::from(AppError::TransportError {
                camera: name,
                message: e.to_string(),
            })
        })?;

    // Absolute recall is the new software truth for this camera.
    // Prefer transport report; fall back to commanded absolute (with offset applied).
    let pose = if let Some((p, t, z)) = transport.current_pose() {
        PtzPose {
            pan: p,
            tilt: t,
            zoom: z,
        }
    } else {
        PtzPose { pan, tilt, zoom }
    };
    // Explicit seed after set so any delayed reads see the post-recall pose.
    transport.seed_pose(pose.pan, pose.tilt, pose.zoom);
    state.set_last_pose(uuid, pose);
    tracing::debug!(
        camera = %camera_id,
        pan = pose.pan,
        tilt = pose.tilt,
        zoom = pose.zoom,
        "preset recall: last_ptz_pose updated for OBSBOT continuity"
    );

    Ok(())
}

/// Live absolute pose → stored preset coords in the camera's New Center frame
/// (B-032: recall adds the offset back, so storing the raw pose counted it twice).
pub(crate) fn stored_from_pose(
    state: &AppState,
    uuid: &Uuid,
    camera_id: &str,
    pose: PtzPose,
) -> CmdResult<(f64, f64, f64)> {
    let offset = state
        .camera_manager
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?
        .get_camera(uuid)
        .map(|c| c.preset_offset)
        .ok_or_else(|| AppErrorDto::from(AppError::CameraNotFound(camera_id.to_string())))?;
    Ok(crate::services::preset_math::preset_from_pose(
        pose.pan, pose.tilt, pose.zoom, offset,
    ))
}

/// Save preset ensuring a non-nil id and auto-assign next number when number == 0 and empty list slot.
#[tauri::command]
pub async fn save_preset_v2(
    app: AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
    preset: CameraPreset,
) -> CmdResult<CameraPreset> {
    let (camera, preset) = save_preset_core(&state, &camera_id, preset).await?;
    let _ = app.emit(crate::events::CAMERA_UPDATED, &camera);
    let _ = app.emit(
        "preset-saved",
        &serde_json::json!({
            "camera_id": camera_id,
            "preset_number": preset.number,
        }),
    );
    Ok(preset)
}

/// UI save without the event emits (testable without an AppHandle). Stores the live pose
/// relative to the current center, like the controller's Preset Save N.
pub(crate) async fn save_preset_core(
    state: &AppState,
    camera_id: &str,
    mut preset: CameraPreset,
) -> CmdResult<(crate::models::CameraSource, CameraPreset)> {
    let uuid = Uuid::parse_str(camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;

    if preset.id.is_nil() {
        preset.id = Uuid::new_v4();
    }
    if preset.name.trim().is_empty() {
        preset.name = format!("Preset {}", preset.number);
    }

    let live = crate::commands::camera_commands::capture_live_pose(state, &uuid).await;
    if let Some(pose) = live.or_else(|| state.get_last_pose(&uuid)) {
        (preset.pan, preset.tilt, preset.zoom) = stored_from_pose(state, &uuid, camera_id, pose)?;
    }

    let mut mgr = state
        .camera_manager
        .write()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;

    let mut camera = mgr
        .get_camera(&uuid)
        .cloned()
        .ok_or_else(|| AppErrorDto::from(AppError::CameraNotFound(camera_id.to_string())))?;

    // Auto-number: if number is 0, assign next free positive integer.
    if preset.number == 0 {
        let max = camera.presets.iter().map(|p| p.number).max().unwrap_or(0);
        preset.number = max + 1;
        if preset.name.starts_with("Preset ") {
            preset.name = format!("Preset {}", preset.number);
        }
    }

    if let Some(existing) = camera
        .presets
        .iter_mut()
        .find(|p| p.number == preset.number)
    {
        *existing = preset.clone();
    } else {
        camera.presets.push(preset.clone());
        camera.presets.sort_by_key(|p| p.number);
    }

    mgr.update_camera(camera.clone())
        .map_err(AppErrorDto::from)?;
    Ok((camera, preset))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CameraSource;
    use crate::services::preset_math::{apply_preset_offset, preset_from_pose};
    use crate::services::CameraManager;

    const EPS: f64 = 1e-9;

    fn close(a: (f64, f64, f64), b: (f64, f64, f64)) -> bool {
        (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() < EPS && (a.2 - b.2).abs() < EPS
    }

    /// PRESET-CENTER-MODEL: save P at C1 -> New Center to C2 -> recall target == P_rel + C2;
    /// Reset -> target == P_rel. Stored presets are never rewritten by an offset change.
    #[test]
    fn new_center_and_reset_move_presets_with_center() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());

        let q = (0.2, -0.2, 0.3);
        let c1 = (0.1, 0.05, 0.0);
        let rel = preset_from_pose(q.0, q.1, q.2, c1);
        let camera = CameraSource {
            id: Uuid::new_v4(),
            source_name: "Test Camera".into(),
            preset_offset: c1,
            presets: vec![CameraPreset {
                id: Uuid::new_v4(),
                number: 1,
                name: "Preset 1".into(),
                pan: rel.0,
                tilt: rel.1,
                zoom: rel.2,
                focus: 0.0,
            }],
            ..Default::default()
        };
        let uuid = camera.id;
        mgr.add_camera(camera).unwrap();
        let target = |mgr: &CameraManager| {
            let cam = mgr.get_camera(&uuid).unwrap();
            let p = &cam.presets[0];
            assert!(
                close((p.pan, p.tilt, p.zoom), rel),
                "stored preset rewritten"
            );
            apply_preset_offset(p.pan, p.tilt, p.zoom, cam.preset_offset)
        };

        let c2 = (-0.3, 0.2, 0.1);
        set_offset_only(&mut mgr, &uuid, "test", c2).unwrap();
        assert!(close(
            target(&mgr),
            (rel.0 + c2.0, rel.1 + c2.1, rel.2 + c2.2)
        ));

        set_offset_only(&mut mgr, &uuid, "test", (0.0, 0.0, 0.0)).unwrap();
        assert_eq!(
            mgr.get_camera(&uuid).unwrap().preset_offset,
            (0.0, 0.0, 0.0)
        );
        assert!(close(target(&mgr), rel));
    }
}
