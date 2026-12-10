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

/// Serializes pop-out title computation + `set_title` so concurrent select/clear
/// apply titles in state order.
static POPOUT_TITLE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Build the pop-out window title from a camera name (`None`/blank -> no active camera).
pub(crate) fn format_popout_title(camera_name: Option<&str>) -> String {
    match camera_name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("Argus PTZ - {name}"),
        None => "Argus PTZ - No active camera".to_string(),
    }
}

fn popout_title(state: &AppState) -> String {
    let name = state.camera_manager.read().ok().and_then(|cm| {
        cm.get_active_camera()
            .map(|camera| camera.source_name.clone())
    });
    format_popout_title(name.as_deref())
}

/// Re-apply the active-camera title to the open pop-out. No-op when the
/// pop-out is closed. The camera_manager read lock is dropped before `set_title`.
pub(crate) fn refresh_popout_title<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState) {
    let _guard = POPOUT_TITLE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(window) = app.get_webview_window(POPOUT_LABEL) else {
        return;
    };
    let title = popout_title(state);
    if let Err(err) = window.set_title(&title) {
        tracing::debug!(error = %err, "pop-out set_title failed");
    }
}

/// Open the active-camera pop-out, or focus it when it is already open.
/// Async on purpose: building a webview window from a sync command deadlocks on
/// Windows (WebView2 runs sync commands on the main thread).
#[tauri::command]
pub async fn open_popout_window(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    if let Some(window) = app.get_webview_window(POPOUT_LABEL) {
        refresh_popout_title(&app, &state);
        let _ = window.unminimize();
        let _ = window.set_focus();
        return Ok(());
    }

    let title = popout_title(&state);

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
    // A select/clear during build could have changed the active camera.
    refresh_popout_title(&app, &state);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popout_title_formats_camera_name() {
        assert_eq!(format_popout_title(Some("Lobby")), "Argus PTZ - Lobby");
        assert_eq!(format_popout_title(Some("  Lobby ")), "Argus PTZ - Lobby");
        assert_eq!(format_popout_title(None), "Argus PTZ - No active camera");
        assert_eq!(
            format_popout_title(Some("   ")),
            "Argus PTZ - No active camera"
        );
    }

    #[test]
    fn close_requested_shutdown_only_for_main() {
        assert!(window_close_runs_shutdown(MAIN_WINDOW_LABEL));
        assert!(!window_close_runs_shutdown(POPOUT_LABEL));
        assert!(!window_close_runs_shutdown(""));
        assert!(!window_close_runs_shutdown("main-popout"));
    }
}
