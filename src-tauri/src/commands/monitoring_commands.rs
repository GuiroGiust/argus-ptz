use tauri::State;

use crate::models::{AppError, AppErrorDto};
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

#[tauri::command]
pub async fn toggle_latency_monitor(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    enabled: Option<bool>,
) -> CmdResult<bool> {
    let monitor = state
        .latency_monitor_svc
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;

    let want = enabled.unwrap_or(!monitor.is_running());
    if want {
        monitor.start(app);
        if let Ok(mut flag) = state.latency_monitor.write() {
            *flag = true;
        }
    } else {
        monitor.stop();
        if let Ok(mut flag) = state.latency_monitor.write() {
            *flag = false;
        }
    }
    Ok(want)
}

#[tauri::command]
pub async fn is_latency_monitor_running(state: State<'_, AppState>) -> CmdResult<bool> {
    let monitor = state
        .latency_monitor_svc
        .read()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
    Ok(monitor.is_running())
}
