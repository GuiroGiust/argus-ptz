//! §9.3 daily-rolling JSON logs under `<base>/.argus/logs`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::fmt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

const DEFAULT_FILTER: &str =
    "info,argus_ptz_lib::services::hid_report_parser=warn,argus_startup=info";

const LOG_FILE_PREFIX: &str = "argus.log";

/// 7 days of daily log files.
const MAX_LOG_FILES: usize = 7;

/// Holds the non-blocking worker for the process lifetime.
static LOG_GUARD: OnceLock<WorkerGuard> = OnceLock::new();

/// `<base>/.argus/logs` — not the Tauri app log dir.
pub fn logs_dir(base: &Path) -> PathBuf {
    base.join(".argus").join("logs")
}

/// Best-effort user home (`HOME` / `USERPROFILE`), else the current directory.
pub fn user_home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Create `<base>/.argus/logs` without installing a global subscriber.
pub fn prepare_logs_dir(base: &Path) -> io::Result<PathBuf> {
    let dir = logs_dir(base);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn env_filter() -> EnvFilter {
    EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER))
}

/// Daily rolling file appender. Does not set a global subscriber.
/// Errors (instead of panicking) when the log file cannot be opened.
pub fn file_appender(logs_dir: &Path) -> io::Result<(NonBlocking, WorkerGuard)> {
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .max_log_files(MAX_LOG_FILES)
        .build(logs_dir)
        .map_err(io::Error::other)?;
    Ok(tracing_appender::non_blocking(appender))
}

/// Create the logs dir and its file sink. No global subscriber is touched.
pub fn file_sink(base: &Path) -> io::Result<(NonBlocking, WorkerGuard)> {
    file_appender(&prepare_logs_dir(base)?)
}

/// Install the global subscriber. File (JSON, daily rolling) plus stderr in debug
/// builds; if the file sink fails, stderr only (all builds) plus one warn line.
/// Returns the guard to keep alive (see [`install_guard`]), `None` when console-only.
pub fn init_logging(base: &Path) -> Option<WorkerGuard> {
    let filter = env_filter();
    match file_sink(base) {
        Ok((writer, guard)) => {
            let file_layer = fmt::layer().json().with_ansi(false).with_writer(writer);
            let console_layer =
                cfg!(debug_assertions).then(|| fmt::layer().with_writer(std::io::stderr));
            let _ = tracing_subscriber::registry()
                .with(filter)
                .with(file_layer)
                .with(console_layer)
                .try_init();
            Some(guard)
        }
        Err(e) => {
            let _ = tracing_subscriber::registry()
                .with(filter)
                .with(fmt::layer().with_writer(std::io::stderr))
                .try_init();
            tracing::warn!(
                "file logging disabled, console only: cannot open {}: {e}",
                logs_dir(base).display()
            );
            None
        }
    }
}

/// Store the worker guard in a process-lifetime [`OnceLock`] so it is not dropped.
pub fn install_guard(guard: WorkerGuard) {
    let _ = LOG_GUARD.set(guard);
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn real_home() -> Option<PathBuf> {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    }

    #[test]
    fn prepare_logs_dir_creates_under_injected_base_not_real_home() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path();
        let dir = prepare_logs_dir(base).expect("prepare_logs_dir");

        assert_eq!(dir, base.join(".argus").join("logs"));
        assert!(dir.is_dir(), "logs dir must be created");
        assert!(
            dir.starts_with(base),
            "logs dir must stay under the injected base"
        );

        if let Some(home) = real_home() {
            assert_ne!(base, home.as_path(), "tempdir must not be the real home");
            // Windows temp lives under %USERPROFILE%, so only rule out the real logs dir.
            assert_ne!(
                dir,
                home.join(".argus").join("logs"),
                "must not write to the real home logs dir"
            );
        }
    }

    #[test]
    fn file_appender_builds_without_setting_global_subscriber() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = prepare_logs_dir(tmp.path()).expect("prepare_logs_dir");
        let (_writer, _guard) = file_appender(&dir).expect("file_appender");
        assert!(dir.is_dir());
    }

    #[test]
    fn unwritable_base_falls_back_to_console_only() {
        let tmp = tempfile::tempdir().expect("tempdir");
        // A regular file where `.argus` must be a dir: create_dir_all fails on every OS.
        std::fs::write(tmp.path().join(".argus"), b"not a dir").expect("block file");

        assert!(file_sink(tmp.path()).is_err(), "file sink must fail");
        assert!(
            init_logging(tmp.path()).is_none(),
            "init must succeed console-only, with no file guard"
        );
        assert!(!logs_dir(tmp.path()).exists(), "no file layer dir created");
    }

    fn assert_temp_not_home(dir: &Path) {
        if let Some(home) = real_home() {
            assert_ne!(dir, home.as_path(), "tempdir must not be the real home");
        }
    }

    /// `argus.log.2026-10-01` … `argus.log.2026-10-30`, oldest date first.
    ///
    /// Prune sorts by creation time and reads the date only when that time is
    /// missing. A tight loop can stamp every file identically, so each later
    /// date is rewritten until its creation time is strictly newer.
    fn seed_october_logs(dir: &Path) {
        let mut previous = None;
        for day in 1..=30 {
            previous = seed_dated_log(dir, day, previous);
        }
    }

    fn seed_dated_log(
        dir: &Path,
        day: u32,
        previous: Option<std::time::SystemTime>,
    ) -> Option<std::time::SystemTime> {
        let path = dir.join(format!("{LOG_FILE_PREFIX}.2026-10-{day:02}"));
        for attempt in 0..20 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            std::fs::write(&path, b"old").expect("seed log");
            let created = std::fs::metadata(&path)
                .ok()
                .and_then(|meta| meta.created().ok())?;
            if previous.map_or(true, |prev| created > prev) {
                return Some(created);
            }
            std::fs::remove_file(&path).expect("drop same-stamp seed");
        }
        panic!("creation time did not advance for {}", path.display());
    }

    fn argus_log_names(dir: &Path) -> Vec<String> {
        let mut names = std::fs::read_dir(dir)
            .expect("read_dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.starts_with(LOG_FILE_PREFIX))
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    fn write_flush_drop(dir: &Path) {
        let (mut writer, guard) = file_appender(dir).expect("file_appender");
        writeln!(writer, "retention-check").expect("write");
        writer.flush().expect("flush");
        drop(guard);
    }

    #[test]
    fn file_appender_prunes_old_daily_logs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        assert_temp_not_home(dir);
        seed_october_logs(dir);

        write_flush_drop(dir);

        let remaining = argus_log_names(dir);
        assert!(
            remaining.len() <= MAX_LOG_FILES,
            "at most {MAX_LOG_FILES} `{LOG_FILE_PREFIX}` files, found {}: {remaining:?}",
            remaining.len()
        );

        // Prune leaves MAX_LOG_FILES - 1 existing files, then opens today's file.
        let kept_existing = MAX_LOG_FILES - 1;
        let oldest_kept_day = 30 - kept_existing + 1;
        for day in oldest_kept_day..=30 {
            let name = format!("{LOG_FILE_PREFIX}.2026-10-{day:02}");
            assert!(
                remaining.iter().any(|kept| kept == &name),
                "newest dated log {name} should be kept; remaining={remaining:?}"
            );
        }
        let oldest = format!("{LOG_FILE_PREFIX}.2026-10-01");
        assert!(
            !remaining.iter().any(|name| name == &oldest),
            "oldest dated log should be pruned; remaining={remaining:?}"
        );
        assert!(
            remaining.iter().any(|name| {
                std::fs::read_to_string(dir.join(name))
                    .expect("read kept log")
                    .contains("retention-check")
            }),
            "flushed write should land in a kept log"
        );
    }

    #[test]
    fn file_appender_keeps_unrelated_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        assert_temp_not_home(dir);

        let unrelated = dir.join("notes.txt");
        std::fs::write(&unrelated, b"keep").expect("seed unrelated");
        seed_october_logs(dir);

        write_flush_drop(dir);

        assert_eq!(
            std::fs::read(&unrelated).expect("read unrelated"),
            b"keep",
            "a non-argus.log file must survive pruning"
        );
    }
}
