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
}
