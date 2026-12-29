//! EPIC-007 — UVC image property IPC.

use tauri::State;
use uuid::Uuid;

use crate::models::{AppError, AppErrorDto, CameraConnectionStatus};
use crate::state::AppState;
use crate::transports::uvc_image::{self, UvcImageCaps, UvcImageProp};

type CmdResult<T> = Result<T, AppErrorDto>;

/// Resolve UVC identity: explicit device fields win; else load from camera id / active.
fn resolve_uvc_identity(
    state: &AppState,
    camera_id: Option<String>,
    device_name: Option<String>,
    device_index: Option<u32>,
) -> Result<(String, u32, Option<Uuid>), AppErrorDto> {
    let explicit_name = device_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(name) = explicit_name {
        let target = camera_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| Uuid::parse_str(s).ok());
        return Ok((name.to_string(), device_index.unwrap_or(0), target));
    }
    if let Some(idx) = device_index {
        // Index-only (no name) — still valid for open-by-index.
        if camera_id
            .as_ref()
            .map(|s| s.trim().is_empty())
            .unwrap_or(true)
        {
            return Ok((String::new(), idx, None));
        }
    }

    let mgr = state
        .camera_manager
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    let cam = if let Some(id) = camera_id.filter(|s| !s.trim().is_empty()) {
        let uuid = Uuid::parse_str(&id)
            .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {id}"))))?;
        mgr.get_camera(&uuid)
            .cloned()
            .ok_or_else(|| AppErrorDto::from(AppError::CameraNotFound(id)))?
    } else {
        mgr.get_active_camera()
            .cloned()
            .ok_or_else(|| AppErrorDto::from(AppError::NoActiveCamera))?
    };
    let name = if !cam.uvc.device_name.trim().is_empty() {
        cam.uvc.device_name.clone()
    } else if !cam.control.uvc_device_name.trim().is_empty() {
        cam.control.uvc_device_name.clone()
    } else {
        cam.video.source_name.clone()
    };
    let index = device_index.unwrap_or(cam.uvc.device_index);
    Ok((name, index, Some(cam.id)))
}

#[tauri::command]
pub async fn get_uvc_image_caps(
    state: State<'_, AppState>,
    camera_id: Option<String>,
    device_name: Option<String>,
    device_index: Option<u32>,
) -> CmdResult<UvcImageCaps> {
    let (name, index, _) = resolve_uvc_identity(&state, camera_id, device_name, device_index)?;
    tokio::task::spawn_blocking(move || uvc_image::get_image_caps(&name, index))
        .await
        .map_err(|e| AppErrorDto::from(AppError::Internal(format!("join: {e}"))))?
        .map_err(AppErrorDto::from)
}

#[tauri::command]
pub async fn set_uvc_image_prop(
    state: State<'_, AppState>,
    camera_id: Option<String>,
    device_name: Option<String>,
    device_index: Option<u32>,
    prop_id: String,
    value: i32,
    auto: Option<bool>,
) -> CmdResult<UvcImageProp> {
    let (name, index, target_camera_id) =
        resolve_uvc_identity(&state, camera_id, device_name, device_index)?;
    let manager = std::sync::Arc::clone(&state.camera_manager);
    let updated = tokio::task::spawn_blocking(move || {
        set_and_record_uvc_image_prop(&manager, target_camera_id, auto, || {
            uvc_image::set_image_prop(&name, index, &prop_id, value, auto)
        })
    })
    .await
    .map_err(|e| AppErrorDto::from(AppError::Internal(format!("join: {e}"))))?
    .map_err(AppErrorDto::from)?;
    Ok(updated)
}

// Held across the device write and recording, so a restore cannot interleave.
fn set_and_record_uvc_image_prop(
    manager: &std::sync::RwLock<crate::services::CameraManager>,
    target_camera_id: Option<Uuid>,
    auto: Option<bool>,
    set: impl FnOnce() -> Result<UvcImageProp, AppError>,
) -> Result<UvcImageProp, AppError> {
    let lock = target_camera_id.map(uvc_image::image_op_lock);
    let _guard = lock
        .as_ref()
        .map(|lock| lock.lock().unwrap_or_else(|e| e.into_inner()));
    let updated = set()?;

    // Only a successful device set is remembered; a record failure never fails the set.
    if let Some(id) = target_camera_id {
        let snapshot = match manager.write() {
            Ok(mut mgr) => match mgr.record_uvc_image_prop(
                &id,
                updated.id.clone(),
                updated.value,
                Some(updated.auto).or(auto),
            ) {
                Ok(snapshot) => Some(snapshot),
                Err(e) => {
                    tracing::warn!(error = %e, camera_id = %id, "uvc image prop set on device but not recorded");
                    None
                }
            },
            Err(e) => {
                tracing::warn!(error = %e, camera_id = %id, "camera_manager lock poisoned; uvc image prop not recorded");
                None
            }
        };
        if let Some(snapshot) = snapshot {
            if let crate::services::PersistReport::Failed { message } = snapshot.save() {
                tracing::warn!(error = %message, camera_id = %id, "uvc image prop recorded but save failed");
            }
        }
    }
    Ok(updated)
}

fn saved_props_to_apply(cam: &crate::models::CameraSource) -> Vec<(String, i32, Option<bool>)> {
    if super::camera_commands::normalize_video_protocol(&cam.video.protocol) != "Uvc" {
        return Vec::new();
    }
    let Some(saved) = &cam.uvc_image else {
        return Vec::new();
    };
    saved
        .iter()
        .map(|(prop_id, setting)| (prop_id.clone(), setting.value, setting.auto))
        .collect()
}

type BatchRun = dyn FnOnce(
        &str,
        u32,
        &[uvc_image::BatchProp],
        &mut dyn FnMut(&uvc_image::BatchProp) -> uvc_image::BatchCheck,
    ) -> Result<(), AppError>
    + Send;

async fn apply_saved_uvc_image_batch(state: &AppState, camera_id: Uuid, run: Box<BatchRun>) {
    let restore_epoch = uvc_image::begin_restore(camera_id);
    let (props, generation, disconnect_epoch) = {
        let mgr = match state.camera_manager.read() {
            Ok(mgr) => mgr,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    camera_id = %camera_id,
                    "uvc image apply: camera_manager lock poisoned"
                );
                return;
            }
        };
        let Some(cam) = mgr.get_camera(&camera_id) else {
            return;
        };
        if matches!(
            mgr.camera_status(&camera_id),
            None | Some(
                CameraConnectionStatus::Disconnected
                    | CameraConnectionStatus::Error
                    | CameraConnectionStatus::Connecting
            )
        ) {
            tracing::debug!(camera_id = %camera_id, "uvc image apply: skipped; camera not connected");
            return;
        }
        (
            saved_props_to_apply(cam),
            mgr.uvc_image_generation(&camera_id),
            mgr.user_disconnect_epoch(&camera_id),
        )
    };
    if props.is_empty() {
        return;
    }

    let (name, index) = match resolve_uvc_identity(state, Some(camera_id.to_string()), None, None) {
        Ok((name, index, _)) => (name, index),
        Err(e) => {
            tracing::warn!(
                error = ?e,
                camera_id = %camera_id,
                "uvc image apply: could not resolve device identity"
            );
            return;
        }
    };

    let manager = std::sync::Arc::clone(&state.camera_manager);
    let join = tokio::task::spawn_blocking(move || {
        let lock = uvc_image::image_op_lock(camera_id);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut check = |prop: &uvc_image::BatchProp| {
            let (prop_id, value, auto) = prop;
            let mgr = match manager.read() {
                Ok(mgr) => mgr,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        camera_id = %camera_id,
                        "uvc image apply: camera_manager lock poisoned"
                    );
                    return uvc_image::BatchCheck::Stop;
                }
            };
            let Some(cam) = mgr.get_camera(&camera_id) else {
                tracing::debug!(camera_id = %camera_id, %prop_id, "uvc image apply: stopped; camera removed");
                return uvc_image::BatchCheck::Stop;
            };
            if matches!(
                mgr.camera_status(&camera_id),
                None | Some(
                    CameraConnectionStatus::Disconnected
                        | CameraConnectionStatus::Error
                        | CameraConnectionStatus::Connecting
                )
            ) || mgr.user_disconnect_epoch(&camera_id) != disconnect_epoch
                || uvc_image::restore_epoch(camera_id) != restore_epoch
            {
                tracing::debug!(camera_id = %camera_id, %prop_id, "uvc image apply: stopped; camera disconnected or reconnected");
                return uvc_image::BatchCheck::Stop;
            }
            if mgr.uvc_image_generation(&camera_id) == generation
                || cam
                    .uvc_image
                    .as_ref()
                    .and_then(|saved| saved.get(prop_id))
                    .is_some_and(|setting| setting.value == *value && setting.auto == *auto)
            {
                uvc_image::BatchCheck::Write
            } else {
                tracing::debug!(camera_id = %camera_id, %prop_id, "uvc image apply: skipped; saved prop changed");
                uvc_image::BatchCheck::Skip
            }
        };
        if let Err(e) = run(&name, index, &props, &mut check) {
            tracing::warn!(
                error = %e,
                camera_id = %camera_id,
                "uvc image apply: failed to restore saved props"
            );
        }
    })
    .await;

    if let Err(e) = join {
        tracing::warn!(
            error = %e,
            camera_id = %camera_id,
            "uvc image apply: blocking task failed"
        );
    }
}

#[cfg(test)]
pub(crate) async fn apply_saved_uvc_image_with<F>(state: &AppState, camera_id: Uuid, setter: F)
where
    F: FnMut(&str, u32, &str, i32, Option<bool>) -> Result<(), AppError> + Send + 'static,
{
    apply_saved_uvc_image_batch(
        state,
        camera_id,
        Box::new(move |name, index, props, check| {
            struct TestDevice<F> {
                name: String,
                index: u32,
                setter: F,
            }
            impl<F> uvc_image::BatchDevice for TestDevice<F>
            where
                F: FnMut(&str, u32, &str, i32, Option<bool>) -> Result<(), AppError>,
            {
                fn set(
                    &mut self,
                    prop_id: &str,
                    value: i32,
                    auto: Option<bool>,
                ) -> Result<UvcImageProp, AppError> {
                    (self.setter)(&self.name, self.index, prop_id, value, auto)?;
                    Ok(UvcImageProp {
                        id: prop_id.to_string(),
                        label: String::new(),
                        min: 0,
                        max: 0,
                        step: 1,
                        default: 0,
                        value,
                        supports_auto: false,
                        auto: auto.unwrap_or(false),
                        source: String::new(),
                    })
                }
            }
            let mut setter = Some(setter);
            uvc_image::set_image_props_with(name, index, props, check, || {
                setter
                    .take()
                    .map(|setter| TestDevice {
                        name: name.to_string(),
                        index,
                        setter,
                    })
                    .ok_or_else(|| AppError::Internal("test device already opened".into()))
            })
        }),
    )
    .await;
}

pub(crate) async fn apply_saved_uvc_image(state: &AppState, camera_id: Uuid) {
    apply_saved_uvc_image_batch(state, camera_id, Box::new(uvc_image::set_image_props)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        CameraSource, ControlConnectionSettings, UvcSettings, VideoConnectionSettings,
    };
    use crate::services::CameraManager;

    fn loaded_state() -> (AppState, tempfile::TempDir) {
        let state = AppState::default();
        let tmpdir = tempfile::tempdir().unwrap();
        {
            let mut mgr = state.camera_manager.write().unwrap();
            *mgr = CameraManager::load(tmpdir.path().to_path_buf()).unwrap();
        }
        (state, tmpdir)
    }

    fn add_camera(
        state: &AppState,
        uvc_name: &str,
        uvc_index: u32,
        control_name: &str,
        source_name: &str,
    ) -> Uuid {
        let id = Uuid::new_v4();
        let camera = CameraSource {
            id,
            source_name: "Camera 1".into(),
            video: VideoConnectionSettings {
                source_name: source_name.into(),
                ..Default::default()
            },
            control: ControlConnectionSettings {
                uvc_device_name: control_name.into(),
                ..Default::default()
            },
            uvc: UvcSettings {
                device_name: uvc_name.into(),
                device_index: uvc_index,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut mgr = state.camera_manager.write().unwrap();
        mgr.add_camera(camera).unwrap();
        let _ = mgr.mark_control_connected(&id);
        id
    }

    #[test]
    fn trimmed_explicit_name_wins_over_camera() {
        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "FromUvc", 8, "FromCtrl", "FromSrc");

        let got = resolve_uvc_identity(
            &state,
            Some(id.to_string()),
            Some("  Explicit Cam  ".into()),
            Some(3),
        )
        .unwrap();

        assert_eq!((got.0, got.1), ("Explicit Cam".to_string(), 3));
        assert_eq!(got.2, Some(id));
    }

    #[test]
    fn explicit_name_index_defaults_to_zero() {
        let (state, _tmp) = loaded_state();

        let got = resolve_uvc_identity(&state, None, Some("  Solo  ".into()), None).unwrap();

        assert_eq!((got.0, got.1), ("Solo".to_string(), 0));
        assert_eq!(got.2, None);
    }

    #[test]
    fn index_only_blank_id_returns_empty_name() {
        let (state, _tmp) = loaded_state();

        let blank = resolve_uvc_identity(&state, Some("   ".into()), None, Some(4)).unwrap();
        assert_eq!((blank.0, blank.1, blank.2), (String::new(), 4, None));

        let empty =
            resolve_uvc_identity(&state, Some(String::new()), Some("  ".into()), Some(7)).unwrap();
        assert_eq!((empty.0, empty.1, empty.2), (String::new(), 7, None));

        let missing = resolve_uvc_identity(&state, None, None, Some(2)).unwrap();
        assert_eq!((missing.0, missing.1, missing.2), (String::new(), 2, None));
    }

    #[test]
    fn id_and_index_overrides_camera_index() {
        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 5, "CtrlCam", "SrcCam");

        let got = resolve_uvc_identity(&state, Some(id.to_string()), None, Some(9)).unwrap();

        assert_eq!((got.0, got.1), ("UvcCam".to_string(), 9));
        assert_eq!(got.2, Some(id));
    }

    #[test]
    fn unknown_id_returns_camera_not_found() {
        let (state, _tmp) = loaded_state();
        let missing = Uuid::new_v4();

        let err = resolve_uvc_identity(&state, Some(missing.to_string()), None, None).unwrap_err();

        assert_eq!(err.code, "CameraNotFound");
    }

    #[test]
    fn bad_uuid_returns_err() {
        let (state, _tmp) = loaded_state();

        let err = resolve_uvc_identity(&state, Some("not-a-uuid".into()), None, None);

        assert!(err.is_err());
    }

    #[test]
    fn no_id_and_no_active_camera_returns_no_active_camera() {
        let (state, _tmp) = loaded_state();
        add_camera(&state, "UvcCam", 1, "CtrlCam", "SrcCam");

        let err = resolve_uvc_identity(&state, None, None, None).unwrap_err();

        assert_eq!(err.code, "NoActiveCamera");
    }

    #[test]
    fn name_fallback_order_is_uvc_then_control_then_source_name() {
        let (state, _tmp) = loaded_state();

        let uvc_id = add_camera(&state, "UvcCam", 5, "CtrlCam", "SrcCam");
        state
            .camera_manager
            .write()
            .unwrap()
            .set_active_camera(uvc_id)
            .unwrap();
        let active = resolve_uvc_identity(&state, None, None, None).unwrap();
        assert_eq!((active.0, active.1), ("UvcCam".to_string(), 5));
        assert_eq!(active.2, Some(uvc_id));

        let control_id = add_camera(&state, "   ", 6, "CtrlCam", "SrcCam");
        let by_control = resolve_uvc_identity(&state, Some(control_id.to_string()), None, None).unwrap();
        assert_eq!((by_control.0, by_control.1), ("CtrlCam".to_string(), 6));
        assert_eq!(by_control.2, Some(control_id));

        let source_id = add_camera(&state, "", 7, "  ", "SrcCam");
        let by_source = resolve_uvc_identity(
            &state,
            Some(source_id.to_string()),
            Some(String::new()),
            None,
        )
        .unwrap();
        assert_eq!((by_source.0, by_source.1), ("SrcCam".to_string(), 7));
        assert_eq!(by_source.2, Some(source_id));
    }

    #[test]
    fn explicit_name_with_unusable_camera_id_has_no_target() {
        let (state, _tmp) = loaded_state();

        let bad =
            resolve_uvc_identity(&state, Some("not-a-uuid".into()), Some("Cam".into()), None)
                .unwrap();
        assert_eq!((bad.0, bad.1, bad.2), ("Cam".to_string(), 0, None));

        let unknown = Uuid::new_v4();
        let kept = resolve_uvc_identity(
            &state,
            Some(unknown.to_string()),
            Some("Cam".into()),
            Some(1),
        )
        .unwrap();
        assert_eq!(kept.2, Some(unknown));
    }

    #[test]
    fn saved_props_to_apply_lists_each_saved_prop_with_auto() {
        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 5, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 10, None)
                .unwrap();
            mgr.record_uvc_image_prop(&id, "contrast".into(), -2, Some(true))
                .unwrap();
            mgr.record_uvc_image_prop(&id, "exposure".into(), 300, Some(false))
                .unwrap();
        }

        let cam = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .clone();
        let props = saved_props_to_apply(&cam);

        assert_eq!(
            props,
            vec![
                ("brightness".to_string(), 10, None),
                ("contrast".to_string(), -2, Some(true)),
                ("exposure".to_string(), 300, Some(false)),
            ]
        );
    }

    #[tokio::test]
    async fn camera_without_saved_props_applies_nothing() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let (state, _tmp) = loaded_state();
        let none_id = add_camera(&state, "NoneCam", 1, "CtrlCam", "SrcCam");

        let empty_id = add_camera(&state, "EmptyCam", 2, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            let mut cam = mgr.get_camera(&empty_id).unwrap().clone();
            mgr.remove_camera(&empty_id).unwrap();
            cam.uvc_image = Some(std::collections::BTreeMap::new());
            mgr.add_camera(cam).unwrap();
        }

        let non_uvc_id = add_camera(&state, "NdiCam", 3, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&non_uvc_id, "brightness".into(), 7, Some(true))
                .unwrap();
            let mut cam = mgr.get_camera(&non_uvc_id).unwrap().clone();
            cam.video.protocol = "Ndi".into();
            mgr.update_camera(cam).unwrap();
        }

        for id in [none_id, empty_id, non_uvc_id] {
            let cam = state
                .camera_manager
                .read()
                .unwrap()
                .get_camera(&id)
                .unwrap()
                .clone();
            assert!(saved_props_to_apply(&cam).is_empty());

            let calls = Arc::new(AtomicUsize::new(0));
            let calls_cl = Arc::clone(&calls);
            apply_saved_uvc_image_with(&state, id, move |_, _, _, _, _| {
                calls_cl.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .await;
            assert_eq!(calls.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn apply_failure_does_not_fail_connect() {
        use std::sync::{Arc, Mutex};

        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 4, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 10, None)
                .unwrap();
            mgr.record_uvc_image_prop(&id, "contrast".into(), 20, Some(true))
                .unwrap();
            mgr.record_uvc_image_prop(&id, "exposure".into(), 30, Some(false))
                .unwrap();
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let calls_cl = Arc::clone(&calls);
        let mut first = true;
        apply_saved_uvc_image_with(&state, id, move |name, index, prop_id, value, auto| {
            calls_cl.lock().unwrap().push((
                name.to_string(),
                index,
                prop_id.to_string(),
                value,
                auto,
            ));
            if first {
                first = false;
                return Err(AppError::Internal("injected failure".into()));
            }
            Ok(())
        })
        .await;

        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 3);
        assert_eq!(
            calls
                .iter()
                .map(|(_, _, prop_id, _, _)| prop_id.clone())
                .collect::<Vec<_>>(),
            vec!["brightness", "contrast", "exposure"]
        );
        assert_eq!(
            calls
                .iter()
                .map(|(_, _, _, value, _)| *value)
                .collect::<Vec<_>>(),
            vec![10, 20, 30]
        );
        assert!(calls
            .iter()
            .all(|(name, index, _, _, _)| name == "UvcCam" && *index == 4));

        apply_saved_uvc_image(&state, id).await;
    }

    #[tokio::test]
    async fn apply_does_not_rewrite_saved_props() {
        use std::sync::{Arc, Mutex};

        let (state, tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 9, "CtrlCam", "SrcCam");
        let expected_props = [
            ("brightness".to_string(), 12, None),
            ("contrast".to_string(), -3, Some(true)),
            ("exposure".to_string(), 44, Some(false)),
        ];
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 12, None)
                .unwrap();
            mgr.record_uvc_image_prop(&id, "contrast".into(), -3, Some(true))
                .unwrap();
            mgr.record_uvc_image_prop(&id, "exposure".into(), 44, Some(false))
                .unwrap()
                .save();
        }

        let snapshot = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .uvc_image
            .clone();
        assert!(snapshot.is_some());

        let mut removed = 0;
        for entry in std::fs::read_dir(tmp.path()).unwrap() {
            let path = entry.unwrap().path();
            assert!(path.is_file());
            std::fs::remove_file(path).unwrap();
            removed += 1;
        }
        assert!(removed > 0);

        let calls = Arc::new(Mutex::new(Vec::new()));
        let calls_cl = Arc::clone(&calls);
        apply_saved_uvc_image_with(&state, id, move |name, index, prop_id, value, auto| {
            calls_cl.lock().unwrap().push((
                name.to_string(),
                index,
                prop_id.to_string(),
                value,
                auto,
            ));
            Ok(())
        })
        .await;

        let calls_cl = Arc::clone(&calls);
        apply_saved_uvc_image_with(&state, id, move |name, index, prop_id, value, auto| {
            calls_cl.lock().unwrap().push((
                name.to_string(),
                index,
                prop_id.to_string(),
                value,
                auto,
            ));
            Err(AppError::Internal("injected failure".into()))
        })
        .await;

        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls.len(), expected_props.len() * 2);
        for chunk in calls.chunks(expected_props.len()) {
            assert_eq!(
                chunk
                    .iter()
                    .map(|(name, index, prop_id, value, auto)| (
                        name.as_str(),
                        *index,
                        prop_id.as_str(),
                        *value,
                        *auto
                    ))
                    .collect::<Vec<_>>(),
                expected_props
                    .iter()
                    .map(|(prop_id, value, auto)| ("UvcCam", 9, prop_id.as_str(), *value, *auto))
                    .collect::<Vec<_>>()
            );
        }

        let after = state
            .camera_manager
            .read()
            .unwrap()
            .get_camera(&id)
            .unwrap()
            .uvc_image
            .clone();
        assert_eq!(after, snapshot);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn apply_skips_prop_changed_after_snapshot() {
        use std::sync::{Arc, Mutex};

        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 1, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 10, None)
                .unwrap();
            mgr.record_uvc_image_prop(&id, "contrast".into(), 20, None)
                .unwrap();
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let calls_cl = Arc::clone(&calls);
        let manager = Arc::clone(&state.camera_manager);
        apply_saved_uvc_image_with(&state, id, move |_, _, prop_id, value, _| {
            calls_cl.lock().unwrap().push((prop_id.to_string(), value));
            if prop_id == "brightness" {
                manager
                    .write()
                    .unwrap()
                    .record_uvc_image_prop(&id, "contrast".into(), 99, None)
                    .unwrap();
            }
            Ok(())
        })
        .await;

        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls, vec![("brightness".to_string(), 10)]);
    }

    #[tokio::test]
    async fn apply_still_writes_unchanged_props() {
        use std::sync::{Arc, Mutex};

        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 2, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 10, None)
                .unwrap();
            mgr.record_uvc_image_prop(&id, "contrast".into(), 20, None)
                .unwrap();
            mgr.record_uvc_image_prop(&id, "saturation".into(), 30, None)
                .unwrap();
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let calls_cl = Arc::clone(&calls);
        let manager = Arc::clone(&state.camera_manager);
        apply_saved_uvc_image_with(&state, id, move |_, _, prop_id, value, _| {
            calls_cl.lock().unwrap().push((prop_id.to_string(), value));
            if prop_id == "brightness" {
                manager
                    .write()
                    .unwrap()
                    .record_uvc_image_prop(&id, "contrast".into(), 99, None)
                    .unwrap();
            }
            Ok(())
        })
        .await;

        let calls = calls.lock().unwrap().clone();
        assert_eq!(
            calls,
            vec![
                ("brightness".to_string(), 10),
                ("saturation".to_string(), 30),
            ]
        );
    }

    #[tokio::test]
    async fn apply_skips_disconnected_camera() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 3, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 10, None)
                .unwrap();
            mgr.mark_user_disconnected(&id);
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_cl = Arc::clone(&calls);
        apply_saved_uvc_image_with(&state, id, move |_, _, _, _, _| {
            calls_cl.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .await;

        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn apply_stops_after_disconnect_mid_apply() {
        use std::sync::{Arc, Mutex};

        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 4, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 10, None)
                .unwrap();
            mgr.record_uvc_image_prop(&id, "contrast".into(), 20, None)
                .unwrap();
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let calls_cl = Arc::clone(&calls);
        let manager = Arc::clone(&state.camera_manager);
        apply_saved_uvc_image_with(&state, id, move |_, _, prop_id, value, _| {
            calls_cl.lock().unwrap().push((prop_id.to_string(), value));
            if prop_id == "brightness" {
                manager.write().unwrap().mark_user_disconnected(&id);
            }
            Ok(())
        })
        .await;

        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls, vec![("brightness".to_string(), 10)]);
    }

    #[tokio::test]
    async fn apply_still_writes_when_connected() {
        use std::sync::{Arc, Mutex};

        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 5, "CtrlCam", "SrcCam");
        assert_eq!(
            state
                .camera_manager
                .read()
                .unwrap()
                .uvc_image_generation(&id),
            0
        );
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 10, None)
                .unwrap();
            assert_eq!(mgr.uvc_image_generation(&id), 1);
            mgr.record_uvc_image_prop(&id, "contrast".into(), 20, Some(true))
                .unwrap();
            assert_eq!(mgr.uvc_image_generation(&id), 2);
            mgr.record_uvc_image_prop(&id, "saturation".into(), 30, Some(false))
                .unwrap();
            assert_eq!(mgr.uvc_image_generation(&id), 3);
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let calls_cl = Arc::clone(&calls);
        apply_saved_uvc_image_with(&state, id, move |_, _, prop_id, value, auto| {
            calls_cl
                .lock()
                .unwrap()
                .push((prop_id.to_string(), value, auto));
            Ok(())
        })
        .await;

        let calls = calls.lock().unwrap().clone();
        assert_eq!(
            calls,
            vec![
                ("brightness".to_string(), 10, None),
                ("contrast".to_string(), 20, Some(true)),
                ("saturation".to_string(), 30, Some(false)),
            ]
        );
    }
    fn batch_test_prop(id: &str, value: i32, auto: bool) -> UvcImageProp {
        UvcImageProp {
            id: id.into(),
            label: String::new(),
            min: 0,
            max: 100,
            step: 1,
            default: 0,
            value,
            supports_auto: true,
            auto,
            source: String::new(),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn restore_and_user_set_serialize() {
        use std::sync::{mpsc, Arc, Mutex};
        use std::time::Duration;

        let (state, _tmp) = loaded_state();
        let state = Arc::new(state);
        let id = add_camera(&state, "UvcCam", 6, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 10, None)
                .unwrap();
            mgr.record_uvc_image_prop(&id, "contrast".into(), 20, None)
                .unwrap();
        }

        let events = Arc::new(Mutex::new(Vec::<String>::new()));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let restore_state = Arc::clone(&state);
        let restore_events = Arc::clone(&events);
        let restore = tokio::spawn(async move {
            apply_saved_uvc_image_with(&restore_state, id, move |_, _, prop, _, _| {
                restore_events
                    .lock()
                    .unwrap()
                    .push(format!("restore {prop}"));
                if prop == "brightness" {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                Ok(())
            })
            .await;
        });

        tokio::task::spawn_blocking(move || {
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap()
        })
        .await
        .unwrap();

        let (started_tx, started_rx) = mpsc::channel();
        let user_manager = Arc::clone(&state.camera_manager);
        let user_events = Arc::clone(&events);
        let user = tokio::task::spawn_blocking(move || {
            started_tx.send(()).unwrap();
            set_and_record_uvc_image_prop(&user_manager, Some(id), Some(false), || {
                user_events.lock().unwrap().push("user contrast".into());
                Ok(batch_test_prop("contrast", 99, false))
            })
            .unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        tokio::time::sleep(Duration::from_millis(100)).await;
        let manager_free = state.camera_manager.try_write().is_ok();
        let before_release = events.lock().unwrap().clone();
        release_tx.send(()).unwrap();
        restore.await.unwrap();
        user.await.unwrap();

        assert!(
            manager_free,
            "restore must not hold the manager lock during a write"
        );
        assert_eq!(before_release, ["restore brightness"]);
        assert_eq!(
            *events.lock().unwrap(),
            ["restore brightness", "restore contrast", "user contrast"]
        );
        let mgr = state.camera_manager.read().unwrap();
        assert_eq!(
            mgr.get_camera(&id)
                .unwrap()
                .uvc_image
                .as_ref()
                .unwrap()
                .get("contrast")
                .unwrap()
                .value,
            99
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn restore_stops_on_reconnect_epoch() {
        use std::sync::{mpsc, Arc, Mutex};
        use std::time::Duration;

        let (state, _tmp) = loaded_state();
        let state = Arc::new(state);
        let id = add_camera(&state, "UvcCam", 7, "CtrlCam", "SrcCam");
        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.record_uvc_image_prop(&id, "brightness".into(), 10, None)
                .unwrap();
            mgr.record_uvc_image_prop(&id, "contrast".into(), 20, None)
                .unwrap();
        }
        let calls = Arc::new(Mutex::new(Vec::<String>::new()));
        let calls_cl = Arc::clone(&calls);
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let old_state = Arc::clone(&state);
        let old = tokio::spawn(async move {
            apply_saved_uvc_image_with(&old_state, id, move |_, _, prop, _, _| {
                calls_cl.lock().unwrap().push(format!("old {prop}"));
                if prop == "brightness" {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                Ok(())
            })
            .await;
        });
        tokio::task::spawn_blocking(move || {
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap()
        })
        .await
        .unwrap();

        {
            let mut mgr = state.camera_manager.write().unwrap();
            mgr.update_camera_status(&id, CameraConnectionStatus::Error);
            mgr.update_camera_status(&id, CameraConnectionStatus::Connected);
        }
        let before = crate::transports::uvc_image::restore_epoch(id);
        let new_state = Arc::clone(&state);
        let new_calls = Arc::clone(&calls);
        let new = tokio::spawn(async move {
            apply_saved_uvc_image_with(&new_state, id, move |_, _, prop, _, _| {
                new_calls.lock().unwrap().push(format!("new {prop}"));
                Ok(())
            })
            .await;
        });
        tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while crate::transports::uvc_image::restore_epoch(id) == before {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
        })
        .await
        .unwrap();

        release_tx.send(()).unwrap();
        old.await.unwrap();
        new.await.unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            ["old brightness", "new brightness", "new contrast"]
        );
    }
}
