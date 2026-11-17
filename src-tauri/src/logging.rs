//! §9.3 daily-rolling JSON logs under `<base>/.argus/logs`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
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
pub fn file_appender(logs_dir: &Path) -> (NonBlocking, WorkerGuard) {
    let appender = tracing_appender::rolling::daily(logs_dir, LOG_FILE_PREFIX);
    tracing_appender::non_blocking(appender)
}

/// Install file (JSON, daily rolling) and, in debug builds, stderr console layers.
/// The returned guard must be kept alive (see [`install_guard`]).
pub fn init_logging(base: &Path) -> io::Result<WorkerGuard> {
    let dir = prepare_logs_dir(base)?;
    let (writer, guard) = file_appender(&dir);

    let file_layer = fmt::layer().json().with_ansi(false).with_writer(writer);
    let filter = env_filter();

    let init_result = {
        #[cfg(debug_assertions)]
        {
            let console_layer = fmt::layer().with_writer(std::io::stderr);
            tracing_subscriber::registry()
                .with(filter)
                .with(file_layer)
                .with(console_layer)
                .try_init()
        }
        #[cfg(not(debug_assertions))]
        {
            tracing_subscriber::registry()
                .with(filter)
                .with(file_layer)
                .try_init()
        }
    };

    if let Err(e) = init_result {
        return Err(io::Error::new(io::ErrorKind::Other, e));
    }

    Ok(guard)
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
            assert!(
                !dir.starts_with(&home),
                "must not write under the real home ({})",
                home.display()
            );
        }
    }

    #[test]
    fn file_appender_builds_without_setting_global_subscriber() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = prepare_logs_dir(tmp.path()).expect("prepare_logs_dir");
        let (_writer, _guard) = file_appender(&dir);
        assert!(dir.is_dir());
    }
}
