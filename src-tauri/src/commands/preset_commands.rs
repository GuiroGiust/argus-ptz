use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

use crate::models::{AppError, AppErrorDto, CameraPreset};
use crate::models::PtzPose;
use crate::services::preset_math::apply_preset_offset as offset_coords;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

fn to_dto(e: AppError) -> AppErrorDto {
    e.to_dto()
}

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
        .map_err(|_| AppError::Internal(format!("Invalid UUID: {camera_id}")).to_dto())?;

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
        .map_err(|_| AppError::Internal(format!("Invalid UUID: {camera_id}")).to_dto())?;

    let pose = new_center_pose(&state, &uuid).await.ok_or_else(|| {
        AppError::Internal(
            "No tracked position yet — move the camera first, then set New Center".into(),
        )
        .to_dto()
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
        .map_err(|_| AppError::Internal(format!("Invalid UUID: {camera_id}")).to_dto())?;
    write_preset_offset(&app, &state, uuid, camera_id, (0.0, 0.0, 0.0)).await
}

/// Set the camera's preset offset (clamped to [-1, 1]) and rebase every stored preset from
/// the old offset to the new one so each recalls to the same physical spot (New Center,
/// Reset, manual offset). Persists via update_camera and returns the saved camera.
pub(crate) fn set_offset_rebasing_presets(
    mgr: &mut crate::services::camera_manager::CameraManager,
    uuid: &Uuid,
    camera_id: &str,
    offset: (f64, f64, f64),
) -> Result<crate::models::CameraSource, AppError> {
    let mut camera = mgr
        .get_camera(uuid)
        .cloned()
        .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()))?;

    let old = camera.preset_offset;
    let new = (
        offset.0.clamp(-1.0, 1.0),
        offset.1.clamp(-1.0, 1.0),
        offset.2.clamp(-1.0, 1.0),
    );

    for preset in camera.presets.iter_mut() {
        let ((p, t, z), clamped) = crate::services::preset_math::rebase_preset(
            preset.pan,
            preset.tilt,
            preset.zoom,
            old,
            new,
        );
        preset.pan = p;
        preset.tilt = t;
        preset.zoom = z;
        if clamped {
            tracing::warn!(
                camera = %camera_id,
                preset = preset.number,
                "preset rebase: recall target was out of range; clamped to [-1, 1]"
            );
        }
    }

    camera.preset_offset = new;
    mgr.update_camera(camera.clone())?;
    Ok(camera)
}

/// Persist offset and rebase every stored preset from the old offset to the new one.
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
            .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;
        set_offset_rebasing_presets(&mut mgr, &uuid, &camera_id, offset).map_err(to_dto)?
    };

    let _ = app.emit(crate::events::CAMERA_UPDATED, &camera);
    Ok(())
}

/// Recall a preset with offset applied (used by UI and patrol).
pub async fn recall_preset_with_offset(
    state: &State<'_, AppState>,
    camera_id: &str,
    preset_number: u32,
) -> CmdResult<()> {
    let uuid = Uuid::parse_str(camera_id)
        .map_err(|_| AppError::Internal(format!("Invalid UUID: {camera_id}")).to_dto())?;

    let (preset, offset, control, name) = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;
        let camera = mgr
            .get_camera(&uuid)
            .cloned()
            .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()).to_dto())?;
        let preset = camera
            .presets
            .iter()
            .find(|p| p.number == preset_number)
            .cloned()
            .ok_or_else(|| {
                AppError::Internal(format!(
                    "Preset {preset_number} not found for camera {}",
                    camera.source_name
                ))
                .to_dto()
            })?;
        let control = camera.control.clone().with_uvc_identity(&camera.uvc);
        (
            preset,
            camera.preset_offset,
            control,
            camera.source_name,
        )
    };

    let (pan, tilt, zoom) = offset_coords(preset.pan, preset.tilt, preset.zoom, offset);

    // OSC-SLOT-OFFSET: an OBSBOT hw slot (focus 1..8) would skip the New Center offset.
    let focus = if matches!(control.protocol, crate::models::CameraProtocol::ObsbotOsc) {
        crate::transports::obsbot_osc::recall_focus(preset.focus, offset)
    } else {
        preset.focus
    };

    let factory = {
        let registry = state
            .transport_registry
            .read()
            .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;
        registry
            .get_factory(&control.protocol)
            .ok_or_else(|| AppError::ProtocolNotSupported(control.protocol.clone()).to_dto())?
    };

    let transport = factory(control)
        .await
        .map_err(|e| AppError::TransportError {
            camera: name.clone(),
            message: e.to_string(),
        }
        .to_dto())?;

    state.seed_transport_pose(&uuid, transport.as_ref());

    transport
        .recall_preset(pan, tilt, zoom, focus)
        .await
        .map_err(|e| AppError::TransportError {
            camera: name,
            message: e.to_string(),
        }
        .to_dto())?;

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
        .map_err(|e| AppError::Internal(e.to_string()).to_dto())?
        .get_camera(uuid)
        .map(|c| c.preset_offset)
        .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()).to_dto())?;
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
    mut preset: CameraPreset,
) -> CmdResult<CameraPreset> {
    let uuid = Uuid::parse_str(&camera_id)
        .map_err(|_| AppError::Internal(format!("Invalid UUID: {camera_id}")).to_dto())?;

    if preset.id.is_nil() {
        preset.id = Uuid::new_v4();
    }
    if preset.name.trim().is_empty() {
        preset.name = format!("Preset {}", preset.number);
    }

    let live = crate::commands::camera_commands::capture_live_pose(&state, &uuid).await;
    if let Some(pose) = live.or_else(|| state.get_last_pose(&uuid)) {
        (preset.pan, preset.tilt, preset.zoom) =
            stored_from_pose(&state, &uuid, &camera_id, pose)?;
    }

    let mut mgr = state
        .camera_manager
        .write()
        .map_err(|e| AppError::Internal(e.to_string()).to_dto())?;

    let mut camera = mgr
        .get_camera(&uuid)
        .cloned()
        .ok_or_else(|| AppError::CameraNotFound(camera_id.clone()).to_dto())?;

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

    mgr.update_camera(camera.clone()).map_err(to_dto)?;
    drop(mgr);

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CameraSource;
    use crate::services::camera_manager::CameraManager;
    use crate::services::preset_math::{apply_preset_offset, preset_from_pose};

    const EPS: f64 = 1e-9;

    fn close(a: (f64, f64, f64), b: (f64, f64, f64)) -> bool {
        (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() < EPS && (a.2 - b.2).abs() < EPS
    }

    #[test]
    fn new_center_and_reset_rebase_stored_presets() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());

        let q = (0.5, -0.2, 0.3);
        let old = (0.1, 0.05, 0.0);
        let (sp, st, sz) = preset_from_pose(q.0, q.1, q.2, old);
        let camera = CameraSource {
            id: Uuid::new_v4(),
            source_name: "Test Camera".into(),
            preset_offset: old,
            presets: vec![CameraPreset {
                id: Uuid::new_v4(),
                number: 1,
                name: "Preset 1".into(),
                pan: sp,
                tilt: st,
                zoom: sz,
                focus: 0.0,
            }],
            ..Default::default()
        };
        let uuid = camera.id;
        mgr.add_camera(camera).unwrap();

        set_offset_rebasing_presets(&mut mgr, &uuid, "test", (-0.3, 0.2, 0.1)).unwrap();
        {
            let cam = mgr.get_camera(&uuid).unwrap();
            let stored = (cam.presets[0].pan, cam.presets[0].tilt, cam.presets[0].zoom);
            assert!(close(
                apply_preset_offset(stored.0, stored.1, stored.2, cam.preset_offset),
                q
            ));
        }

        set_offset_rebasing_presets(&mut mgr, &uuid, "test", (0.0, 0.0, 0.0)).unwrap();
        {
            let cam = mgr.get_camera(&uuid).unwrap();
            let stored = (cam.presets[0].pan, cam.presets[0].tilt, cam.presets[0].zoom);
            assert!(close(
                apply_preset_offset(stored.0, stored.1, stored.2, cam.preset_offset),
                q
            ));
            assert_eq!(cam.preset_offset, (0.0, 0.0, 0.0));
        }

        let before = {
            let p = &mgr.get_camera(&uuid).unwrap().presets[0];
            (p.pan, p.tilt, p.zoom)
        };
        set_offset_rebasing_presets(&mut mgr, &uuid, "test", (0.0, 0.0, 0.0)).unwrap();
        let after = {
            let p = &mgr.get_camera(&uuid).unwrap().presets[0];
            (p.pan, p.tilt, p.zoom)
        };
        assert_eq!(before, after);
    }
}
