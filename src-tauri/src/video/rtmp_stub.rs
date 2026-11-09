use crate::models::{AppError, VideoSourceConfig};
use super::traits::{CaptureMode, VideoSource};

// Spec-required stub (SPECIFICATION-TAURI.md: "RtmpVideoSource stub"); not constructed until RTMP lands.
#[allow(dead_code)]
pub struct RtmpVideoSource;

impl RtmpVideoSource {
    #[allow(dead_code)] // spec stub, see struct
    pub fn new() -> Self {
        Self
    }
}

impl VideoSource for RtmpVideoSource {
    fn start(&mut self) -> Result<(), AppError> {
        Err(AppError::VideoError("RTMP video sources are not yet implemented — coming soon".into()))
    }

    fn stop(&mut self) -> Result<(), AppError> {
        Ok(())
    }

    fn configure(&mut self, _config: VideoSourceConfig) -> Result<(), AppError> {
        Ok(())
    }

    fn set_desired_resolution(&mut self, _width: u32, _height: u32) -> Result<(), AppError> {
        Ok(())
    }

    fn set_mode(&mut self, _mode: CaptureMode) -> Result<(), AppError> {
        Ok(())
    }
}
