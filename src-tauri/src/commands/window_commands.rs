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
/// Private on purpose: outside this module the title follows camera mutations
/// through [`refresh_popout_title_after_camera_event`], called by the camera-event emit paths.
fn refresh_popout_title<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState) {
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

/// Refresh the pop-out title after a camera event was emitted. The title depends
/// on which camera is active and on its name, and every path that changes either
/// emits a camera event, so no mutation path has to remember to refresh.
pub(crate) fn refresh_popout_title_after_camera_event<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) {
    if app.get_webview_window(POPOUT_LABEL).is_none() {
        return;
    }
    let state = app.state::<AppState>();
    refresh_popout_title(app, &state);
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

    /// Rust sources under src/, as (path relative to src/, contents).
    fn rust_sources() -> Vec<(String, String)> {
        fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, root, out);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    let rel = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace(std::path::MAIN_SEPARATOR, "/");
                    out.push((rel, std::fs::read_to_string(&path).unwrap()));
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut out = Vec::new();
        walk(&root, &root, &mut out);
        out
    }

    fn files_containing(needle: &str) -> Vec<String> {
        let mut files: Vec<String> = rust_sources()
            .into_iter()
            .filter(|(_, source)| source.contains(needle))
            .map(|(path, _)| path)
            .collect();
        files.sort();
        files
    }

    #[test]
    fn popout_title_refresh_is_private_to_window_commands() {
        assert_eq!(
            files_containing("refresh_popout_title("),
            vec!["commands/window_commands.rs"],
            "refresh_popout_title is private: camera mutations refresh the pop-out title through the camera-event emit paths"
        );
    }

    #[test]
    fn popout_title_follows_camera_events_only_from_emit_paths() {
        assert_eq!(
            files_containing("refresh_popout_title_after_camera_event("),
            vec![
                "commands/camera_commands.rs",
                "commands/window_commands.rs",
                "services/button_action_service.rs",
            ],
            "only the camera-event emit paths (emit_camera_mutation, the AppHandle CameraUpdatedSink) refresh the pop-out title"
        );
    }

    #[test]
    fn camera_events_are_emitted_only_from_emit_paths() {
        // Every camera event goes out through emit_camera_mutation or the AppHandle
        // CameraUpdatedSink, which refresh the pop-out title. A direct emit would skip it.
        let allowed = [
            "commands/camera_commands.rs",
            "services/button_action_service.rs",
        ];
        // Status events do not change the title.
        const TITLE_EVENTS: [&str; 5] = [
            "CAMERA_ADDED",
            "CAMERA_UPDATED",
            "CAMERA_REMOVED",
            "CAMERA_SELECTED",
            "CAMERA_DESELECTED",
        ];
        let direct: Vec<String> = rust_sources()
            .into_iter()
            .filter(|(path, _)| !allowed.contains(&path.as_str()))
            .filter(|(_, source)| {
                let code: String = source
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"))
                    .collect::<Vec<_>>()
                    .join(" ");
                code.match_indices(".emit(").any(|(at, call)| {
                    let args = &code[at + call.len()..];
                    let end = args.find([',', ')']).unwrap_or(args.len());
                    TITLE_EVENTS.iter().any(|event| args[..end].contains(event))
                })
            })
            .map(|(path, _)| path)
            .collect();
        assert_eq!(
            direct,
            Vec::<String>::new(),
            "emit camera events through emit_camera_mutation so the pop-out title is refreshed"
        );
    }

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
