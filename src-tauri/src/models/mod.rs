#![allow(dead_code)]
#![allow(unused_imports)]

pub mod camera;
pub mod hotkeys;

pub use camera::{
    ActiveProfileChanged, AppError, AppErrorDto, AxisDetail, BezierParams, ButtonMapping,
    ByteDelta, CameraConnectionStatus, CameraPreset, CameraProtocol, CameraSource,
    ControlConnectionSettings, ControllerInfo, ControllerProfile, CurveType, DiscoveredDevice,
    JoystickValues, PtzPose, RawReportPayload, UvcSettings, VendorAxisDef, VendorDpadDef,
    VendorProfile, VideoConnectionSettings, VideoSourceConfig,
};
pub use hotkeys::{
    code_to_label, default_hotkey_bindings, find_chord_conflict, hotkey_bindings_path,
    is_modifier_code, load_hotkey_bindings, save_hotkey_bindings, HotkeyBindingsFile, HotkeyChord,
    SetHotkeyResult, HOLD_ACTIONS,
};
