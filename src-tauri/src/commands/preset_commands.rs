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
/// Link loss and reconnect clear that tracked pose, so a miss after unplug does not
/// reuse pre-loss coordinates. A session that never dropped still falls back to it
/// (no inquiry, or a transient miss on a live link).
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
fn offset_camera(
    mgr: &crate::services::CameraManager,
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
    Ok(camera)
}

#[cfg(test)]
pub(crate) fn set_offset_only(
    mgr: &mut crate::services::CameraManager,
    uuid: &Uuid,
    camera_id: &str,
    offset: (f64, f64, f64),
) -> Result<crate::models::CameraSource, AppError> {
    let camera = offset_camera(mgr, uuid, camera_id, offset)?;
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
    let (camera, snapshot) = {
        let mut mgr = state
            .camera_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        let camera = offset_camera(&mgr, &uuid, &camera_id, offset).map_err(AppErrorDto::from)?;
        let snapshot = mgr
            .update_camera_deferred(camera.clone())
            .map_err(AppErrorDto::from)?;
        (camera, snapshot)
    };
    let report = snapshot.save_blocking().await?;

    crate::commands::camera_commands::emit_camera_mutation(
        app,
        crate::events::CAMERA_UPDATED,
        &camera,
        &report,
    );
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
    let (camera, preset, report) = save_preset_core(&state, &camera_id, preset).await?;
    crate::commands::camera_commands::emit_camera_mutation(
        &app,
        crate::events::CAMERA_UPDATED,
        &camera,
        &report,
    );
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
/// A nil id is minted only for a new slot; an overwrite with a nil id keeps the stored id.
pub(crate) async fn save_preset_core(
    state: &AppState,
    camera_id: &str,
    mut preset: CameraPreset,
) -> CmdResult<(
    crate::models::CameraSource,
    CameraPreset,
    crate::services::PersistReport,
)> {
    let uuid = Uuid::parse_str(camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;

    if preset.name.trim().is_empty() {
        preset.name = format!("Preset {}", preset.number);
    }

    let live = crate::commands::camera_commands::capture_live_pose(state, &uuid).await;
    if let Some(pose) = live.or_else(|| state.get_last_pose(&uuid)) {
        (preset.pan, preset.tilt, preset.zoom) = stored_from_pose(state, &uuid, camera_id, pose)?;
    }

    let (camera, preset, snapshot) = {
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
            // Nil id on overwrite keeps the stored id. A non-nil client id replaces it.
            if preset.id.is_nil() {
                preset.id = existing.id;
            }
            *existing = preset.clone();
        } else {
            if preset.id.is_nil() {
                preset.id = Uuid::new_v4();
            }
            camera.presets.push(preset.clone());
            camera.presets.sort_by_key(|p| p.number);
        }

        let snapshot = mgr
            .update_camera_deferred(camera.clone())
            .map_err(AppErrorDto::from)?;
        Ok::<_, AppErrorDto>((camera, preset, snapshot))
    }?;
    let report = snapshot.save_blocking().await?;
    Ok((camera, preset, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CameraSource, ControlConnectionSettings, PtzPose};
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

    /// Default control protocol has no transport factory, so `capture_live_pose` is
    /// `None` and `save_preset_core` stores `set_last_pose`.
    fn state_with_camera(
        presets: Vec<CameraPreset>,
        offset: (f64, f64, f64),
    ) -> (AppState, tempfile::TempDir, Uuid) {
        let state = AppState::default();
        let tmpdir = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        let camera = CameraSource {
            id,
            source_name: "Camera 1".into(),
            control: ControlConnectionSettings::default(),
            presets,
            preset_offset: offset,
            ..Default::default()
        };
        {
            let mut mgr = state.camera_manager.write().unwrap();
            *mgr = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
            mgr.add_camera(camera).unwrap();
        }
        (state, tmpdir, id)
    }

    fn pose(pan: f64, tilt: f64, zoom: f64) -> PtzPose {
        PtzPose { pan, tilt, zoom }
    }

    fn preset_at(number: u32, name: &str) -> CameraPreset {
        CameraPreset {
            id: Uuid::new_v4(),
            number,
            name: name.into(),
            pan: 0.0,
            tilt: 0.0,
            zoom: 0.0,
            focus: 0.0,
        }
    }

    fn stored_numbers(state: &AppState, id: &Uuid) -> Vec<u32> {
        state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(id)
            .unwrap()
            .presets
            .iter()
            .map(|p| p.number)
            .collect()
    }

    /// The report belongs to this save: a later save on another thread must not swap it.
    #[tokio::test]
    async fn save_preset_core_report_is_for_its_own_save() {
        use crate::services::PersistReport;
        let (state, _tmp, id) = state_with_camera(vec![], (0.0, 0.0, 0.0));
        state
            .camera_manager
            .write()
            .unwrap()
            .set_save_writer(|_, _| Err("read-only".into()));

        let (_, _, report) = save_preset_core(&state, &id.to_string(), preset_at(1, "A"))
            .await
            .unwrap();
        assert!(matches!(report, PersistReport::Failed { .. }), "{report:?}");

        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.clear_save_writer();
            assert_eq!(mgr.save(), PersistReport::Recovered);
        }

        let (_, _, report) = save_preset_core(&state, &id.to_string(), preset_at(2, "B"))
            .await
            .unwrap();
        assert_eq!(report, PersistReport::Saved);
    }

    #[tokio::test]
    async fn save_preset_core_nil_id_gets_a_new_uuid() {
        let (state, _tmp, id) = state_with_camera(vec![], (0.0, 0.0, 0.0));
        state.set_last_pose(id, pose(0.1, 0.0, 0.0));

        let (_, saved, _) = save_preset_core(
            &state,
            &id.to_string(),
            CameraPreset {
                id: Uuid::nil(),
                number: 1,
                name: "Wide".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert!(!saved.id.is_nil());
        let stored_id = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .presets[0]
            .id;
        assert_eq!(stored_id, saved.id);
    }

    /// UI save sends a nil id for every slot (use-tauri omits `id`). Overwriting slot N
    /// must keep the id already stored for that number.
    #[tokio::test]
    async fn save_preset_core_nil_id_overwrite_keeps_existing_id() {
        let old_id = Uuid::new_v4();
        let (state, _tmp, id) = state_with_camera(
            vec![CameraPreset {
                id: old_id,
                number: 2,
                name: "Old".into(),
                pan: 0.1,
                tilt: 0.2,
                zoom: 0.3,
                focus: 1.0,
            }],
            (0.0, 0.0, 0.0),
        );
        state.set_last_pose(id, pose(0.4, -0.5, 0.6));

        let (_, saved, _) = save_preset_core(
            &state,
            &id.to_string(),
            CameraPreset {
                id: Uuid::nil(),
                number: 2,
                name: "Updated".into(),
                focus: 0.25,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert_eq!(saved.id, old_id);
        assert_eq!(saved.name, "Updated");
        assert_eq!(saved.focus, 0.25);
        assert!(close((saved.pan, saved.tilt, saved.zoom), (0.4, -0.5, 0.6)));
        let presets = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .presets
            .clone();
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0].id, old_id);
        assert_eq!(presets[0].number, 2);
    }

    /// No live readback and no tracked pose: a new slot and an overwrite both keep the
    /// pan/tilt/zoom the client sent. `save_preset` and `save_preset_v2` share this path.
    #[tokio::test]
    async fn save_preset_core_without_pose_keeps_client_pan_tilt_zoom() {
        let old_id = Uuid::new_v4();
        let offset = (0.2, -0.1, 0.05);
        let (state, _tmp, id) = state_with_camera(
            vec![CameraPreset {
                id: old_id,
                number: 2,
                name: "Old".into(),
                pan: 0.9,
                tilt: 0.9,
                zoom: 0.9,
                focus: 1.0,
            }],
            offset,
        );
        let protocol = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .control
            .protocol
            .clone();
        assert!(
            state
                .transport_registry
                .read()
                .unwrap()
                .get_factory(&protocol)
                .is_none(),
            "default control must have no transport factory"
        );
        assert!(state.get_last_pose(&id).is_none());

        let client = (0.33, -0.44, 0.55);
        let (_, created, _) = save_preset_core(
            &state,
            &id.to_string(),
            CameraPreset {
                id: Uuid::nil(),
                number: 1,
                name: "New".into(),
                pan: client.0,
                tilt: client.1,
                zoom: client.2,
                focus: 0.0,
            },
        )
        .await
        .unwrap();
        assert!(
            close((created.pan, created.tilt, created.zoom), client),
            "new slot rewrote client pose"
        );
        assert!(!created.id.is_nil());

        let overwrite = (0.11, 0.22, 0.33);
        let (_, replaced, _) = save_preset_core(
            &state,
            &id.to_string(),
            CameraPreset {
                id: Uuid::nil(),
                number: 2,
                name: "Replaced".into(),
                pan: overwrite.0,
                tilt: overwrite.1,
                zoom: overwrite.2,
                focus: 0.5,
            },
        )
        .await
        .unwrap();
        assert_eq!(replaced.id, old_id);
        assert!(
            close((replaced.pan, replaced.tilt, replaced.zoom), overwrite),
            "overwrite rewrote client pose"
        );
        let stored = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .presets
            .clone();
        assert_eq!(
            stored.iter().map(|p| p.number).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(stored.iter().find(|p| p.number == 2).unwrap().id, old_id);
        assert!(close(
            (stored[0].pan, stored[0].tilt, stored[0].zoom),
            client
        ));
    }

    #[tokio::test]
    async fn save_preset_core_blank_name_becomes_preset_n() {
        let (state, _tmp, id) = state_with_camera(vec![], (0.0, 0.0, 0.0));
        state.set_last_pose(id, pose(0.1, 0.0, 0.0));

        let (_, saved, _) = save_preset_core(
            &state,
            &id.to_string(),
            CameraPreset {
                id: Uuid::new_v4(),
                number: 4,
                name: "  \t ".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert_eq!(saved.number, 4);
        assert_eq!(saved.name, "Preset 4");
    }

    #[tokio::test]
    async fn save_preset_core_number_zero_assigns_max_plus_one_and_renames() {
        let (state, _tmp, id) = state_with_camera(
            vec![preset_at(2, "Preset 2"), preset_at(4, "Preset 4")],
            (0.0, 0.0, 0.0),
        );
        state.set_last_pose(id, pose(0.1, 0.0, 0.0));

        let (_, saved, _) = save_preset_core(
            &state,
            &id.to_string(),
            CameraPreset {
                id: Uuid::new_v4(),
                number: 0,
                name: String::new(),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert_eq!(saved.number, 5);
        assert_eq!(saved.name, "Preset 5");
        assert_eq!(stored_numbers(&state, &id), vec![2, 4, 5]);
    }

    #[tokio::test]
    async fn save_preset_core_same_number_replaces_without_duplicating() {
        let old_id = Uuid::new_v4();
        let (state, _tmp, id) = state_with_camera(
            vec![
                preset_at(1, "Preset 1"),
                CameraPreset {
                    id: old_id,
                    number: 2,
                    name: "Old".into(),
                    pan: 0.9,
                    tilt: 0.9,
                    zoom: 0.9,
                    focus: 1.0,
                },
            ],
            (0.0, 0.0, 0.0),
        );
        state.set_last_pose(id, pose(0.15, -0.25, 0.35));
        let new_id = Uuid::new_v4();

        let (_, saved, _) = save_preset_core(
            &state,
            &id.to_string(),
            CameraPreset {
                id: new_id,
                number: 2,
                name: "Replaced".into(),
                focus: 0.5,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert_eq!(saved.id, new_id);
        assert_eq!(saved.name, "Replaced");
        assert_eq!(stored_numbers(&state, &id), vec![1, 2]);
        let presets = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .presets
            .clone();
        assert!(presets.iter().all(|p| p.id != old_id));
        assert_eq!(presets.iter().filter(|p| p.number == 2).count(), 1);
        assert!(close(
            (saved.pan, saved.tilt, saved.zoom),
            (0.15, -0.25, 0.35)
        ));
    }

    #[tokio::test]
    async fn save_preset_core_inserts_presets_sorted_by_number() {
        let (state, _tmp, id) = state_with_camera(
            vec![preset_at(5, "Preset 5"), preset_at(1, "Preset 1")],
            (0.0, 0.0, 0.0),
        );
        state.set_last_pose(id, pose(0.0, 0.0, 0.0));

        save_preset_core(&state, &id.to_string(), preset_at(3, "Preset 3"))
            .await
            .unwrap();

        assert_eq!(stored_numbers(&state, &id), vec![1, 3, 5]);
    }

    /// B-032: a live/last pose is stored in the New Center frame (`pose - offset`),
    /// so recall (`stored + offset`) does not apply the offset a second time.
    #[tokio::test]
    async fn save_preset_core_stores_last_pose_relative_to_offset() {
        let offset = (0.2, -0.1, 0.0);
        let (state, _tmp, id) = state_with_camera(vec![], offset);
        let protocol = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .control
            .protocol
            .clone();
        assert!(
            state
                .transport_registry
                .read()
                .unwrap()
                .get_factory(&protocol)
                .is_none(),
            "default control must have no transport factory"
        );

        let live = pose(0.55, -0.35, 0.4);
        state.set_last_pose(id, live);
        let expected = preset_from_pose(live.pan, live.tilt, live.zoom, offset);

        let (_, saved, _) = save_preset_core(
            &state,
            &id.to_string(),
            CameraPreset {
                id: Uuid::new_v4(),
                number: 1,
                name: "Preset 1".into(),
                pan: live.pan,
                tilt: live.tilt,
                zoom: live.zoom,
                focus: 0.0,
            },
        )
        .await
        .unwrap();

        assert!(
            close((saved.pan, saved.tilt, saved.zoom), expected),
            "stored {:?} != preset_from_pose {:?}",
            (saved.pan, saved.tilt, saved.zoom),
            expected
        );
        assert!(
            !close(
                (saved.pan, saved.tilt, saved.zoom),
                (live.pan, live.tilt, live.zoom)
            ),
            "offset was not removed from the stored pose"
        );
        let persisted = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .presets[0]
            .clone();
        assert!(close(
            (persisted.pan, persisted.tilt, persisted.zoom),
            expected
        ));
    }

    #[tokio::test]
    async fn save_preset_core_bad_uuid_and_unknown_camera_return_stable_codes() {
        let (state, _tmp, _id) = state_with_camera(vec![], (0.0, 0.0, 0.0));

        let bad = save_preset_core(&state, "not-a-uuid", CameraPreset::default())
            .await
            .unwrap_err();
        assert_eq!(bad.code, "Internal");

        let missing = Uuid::new_v4();
        let unknown = save_preset_core(&state, &missing.to_string(), preset_at(1, "Preset 1"))
            .await
            .unwrap_err();
        assert_eq!(unknown.code, "CameraNotFound");
    }

    #[test]
    fn set_offset_only_clamps_pan_and_tilt_to_unit_interval() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::load(dir.path().to_path_buf()).unwrap();
        let id = Uuid::new_v4();
        mgr.add_camera(CameraSource {
            id,
            source_name: "Camera 1".into(),
            control: ControlConnectionSettings::default(),
            ..Default::default()
        })
        .unwrap();

        let camera = set_offset_only(&mut mgr, &id, &id.to_string(), (2.0, -2.0, 0.5)).unwrap();

        assert!(close(camera.preset_offset, (1.0, -1.0, 0.5)));
        assert!(close(
            mgr.get_camera(&id).unwrap().preset_offset,
            (1.0, -1.0, 0.5)
        ));
    }
}
