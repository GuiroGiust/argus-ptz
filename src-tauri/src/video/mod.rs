pub mod frame;
pub mod manager;
#[cfg(feature = "e2e-mock-video")]
pub mod mjpeg_parse;
#[cfg(feature = "e2e-mock-video")]
pub mod mjpeg_source;
#[cfg(windows)]
pub mod ndi_ffi;
#[cfg(windows)]
pub mod ndi_registry;
pub mod ndi_source;
pub mod rtmp_stub;
pub mod scale;
pub mod shared_buffer;
pub mod traits;
pub mod uvc_device_gate;
pub mod uvc_resolve;
pub mod uvc_source;

pub use frame::{FramePacket, RingBuffer1};
pub use manager::{FrameSubscriber, VideoLease, VideoManager, VideoSession};
pub use ndi_source::{list_ndi_sources, NdiVideoSource};
#[allow(unused_imports)]
pub use rtmp_stub::RtmpVideoSource;
pub use traits::CaptureMode;
pub use uvc_resolve::{list_uvc_devices, resolve_uvc_device};
pub use uvc_source::UvcVideoSource;
