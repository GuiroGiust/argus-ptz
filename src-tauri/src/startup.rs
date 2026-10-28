//! Process-wide cold-start timing (spec: app cold start < 2s).

use std::sync::OnceLock;
use std::time::Instant;

static PROCESS_START: OnceLock<Instant> = OnceLock::new();

/// Call once at the very beginning of `run()`.
pub fn mark_process_start() {
    let _ = PROCESS_START.set(Instant::now());
}

pub fn elapsed_ms() -> u64 {
    PROCESS_START
        .get()
        .map(|t| t.elapsed().as_millis() as u64)
        .unwrap_or(0)
}

pub fn log_milestone(label: &str) {
    tracing::info!(
        target: "argus_startup",
        "startup: {label} at {}ms",
        elapsed_ms()
    );
}
