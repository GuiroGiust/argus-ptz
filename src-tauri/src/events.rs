pub const CONTROLLER_LIST_CHANGED: &str = "controller-list-changed";
#[cfg(not(target_os = "windows"))]
pub const CONTROLLER_DISCONNECTED: &str = "controller-disconnected";
pub const CONTROLLER_AXIS_CHANGED: &str = "controller-axis-changed";
#[cfg(target_os = "windows")]
pub const CONTROLLER_BUTTON_PRESSED: &str = "controller-button-pressed";
/// Full set of currently pressed control buttons (names UPPERCASE), emitted on any change.
#[cfg(target_os = "windows")]
pub const CONTROLLER_BUTTONS_CHANGED: &str = "controller-buttons-changed";
#[cfg(target_os = "windows")]
pub const CONTROLLER_RAW_REPORT: &str = "controller-raw-report";
/// Fired when a controller profile is activated (manual load or auto on connect/restart).
pub const ACTIVE_PROFILE_CHANGED: &str = "active-profile-changed";
pub const CAMERA_STATUS_CHANGED: &str = "camera-status-changed";
pub const CAMERA_ADDED: &str = "camera-added";
pub const CAMERA_REMOVED: &str = "camera-removed";
pub const CAMERA_UPDATED: &str = "camera-updated";
pub const CAMERA_SELECTED: &str = "camera-selected";
/// No camera is active anymore. Payload: the id that was active (String).
pub const CAMERA_DESELECTED: &str = "camera-deselected";
/// Disk write of camera settings failed. Payload: [`CameraPersistFailedPayload`].
pub const CAMERA_PERSIST_FAILED: &str = "camera-persist-failed";
/// A later save succeeded after [`CAMERA_PERSIST_FAILED`]. Emitted once per failure streak.
pub const CAMERA_PERSIST_RECOVERED: &str = "camera-persist-recovered";
pub const VIDEO_ERROR: &str = "video-error";
pub const LATENCY_SAMPLE: &str = "latency-sample";
pub const DEVICE_DISCOVERED: &str = "device-discovered";
pub const DEVICE_REMOVED: &str = "device-removed";
pub const DISCOVERY_STOPPED: &str = "discovery-stopped";
pub const PATROL_PROGRESS: &str = "patrol-progress";
/// Main Cameras Speed bar / `ui_ptz_speed_scale` (f64).
pub const UI_PTZ_SPEED_CHANGED: &str = "ui-ptz-speed-changed";

// ── Event payloads ──

/// Emitted as `camera-status-changed` payload.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CameraStatusPayload {
    pub id: String,
    pub status: String,
}

/// Emitted as `video-error` payload.
#[derive(Debug, Clone, serde::Serialize)]
pub struct VideoErrorPayload {
    pub camera_id: String,
    pub message: String,
}

/// Emitted as `camera-persist-failed` payload.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CameraPersistFailedPayload {
    pub message: String,
}
