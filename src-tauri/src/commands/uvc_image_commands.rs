//! EPIC-007 — UVC image property IPC.

use tauri::State;
use uuid::Uuid;

use crate::models::{AppError, AppErrorDto};
use crate::state::AppState;
use crate::transports::uvc_image::{self, UvcImageCaps, UvcImageProp};

type CmdResult<T> = Result<T, AppErrorDto>;

/// Resolve UVC identity: explicit device fields win; else load from camera id / active.
fn resolve_uvc_identity(
    state: &AppState,
    camera_id: Option<String>,
    device_name: Option<String>,
    device_index: Option<u32>,
) -> Result<(String, u32), AppErrorDto> {
    let explicit_name = device_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(name) = explicit_name {
        return Ok((name.to_string(), device_index.unwrap_or(0)));
    }
    if let Some(idx) = device_index {
        // Index-only (no name) — still valid for open-by-index.
        if camera_id
            .as_ref()
            .map(|s| s.trim().is_empty())
            .unwrap_or(true)
        {
            return Ok((String::new(), idx));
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
    Ok((name, index))
}

#[tauri::command]
pub async fn get_uvc_image_caps(
    state: State<'_, AppState>,
    camera_id: Option<String>,
    device_name: Option<String>,
    device_index: Option<u32>,
) -> CmdResult<UvcImageCaps> {
    let (name, index) = resolve_uvc_identity(&state, camera_id, device_name, device_index)?;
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
    let (name, index) = resolve_uvc_identity(&state, camera_id, device_name, device_index)?;
    tokio::task::spawn_blocking(move || {
        uvc_image::set_image_prop(&name, index, &prop_id, value, auto)
    })
    .await
    .map_err(|e| AppErrorDto::from(AppError::Internal(format!("join: {e}"))))?
    .map_err(AppErrorDto::from)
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
        state
            .camera_manager
            .write()
            .unwrap()
            .add_camera(camera)
            .unwrap();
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

        assert_eq!(got, ("Explicit Cam".to_string(), 3));
    }

    #[test]
    fn explicit_name_index_defaults_to_zero() {
        let (state, _tmp) = loaded_state();

        let got = resolve_uvc_identity(&state, None, Some("  Solo  ".into()), None).unwrap();

        assert_eq!(got, ("Solo".to_string(), 0));
    }

    #[test]
    fn index_only_blank_id_returns_empty_name() {
        let (state, _tmp) = loaded_state();

        let blank = resolve_uvc_identity(&state, Some("   ".into()), None, Some(4)).unwrap();
        assert_eq!(blank, (String::new(), 4));

        let empty =
            resolve_uvc_identity(&state, Some(String::new()), Some("  ".into()), Some(7)).unwrap();
        assert_eq!(empty, (String::new(), 7));

        let missing = resolve_uvc_identity(&state, None, None, Some(2)).unwrap();
        assert_eq!(missing, (String::new(), 2));
    }

    #[test]
    fn id_and_index_overrides_camera_index() {
        let (state, _tmp) = loaded_state();
        let id = add_camera(&state, "UvcCam", 5, "CtrlCam", "SrcCam");

        let got = resolve_uvc_identity(&state, Some(id.to_string()), None, Some(9)).unwrap();

        assert_eq!(got, ("UvcCam".to_string(), 9));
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
        assert_eq!(
            resolve_uvc_identity(&state, None, None, None).unwrap(),
            ("UvcCam".to_string(), 5)
        );

        let control_id = add_camera(&state, "   ", 6, "CtrlCam", "SrcCam");
        assert_eq!(
            resolve_uvc_identity(&state, Some(control_id.to_string()), None, None).unwrap(),
            ("CtrlCam".to_string(), 6)
        );

        let source_id = add_camera(&state, "", 7, "  ", "SrcCam");
        assert_eq!(
            resolve_uvc_identity(
                &state,
                Some(source_id.to_string()),
                Some(String::new()),
                None
            )
            .unwrap(),
            ("SrcCam".to_string(), 7)
        );
    }
}
