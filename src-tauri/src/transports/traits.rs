use async_trait::async_trait;

use crate::models::AppError;

pub type TransportResult<T> = Result<T, AppError>;

// False positive: async_trait adds a bare #[must_use] to the boxed-future methods it generates.
#[allow(clippy::double_must_use)]
#[async_trait]
pub trait CameraTransport: Send + Sync + std::fmt::Debug {
    async fn send_async(&self, command: Vec<u8>, delay_ms: u64) -> TransportResult<()>;

    async fn send_pan_tilt_relative(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()>;

    async fn send_zoom_relative(&self, zoom: f64, speed: f64) -> TransportResult<()>;

    async fn send_pan_tilt_absolute(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()>;

    async fn send_zoom_absolute(&self, zoom: f64, speed: f64) -> TransportResult<()>;

    async fn recall_preset(
        &self,
        pan: f64,
        tilt: f64,
        zoom: f64,
        focus: f64,
    ) -> TransportResult<()>;

    async fn send_command(&self, command: Vec<u8>) -> TransportResult<()>;

    /// Seed software-tracked pose (normalized pan/tilt [-1,1], zoom [0,1]).
    /// Used so ephemeral transports (esp. OBSBOT) continue from last known position.
    fn seed_pose(&self, _pan: f64, _tilt: f64, _zoom: f64) {}

    /// Current software-tracked pose if this transport tracks one (OBSBOT).
    fn current_pose(&self) -> Option<(f64, f64, f64)> {
        None
    }

    /// Hardware pose inquiry when the protocol supports it (VISCA pan/tilt/zoom position).
    /// Returns normalized `(pan, tilt, zoom)` or `Ok(None)` if unsupported / no reply.
    async fn query_pose(&self) -> TransportResult<Option<(f64, f64, f64)>> {
        Ok(None)
    }
}
