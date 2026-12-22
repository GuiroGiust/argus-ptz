#![allow(unused_imports)]

pub mod camera;
pub mod hotkeys;
pub mod persist;

pub use camera::{
    ActiveProfileChanged, AppError, AppErrorDto, AxisDetail, BezierParams, ButtonMapping,
    CameraConnectionStatus, CameraPreset, CameraProtocol, CameraSource, ControlConnectionSettings,
    ControllerInfo, ControllerProfile, CurveType, DiscoveredDevice, JoystickValues, PtzPose,
    UvcSettings, VendorAxisDef, VendorDpadDef, VendorProfile, VideoConnectionSettings,
    VideoSourceConfig,
};
#[cfg(target_os = "windows")]
pub use camera::{ByteDelta, RawReportPayload};
pub use hotkeys::{
    default_hotkey_bindings, find_chord_conflict, hotkey_bindings_path, is_modifier_code,
    load_hotkey_bindings, save_hotkey_bindings, HotkeyBindingsFile, HotkeyChord, SetHotkeyResult,
};
