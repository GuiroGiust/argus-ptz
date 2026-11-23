//! EPIC-007 — UVC image property IPC.

use tauri::State;
use uuid::Uuid;

use crate::models::{AppError, AppErrorDto};
use crate::state::AppState;
use crate::transports::uvc_image::{self, UvcImageCaps, UvcImageProp};

type CmdResult<T> = Result<T, AppErrorDto>;

/// Resolve UVC identity: explicit device fields win; else load from camera id / active.
fn resolve_uvc_identity(
    state: &State<'_, AppState>,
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
