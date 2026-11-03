#![allow(dead_code)]

pub mod button_action_service;
mod camera_manager;
pub mod curve_engine;
mod discovery_service;
mod input_service;
#[cfg(target_os = "windows")]
mod hid_report_parser;
#[cfg(target_os = "windows")]
mod input_service_windows;
pub mod latency_monitor;
pub mod latency_window;
pub mod obs_service;
pub mod patrol_service;
pub mod preset_math;
mod ptz_controller;

pub use button_action_service::ButtonActionService;
pub use camera_manager::CameraManager;
// Used by curve_commands / tests; keep crate-visible without wildcard.
#[allow(unused_imports)]
pub use curve_engine::{apply_curve, evaluate_bezier};
pub use discovery_service::DiscoveryService;
pub use input_service::InputService;
pub use latency_monitor::LatencyMonitor;
pub use obs_service::ObsService;
pub use patrol_service::PatrolService;
pub use ptz_controller::PtzController;
