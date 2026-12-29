//! Keyboard hotkey bindings (EPIC-008).
//!
//! Chord identity uses `KeyboardEvent.code` strings (e.g. `KeyQ`, `Digit1`, `ArrowLeft`).
//! Display order is always Ctrl → Alt → Shift → key.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Simultaneous modifiers + one non-modifier key (`KeyboardEvent.code`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct HotkeyChord {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    /// `KeyboardEvent.code` (preferred) — e.g. `KeyQ`, `F1`, `ArrowUp`.
    pub key: String,
}

impl HotkeyChord {
    pub fn new(ctrl: bool, alt: bool, shift: bool, key: impl Into<String>) -> Self {
        Self {
            ctrl,
            alt,
            shift,
            key: key.into(),
        }
    }

    /// Normalize key token and drop empty / pure-modifier codes.
    pub fn canonicalize(mut self) -> Option<Self> {
        self.key = self.key.trim().to_string();
        if self.key.is_empty() || is_modifier_code(&self.key) {
            return None;
        }
        Some(self)
    }

    /// Human-readable chord: `Ctrl+Alt+Shift+T`.
    #[cfg(test)]
    pub fn display_string(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(4);
        if self.ctrl {
            parts.push("Ctrl".into());
        }
        if self.alt {
            parts.push("Alt".into());
        }
        if self.shift {
            parts.push("Shift".into());
        }
        parts.push(code_to_label(&self.key));
        parts.join("+")
    }
}

/// On-disk format for `{app_data}/HotkeyBindings.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HotkeyBindingsFile {
    #[serde(default = "default_version")]
    pub version: u32,
    /// action name → chord (only bound actions).
    #[serde(default)]
    pub bindings: HashMap<String, HotkeyChord>,
}

fn default_version() -> u32 {
    1
}

impl Default for HotkeyBindingsFile {
    fn default() -> Self {
        Self {
            version: 1,
            bindings: default_hotkey_bindings(),
        }
    }
}

/// Continuous PTZ hold actions (not in controller `DEFAULT_ACTIONS`).
#[cfg(test)]
pub const HOLD_ACTIONS: &[&str] = &[
    "Pan Left",
    "Pan Right",
    "Tilt Up",
    "Tilt Down",
    "Zoom In",
    "Zoom Out",
];

/// Seed matching the legacy `useKeyboardPtz` map (`KeyboardEvent.code`).
pub fn default_hotkey_bindings() -> HashMap<String, HotkeyChord> {
    let mut m = HashMap::new();
    m.insert("Tilt Up".into(), HotkeyChord::new(false, false, false, "ArrowUp"));
    m.insert(
        "Tilt Down".into(),
        HotkeyChord::new(false, false, false, "ArrowDown"),
    );
    m.insert(
        "Pan Left".into(),
        HotkeyChord::new(false, false, false, "ArrowLeft"),
    );
    m.insert(
        "Pan Right".into(),
        HotkeyChord::new(false, false, false, "ArrowRight"),
    );
    m.insert(
        "Zoom In".into(),
        HotkeyChord::new(false, false, false, "PageUp"),
    );
    m.insert(
        "Zoom Out".into(),
        HotkeyChord::new(false, false, false, "PageDown"),
    );
    m
}

/// True for Control*/Alt*/Shift*/Meta* codes that must never be the primary key.
pub fn is_modifier_code(code: &str) -> bool {
    matches!(
        code,
        "ControlLeft"
            | "ControlRight"
            | "AltLeft"
            | "AltRight"
            | "ShiftLeft"
            | "ShiftRight"
            | "MetaLeft"
            | "MetaRight"
            | "OSLeft"
            | "OSRight"
    )
}

/// Short label for UI (`KeyQ` → `Q`, `Digit1` → `1`, `ArrowLeft` → `←`).
#[cfg(test)]
pub fn code_to_label(code: &str) -> String {
    match code {
        "ArrowUp" => "↑".into(),
        "ArrowDown" => "↓".into(),
        "ArrowLeft" => "←".into(),
        "ArrowRight" => "→".into(),
        "PageUp" => "PageUp".into(),
        "PageDown" => "PageDown".into(),
        "Escape" => "Esc".into(),
        "Backspace" => "Backspace".into(),
        "Enter" => "Enter".into(),
        "Space" => "Space".into(),
        "Tab" => "Tab".into(),
        "Home" => "Home".into(),
        "End" => "End".into(),
        "Insert" => "Insert".into(),
        "Delete" => "Delete".into(),
        "NumpadAdd" => "Num+".into(),
        "NumpadSubtract" => "Num-".into(),
        "NumpadMultiply" => "Num*".into(),
        "NumpadDivide" => "Num/".into(),
        "Equal" => "=".into(),
        "Minus" => "-".into(),
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "/".into(),
        "Backslash" => "\\".into(),
        "Semicolon" => ";".into(),
        "Quote" => "'".into(),
        "BracketLeft" => "[".into(),
        "BracketRight" => "]".into(),
        "Backquote" => "`".into(),
        c if c.starts_with("Key") && c.len() == 4 => c[3..].to_string(),
        c if c.starts_with("Digit") && c.len() == 6 => c[5..].to_string(),
        c if c.starts_with("Numpad") && c.len() == 7 => format!("Num{}", &c[6..]),
        c if c.starts_with('F') && c.len() <= 3 && c[1..].chars().all(|ch| ch.is_ascii_digit()) => {
            c.to_string()
        }
        other => other.to_string(),
    }
}

/// Find action that already owns this chord (if any).
pub fn find_chord_conflict(
    bindings: &HashMap<String, HotkeyChord>,
    chord: &HotkeyChord,
    except_action: Option<&str>,
) -> Option<String> {
    bindings.iter().find_map(|(action, existing)| {
        if Some(action.as_str()) == except_action {
            return None;
        }
        if existing == chord {
            Some(action.clone())
        } else {
            None
        }
    })
}

pub fn hotkey_bindings_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("HotkeyBindings.json")
}

fn quarantine_corrupt(path: &Path, reason: &str) -> Result<(), String> {
    let backup = crate::models::persist::quarantine_corrupt_file(path, "HotkeyBindings.json")
        .map_err(|e| format!("{reason}; failed to quarantine corrupt HotkeyBindings.json: {e}"))?;
    tracing::warn!(
        path = %backup.display(),
        "Quarantined unreadable HotkeyBindings.json"
    );
    Ok(())
}

/// Read-only snapshot, safe to load without the hotkey lock because saves use write_atomic.
/// Returns defaults for an unreadable or corrupt file and leaves that file unchanged.
/// Never use this for read-modify-write; use [`load_hotkey_bindings_locked`] instead.
pub(crate) fn load_hotkey_bindings_snapshot(app_data_dir: &Path) -> Result<HotkeyBindingsFile, String> {
    load_hotkey_bindings_with(app_data_dir, None)
}

fn load_hotkey_bindings_with(
    app_data_dir: &Path,
    lock: Option<&HotkeyFileLock>,
) -> Result<HotkeyBindingsFile, String> {
    let path = hotkey_bindings_path(app_data_dir);
    if !path.exists() {
        return Ok(HotkeyBindingsFile::default());
    }
    let json = match std::fs::read_to_string(&path) {
        Ok(json) => json,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(HotkeyBindingsFile::default());
        }
        Err(e) => {
            let reason = format!("Failed to read HotkeyBindings.json: {e}");
            if lock.is_some() {
                quarantine_corrupt(&path, &reason)?;
            }
            return Ok(HotkeyBindingsFile::default());
        }
    };
    let mut file: HotkeyBindingsFile = match serde_json::from_str(&json) {
        Ok(file) => file,
        Err(e) => {
            let reason = format!("Failed to parse HotkeyBindings.json: {e}");
            if lock.is_some() {
                quarantine_corrupt(&path, &reason)?;
            }
            return Ok(HotkeyBindingsFile::default());
        }
    };
    // Drop invalid chords.
    file.bindings
        .retain(|_, c| c.clone().canonicalize().is_some());
    Ok(file)
}

pub(crate) use crate::models::persist::write_atomic;

static HOTKEY_FILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Proof that the process-wide hotkey lock is held.
pub struct HotkeyFileLock {
    _guard: std::sync::MutexGuard<'static, ()>,
}

pub(crate) fn hotkey_file_lock() -> HotkeyFileLock {
    HotkeyFileLock {
        _guard: HOTKEY_FILE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
    }
}

/// Load bindings for read-modify-write, quarantining an unreadable or corrupt file.
pub(crate) fn load_hotkey_bindings_locked(
    app_data_dir: &Path,
    lock: &HotkeyFileLock,
) -> Result<HotkeyBindingsFile, String> {
    load_hotkey_bindings_with(app_data_dir, Some(lock))
}

pub fn save_hotkey_bindings(
    app_data_dir: &Path,
    file: &HotkeyBindingsFile,
    _lock: &HotkeyFileLock,
) -> Result<(), String> {
    std::fs::create_dir_all(app_data_dir)
        .map_err(|e| format!("Failed to create app data dir: {e}"))?;
    let path = hotkey_bindings_path(app_data_dir);
    let json = serde_json::to_string_pretty(file)
        .map_err(|e| format!("Failed to serialize hotkeys: {e}"))?;
    write_atomic(&path, &json).map_err(|e| format!("Failed to write HotkeyBindings.json: {e}"))?;
    Ok(())
}

/// Result of assigning a chord (conflict auto-replace).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetHotkeyResult {
    pub bindings: HashMap<String, HotkeyChord>,
    /// Previous owner of this chord, if any (cleared by replace).
    pub replaced_action: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save_hotkey_bindings(dir: &Path, file: &HotkeyBindingsFile) -> Result<(), String> {
        let lock = hotkey_file_lock();
        super::save_hotkey_bindings(dir, file, &lock)
    }

    #[test]
    fn hotkey_save_token_holds_process_lock() {
        let lock = hotkey_file_lock();
        assert!(matches!(
            HOTKEY_FILE_LOCK.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));
        let dir = tempfile::tempdir().unwrap();
        let file = HotkeyBindingsFile::default();
        super::save_hotkey_bindings(dir.path(), &file, &lock).unwrap();
        assert_eq!(load_hotkey_bindings_snapshot(dir.path()).unwrap(), file);
        assert_eq!(load_hotkey_bindings_locked(dir.path(), &lock).unwrap(), file);
        drop(lock);
        let _lock = hotkey_file_lock();
    }

    #[test]
    fn display_order_ctrl_alt_shift_key() {
        let c = HotkeyChord::new(true, true, true, "KeyT");
        assert_eq!(c.display_string(), "Ctrl+Alt+Shift+T");
    }

    #[test]
    fn canonicalize_rejects_modifier_only() {
        assert!(HotkeyChord::new(true, false, false, "ControlLeft")
            .canonicalize()
            .is_none());
        assert!(HotkeyChord::new(false, false, false, "ArrowLeft")
            .canonicalize()
            .is_some());
    }

    #[test]
    fn conflict_detection() {
        let mut m = HashMap::new();
        m.insert(
            "Select Camera 1".into(),
            HotkeyChord::new(false, false, false, "F1"),
        );
        let chord = HotkeyChord::new(false, false, false, "F1");
        assert_eq!(
            find_chord_conflict(&m, &chord, None).as_deref(),
            Some("Select Camera 1")
        );
        assert_eq!(
            find_chord_conflict(&m, &chord, Some("Select Camera 1")),
            None
        );
    }

    #[test]
    fn defaults_seed_ptz_arrows() {
        let d = default_hotkey_bindings();
        assert_eq!(d.get("Tilt Up").map(|c| c.key.as_str()), Some("ArrowUp"));
        assert_eq!(d.get("Zoom In").map(|c| c.key.as_str()), Some("PageUp"));
        assert_eq!(d.len(), HOLD_ACTIONS.len());
    }

    #[test]
    fn round_trip_file() {
        let dir = std::env::temp_dir().join(format!(
            "argus_hotkey_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = HotkeyBindingsFile::default();
        save_hotkey_bindings(&dir, &file).unwrap();
        let loaded = load_hotkey_bindings_snapshot(&dir).unwrap();
        assert_eq!(loaded.bindings.len(), file.bindings.len());
        assert_eq!(
            loaded.bindings.get("Pan Left"),
            file.bindings.get("Pan Left")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn code_labels() {
        assert_eq!(code_to_label("KeyQ"), "Q");
        assert_eq!(code_to_label("Digit5"), "5");
        assert_eq!(code_to_label("F12"), "F12");
    }

    fn scratch_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "argus_hotkey_{label}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn bindings_with(key: &str) -> HotkeyBindingsFile {
        let mut bindings = HashMap::new();
        bindings.insert("Pan Left".into(), HotkeyChord::new(true, false, false, key));
        HotkeyBindingsFile {
            version: 1,
            bindings,
        }
    }

    fn assert_no_tmp(dir: &Path) {
        let tmp = hotkey_bindings_path(dir).with_extension("json.tmp");
        assert!(!tmp.exists(), "save left {}", tmp.display());
    }

    fn corrupt_backups(dir: &Path) -> Vec<std::path::PathBuf> {
        let mut out: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("HotkeyBindings.json.corrupt-"))
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn save_round_trips_and_leaves_no_tmp() {
        let dir = scratch_dir("roundtrip");
        let file = bindings_with("KeyA");
        save_hotkey_bindings(&dir, &file).unwrap();
        assert_no_tmp(&dir);
        assert_eq!(load_hotkey_bindings_snapshot(&dir).unwrap(), file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_replaces_existing_target() {
        let dir = scratch_dir("replace");
        save_hotkey_bindings(&dir, &bindings_with("KeyA")).unwrap();
        let next = bindings_with("KeyB");
        save_hotkey_bindings(&dir, &next).unwrap();
        assert_no_tmp(&dir);
        assert_eq!(load_hotkey_bindings_snapshot(&dir).unwrap(), next);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_with_preplanted_stale_tmp_round_trips() {
        let dir = scratch_dir("stale");
        let path = hotkey_bindings_path(&dir);
        std::fs::write(&path, b"{\"version\":1,\"bindings\":{}}").unwrap();
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, b"{truncated stale tmp").unwrap();
        let file = bindings_with("KeyC");
        save_hotkey_bindings(&dir, &file).unwrap();
        assert_no_tmp(&dir);
        assert_eq!(load_hotkey_bindings_snapshot(&dir).unwrap(), file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_hotkeys_file_is_quarantined_and_defaults_returned() {
        let dir = scratch_dir("corrupt_json");
        let path = hotkey_bindings_path(&dir);
        let bad = b"{\"version\":1,\"bindings\":{\"Pan Left\":";
        std::fs::write(&path, bad).unwrap();

        let loaded = {
            let lock = hotkey_file_lock();
            load_hotkey_bindings_locked(&dir, &lock).unwrap()
        };
        assert_eq!(loaded, HotkeyBindingsFile::default());
        assert!(!path.exists(), "corrupt file should be renamed away");

        let backups = corrupt_backups(&dir);
        assert_eq!(backups.len(), 1, "expected one corrupt backup: {backups:?}");
        assert_eq!(std::fs::read(&backups[0]).unwrap(), bad);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn after_quarantine_save_writes_fresh_file_and_backup_kept() {
        let dir = scratch_dir("quarantine_then_save");
        let path = hotkey_bindings_path(&dir);
        let bad = b"{not json at all";
        std::fs::write(&path, bad).unwrap();

        let loaded = {
            let lock = hotkey_file_lock();
            load_hotkey_bindings_locked(&dir, &lock).unwrap()
        };
        assert_eq!(loaded, HotkeyBindingsFile::default());
        let backups = corrupt_backups(&dir);
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(&backups[0]).unwrap(), bad);

        let file = bindings_with("KeyZ");
        save_hotkey_bindings(&dir, &file).unwrap();
        let reloaded = load_hotkey_bindings_snapshot(&dir).unwrap();
        assert_eq!(reloaded, file);

        let backups_after = corrupt_backups(&dir);
        assert_eq!(backups_after.len(), 1);
        assert_eq!(std::fs::read(&backups_after[0]).unwrap(), bad);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_utf8_hotkeys_file_is_quarantined() {
        let dir = scratch_dir("invalid_utf8");
        let path = hotkey_bindings_path(&dir);
        let bad: &[u8] = &[0xff, 0xfe, 0x80];
        std::fs::write(&path, bad).unwrap();

        let loaded = {
            let lock = hotkey_file_lock();
            load_hotkey_bindings_locked(&dir, &lock).unwrap()
        };
        assert_eq!(loaded, HotkeyBindingsFile::default());
        assert!(!path.exists());

        let backups = corrupt_backups(&dir);
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(&backups[0]).unwrap(), bad);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_snapshot_returns_defaults_and_leaves_file_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = hotkey_bindings_path(dir.path());
        for bad in [b"{not json".as_slice(), &[0xff, 0xfe, 0x80][..]] {
            std::fs::write(&path, bad).unwrap();
            let loaded = load_hotkey_bindings_snapshot(dir.path()).unwrap();
            assert_eq!(loaded, HotkeyBindingsFile::default());
            assert_eq!(std::fs::read(&path).unwrap(), bad);
            assert!(corrupt_backups(dir.path()).is_empty());
        }
    }

    #[test]
    fn corrupt_file_is_quarantined_by_locked_load_after_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = hotkey_bindings_path(dir.path());
        let bad = b"{not json";
        std::fs::write(&path, bad).unwrap();
        assert_eq!(
            load_hotkey_bindings_snapshot(dir.path()).unwrap(),
            HotkeyBindingsFile::default()
        );

        let lock = hotkey_file_lock();
        let loaded = load_hotkey_bindings_locked(dir.path(), &lock).unwrap();
        assert_eq!(loaded, HotkeyBindingsFile::default());
        assert!(!path.exists());
        let backups = corrupt_backups(dir.path());
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(&backups[0]).unwrap(), bad);
    }

    #[test]
    fn valid_file_is_not_quarantined() {
        let dir = scratch_dir("valid_no_quarantine");
        let file = bindings_with("KeyQ");
        save_hotkey_bindings(&dir, &file).unwrap();

        let loaded = load_hotkey_bindings_snapshot(&dir).unwrap();
        assert_eq!(loaded, file);
        assert!(corrupt_backups(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_returns_defaults_without_backup() {
        let dir = scratch_dir("missing");
        let loaded = load_hotkey_bindings_snapshot(&dir).unwrap();
        assert_eq!(loaded, HotkeyBindingsFile::default());
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert!(entries.is_empty(), "dir should stay empty: {entries:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// In-place `std::fs::write` keeps the same inode. Atomic replace (write temp, rename
    /// over the target) publishes a new inode, so a crash mid-write cannot truncate the
    /// previous file.
    #[cfg(unix)]
    #[test]
    fn save_replaces_existing_file_without_truncating_in_place() {
        use std::os::unix::fs::MetadataExt;

        let dir = scratch_dir("inode");
        let path = hotkey_bindings_path(&dir);
        save_hotkey_bindings(&dir, &bindings_with("KeyA")).unwrap();
        let before = std::fs::metadata(&path).unwrap().ino();
        save_hotkey_bindings(&dir, &bindings_with("KeyB")).unwrap();
        let after = std::fs::metadata(&path).unwrap().ino();
        assert_ne!(
            before, after,
            "save truncated the existing file in place (inode unchanged)"
        );
        assert_no_tmp(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
