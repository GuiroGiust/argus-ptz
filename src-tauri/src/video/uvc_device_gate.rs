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
    match attempt() {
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
        }
    }

    // Ask capture thread to drop the device.
    gate.request_yield();
    let deadline = Instant::now() + Duration::from_millis(800);
    while gate.video_holding() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    let result = retry();
    gate.clear_yield();
    // Give capture a moment to reopen before next control burst.
    std::thread::sleep(Duration::from_millis(20));
    result
}

fn is_busy_error(e: &AppError) -> bool {
    let s = e.to_string().to_lowercase();
    s.contains("busy")
        || s.contains("in use")
        || s.contains("cannot open")
        || s.contains("access is denied")
        || s.contains("0x80070005")
        || s.contains("0x80070020")
        || s.contains("failed to bind")
        || s.contains("already")
}
