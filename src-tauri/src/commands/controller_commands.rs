use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use tauri::AppHandle;
use tauri::{Emitter, Manager};

use crate::models::hotkeys::write_atomic;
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

fn profiles_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    let mut dir = app
        .path()
        .app_data_dir()
        .map_err(|e| AppError::Internal(format!("Failed to resolve app data dir: {e}")))?;
    dir.push("profiles");
    Ok(dir)
}

/// Write the profile to the profiles dir as a sanitized file name.
///
/// Different names can sanitize to the same file (e.g. "Studio A" and
/// "studio-a"). If the target file already holds a parseable profile whose
/// trimmed name differs, refuse instead of silently overwriting it. An
/// unreadable or unparseable existing file is overwritten as before.
fn save_profile_to_dir(dir: &std::path::Path, profile: &ControllerProfile) -> CmdResult<()> {
    fs::create_dir_all(dir)
        .map_err(|e| AppError::Internal(format!("Failed to create profiles dir: {e}")))?;

    let path = dir.join(format!("{}.json", sanitize_name(&profile.name)));

    if let Some(existing) = fs::read_to_string(&path)
        .ok()
        .and_then(|json| serde_json::from_str::<ControllerProfile>(&json).ok())
    {
        if existing.name.trim() != profile.name.trim() {
            return Err(AppError::Internal(format!(
                "A different profile '{}' already uses this file name; choose another name",
                existing.name.trim()
            ))
            .into());
        }
    }

    let json = serde_json::to_string_pretty(&profile)
        .map_err(|e| AppError::Internal(format!("Serialization error: {e}")))?;
    write_atomic(&path, &json)
        .map_err(|e| AppError::Internal(format!("Failed to write profile: {e}")))?;
    Ok(())
}

#[tauri::command]
pub async fn save_controller_profile(app: AppHandle, profile: ControllerProfile) -> CmdResult<()> {
    let dir = profiles_dir(&app)?;
    save_profile_to_dir(&dir, &profile)?;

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
    load_last_used_profiles_from_path(&path)
}

fn corrupt_backup_path(path: &Path) -> PathBuf {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let base = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("last_used_profiles.json");
    let mut candidate = parent.join(format!("{base}.corrupt-{secs}"));
    let mut n = 1u32;
    while candidate.exists() && n < 10_000 {
        candidate = parent.join(format!("{base}.corrupt-{secs}-{n}"));
        n += 1;
    }
    candidate
}

fn quarantine_corrupt(path: &Path, reason: &str) {
    let backup = corrupt_backup_path(path);
    match fs::rename(path, &backup) {
        Ok(()) => tracing::warn!(
            path = %backup.display(),
            "Quarantined unreadable last_used_profiles.json ({reason})"
        ),
        Err(e) => tracing::warn!(
            path = %path.display(),
            "Failed to quarantine corrupt last_used_profiles.json: {e} ({reason})"
        ),
    }
}

/// Load the mapping at the given path. A missing file yields an empty map; an
/// unreadable or corrupt file is renamed aside with a .corrupt-<unix_secs>
/// suffix first so the next save does not silently overwrite the other
/// controllers' entries.
fn load_last_used_profiles_from_path(path: &Path) -> HashMap<String, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return HashMap::new(),
        Err(e) => {
            quarantine_corrupt(path, &format!("read error: {e}"));
            return HashMap::new();
        }
    };
    let json = match String::from_utf8(bytes) {
        Ok(json) => json,
        Err(e) => {
            quarantine_corrupt(path, &format!("invalid UTF-8: {e}"));
            return HashMap::new();
        }
    };
    match serde_json::from_str(&json) {
        Ok(mapping) => mapping,
        Err(e) => {
            quarantine_corrupt(path, &format!("parse error: {e}"));
            HashMap::new()
        }
    }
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
    use super::{sanitize_name, save_profile_to_dir, stable_controller_key, write_atomic};
    use crate::models::ControllerProfile;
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

    fn profile(name: &str, controller_id: &str) -> ControllerProfile {
        ControllerProfile {
            name: name.into(),
            controller_id: controller_id.into(),
            ..ControllerProfile::default()
        }
    }

    fn profiles_dir_for(label: &str) -> PathBuf {
        scratch_file(label).parent().unwrap().to_path_buf()
    }

    fn read_saved(dir: &Path, name: &str) -> ControllerProfile {
        let path = dir.join(format!("{}.json", sanitize_name(name)));
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn save_rejects_different_profile_with_same_sanitized_name() {
        let dir = profiles_dir_for("collision_reject");
        save_profile_to_dir(&dir, &profile("Studio A", "a")).unwrap();

        let err = save_profile_to_dir(&dir, &profile("studio-a", "b")).unwrap_err();
        assert!(
            err.message.contains(
                "A different profile 'Studio A' already uses this file name; choose another name"
            ),
            "unexpected message: {}",
            err.message
        );

        let saved = read_saved(&dir, "Studio A");
        assert_eq!(saved.name, "Studio A");
        assert_eq!(saved.controller_id, "a");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_same_name_overwrites() {
        let dir = profiles_dir_for("collision_same");
        // Seed studio_a.json with a padded stored name so the trimmed-equal path is hit.
        let seeded = serde_json::to_string_pretty(&profile(" Studio A ", "a")).unwrap();
        std::fs::write(dir.join("studio_a.json"), seeded).unwrap();

        save_profile_to_dir(&dir, &profile("Studio A", "b")).unwrap();
        assert_eq!(read_saved(&dir, "Studio A").controller_id, "b");

        save_profile_to_dir(&dir, &profile("Studio A", "c")).unwrap();
        assert_eq!(read_saved(&dir, "Studio A").controller_id, "c");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_new_name_writes_file() {
        let dir = profiles_dir_for("collision_new");
        save_profile_to_dir(&dir, &profile("Fresh", "a")).unwrap();
        assert!(dir.join("fresh.json").exists());
        assert_eq!(read_saved(&dir, "Fresh").name, "Fresh");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_over_unreadable_existing_file_still_writes() {
        let dir = profiles_dir_for("collision_unreadable");
        let path = dir.join("studio_a.json");

        std::fs::write(&path, "{not json").unwrap();
        save_profile_to_dir(&dir, &profile("Studio A", "a")).unwrap();
        assert_eq!(read_saved(&dir, "Studio A").name, "Studio A");

        std::fs::write(&path, [0xff, 0xfe, 0xfd]).unwrap();
        save_profile_to_dir(&dir, &profile("Studio A", "b")).unwrap();
        assert_eq!(read_saved(&dir, "Studio A").controller_id, "b");
        let _ = std::fs::remove_dir_all(&dir);
    }
    fn last_used_path(label: &str) -> PathBuf {
        scratch_file(label)
            .parent()
            .unwrap()
            .join("last_used_profiles.json")
    }

    fn corrupt_backups(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("last_used_profiles.json.corrupt-"))
            })
            .collect()
    }

    #[test]
    fn missing_last_used_profiles_returns_empty_without_backup() {
        let path = last_used_path("lup_missing");
        let dir = path.parent().unwrap();
        assert!(super::load_last_used_profiles_from_path(&path).is_empty());
        assert!(!path.exists());
        assert!(corrupt_backups(dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_last_used_profiles_is_quarantined_and_returns_empty() {
        for (label, contents) in [
            ("lup_corrupt_json", b"{not json".to_vec()),
            ("lup_corrupt_utf8", vec![0xff, 0xfe, 0xfd]),
        ] {
            let path = last_used_path(label);
            let dir = path.parent().unwrap();
            std::fs::write(&path, &contents).unwrap();
            assert!(super::load_last_used_profiles_from_path(&path).is_empty());
            assert!(!path.exists(), "corrupt file should be renamed away");
            let backups = corrupt_backups(dir);
            assert_eq!(backups.len(), 1, "expected one corrupt backup: {backups:?}");
            assert_eq!(std::fs::read(&backups[0]).unwrap(), contents);
            let _ = std::fs::remove_dir_all(dir);
        }

        // Collision: pre-plant the unsuffixed name for a window of seconds.
        let path = last_used_path("lup_collision");
        let dir = path.parent().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        for secs in now - 2..=now + 5 {
            std::fs::write(
                dir.join(format!("last_used_profiles.json.corrupt-{secs}")),
                "old",
            )
            .unwrap();
        }
        std::fs::write(&path, "[1,2]").unwrap();
        assert!(super::load_last_used_profiles_from_path(&path).is_empty());
        assert!(!path.exists());
        let suffixed: Vec<_> = corrupt_backups(dir)
            .into_iter()
            .filter(|p| std::fs::read(p).unwrap() == b"[1,2]")
            .collect();
        assert_eq!(suffixed.len(), 1, "expected one suffixed backup");
        let name = suffixed[0].file_name().unwrap().to_str().unwrap();
        let tail = name.rsplit('-').next().unwrap();
        assert!(
            name.matches('-').count() >= 2 && tail.parse::<u32>().is_ok(),
            "expected collision suffix: {name}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn valid_last_used_profiles_is_loaded_without_quarantine() {
        let path = last_used_path("lup_valid");
        let dir = path.parent().unwrap();
        let contents = r#"{"1234:5678":"Studio A"}"#;
        std::fs::write(&path, contents).unwrap();
        let mapping = super::load_last_used_profiles_from_path(&path);
        assert_eq!(
            mapping.get("1234:5678").map(String::as_str),
            Some("Studio A")
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
        assert!(corrupt_backups(dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
