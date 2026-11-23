use std::sync::Arc;

use tauri::{AppHandle, State};

use crate::models::{AppError, AppErrorDto};
use crate::startup;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

/// Called by the frontend right after first paint.
/// Starts HID/controller input and the PTZ control loop once the WebView is interactive.
#[tauri::command]
pub fn notify_frontend_ready(app: AppHandle, state: State<'_, AppState>) -> CmdResult<u64> {
    let ms = startup::elapsed_ms();
    startup::log_milestone("frontend_ready");

    let button_action_service = Arc::new(crate::services::ButtonActionService::new(app.clone()));

    state
        .input_service
        .read()
        .map_err(|e| AppError::Internal(format!("Lock error: {e}")))?
        .start(
            app.clone(),
            state.active_profiles.clone(),
            state.configured_controller_names.clone(),
            state.joystick_values.clone(),
            button_action_service,
        );

    // Continuous controller PTZ → active camera (UI/keybinds use one-shot separately).
    state
        .ptz_controller
        .read()
        .map_err(|e| AppError::Internal(format!("Lock error: {e}")))?
        .start(app);
    startup::log_milestone("ptz_control_started");

    Ok(ms)
}

/// Milliseconds since process start — for cold-start diagnostics.
#[tauri::command]
pub fn get_startup_ms() -> u64 {
    startup::elapsed_ms()
}
