use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use tauri::AppHandle;
use tauri::{Emitter, Manager};

use crate::models::persist::write_atomic;
use crate::models::ActiveProfileChanged;
use crate::models::AppError;
use crate::models::AppErrorDto;
use crate::models::ControllerInfo;
use crate::models::ControllerProfile;
use crate::models::VendorProfile;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

static CONTROLLER_PROFILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Proof that the process-wide controller profile lock is held.
struct ControllerProfileLock {
    _guard: std::sync::MutexGuard<'static, ()>,
}

fn controller_profile_lock() -> ControllerProfileLock {
    ControllerProfileLock {
        _guard: CONTROLLER_PROFILE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
    }
}

async fn run_profile_io<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> CmdResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| {
        AppError::Internal(format!("controller profile task failed: {e}")).into()
    })
}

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
    let lock = controller_profile_lock();
    save_profile_to_dir_locked(dir, profile, &lock)
}

fn save_profile_to_dir_locked(
    dir: &Path,
    profile: &ControllerProfile,
    lock: &ControllerProfileLock,
) -> CmdResult<()> {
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
    write_profile_locked(&path, &json, lock)
        .map_err(|e| AppError::Internal(format!("Failed to write profile: {e}")).into())
}

fn write_profile_locked(
    path: &Path,
    json: &str,
    _lock: &ControllerProfileLock,
) -> std::io::Result<()> {
    write_atomic(path, json)
}

#[tauri::command]
pub async fn save_controller_profile(app: AppHandle, profile: ControllerProfile) -> CmdResult<()> {
    let dir = profiles_dir(&app)?;
    let controller_id = profile.controller_id.clone();
    run_profile_io(move || save_profile_to_dir(&dir, &profile)).await??;

    // Register the controller display name so connect/disconnect sounds play
    let state = app.state::<AppState>();
    if let Ok(mut names) = state.configured_controller_names.write() {
        names.insert(controller_id);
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

fn quarantine_corrupt(path: &Path, reason: &str, _lock: &ControllerProfileLock) {
    match crate::models::persist::quarantine_corrupt_file(path, "last_used_profiles.json") {
        Ok(backup) => tracing::warn!(
            path = %backup.display(),
            "Quarantined unreadable last_used_profiles.json ({reason})"
        ),
        Err(e) => tracing::warn!(
            path = %path.display(),
            "Failed to quarantine corrupt last_used_profiles.json: {e} ({reason})"
        ),
    }
}

/// Load the mapping at the given path for read-modify-write. A missing file yields an empty map; an
/// unreadable or corrupt file is renamed aside with a .corrupt-<unix_secs>
/// suffix first so the next save does not silently overwrite the other
/// controllers' entries.
fn load_last_used_profiles_locked(
    path: &Path,
    lock: &ControllerProfileLock,
) -> HashMap<String, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return HashMap::new(),
        Err(e) => {
            quarantine_corrupt(path, &format!("read error: {e}"), lock);
            return HashMap::new();
        }
    };
    let json = match String::from_utf8(bytes) {
        Ok(json) => json,
        Err(e) => {
            quarantine_corrupt(path, &format!("invalid UTF-8: {e}"), lock);
            return HashMap::new();
        }
    };
    match serde_json::from_str(&json) {
        Ok(mapping) => mapping,
        Err(e) => {
            quarantine_corrupt(path, &format!("parse error: {e}"), lock);
            HashMap::new()
        }
    }
}

/// Save the last-used-profiles mapping to disk
fn save_last_used_profiles_locked(
    path: &Path,
    mapping: &HashMap<String, String>,
    lock: &ControllerProfileLock,
) -> CmdResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| AppError::Internal(format!("Failed to create app data dir: {e}")))?;
    }
    let json = serde_json::to_string_pretty(mapping)
        .map_err(|e| AppError::Internal(format!("Serialization error: {e}")))?;
    write_profile_locked(path, &json, lock)
        .map_err(|e| AppError::Internal(format!("Failed to write last-used profiles: {e}")))?;
    Ok(())
}

/// Load (and quarantine if corrupt) the last-used mapping for the Windows input service.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn load_last_used_profiles(path: &Path) -> HashMap<String, String> {
    let lock = controller_profile_lock();
    load_last_used_profiles_locked(path, &lock)
}

fn record_last_used_in_dir(dir: &Path, key: &str, profile_name: &str) -> CmdResult<()> {
    let lock = controller_profile_lock();
    let path = dir.join("last_used_profiles.json");
    let mut mapping = load_last_used_profiles_locked(&path, &lock);
    mapping.insert(key.to_string(), profile_name.to_string());
    save_last_used_profiles_locked(&path, &mapping, &lock)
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
    let profile = {
        let profile_name = profile_name.clone();
        run_profile_io(move || -> CmdResult<ControllerProfile> {
            let json = fs::read_to_string(&path).map_err(|e| {
                AppError::Internal(format!("Failed to read profile '{profile_name}': {e}"))
            })?;
            serde_json::from_str(&json).map_err(|e| {
                AppError::ProfileParseError(format!(
                    "Failed to parse profile '{profile_name}': {e}"
                ))
                .into()
            })
        })
        .await??
    };

    // Runtime map is per connected instance (full controller_id).
    if let Ok(mut profiles) = state.active_profiles.write() {
        profiles.insert(controller_id.clone(), profile);
    }

    // Persist last-used under stable VID:PID so auto-activate works after restart.
    let key = stable_controller_key(&controller_id);
    if let Ok(path) = last_used_profiles_path(&app) {
        if let Some(dir) = path.parent().map(Path::to_path_buf) {
            let profile_name = profile_name.clone();
            // Persistence remains best-effort; activation succeeds without it.
            if let Err(e) = run_profile_io(move || {
                if let Err(e) = record_last_used_in_dir(&dir, &key, &profile_name) {
                    tracing::warn!(error = ?e, "Failed to record last-used controller profile");
                }
            })
            .await
            {
                tracing::warn!(error = ?e, "Failed to record last-used controller profile");
            }
        }
    }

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
        assert!(load_last_used_for_test(&path).is_empty());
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
            assert!(load_last_used_for_test(&path).is_empty());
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
        assert!(load_last_used_for_test(&path).is_empty());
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
        let mapping = load_last_used_for_test(&path);
        assert_eq!(
            mapping.get("1234:5678").map(String::as_str),
            Some("Studio A")
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
        assert!(corrupt_backups(dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn load_last_used_for_test(path: &Path) -> std::collections::HashMap<String, String> {
        let lock = super::controller_profile_lock();
        super::load_last_used_profiles_locked(path, &lock)
    }

    #[test]
    fn concurrent_last_used_profile_writes_keep_both_controllers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last_used_profiles.json");
        let barrier = std::sync::Barrier::new(3);
        let rounds = 20;
        let mut failure = None;

        std::thread::scope(|scope| {
            for (key, name) in [("054C:09CC", "Studio A"), ("045E:028E", "Studio B")] {
                let (dir, barrier) = (dir.path(), &barrier);
                scope.spawn(move || {
                    for _ in 0..rounds {
                        barrier.wait();
                        let _ = super::record_last_used_in_dir(dir, key, name);
                        barrier.wait();
                    }
                });
            }
            for round in 0..rounds {
                let reset = std::fs::remove_file(&path);
                let reset_ok = reset.is_ok()
                    || reset.unwrap_err().kind() == std::io::ErrorKind::NotFound;
                barrier.wait();
                barrier.wait();
                let saved: std::collections::HashMap<String, String> = std::fs::read(&path)
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default();
                if failure.is_none()
                    && (!reset_ok
                        || saved.get("054C:09CC").map(String::as_str) != Some("Studio A")
                        || saved.get("045E:028E").map(String::as_str) != Some("Studio B"))
                {
                    failure = Some((round, saved));
                }
            }
        });
        assert!(failure.is_none(), "lost last-used profile: {failure:?}");
    }

    #[test]
    fn concurrent_profile_saves_with_colliding_file_names_do_not_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let barrier = std::sync::Barrier::new(3);
        let rounds = 20;
        let results = std::sync::Mutex::new(Vec::new());
        let mut failures = Vec::new();

        std::thread::scope(|scope| {
            for name in ["Studio A", "studio-a"] {
                let (dir, barrier, results) = (dir.path(), &barrier, &results);
                scope.spawn(move || {
                    for _ in 0..rounds {
                        barrier.wait();
                        let result = save_profile_to_dir(dir, &profile(name, name));
                        results.lock().unwrap().push((name, result.is_ok()));
                        barrier.wait();
                    }
                });
            }
            for round in 0..rounds {
                barrier.wait();
                barrier.wait();
                let done = std::mem::take(&mut *results.lock().unwrap());
                let winners: Vec<_> = done.iter().filter(|(_, ok)| *ok).map(|(n, _)| *n).collect();
                let saved = std::fs::read(dir.path().join("studio_a.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice::<ControllerProfile>(&b).ok());
                if winners.len() != 1
                    || saved.as_ref().map(|p| p.name.as_str()) != winners.first().copied()
                {
                    failures.push(format!("round {round}: {done:?}, saved {:?}", saved.map(|p| p.name)));
                }
                let _ = std::fs::remove_file(dir.path().join("studio_a.json"));
            }
        });
        assert!(failures.is_empty(), "colliding saves: {failures:?}");
    }

    #[test]
    fn recording_last_used_profile_quarantines_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last_used_profiles.json");
        let bad = b"{not json";
        std::fs::write(&path, bad).unwrap();

        super::record_last_used_in_dir(dir.path(), "054C:09CC", "Studio A").unwrap();

        let backups = corrupt_backups(dir.path());
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(&backups[0]).unwrap(), bad);
        let saved = load_last_used_for_test(&path);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved.get("054C:09CC").map(String::as_str), Some("Studio A"));
    }

    #[test]
    fn shared_last_used_load_waits_for_controller_profile_lock() {
        for initial in ["{not json", r#"{"1234:5678":"Old"}"#] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("last_used_profiles.json");
            std::fs::write(&path, initial).unwrap();

            let lock = super::controller_profile_lock();
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let reader_path = path.clone();
            let reader = std::thread::spawn(move || {
                let _ = done_tx.send(super::load_last_used_profiles(&reader_path));
            });
            let early = done_rx.recv_timeout(std::time::Duration::from_millis(200));
            let while_locked = std::fs::read_to_string(&path);
            let backups_while_locked = corrupt_backups(dir.path());

            // Simulate the lock holder replacing the mapping before releasing it.
            let written = std::fs::write(&path, r#"{"1234:5678":"New"}"#);
            drop(lock);
            reader.join().unwrap();

            assert!(matches!(
                early,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ));
            assert_eq!(while_locked.unwrap(), initial);
            assert!(backups_while_locked.is_empty());
            written.unwrap();
            let mapping = done_rx.recv().unwrap();
            assert_eq!(mapping.get("1234:5678").map(String::as_str), Some("New"));
            assert!(corrupt_backups(dir.path()).is_empty());
        }
    }

    #[test]
    fn shared_last_used_load_quarantines_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last_used_profiles.json");
        let bad = b"{not json";
        std::fs::write(&path, bad).unwrap();

        let mapping = super::load_last_used_profiles(&path);
        assert!(mapping.is_empty());
        assert!(!path.exists(), "corrupt file should be renamed away");
        let backups = corrupt_backups(dir.path());
        assert_eq!(backups.len(), 1, "expected one corrupt backup: {backups:?}");
        assert_eq!(std::fs::read(&backups[0]).unwrap(), bad);

        super::record_last_used_in_dir(dir.path(), "1234:5678", "Studio A").unwrap();
        let mapping = super::load_last_used_profiles(&path);
        assert_eq!(
            mapping.get("1234:5678").map(String::as_str),
            Some("Studio A")
        );
    }
}
