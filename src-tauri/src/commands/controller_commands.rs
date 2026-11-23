use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use tauri::AppHandle;
use tauri::{Emitter, Manager};

use crate::models::ActiveProfileChanged;
use crate::models::AppError;
use crate::models::AppErrorDto;
use crate::models::ControllerInfo;
use crate::models::ControllerProfile;
use crate::models::VendorProfile;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

fn sanitize_name(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect::<String>()
}

/// Temp file then rename so a crash mid-write cannot truncate the previous JSON.
/// If rename cannot replace an existing destination (Windows / OneDrive), fall
/// back to a direct write and remove the temp file.
fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, contents)?;
    if fs::rename(&tmp_path, path).is_err() {
        fs::write(path, contents)?;
        fs::remove_file(&tmp_path).ok();
    }
    Ok(())
}

fn profiles_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    let mut dir = app
        .path()
        .app_data_dir()
        .map_err(|e| AppError::Internal(format!("Failed to resolve app data dir: {e}")))?;
    dir.push("profiles");
    Ok(dir)
}

#[tauri::command]
pub async fn save_controller_profile(app: AppHandle, profile: ControllerProfile) -> CmdResult<()> {
    let dir = profiles_dir(&app)?;
    fs::create_dir_all(&dir)
        .map_err(|e| AppError::Internal(format!("Failed to create profiles dir: {e}")))?;

    let mut path = dir;
    path.push(format!("{}.json", sanitize_name(&profile.name)));

    let json = serde_json::to_string_pretty(&profile)
        .map_err(|e| AppError::Internal(format!("Serialization error: {e}")))?;
    write_atomic(&path, &json)
        .map_err(|e| AppError::Internal(format!("Failed to write profile: {e}")))?;

    // Register the controller display name so connect/disconnect sounds play
    let state = app.state::<AppState>();
    if let Ok(mut names) = state.configured_controller_names.write() {
        names.insert(profile.controller_id);
    }

    Ok(())
}

#[tauri::command]
pub async fn load_controller_profile(app: AppHandle, name: String) -> CmdResult<ControllerProfile> {
    let mut path = profiles_dir(&app)?;
    path.push(format!("{}.json", sanitize_name(&name)));

    let json = fs::read_to_string(&path)
        .map_err(|e| AppError::Internal(format!("Failed to read profile '{name}': {e}")))?;
    let profile: ControllerProfile = serde_json::from_str(&json).map_err(|e| {
        AppError::ProfileParseError(format!("Failed to parse profile '{name}': {e}"))
    })?;
    Ok(profile)
}

#[tauri::command]
pub async fn list_controller_profiles(app: AppHandle) -> CmdResult<Vec<String>> {
    let dir = profiles_dir(&app)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut profiles: Vec<String> = Vec::new();
    let entries = fs::read_dir(&dir)
        .map_err(|e| AppError::Internal(format!("Failed to list profiles: {e}")))?;

    for entry in entries {
        let entry = entry.map_err(|e| AppError::Internal(format!("Failed to read entry: {e}")))?;
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            // Prefer the human-readable `name` field from the JSON (not the sanitized filename).
            let label = fs::read_to_string(&path)
                .ok()
                .and_then(|json| serde_json::from_str::<ControllerProfile>(&json).ok())
                .map(|p| p.name)
                .filter(|n| !n.trim().is_empty())
                .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()));
            if let Some(name) = label {
                profiles.push(name);
            }
        }
    }

    profiles.sort();
    profiles.dedup();
    Ok(profiles)
}

#[tauri::command]
pub fn list_controllers(state: tauri::State<'_, AppState>) -> CmdResult<Vec<ControllerInfo>> {
    let service = state
        .input_service
        .read()
        .map_err(|e| AppError::Internal(format!("Lock error: {e}")))?;
    Ok(service.list_controllers())
}

fn vendor_profiles_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    let mut dir = app
        .path()
        .app_data_dir()
        .map_err(|e| AppError::Internal(format!("Failed to resolve app data dir: {e}")))?;
    dir.push("controller-profiles");
    Ok(dir)
}

fn sanitize_vid_pid(vid_pid: &str) -> String {
    vid_pid.replace(':', "_")
}

#[allow(dead_code)]
fn desanitize_vid_pid(filename: &str) -> String {
    filename.replace('_', ":")
}

/// List of common HID axis names that should be shown as suggestions.
const COMMON_AXIS_NAMES: &[&str] = &[
    "left_x",
    "left_y",
    "right_x",
    "right_y",
    "lt",
    "rt",
    "dpad_x",
    "dpad_y",
    "left_stick_x",
    "left_stick_y",
    "right_stick_x",
    "right_stick_y",
    "accel_x",
    "accel_y",
    "accel_z",
    "gyro_x",
    "gyro_y",
    "gyro_z",
    "touch_x",
    "touch_y",
    "battery",
    "temperature",
];

#[tauri::command]
pub fn has_vendor_profile(app: AppHandle, vid_pid: String) -> CmdResult<bool> {
    let dir = vendor_profiles_dir(&app)?;
    let mut path = dir;
    path.push(format!("{}.json", sanitize_vid_pid(&vid_pid)));
    Ok(path.exists())
}

#[tauri::command]
pub fn load_vendor_profile(app: AppHandle, vid_pid: String) -> CmdResult<VendorProfile> {
    let dir = vendor_profiles_dir(&app)?;
    let mut path = dir;
    path.push(format!("{}.json", sanitize_vid_pid(&vid_pid)));
    let json = fs::read_to_string(&path).map_err(|e| {
        AppError::Internal(format!("Failed to read vendor profile '{vid_pid}': {e}"))
    })?;
    serde_json::from_str(&json).map_err(|e| {
        AppErrorDto::from(AppError::ProfileParseError(format!(
            "Failed to parse vendor profile '{vid_pid}': {e}"
        )))
    })
}

#[tauri::command]
pub fn save_vendor_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    vid_pid: String,
    profile: VendorProfile,
) -> CmdResult<()> {
    let dir = vendor_profiles_dir(&app)?;
    fs::create_dir_all(&dir)
        .map_err(|e| AppError::Internal(format!("Failed to create vendor profiles dir: {e}")))?;
    let mut path = dir;
    path.push(format!("{}.json", sanitize_vid_pid(&vid_pid)));
    let json = serde_json::to_string_pretty(&profile)
        .map_err(|e| AppError::Internal(format!("Serialization error: {e}")))?;
    write_atomic(&path, &json)
        .map_err(|e| AppError::Internal(format!("Failed to write vendor profile: {e}")))?;

    // Update in-memory state so list_controllers returns correct has_vendor_profile
    if let Ok(service) = state.input_service.read() {
        service.set_vendor_profile_flag(&vid_pid, true);
        service.vendor_profiles_dirty.store(true, Ordering::SeqCst);
        let list = service.list_controllers();
        let _ = app.emit("controller-list-changed", list);
    }

    Ok(())
}

#[tauri::command]
pub fn list_common_axis_names() -> CmdResult<Vec<String>> {
    Ok(COMMON_AXIS_NAMES.iter().map(|s| s.to_string()).collect())
}

#[tauri::command]
pub fn open_profiles_folder(app: AppHandle) -> CmdResult<()> {
    let dir = profiles_dir(&app)?;
    if !dir.exists() {
        fs::create_dir_all(&dir)
            .map_err(|e| AppError::Internal(format!("Failed to create profiles dir: {e}")))?;
    }

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| AppError::Internal(format!("Failed to open explorer: {e}")))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| AppError::Internal(format!("Failed to open Finder: {e}")))?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| AppError::Internal(format!("Failed to open file manager: {e}")))?;
    }

    Ok(())
}

/// Stable key for last-used profile map: `VID:PID` from `VID:PID_N` or raw id.
/// Survives reconnects; display names and poll-instance suffixes do not.
pub fn stable_controller_key(controller_id: &str) -> String {
    controller_id
        .split('_')
        .next()
        .unwrap_or(controller_id)
        .to_ascii_uppercase()
}

/// Path to the last-used-profiles mapping file
fn last_used_profiles_path(app: &AppHandle) -> CmdResult<PathBuf> {
    let mut dir = app
        .path()
        .app_data_dir()
        .map_err(|e| AppError::Internal(format!("Failed to resolve app data dir: {e}")))?;
    dir.push("last_used_profiles.json");
    Ok(dir)
}

/// Load the last-used-profiles mapping from disk (key = VID:PID, value = profile name).
fn load_last_used_profiles(app: &AppHandle) -> HashMap<String, String> {
    let path = match last_used_profiles_path(app) {
        Ok(p) => p,
        Err(_) => return HashMap::new(),
    };
    let json = match fs::read_to_string(&path) {
        Ok(j) => j,
        Err(_) => return HashMap::new(),
    };
    serde_json::from_str(&json).unwrap_or_default()
}

/// Save the last-used-profiles mapping to disk
fn save_last_used_profiles(app: &AppHandle, mapping: &HashMap<String, String>) -> CmdResult<()> {
    let path = last_used_profiles_path(app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| AppError::Internal(format!("Failed to create app data dir: {e}")))?;
    }
    let json = serde_json::to_string_pretty(mapping)
        .map_err(|e| AppError::Internal(format!("Serialization error: {e}")))?;
    write_atomic(&path, &json)
        .map_err(|e| AppError::Internal(format!("Failed to write last-used profiles: {e}")))?;
    Ok(())
}

#[tauri::command]
pub async fn set_active_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    controller_id: String,
    profile_name: String,
) -> CmdResult<()> {
    // Load profile from disk
    let mut path = profiles_dir(&app)?;
    path.push(format!("{}.json", sanitize_name(&profile_name)));
    let json = fs::read_to_string(&path)
        .map_err(|e| AppError::Internal(format!("Failed to read profile '{profile_name}': {e}")))?;
    let profile: ControllerProfile = serde_json::from_str(&json).map_err(|e| {
        AppError::ProfileParseError(format!("Failed to parse profile '{profile_name}': {e}"))
    })?;

    // Runtime map is per connected instance (full controller_id).
    if let Ok(mut profiles) = state.active_profiles.write() {
        profiles.insert(controller_id.clone(), profile);
    }

    // Persist last-used under stable VID:PID so auto-activate works after restart.
    let key = stable_controller_key(&controller_id);
    let mut mapping = load_last_used_profiles(&app);
    mapping.insert(key, profile_name.clone());
    let _ = save_last_used_profiles(&app, &mapping);

    let _ = app.emit(
        crate::events::ACTIVE_PROFILE_CHANGED,
        ActiveProfileChanged {
            controller_id,
            profile_name: Some(profile_name),
        },
    );

    Ok(())
}

#[tauri::command]
pub async fn clear_active_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    controller_id: String,
) -> CmdResult<()> {
    if let Ok(mut profiles) = state.active_profiles.write() {
        profiles.remove(&controller_id);
    }
    let _ = app.emit(
        crate::events::ACTIVE_PROFILE_CHANGED,
        ActiveProfileChanged {
            controller_id,
            profile_name: None,
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{stable_controller_key, write_atomic};
    use std::path::{Path, PathBuf};

    fn scratch_file(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "argus_cfg_{label}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("profile.json")
    }

    fn assert_no_tmp(path: &Path) {
        let tmp = path.with_extension("json.tmp");
        assert!(!tmp.exists(), "save left {}", tmp.display());
    }

    #[test]
    fn atomic_write_round_trips_and_leaves_no_tmp() {
        let path = scratch_file("roundtrip");
        let contents = "{\"name\":\"a\"}";
        write_atomic(&path, contents).unwrap();
        assert_no_tmp(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn atomic_write_replaces_existing_target() {
        let path = scratch_file("replace");
        write_atomic(&path, "first").unwrap();
        write_atomic(&path, "second").unwrap();
        assert_no_tmp(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn atomic_write_preplanted_stale_tmp_does_not_break_save() {
        let path = scratch_file("stale");
        std::fs::write(&path, "old").unwrap();
        std::fs::write(path.with_extension("json.tmp"), "STALE").unwrap();
        write_atomic(&path, "new").unwrap();
        assert_no_tmp(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// In-place `std::fs::write` keeps the same inode. Atomic replace publishes a new one.
    #[cfg(unix)]
    #[test]
    fn atomic_write_replaces_existing_file_without_truncating_in_place() {
        use std::os::unix::fs::MetadataExt;

        let path = scratch_file("inode");
        write_atomic(&path, "first").unwrap();
        let before = std::fs::metadata(&path).unwrap().ino();
        write_atomic(&path, "second").unwrap();
        let after = std::fs::metadata(&path).unwrap().ino();
        assert_ne!(
            before, after,
            "write truncated the existing file in place (inode unchanged)"
        );
        assert_no_tmp(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn stable_key_strips_instance_suffix() {
        assert_eq!(stable_controller_key("054C:09CC_0"), "054C:09CC");
        assert_eq!(stable_controller_key("054C:09CC_1"), "054C:09CC");
    }

    #[test]
    fn stable_key_preserves_vid_pid() {
        assert_eq!(stable_controller_key("054C:09CC"), "054C:09CC");
    }

    #[test]
    fn stable_key_uppercases() {
        assert_eq!(stable_controller_key("054c:09cc_0"), "054C:09CC");
    }
}
