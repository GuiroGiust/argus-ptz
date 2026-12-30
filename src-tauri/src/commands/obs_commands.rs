use tauri::State;

use crate::models::AppErrorDto;
use crate::services::obs_service::ObsSettings;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

#[tauri::command]
pub async fn get_obs_settings(state: State<'_, AppState>) -> CmdResult<ObsSettings> {
    Ok(state.obs_service.get_settings().await)
}

#[tauri::command]
pub async fn set_obs_settings(state: State<'_, AppState>, settings: ObsSettings) -> CmdResult<()> {
    state
        .obs_service
        .set_settings(settings)
        .await
        .map_err(|e| AppErrorDto::from(crate::models::AppError::Internal(e)))
}

#[tauri::command]
pub async fn test_obs_connection(state: State<'_, AppState>) -> CmdResult<String> {
    state
        .obs_service
        .test_connection()
        .await
        .map_err(AppErrorDto::from)
}

#[tauri::command]
pub async fn obs_set_scene_for_camera(
    state: State<'_, AppState>,
    camera_id: String,
    camera_name: String,
) -> CmdResult<()> {
    let generation = state.obs_service.begin_camera_selection();
    state
        .obs_service
        .on_camera_selected_with_generation(&camera_id, &camera_name, generation)
        .await
        .map_err(AppErrorDto::from)
}
