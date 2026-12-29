//! Coordinate UVC capture vs DirectShow PTZ control (dual-open).
//!
//! When control cannot bind while nokhwa holds the device, the capture thread
//! yields (releases the camera), control runs, then capture reopens.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::models::AppError;

fn gates() -> &'static Mutex<HashMap<String, Arc<DeviceGate>>> {
    static G: OnceLock<Mutex<HashMap<String, Arc<DeviceGate>>>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Per-device coordination between UVC video and UVC control.
pub struct DeviceGate {
    /// Capture should drop the device so control can open.
    yield_for_control: AtomicBool,
    /// Capture currently holds the device open.
    video_holding: AtomicBool,
    /// Serialize control operations on this device.
    control_lock: Mutex<()>,
}

impl DeviceGate {
    fn new() -> Self {
        Self {
            yield_for_control: AtomicBool::new(false),
            video_holding: AtomicBool::new(false),
            control_lock: Mutex::new(()),
        }
    }

    pub fn request_yield(&self) {
        self.yield_for_control.store(true, Ordering::SeqCst);
    }

    pub fn clear_yield(&self) {
        self.yield_for_control.store(false, Ordering::SeqCst);
    }

    pub fn should_yield(&self) -> bool {
        self.yield_for_control.load(Ordering::SeqCst)
    }

    pub fn set_video_holding(&self, holding: bool) {
        self.video_holding.store(holding, Ordering::SeqCst);
    }

    pub fn video_holding(&self) -> bool {
        self.video_holding.load(Ordering::SeqCst)
    }
}

pub fn normalize_device_key(device_name: &str, device_index: u32) -> String {
    let n = device_name.trim().to_lowercase();
    if n.is_empty() {
        format!("index:{device_index}")
    } else {
        // Collapse whitespace for stable keys.
        n.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

pub fn gate_for(device_name: &str, device_index: u32) -> Arc<DeviceGate> {
    let key = normalize_device_key(device_name, device_index);
    let mut map = gates().lock().unwrap_or_else(|e| e.into_inner());
    map.entry(key)
        .or_insert_with(|| Arc::new(DeviceGate::new()))
        .clone()
}

/// Run a control action, yielding UVC video if the device is busy.
///
/// `attempt` is invoked once for the fast path; on busy + live video, capture
/// yields and `retry` runs once after the device is free.
pub fn with_control_access<T, F1, F2>(
    device_name: &str,
    device_index: u32,
    attempt: F1,
    retry: F2,
) -> Result<T, AppError>
where
    F1: FnOnce() -> Result<T, AppError>,
    F2: FnOnce() -> Result<T, AppError>,
{
    let gate = gate_for(device_name, device_index);
    let _lock = gate
        .control_lock
        .lock()
        .map_err(|_| AppError::Internal("UVC control lock poisoned".into()))?;

    // Fast path: try without interrupting video.
    let first_err = match attempt() {
        Ok(v) => return Ok(v),
        Err(e) if !is_busy_error(&e) => return Err(e),
        Err(first) => {
            if !gate.video_holding() {
                return Err(first);
            }
            tracing::info!(
                device = %device_name,
                index = device_index,
                "UVC control busy — yielding video capture for PTZ"
            );
            first
        }
    };

    // Ask capture thread to drop the device.
    gate.request_yield();
    let deadline = Instant::now() + Duration::from_millis(800);
    while gate.video_holding() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    if gate.video_holding() {
        gate.clear_yield();
        return Err(first_err);
    }

    let result = retry();
    gate.clear_yield();
    // Give capture a moment to reopen before next control burst.
    std::thread::sleep(Duration::from_millis(20));
    result
}

fn is_busy_error(e: &AppError) -> bool {
    let s = e.to_string().to_lowercase();
    s.contains("0x80070020") || s.contains("0x80070005")
}

#[cfg(any(windows, test))]
pub(crate) fn bind_error(friendly: &str, error: &dyn std::fmt::Display, hresult: i32) -> AppError {
    AppError::Internal(format!(
        "Failed to bind video filter for '{friendly}': {error} [HRESULT 0x{:08X}]",
        hresult as u32
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::{bind_error, gate_for, is_busy_error, normalize_device_key, with_control_access};
    use crate::models::AppError;

    fn video_err(msg: &str) -> AppError {
        AppError::VideoError(msg.to_string())
    }

    fn expect_video_error<T: std::fmt::Debug>(result: Result<T, AppError>) -> String {
        match result {
            Err(AppError::VideoError(msg)) => msg,
            other => panic!("expected VideoError, got {other:?}"),
        }
    }

    #[test]
    fn normalize_device_key_case_whitespace_and_empty() {
        assert_eq!(normalize_device_key("Logitech C920", 3), "logitech c920");
        assert_eq!(normalize_device_key("LOGITECH C920", 9), "logitech c920");
        assert_eq!(
            normalize_device_key("  logitech   c920  ", 1),
            "logitech c920"
        );
        assert_eq!(normalize_device_key("logitech\tc920\n", 1), "logitech c920");
        assert_eq!(
            normalize_device_key("  OBSBOT   Tiny 2 ", 2),
            "obsbot tiny 2"
        );
        assert_eq!(normalize_device_key("", 4), "index:4");
        assert_eq!(normalize_device_key("   \t", 8), "index:8");
        assert_eq!(normalize_device_key("   ", 0), "index:0");
    }

    #[test]
    fn fast_path_ok_skips_retry_and_does_not_yield() {
        let name = "uvc-gate-test-fast-ok";
        let index = 41;
        let gate = gate_for(name, index);
        assert!(!gate.should_yield());

        let retries = AtomicUsize::new(0);
        let result = with_control_access(
            name,
            index,
            || Ok(11u8),
            || {
                let _ = retries.fetch_add(1, Ordering::SeqCst);
                Ok(0)
            },
        );

        assert_eq!(result.expect("fast path"), 11);
        assert_eq!(retries.load(Ordering::SeqCst), 0);
        assert!(!gate.should_yield());
    }

    #[test]
    fn non_busy_error_is_returned_without_retry() {
        let name = "uvc-gate-test-non-busy";
        let index = 42;
        let gate = gate_for(name, index);
        // Holding must not matter: a non-busy error never yields.
        gate.set_video_holding(true);

        let retries = AtomicUsize::new(0);
        let result = with_control_access(
            name,
            index,
            || Err(video_err("timed out")),
            || {
                let _ = retries.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        );

        assert_eq!(expect_video_error(result), "timed out");
        assert_eq!(retries.load(Ordering::SeqCst), 0);
        assert!(!gate.should_yield());
    }

    #[test]
    fn busy_without_video_holding_returns_first_error_without_retry() {
        let name = "uvc-gate-test-busy-idle";
        let index = 43;
        let gate = gate_for(name, index);
        assert!(!gate.video_holding());

        let retries = AtomicUsize::new(0);
        let result = with_control_access(
            name,
            index,
            || -> Result<(), AppError> { Err(video_err("0x80070020 device busy")) },
            || {
                let _ = retries.fetch_add(1, Ordering::SeqCst);
                Err(video_err("retry should not run"))
            },
        );

        assert_eq!(expect_video_error(result), "0x80070020 device busy");
        assert_eq!(retries.load(Ordering::SeqCst), 0);
        assert!(!gate.should_yield());
    }

    #[test]
    fn busy_while_holding_yields_then_retries_and_clears() {
        let name = "uvc-gate-test-busy-hold";
        let index = 44;
        let gate = gate_for(name, index);
        gate.clear_yield();
        gate.set_video_holding(true);

        let saw_yield = Arc::new(AtomicBool::new(false));
        let started = Arc::new(AtomicBool::new(false));
        let gate_bg = Arc::clone(&gate);
        let saw_bg = Arc::clone(&saw_yield);
        let started_bg = Arc::clone(&started);
        let helper = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_millis(2_000);
            started_bg.store(true, Ordering::SeqCst);
            while Instant::now() < deadline {
                if gate_bg.should_yield() {
                    saw_bg.store(true, Ordering::SeqCst);
                    gate_bg.set_video_holding(false);
                    return;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });

        let start = Instant::now();
        while !started.load(Ordering::SeqCst) && start.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(started.load(Ordering::SeqCst), "yield helper did not start");

        let retries = AtomicUsize::new(0);
        let result = with_control_access(
            name,
            index,
            || Err(video_err("0x80070020 device busy")),
            || {
                let _ = retries.fetch_add(1, Ordering::SeqCst);
                assert!(
                    !gate.video_holding(),
                    "retry ran before capture released the device"
                );
                Ok("ok-after-yield")
            },
        );
        helper.join().expect("yield helper");

        assert!(
            saw_yield.load(Ordering::SeqCst),
            "request_yield was not observed"
        );
        assert_eq!(retries.load(Ordering::SeqCst), 1);
        assert_eq!(result.expect("retry after yield"), "ok-after-yield");
        assert!(!gate.should_yield());
    }

    #[test]
    fn timeout_skips_retry_and_clears_yield() {
        let name = "uvc-gate-test-timeout";
        let index = 45;
        let gate = gate_for(name, index);
        gate.clear_yield();
        gate.set_video_holding(true);

        let retries = AtomicUsize::new(0);
        let result = with_control_access(
            name,
            index,
            || -> Result<(), AppError> { Err(video_err("device busy (0x80070020)")) },
            || {
                let _ = retries.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        );

        assert_eq!(expect_video_error(result), "device busy (0x80070020)");
        assert_eq!(retries.load(Ordering::SeqCst), 0);
        assert!(!gate.should_yield());
        gate.set_video_holding(false);
    }

    #[test]
    fn is_busy_error_matches_each_busy_pattern() {
        let patterns = ["0x80070005", "0x80070020"];
        for pattern in patterns {
            assert!(
                is_busy_error(&video_err(pattern)),
                "expected busy for {pattern}"
            );
            let upper = pattern.to_uppercase();
            assert!(
                is_busy_error(&video_err(&upper)),
                "expected case-insensitive busy for {pattern}"
            );
        }
        for pattern in [
            "busy",
            "in use",
            "cannot open",
            "access is denied",
            "failed to bind",
            "already",
            "timed out",
        ] {
            assert!(
                !is_busy_error(&video_err(pattern)),
                "expected not busy for {pattern}"
            );
        }
    }

    #[test]
    fn generic_bind_failure_is_not_busy() {
        let err = bind_error("cam", &"generic failure", 0x80004005u32 as i32);
        assert!(!is_busy_error(&err));
        let text = err.to_string();
        assert!(text.contains("0x80004005"));
        assert!(!text.contains("device may be busy"));

        assert!(is_busy_error(&bind_error(
            "cam",
            &"sharing violation",
            0x80070020u32 as i32
        )));
        assert!(is_busy_error(&bind_error(
            "cam",
            &"access denied",
            0x80070005u32 as i32
        )));

        let name = "uvc-gate-test-generic-bind-failure";
        let index = 45;
        let gate = gate_for(name, index);
        gate.set_video_holding(true);

        let retries = AtomicUsize::new(0);
        let result = with_control_access(
            name,
            index,
            || -> Result<(), AppError> {
                Err(bind_error("cam", &"generic failure", 0x80004005u32 as i32))
            },
            || {
                let _ = retries.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        );

        assert!(result.is_err());
        assert_eq!(retries.load(Ordering::SeqCst), 0);
        assert!(!gate.should_yield());
        gate.set_video_holding(false);
    }
}
