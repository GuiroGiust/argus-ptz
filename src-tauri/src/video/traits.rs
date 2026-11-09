use crate::models::{AppError, VideoSourceConfig};

pub enum CaptureMode {
    Live,
    Thumbnail,
}

/// Trait that every video source (UVC, NDI, RTMP) must implement.
/// Capture runs on a dedicated `std::thread` — all methods are synchronous.
/// Require `Sync` because `VideoManager` (containing `Box<dyn VideoSource>`)
/// lives behind `Arc<RwLock<>>` in `AppState`.
pub trait VideoSource: Send + Sync {
    /// Open the device and begin capturing frames into the ring buffer.
    fn start(&mut self) -> Result<(), AppError>;

    /// Stop capturing and release device resources.
    fn stop(&mut self) -> Result<(), AppError>;

    /// Apply configuration (resolution, format, etc.) before or during capture.
    #[allow(dead_code)] // spec-defined trait method (SPECIFICATION-TAURI.md VideoSource), no caller yet
    fn configure(&mut self, config: VideoSourceConfig) -> Result<(), AppError>;

    /// Hint from the UI: resize captured frames on the capture thread.
    fn set_desired_resolution(&mut self, width: u32, height: u32) -> Result<(), AppError> {
        let _ = (width, height);
        Ok(())
    }

    /// Switch between live rate and thumbnail mode.
    fn set_mode(&mut self, mode: CaptureMode) -> Result<(), AppError> {
        let _ = mode;
        Ok(())
    }
}
