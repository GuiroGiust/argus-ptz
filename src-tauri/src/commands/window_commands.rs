use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::models::{AppError, AppErrorDto};
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

/// Second window that shows the active camera. Created from Rust, so the
/// capability does not grant `create-window` to the webview.
pub const POPOUT_LABEL: &str = "popout";

/// The shell created by `tauri.conf.json` (label defaults to "main").
pub const MAIN_WINDOW_LABEL: &str = "main";

/// App-wide shutdown (input, PTZ, patrol, latency, reconnect) runs for the main
/// window only. Closing the pop-out must not stop the controllers.
pub fn window_close_runs_shutdown(label: &str) -> bool {
    label == MAIN_WINDOW_LABEL
}

fn popout_title(state: &AppState) -> String {
    let name = state.camera_manager.read().ok().and_then(|cm| {
        cm.get_active_camera()
            .map(|camera| camera.source_name.trim().to_string())
            .filter(|name| !name.is_empty())
    });
    match name {
        Some(name) => format!("Argus PTZ - {name}"),
        None => "Argus PTZ - Pop-out".to_string(),
    }
}

/// Open the active-camera pop-out, or focus it when it is already open.
/// Async on purpose: building a webview window from a sync command deadlocks on
/// Windows (WebView2 runs sync commands on the main thread).
#[tauri::command]
pub async fn open_popout_window(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let title = popout_title(&state);
    if let Some(window) = app.get_webview_window(POPOUT_LABEL) {
        let _ = window.set_title(&title);
        let _ = window.unminimize();
        let _ = window.set_focus();
        return Ok(());
    }

    WebviewWindowBuilder::new(
        &app,
        POPOUT_LABEL,
        WebviewUrl::App("index.html?view=popout".into()),
    )
    .title(title)
    .inner_size(960.0, 540.0)
    .resizable(true)
    .decorations(true)
    .background_color(tauri::window::Color(0, 0, 0, 255))
    .build()
    .map_err(|err| AppErrorDto::from(AppError::Internal(err.to_string())))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_requested_shutdown_only_for_main() {
        assert!(window_close_runs_shutdown(MAIN_WINDOW_LABEL));
        assert!(!window_close_runs_shutdown(POPOUT_LABEL));
        assert!(!window_close_runs_shutdown(""));
        assert!(!window_close_runs_shutdown("main-popout"));
    }
}
