use tauri::State;
use uuid::Uuid;

use crate::models::{AppError, AppErrorDto};
use crate::services::patrol_service::PatrolStep;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

#[tauri::command]
pub async fn start_patrol(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
    steps: Vec<PatrolStep>,
) -> CmdResult<()> {
    let uuid = Uuid::parse_str(&camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;

    {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        if mgr.get_camera(&uuid).is_none() {
            return Err(AppErrorDto::from(AppError::CameraNotFound(camera_id)));
        }
    }

    state
        .patrol_service
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?
        .start(app, uuid, steps)
        .map_err(AppErrorDto::from)
}

#[tauri::command]
pub async fn stop_patrol(state: State<'_, AppState>) -> CmdResult<()> {
    state
        .patrol_service
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?
        .stop();
    Ok(())
}

#[tauri::command]
pub async fn is_patrol_running(state: State<'_, AppState>) -> CmdResult<bool> {
    let svc = state
        .patrol_service
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    Ok(svc.is_running())
}
