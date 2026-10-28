//! Hotkey binding IPC (EPIC-008).

use std::collections::HashMap;
use std::path::PathBuf;

use tauri::{AppHandle, Manager};

use crate::models::{
    default_hotkey_bindings, find_chord_conflict, load_hotkey_bindings, save_hotkey_bindings,
    HotkeyBindingsFile, HotkeyChord, SetHotkeyResult,
};

fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data dir: {e}"))
}

#[tauri::command]
pub async fn get_hotkey_bindings(app: AppHandle) -> Result<HashMap<String, HotkeyChord>, String> {
    let dir = app_data_dir(&app)?;
    let file = load_hotkey_bindings(&dir)?;
    Ok(file.bindings)
}

/// Assign `chord` to `action`. If another action owns the chord, it is cleared (replace).
#[tauri::command]
pub async fn set_hotkey_binding(
    app: AppHandle,
    action: String,
    chord: HotkeyChord,
) -> Result<SetHotkeyResult, String> {
    let action = action.trim().to_string();
    if action.is_empty() {
        return Err("Action name is empty".into());
    }
    let chord = chord
        .canonicalize()
        .ok_or_else(|| "Invalid chord (empty key or modifier-only)".to_string())?;

    let dir = app_data_dir(&app)?;
    let mut file = load_hotkey_bindings(&dir)?;
    let replaced = find_chord_conflict(&file.bindings, &chord, Some(&action));
    if let Some(ref other) = replaced {
        file.bindings.remove(other);
    }
    file.bindings.insert(action, chord);
    file.version = 1;
    save_hotkey_bindings(&dir, &file)?;
    Ok(SetHotkeyResult {
        bindings: file.bindings,
        replaced_action: replaced,
    })
}

#[tauri::command]
pub async fn clear_hotkey_binding(
    app: AppHandle,
    action: String,
) -> Result<HashMap<String, HotkeyChord>, String> {
    let action = action.trim().to_string();
    let dir = app_data_dir(&app)?;
    let mut file = load_hotkey_bindings(&dir)?;
    file.bindings.remove(&action);
    save_hotkey_bindings(&dir, &file)?;
    Ok(file.bindings)
}

#[tauri::command]
pub async fn reset_hotkey_defaults(
    app: AppHandle,
) -> Result<HashMap<String, HotkeyChord>, String> {
    let dir = app_data_dir(&app)?;
    let file = HotkeyBindingsFile {
        version: 1,
        bindings: default_hotkey_bindings(),
    };
    save_hotkey_bindings(&dir, &file)?;
    Ok(file.bindings)
}
