#![allow(dead_code)]

pub mod ndi_control;
pub mod obsbot_osc;
pub mod registry;
pub mod traits;
pub mod uvc_control;
pub mod uvc_image;
pub mod visca_commands;
pub mod visca_serial;
pub mod visca_udp;

#[allow(unused_imports)]
pub use ndi_control::NdiControlTransport;
#[allow(unused_imports)]
pub use obsbot_osc::ObsbotOscTransport;
#[allow(unused_imports)]
pub use registry::{TransportFactory, TransportRegistry};
#[allow(unused_imports)]
pub use traits::{CameraTransport, TransportResult};
#[allow(unused_imports)]
pub use uvc_control::UvcControlTransport;
#[allow(unused_imports)]
pub use visca_commands::{
    build_pan_tilt_absolute, build_pan_tilt_drive, build_pan_tilt_stop, build_preset_clear,
    build_preset_recall, build_preset_save, build_zoom_stop, build_zoom_tele, build_zoom_wide,
};
#[allow(unused_imports)]
pub use visca_serial::ViscaSerialTransport;
#[allow(unused_imports)]
pub use visca_udp::ViscaUdpTransport;
