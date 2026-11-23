use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ── Enums ──

#[derive(Debug, Clone, Serialize, Deserialize, Default, Eq, PartialEq, Hash)]
pub enum CameraProtocol {
    ViscaUdp,
    ViscaSerial,
    ObsbotOsc,
    Uvc,
    Ndi,
    Rtmp,
    None,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub enum CameraConnectionStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Streaming,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
pub enum CurveType {
    #[default]
    Linear,
    Exponential,
    Bezier,
}

// ── Core Structs ──

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraSource {
    pub id: Uuid,
    pub source_name: String,
    pub video: VideoConnectionSettings,
    pub control: ControlConnectionSettings,
    pub uvc: UvcSettings,
    pub presets: Vec<CameraPreset>,
    pub preset_offset: (f64, f64, f64),
    pub status: CameraConnectionStatus,
    pub is_active: bool,
}

impl Default for CameraSource {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            source_name: String::new(),
            video: VideoConnectionSettings::default(),
            control: ControlConnectionSettings::default(),
            uvc: UvcSettings::default(),
            presets: Vec::new(),
            preset_offset: (0.0, 0.0, 0.0),
            status: CameraConnectionStatus::Disconnected,
            is_active: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraPreset {
    pub id: Uuid,
    pub number: u32,
    pub name: String,
    pub pan: f64,
    pub tilt: f64,
    pub zoom: f64,
    pub focus: f64,
}

/// Last known normalized PTZ pose for a camera (software-tracked).
/// pan/tilt in [-1, 1]; zoom in [0, 1] (OBSBOT absolute zoom scale).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct PtzPose {
    pub pan: f64,
    pub tilt: f64,
    pub zoom: f64,
}

impl Default for CameraPreset {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            number: 0,
            name: String::new(),
            pan: 0.0,
            tilt: 0.0,
            zoom: 0.0,
            focus: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VideoConnectionSettings {
    pub protocol: String,
    pub source_name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlConnectionSettings {
    pub protocol: CameraProtocol,
    pub ip_address: String,
    pub port: u16,
    pub serial_port: String,
    pub default_pan_tilt_speed: f32,
    pub default_zoom_speed: f32,
    /// When `protocol` is `Uvc`: preferred USB device friendly name (mirrors `UvcSettings.device_name`).
    #[serde(default)]
    pub uvc_device_name: String,
    /// When `protocol` is `Uvc`: fallback enumeration index (mirrors `UvcSettings.device_index`).
    #[serde(default)]
    pub uvc_device_index: u32,
}

impl Default for ControlConnectionSettings {
    fn default() -> Self {
        Self {
            protocol: CameraProtocol::default(),
            ip_address: String::new(),
            port: 0,
            serial_port: String::new(),
            default_pan_tilt_speed: 0.3,
            default_zoom_speed: 0.5,
            uvc_device_name: String::new(),
            uvc_device_index: 0,
        }
    }
}

impl ControlConnectionSettings {
    /// For UVC control, prefer identity from the sibling `UvcSettings` (video form).
    pub fn with_uvc_identity(mut self, uvc: &UvcSettings) -> Self {
        if matches!(self.protocol, CameraProtocol::Uvc) {
            if !uvc.device_name.trim().is_empty() {
                self.uvc_device_name = uvc.device_name.trim().to_string();
            }
            self.uvc_device_index = uvc.device_index;
        }
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UvcSettings {
    /// Hint only — USB enumeration order can change across reboots/replugs.
    pub device_index: u32,
    /// Preferred stable identity: nokhwa `human_name` (matched case-insensitively).
    #[serde(default)]
    pub device_name: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate: u32,
}

impl Default for UvcSettings {
    fn default() -> Self {
        Self {
            device_index: 0,
            device_name: String::new(),
            width: 1920,
            height: 1080,
            frame_rate: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControllerProfile {
    pub name: String,
    pub controller_id: String,
    pub mappings: Vec<ButtonMapping>,
    pub pan_curve: CurveType,
    pub tilt_curve: CurveType,
    pub zoom_curve: CurveType,
    pub pan_bezier: BezierParams,
    pub tilt_bezier: BezierParams,
    pub zoom_bezier: BezierParams,
    pub pan_axis: String,
    pub tilt_axis: String,
    pub zoom_axis: String,
    pub pan_tilt_speed_axis: String,
    pub zoom_speed_axis: String,
    pub invert_pan: bool,
    pub invert_tilt: bool,
    pub invert_zoom: bool,
    pub pan_dead_zone: f64,
    pub tilt_dead_zone: f64,
    pub zoom_dead_zone: f64,
    pub pan_tilt_speed_dead_zone: f64,
    pub pan_tilt_speed_curve: CurveType,
    pub pan_tilt_speed_bezier: BezierParams,
    pub zoom_speed_dead_zone: f64,
    pub zoom_speed_curve: CurveType,
    pub zoom_speed_bezier: BezierParams,
}

impl Default for ControllerProfile {
    fn default() -> Self {
        Self {
            name: String::new(),
            controller_id: String::new(),
            mappings: Vec::new(),
            pan_curve: CurveType::default(),
            tilt_curve: CurveType::default(),
            zoom_curve: CurveType::default(),
            pan_bezier: BezierParams::default(),
            tilt_bezier: BezierParams::default(),
            zoom_bezier: BezierParams::default(),
            pan_axis: String::new(),
            tilt_axis: String::new(),
            zoom_axis: String::new(),
            pan_tilt_speed_axis: String::new(),
            zoom_speed_axis: String::new(),
            invert_pan: false,
            invert_tilt: false,
            invert_zoom: false,
            pan_dead_zone: 0.0,
            tilt_dead_zone: 0.0,
            zoom_dead_zone: 0.0,
            pan_tilt_speed_dead_zone: 0.0,
            pan_tilt_speed_curve: CurveType::default(),
            pan_tilt_speed_bezier: BezierParams::default(),
            zoom_speed_dead_zone: 0.0,
            zoom_speed_curve: CurveType::default(),
            zoom_speed_bezier: BezierParams::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ButtonMapping {
    pub action: String,
    pub primary_button: String,
    pub secondary_button: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BezierParams {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

impl Default for BezierParams {
    fn default() -> Self {
        Self {
            x1: 0.0,
            y1: 0.0,
            x2: 1.0,
            y2: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoystickValues {
    pub pan: f64,
    pub tilt: f64,
    pub pan_speed: f64,
    pub zoom: f64,
    pub zoom_speed: f64,
    pub left_x: f64,
    pub left_y: f64,
    pub right_x: f64,
    pub right_y: f64,
    pub z_axis: f64,
    /// All extracted named axes this tick (e.g. `lt`, `rt`, vendor names) for Remap live UI.
    #[serde(default)]
    pub named_axes: std::collections::HashMap<String, f64>,
}

impl Default for JoystickValues {
    fn default() -> Self {
        Self {
            pan: 0.0,
            tilt: 0.0,
            pan_speed: 0.0,
            zoom: 0.0,
            zoom_speed: 0.0,
            left_x: 0.0,
            left_y: 0.0,
            right_x: 0.0,
            right_y: 0.0,
            z_axis: 0.0,
            named_axes: std::collections::HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiscoveredDevice {
    pub id: String,
    pub name: String,
    pub protocol: CameraProtocol,
    pub address: String,
    pub port: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxisDetail {
    pub name: String,
    pub usage_page: u16,
    pub usage: u16,
    pub link_collection: u16,
    pub report_id: u8,
    pub logical_min: i32,
    pub logical_max: i32,
    pub bit_size: u16,
    pub byte_offset: usize,
    #[serde(default)]
    pub hat_direction: Option<u8>,
}

// ── Layer 1: HID Vendor Profile (byte-offset mapping) ──

fn default_bit_size() -> u16 {
    8
}

fn default_mapping_type() -> String {
    "axis".to_string()
}

fn default_dpad_encoding() -> String {
    "hat".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorAxisDef {
    pub offset: usize,
    pub logical_min: i32,
    pub logical_max: i32,
    #[serde(default = "default_mapping_type")]
    pub mapping_type: String,
    #[serde(default)]
    pub inverted: bool,
    #[serde(default)]
    pub bit_index: Option<u8>,
    #[serde(default = "default_bit_size")]
    pub bit_size: u16,
    /// Normalized idle rest in [-1, 1] after bipolar HID normalize of snapped calibration raw.
    /// `None` = never calibrated (UI prompts Capture rest; runtime uses name heuristic).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorDpadDef {
    pub offset: usize,
    pub bit_index: u8,
    pub logical_min: i32,
    pub logical_max: i32,
    #[serde(default)]
    pub inverted: bool,
    #[serde(default = "default_dpad_encoding")]
    pub encoding: String,
    #[serde(default)]
    pub direction_bits: std::collections::HashMap<String, u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorProfile {
    pub name: String,
    pub report_id: u8,
    pub axes: std::collections::HashMap<String, VendorAxisDef>,
    #[serde(default)]
    pub dpads: std::collections::HashMap<String, VendorDpadDef>,
}

// ── Layer 1: Raw report event payload ──

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawReportPayload {
    pub controller_id: String,
    pub report_id: u8,
    pub bytes: Vec<u8>,
    pub deltas: Vec<ByteDelta>,
}

/// Emitted when a controller profile is activated or cleared (`active-profile-changed`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveProfileChanged {
    pub controller_id: String,
    /// `None` when the active profile was cleared (disconnect / clear command).
    pub profile_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ByteDelta {
    pub offset: usize,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ControllerInfo {
    pub display_name: String,
    pub id: String,
    pub controller_type: String,
    pub available_axes: Vec<String>,
    pub button_count: u16,
    pub axes: Vec<AxisDetail>,
    pub has_vendor_profile: bool,
    #[serde(default)]
    pub button_byte_offsets: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VideoSourceConfig {
    pub protocol: String,
    pub source_name: String,
    pub url: String,
}

// ── Error Types ──

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Camera not found: {0}")]
    CameraNotFound(String),
    #[error("Camera ({0}) is not connected")]
    CameraNotConnected(String),
    #[error("No active camera selected")]
    NoActiveCamera,
    #[error("Transport error for camera '{camera}': {message}")]
    TransportError { camera: String, message: String },
    #[error("Protocol not supported: {0:?}")]
    ProtocolNotSupported(CameraProtocol),
    #[error("{0}")]
    SerialError(String),
    #[error("{0}")]
    UdpError(String),
    #[error("{0}")]
    VideoError(String),
    #[error("Controller not connected: {0}")]
    ControllerNotConnected(String),
    #[error("Profile parse error: {0}")]
    ProfileParseError(String),
    #[error("Internal error: {0}")]
    Internal(String),
}

/// Stable IPC code: the variant name only. Payloads stay in `message`.
fn app_error_code(err: &AppError) -> &'static str {
    match err {
        AppError::CameraNotFound(_) => "CameraNotFound",
        AppError::CameraNotConnected(_) => "CameraNotConnected",
        AppError::NoActiveCamera => "NoActiveCamera",
        AppError::TransportError { .. } => "TransportError",
        AppError::ProtocolNotSupported(_) => "ProtocolNotSupported",
        AppError::SerialError(_) => "SerialError",
        AppError::UdpError(_) => "UdpError",
        AppError::VideoError(_) => "VideoError",
        AppError::ControllerNotConnected(_) => "ControllerNotConnected",
        AppError::ProfileParseError(_) => "ProfileParseError",
        AppError::Internal(_) => "Internal",
    }
}

impl From<AppError> for AppErrorDto {
    fn from(err: AppError) -> Self {
        let code = app_error_code(&err).to_string();
        let message = err.to_string();
        AppErrorDto {
            code,
            message,
            detail: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AppErrorDto {
    pub code: String,
    pub message: String,
    pub detail: Option<String>,
}

#[cfg(test)]
mod app_error_dto_tests {
    use super::{AppError, AppErrorDto, CameraProtocol};

    #[test]
    fn dto_code_is_bare_variant_name() {
        let payload = "PAYLOAD_SENTINEL_9f3a";
        let cases: Vec<(AppError, &str)> = vec![
            (
                AppError::SerialError(format!("open {payload} failed")),
                "SerialError",
            ),
            (
                AppError::Internal(format!("lock poisoned: {payload}")),
                "Internal",
            ),
            (
                AppError::TransportError {
                    camera: format!("cam-{payload}"),
                    message: "timed out".into(),
                },
                "TransportError",
            ),
            (
                AppError::ProtocolNotSupported(CameraProtocol::ViscaUdp),
                "ProtocolNotSupported",
            ),
            (AppError::NoActiveCamera, "NoActiveCamera"),
            (AppError::CameraNotFound(payload.into()), "CameraNotFound"),
        ];

        for (err, expected_code) in cases {
            let display = err.to_string();
            let dto = AppErrorDto::from(err);
            assert_eq!(dto.code, expected_code);
            assert!(!dto.code.contains(payload));
            assert!(!dto.code.contains('('));
            assert!(!dto.code.contains("ViscaUdp"));
            assert_eq!(dto.message, display);
            assert!(dto.detail.is_none());
        }
    }
}
