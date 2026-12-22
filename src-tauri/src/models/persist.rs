//! Shared persistence helpers: atomic JSON writes and corrupt-file quarantine.

use std::path::{Path, PathBuf};

/// Temp file, fsync, then rename, so a crash or power loss mid-write cannot
/// truncate the previous JSON. On Windows, rename replaces an existing file but
/// fails while another process holds it open (AV scan, OneDrive sync); then fall
/// back to a direct write. Shared by hotkeys, cameras, OBS settings and controller profiles.
pub(crate) fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;

    let tmp_path = path.with_extension("json.tmp");
    let mut tmp = std::fs::File::create(&tmp_path)?;
    tmp.write_all(contents.as_bytes())?;
    tmp.sync_all()?;
    // Close before rename: an open handle blocks the rename on Windows.
    drop(tmp);
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        tracing::warn!(path = %path.display(), error = %e, "atomic rename failed, writing in place");
        std::fs::write(path, contents)?;
        std::fs::remove_file(&tmp_path).ok();
    }
    Ok(())
}

/// Pick `<name>.corrupt-<unix_secs>` next to `path`, adding `-n` while that name
/// already exists. `default_name` is used only if `path` has no UTF-8 file name.
pub(crate) fn corrupt_backup_path(path: &Path, default_name: &str) -> PathBuf {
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
        .unwrap_or(default_name);
    let mut candidate = parent.join(format!("{base}.corrupt-{secs}"));
    let mut n = 1u32;
    while candidate.exists() && n < 10_000 {
        candidate = parent.join(format!("{base}.corrupt-{secs}-{n}"));
        n += 1;
    }
    candidate
}

/// Rename `path` to its corrupt backup name; returns the backup path.
/// Callers decide whether a failed rename is fatal and what to log.
pub(crate) fn quarantine_corrupt_file(path: &Path, default_name: &str) -> std::io::Result<PathBuf> {
    let backup = corrupt_backup_path(path, default_name);
    std::fs::rename(path, &backup)?;
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "argus_persist_{tag}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn now_secs() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn write_atomic_creates_file_and_leaves_no_temp() {
        let dir = scratch_dir("write_new");
        let path = dir.join("data.json");
        write_atomic(&path, "{\"a\":1}").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"a\":1}");
        assert_eq!(entries(&dir), vec!["data.json".to_string()]);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn write_atomic_overwrites_cleanly_and_leaves_no_temp() {
        let dir = scratch_dir("write_overwrite");
        let path = dir.join("data.json");
        write_atomic(&path, "first").unwrap();
        write_atomic(&path, "second").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        assert_eq!(entries(&dir), vec!["data.json".to_string()]);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn write_atomic_errors_when_parent_dir_missing() {
        // write_atomic does not create parent dirs; callers create them before saving.
        let dir = scratch_dir("write_missing_parent");
        let path = dir.join("missing").join("data.json");
        assert!(write_atomic(&path, "x").is_err());
        assert!(!path.exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn quarantine_renames_corrupt_file_and_keeps_content() {
        let dir = scratch_dir("quarantine");
        let path = dir.join("data.json");
        fs::write(&path, "{truncated").unwrap();
        let backup = quarantine_corrupt_file(&path, "data.json").unwrap();
        assert!(!path.exists());
        let name = backup.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("data.json.corrupt-"), "{name}");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{truncated");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn quarantine_adds_collision_suffix_when_backup_exists() {
        let dir = scratch_dir("quarantine_collision");
        let path = dir.join("data.json");
        fs::write(&path, "bad").unwrap();
        // Occupy every plain `data.json.corrupt-<secs>` candidate around now.
        let now = now_secs();
        for secs in now.saturating_sub(2)..=(now + 5) {
            fs::write(dir.join(format!("data.json.corrupt-{secs}")), "old").unwrap();
        }
        let backup = quarantine_corrupt_file(&path, "data.json").unwrap();
        assert!(!path.exists());
        let name = backup.file_name().unwrap().to_string_lossy().into_owned();
        let suffix = name.strip_prefix("data.json.corrupt-").unwrap();
        assert!(
            suffix.contains('-'),
            "expected collision suffix, got {name}"
        );
        assert_eq!(fs::read_to_string(&backup).unwrap(), "bad");
        assert_eq!(
            fs::read_to_string(dir.join(format!("data.json.corrupt-{now}"))).unwrap(),
            "old"
        );
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn quarantine_missing_file_returns_err() {
        let dir = scratch_dir("quarantine_missing");
        let path = dir.join("data.json");
        assert!(quarantine_corrupt_file(&path, "data.json").is_err());
        fs::remove_dir_all(&dir).ok();
    }
}
