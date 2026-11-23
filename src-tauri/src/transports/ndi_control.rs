//! NDI PTZ control — uses the active video receiver when streaming.
//! Falls back to a short-lived receiver when video is not open.

use async_trait::async_trait;
use tracing::info;

use crate::models::{AppError, ControlConnectionSettings};
use crate::transports::traits::{CameraTransport, TransportResult};

/// Control path for NDI sources that expose PTZ over the NDI SDK.
#[derive(Debug)]
pub struct NdiControlTransport {
    /// NDI source name (same string as video.source_name).
    source_name: String,
}

impl NdiControlTransport {
    pub async fn from_settings(settings: &ControlConnectionSettings) -> TransportResult<Self> {
        // For NDI control, `ip_address` holds the NDI source name.
        // `serial_port` is the fallback when `ip_address` is blank.
        let name = if !settings.ip_address.trim().is_empty() {
            settings.ip_address.trim().to_string()
        } else {
            settings.serial_port.trim().to_string()
        };
        if name.is_empty() {
            return Err(AppError::Internal(
                "NDI control requires source name (set control IP field to NDI source name, or open NDI video first)".into(),
            ));
        }
        info!(source = %name, "NdiControlTransport created");
        Ok(Self { source_name: name })
    }

    #[cfg(windows)]
    fn with_receiver<T, F>(&self, f: F) -> TransportResult<T>
    where
        F: FnOnce(&crate::video::ndi_ffi::NdiReceiver) -> TransportResult<T>,
    {
        use crate::video::ndi_registry;

        // Prefer live video session receiver (same connection as Multiview).
        if let Some(handle) = ndi_registry::lookup_by_source(&self.source_name) {
            let guard = handle
                .lock()
                .map_err(|_| AppError::Internal("NDI handle lock poisoned".into()))?;
            return f(&guard.receiver);
        }

        // Ephemeral receiver for Test Connection / control without video.
        let recv = crate::video::ndi_ffi::NdiReceiver::connect(&self.source_name)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        // Brief settle so PTZ capability may appear.
        std::thread::sleep(std::time::Duration::from_millis(200));
        f(&recv)
    }

    #[cfg(not(windows))]
    fn with_receiver<T, F>(&self, _f: F) -> TransportResult<T>
    where
        F: FnOnce() -> TransportResult<T>,
    {
        Err(AppError::Internal(
            "NDI PTZ is only supported on Windows".into(),
        ))
    }
}

#[async_trait]
impl CameraTransport for NdiControlTransport {
    async fn send_async(&self, _command: Vec<u8>, _delay_ms: u64) -> TransportResult<()> {
        Err(AppError::Internal(
            "NDI control does not accept raw byte commands".into(),
        ))
    }

    async fn send_pan_tilt_relative(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        let pan = pan.clamp(-1.0, 1.0) * speed.clamp(0.0, 1.0).max(0.05);
        let tilt = tilt.clamp(-1.0, 1.0) * speed.clamp(0.0, 1.0).max(0.05);
        let source = self.source_name.clone();
        tokio::task::spawn_blocking(move || {
            let t = NdiControlTransport {
                source_name: source,
            };
            #[cfg(windows)]
            {
                t.with_receiver(|recv| {
                    if pan.abs() < 0.01 && tilt.abs() < 0.01 {
                        return recv.ptz_pan_tilt_speed(0.0, 0.0);
                    }
                    tracing::debug!(pan, tilt, "NDI PTZ pan/tilt speed");
                    recv.ptz_pan_tilt_speed(pan as f32, tilt as f32)
                })
            }
            #[cfg(not(windows))]
            {
                let _ = (t, pan, tilt);
                Err(AppError::Internal("NDI PTZ Windows only".into()))
            }
        })
        .await
        .map_err(|e| AppError::Internal(format!("NDI PTZ join: {e}")))?
    }

    async fn send_zoom_relative(&self, zoom: f64, speed: f64) -> TransportResult<()> {
        let z = zoom.clamp(-1.0, 1.0) * speed.clamp(0.0, 1.0).max(0.05);
        let source = self.source_name.clone();
        tokio::task::spawn_blocking(move || {
            let t = NdiControlTransport {
                source_name: source,
            };
            #[cfg(windows)]
            {
                t.with_receiver(|recv| {
                    if z.abs() < 0.01 {
                        return recv.ptz_zoom_speed(0.0);
                    }
                    recv.ptz_zoom_speed(z as f32)
                })
            }
            #[cfg(not(windows))]
            {
                let _ = (t, z);
                Err(AppError::Internal("NDI PTZ Windows only".into()))
            }
        })
        .await
        .map_err(|e| AppError::Internal(format!("NDI PTZ join: {e}")))?
    }

    async fn send_pan_tilt_absolute(
        &self,
        pan: f64,
        tilt: f64,
        _speed: f64,
    ) -> TransportResult<()> {
        let pan = pan.clamp(-1.0, 1.0) as f32;
        let tilt = tilt.clamp(-1.0, 1.0) as f32;
        let source = self.source_name.clone();
        tokio::task::spawn_blocking(move || {
            let t = NdiControlTransport {
                source_name: source,
            };
            #[cfg(windows)]
            {
                t.with_receiver(|recv| recv.ptz_pan_tilt_absolute(pan, tilt))
            }
            #[cfg(not(windows))]
            {
                let _ = (t, pan, tilt);
                Err(AppError::Internal("NDI PTZ Windows only".into()))
            }
        })
        .await
        .map_err(|e| AppError::Internal(format!("NDI PTZ join: {e}")))?
    }

    async fn send_zoom_absolute(&self, zoom: f64, _speed: f64) -> TransportResult<()> {
        // Map [0,1] zoom to NDI absolute zoom.
        let z = zoom.clamp(0.0, 1.0) as f32;
        let source = self.source_name.clone();
        tokio::task::spawn_blocking(move || {
            let t = NdiControlTransport {
                source_name: source,
            };
            #[cfg(windows)]
            {
                t.with_receiver(|recv| recv.ptz_zoom_absolute(z))
            }
            #[cfg(not(windows))]
            {
                let _ = (t, z);
                Err(AppError::Internal("NDI PTZ Windows only".into()))
            }
        })
        .await
        .map_err(|e| AppError::Internal(format!("NDI PTZ join: {e}")))?
    }

    async fn recall_preset(
        &self,
        pan: f64,
        tilt: f64,
        zoom: f64,
        _focus: f64,
    ) -> TransportResult<()> {
        // Prefer absolute coords (app presets); NDI hardware presets use number in pan if we
        // ever store them separately — for now software absolute.
        self.send_pan_tilt_absolute(pan, tilt, 0.5).await?;
        if zoom.abs() > 0.001 {
            self.send_zoom_absolute(zoom, 0.5).await?;
        }
        Ok(())
    }

    async fn send_command(&self, command: Vec<u8>) -> TransportResult<()> {
        self.send_async(command, 0).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(ip_address: &str, serial_port: &str) -> ControlConnectionSettings {
        ControlConnectionSettings {
            ip_address: ip_address.to_string(),
            serial_port: serial_port.to_string(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn from_settings_trims_ip_address() {
        let transport = NdiControlTransport::from_settings(&settings("  CAM A  ", ""))
            .await
            .expect("ip_address source name");
        assert_eq!(transport.source_name, "CAM A");
    }

    #[tokio::test]
    async fn from_settings_blank_ip_falls_back_to_serial_port() {
        let transport = NdiControlTransport::from_settings(&settings("   ", "CAM B"))
            .await
            .expect("serial_port fallback");
        assert_eq!(transport.source_name, "CAM B");
    }

    #[tokio::test]
    async fn from_settings_ip_address_wins_over_serial_port() {
        let transport = NdiControlTransport::from_settings(&settings("CAM A", "CAM B"))
            .await
            .expect("ip_address precedence");
        assert_eq!(transport.source_name, "CAM A");
    }

    #[tokio::test]
    async fn from_settings_blank_or_whitespace_names_are_internal_error() {
        for (ip_address, serial_port) in [("", ""), ("   ", " \t ")] {
            let err = NdiControlTransport::from_settings(&settings(ip_address, serial_port))
                .await
                .expect_err("blank source name");
            assert!(
                matches!(err, AppError::Internal(_)),
                "expected Internal, got {err:?}"
            );
        }
    }
}
