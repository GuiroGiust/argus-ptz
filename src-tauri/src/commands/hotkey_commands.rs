//! Hotkey binding IPC (EPIC-008).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

use crate::models::hotkeys::{
    hotkey_file_lock, load_hotkey_bindings_locked, load_hotkey_bindings_snapshot,
};
use crate::models::{
    default_hotkey_bindings, find_chord_conflict, save_hotkey_bindings,
    AppError, AppErrorDto, HotkeyBindingsFile, HotkeyChord, SetHotkeyResult,
};

type CmdResult<T> = Result<T, AppErrorDto>;

fn app_data_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    app.path().app_data_dir().map_err(|e| {
        AppErrorDto::from(AppError::Internal(format!(
            "Failed to resolve app data dir: {e}"
        )))
    })
}

async fn run_hotkey_update<T: Send + 'static>(
    f: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AppErrorDto::from(AppError::Internal(format!("hotkey task failed: {e}"))))?
}

#[tauri::command]
pub async fn get_hotkey_bindings(app: AppHandle) -> CmdResult<HashMap<String, HotkeyChord>> {
    let dir = app_data_dir(&app)?;
    let file = load_hotkey_bindings_snapshot(&dir).map_err(AppError::Internal)?;
    Ok(file.bindings)
}

/// Assign `chord` to `action`. If another action owns the chord, it is cleared (replace).
#[tauri::command]
pub async fn set_hotkey_binding(
    app: AppHandle,
    action: String,
    chord: HotkeyChord,
) -> CmdResult<SetHotkeyResult> {
    let action = action.trim().to_string();
    if action.is_empty() {
        return Err(AppErrorDto::from(AppError::Internal(
            "Action name is empty".into(),
        )));
    }
    let chord = chord
        .canonicalize()
        .ok_or_else(|| AppError::Internal("Invalid chord (empty key or modifier-only)".into()))?;

    let dir = app_data_dir(&app)?;
    run_hotkey_update(move || set_hotkey_binding_in_dir(&dir, action, chord)).await
}

fn set_hotkey_binding_in_dir(
    dir: &Path,
    action: String,
    chord: HotkeyChord,
) -> CmdResult<SetHotkeyResult> {
    let guard = hotkey_file_lock();
    let mut file = load_hotkey_bindings_locked(dir, &guard).map_err(AppError::Internal)?;
    let replaced = find_chord_conflict(&file.bindings, &chord, Some(&action));
    if let Some(ref other) = replaced {
        file.bindings.remove(other);
    }
    file.bindings.insert(action, chord);
    file.version = 1;
    save_hotkey_bindings(dir, &file, &guard).map_err(AppError::Internal)?;
    Ok(SetHotkeyResult {
        bindings: file.bindings,
        replaced_action: replaced,
    })
}

#[tauri::command]
pub async fn clear_hotkey_binding(
    app: AppHandle,
    action: String,
) -> CmdResult<HashMap<String, HotkeyChord>> {
    let action = action.trim().to_string();
    let dir = app_data_dir(&app)?;
    run_hotkey_update(move || clear_hotkey_binding_in_dir(&dir, &action)).await
}

fn clear_hotkey_binding_in_dir(
    dir: &Path,
    action: &str,
) -> CmdResult<HashMap<String, HotkeyChord>> {
    let guard = hotkey_file_lock();
    let mut file = load_hotkey_bindings_locked(dir, &guard).map_err(AppError::Internal)?;
    file.bindings.remove(action);
    save_hotkey_bindings(dir, &file, &guard).map_err(AppError::Internal)?;
    Ok(file.bindings)
}

#[tauri::command]
pub async fn reset_hotkey_defaults(app: AppHandle) -> CmdResult<HashMap<String, HotkeyChord>> {
    let dir = app_data_dir(&app)?;
    run_hotkey_update(move || reset_hotkey_defaults_in_dir(&dir)).await
}

fn reset_hotkey_defaults_in_dir(dir: &Path) -> CmdResult<HashMap<String, HotkeyChord>> {
    let guard = hotkey_file_lock();
    let file = HotkeyBindingsFile {
        version: 1,
        bindings: default_hotkey_bindings(),
    };
    save_hotkey_bindings(dir, &file, &guard).map_err(AppError::Internal)?;
    Ok(file.bindings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn concurrent_clears_of_two_actions_both_persist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let barrier = Barrier::new(3);
        let initial = HotkeyBindingsFile::default();
        assert!(initial.bindings.contains_key("Pan Left"));
        assert!(initial.bindings.contains_key("Pan Right"));

        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for action in ["Pan Left", "Pan Right"] {
                let barrier = &barrier;
                workers.push(scope.spawn(move || {
                    let mut errors = Vec::new();
                    for _ in 0..100 {
                        barrier.wait();
                        if clear_hotkey_binding_in_dir(path, action).is_err() {
                            errors.push(action);
                        }
                        barrier.wait();
                    }
                    errors
                }));
            }
            let mut lost = None;
            for round in 0..100 {
                let lock = hotkey_file_lock();
                save_hotkey_bindings(path, &initial, &lock).unwrap();
                drop(lock);
                barrier.wait();
                barrier.wait();
                let saved = load_hotkey_bindings_snapshot(path).unwrap();
                if (saved.bindings.contains_key("Pan Left")
                    || saved.bindings.contains_key("Pan Right"))
                    && lost.is_none()
                {
                    lost = Some(round);
                }
            }
            assert_eq!(lost, None, "a concurrent clear was lost");
            for worker in workers {
                assert!(worker.join().unwrap().is_empty());
            }
        });
    }
}
