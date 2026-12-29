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
    // Quarantine a corrupt file before replacing it with defaults.
    load_hotkey_bindings_locked(dir, &guard).map_err(AppError::Internal)?;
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

    #[test]
    fn reset_quarantines_corrupt_hotkeys_before_writing_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = crate::models::hotkeys::hotkey_bindings_path(dir.path());
        let bad = b"{not json";
        std::fs::write(&path, bad).unwrap();

        let reset = reset_hotkey_defaults_in_dir(dir.path()).unwrap();
        assert_eq!(reset, default_hotkey_bindings());

        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("HotkeyBindings.json.corrupt-"))
            })
            .collect();
        assert_eq!(backups.len(), 1, "expected one corrupt backup: {backups:?}");
        assert_eq!(std::fs::read(&backups[0]).unwrap(), bad);

        let saved: HotkeyBindingsFile =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.version, 1);
        assert_eq!(saved.bindings, default_hotkey_bindings());
    }
}
