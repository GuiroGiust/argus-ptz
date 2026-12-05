//! Hotkey binding IPC (EPIC-008).

use std::collections::HashMap;
use std::path::PathBuf;

use tauri::{AppHandle, Manager};

use crate::models::{
    default_hotkey_bindings, find_chord_conflict, load_hotkey_bindings, save_hotkey_bindings,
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

#[tauri::command]
pub async fn get_hotkey_bindings(app: AppHandle) -> CmdResult<HashMap<String, HotkeyChord>> {
    let dir = app_data_dir(&app)?;
    let file = load_hotkey_bindings(&dir).map_err(AppError::Internal)?;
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
    let mut file = load_hotkey_bindings(&dir).map_err(AppError::Internal)?;
    let replaced = find_chord_conflict(&file.bindings, &chord, Some(&action));
    if let Some(ref other) = replaced {
        file.bindings.remove(other);
    }
    file.bindings.insert(action, chord);
    file.version = 1;
    save_hotkey_bindings(&dir, &file).map_err(AppError::Internal)?;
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
    let mut file = load_hotkey_bindings(&dir).map_err(AppError::Internal)?;
    file.bindings.remove(&action);
    save_hotkey_bindings(&dir, &file).map_err(AppError::Internal)?;
    Ok(file.bindings)
}

#[tauri::command]
pub async fn reset_hotkey_defaults(app: AppHandle) -> CmdResult<HashMap<String, HotkeyChord>> {
    let dir = app_data_dir(&app)?;
    let file = HotkeyBindingsFile {
        version: 1,
        bindings: default_hotkey_bindings(),
    };
    save_hotkey_bindings(&dir, &file).map_err(AppError::Internal)?;
    Ok(file.bindings)
}
