use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio_serial::{SerialPortBuilderExt, SerialStream};
use tracing::{debug, info};

use crate::models::{AppError, ControlConnectionSettings};
use crate::transports::traits::{CameraTransport, TransportResult};
use crate::transports::visca_commands::{
    build_pan_tilt_absolute, build_pan_tilt_drive, build_pan_tilt_position_inq,
    build_pan_tilt_stop, build_zoom_position_inq, build_zoom_stop, build_zoom_tele,
    build_zoom_wide, parse_pan_tilt_position_reply, parse_zoom_position_reply,
};

/// VISCA-over-Serial transport.
///
/// Sends raw VISCA command bytes over an async serial port.
/// Default: 9600 baud, 8 data bits, no parity, 1 stop bit (8N1).
///
/// Unlike VISCA UDP, there is no framing header — raw bytes are written
/// directly to the serial port.
#[derive(Debug)]
pub struct ViscaSerialTransport {
    port: tokio::sync::Mutex<SerialStream>,
    port_name: String,
}

impl ViscaSerialTransport {
    /// Open a serial port with VISCA defaults (9600 8N1).
    pub async fn new(port_name: &str) -> TransportResult<Self> {
        let port = tokio_serial::new(port_name, 9600)
            .data_bits(tokio_serial::DataBits::Eight)
            .flow_control(tokio_serial::FlowControl::None)
            .parity(tokio_serial::Parity::None)
            .stop_bits(tokio_serial::StopBits::One)
            .open_native_async()
            .map_err(|e| {
                AppError::SerialError(format!("Failed to open serial port {port_name}: {e}"))
            })?;

        info!(port = %port_name, "ViscaSerialTransport created");

        Ok(Self {
            port: tokio::sync::Mutex::new(port),
            port_name: port_name.to_string(),
        })
    }

    /// Convenience constructor from `ControlConnectionSettings`.
    pub async fn from_settings(settings: &ControlConnectionSettings) -> TransportResult<Self> {
        let port_name = &settings.serial_port;
        if port_name.is_empty() {
            return Err(AppError::SerialError("No serial port specified".into()));
        }
        Self::new(port_name).await
    }

    /// Write raw VISCA bytes to the serial port.
    async fn write_raw(&self, raw: &[u8]) -> TransportResult<()> {
        let mut port = self.port.lock().await;

        port.write_all(raw)
            .await
            .map_err(|e| {
                AppError::SerialError(format!(
                    "Failed to write to serial port {}: {e}",
                    self.port_name
                ))
            })?;

        port.flush()
            .await
            .map_err(|e| {
                AppError::SerialError(format!(
                    "Failed to flush serial port {}: {e}",
                    self.port_name
                ))
            })?;

        debug!(
            port = %self.port_name,
            len = raw.len(),
            raw = %raw.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "),
            "VISCA serial bytes written"
        );

        Ok(())
    }

    /// Read one VISCA message ending in `0xFF`; on timeout returns `None` if no bytes arrived, or `Some(partial)` if bytes arrived without `0xFF` (pinned by `read_visca_frame_partial_then_timeout_returns_partial`).
    async fn read_visca_message(&self, timeout_ms: u64) -> TransportResult<Option<Vec<u8>>> {
        let mut port = self.port.lock().await;
        read_visca_frame(&mut *port, timeout_ms)
            .await
            .map_err(|e| {
                AppError::SerialError(format!(
                    "VISCA serial read failed on {}: {e}",
                    self.port_name
                ))
            })
    }
}

/// Read one VISCA frame from `r`.
///
/// Stops on `0xFF`. A read of zero bytes is EOF. The deadline returns whatever
/// bytes arrived (`None` when nothing did). The length check is the existing
/// cap: once the buffer grows past 64 bytes the partial is returned.
async fn read_visca_frame<R: AsyncRead + Unpin>(
    r: &mut R,
    timeout_ms: u64,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut msg = Vec::with_capacity(16);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Ok(if msg.is_empty() { None } else { Some(msg) });
        }
        let mut byte = [0u8; 1];
        match tokio::time::timeout(remaining, r.read(&mut byte)).await {
            Ok(Ok(0)) => {
                return Ok(if msg.is_empty() { None } else { Some(msg) });
            }
            Ok(Ok(_)) => {
                msg.push(byte[0]);
                if byte[0] == 0xFF {
                    return Ok(Some(msg));
                }
                if msg.len() > 64 {
                    return Ok(Some(msg));
                }
            }
            Ok(Err(e)) => return Err(e),
            Err(_) => return Ok(if msg.is_empty() { None } else { Some(msg) }),
        }
    }
}

#[async_trait]
impl CameraTransport for ViscaSerialTransport {
    async fn send_async(&self, command: Vec<u8>, delay_ms: u64) -> TransportResult<()> {
        if delay_ms > 0 {
            tokio::time::sleep(tokio::time::Duration::from_millis(delay_ms)).await;
        }
        self.write_raw(&command).await
    }

    async fn send_pan_tilt_relative(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        if pan.abs() < 0.01 && tilt.abs() < 0.01 {
            return self.write_raw(&build_pan_tilt_stop()).await;
        }
        let cmd = build_pan_tilt_drive(pan, tilt, speed, speed);
        self.write_raw(&cmd).await
    }

    async fn send_zoom_relative(&self, zoom: f64, speed: f64) -> TransportResult<()> {
        if zoom.abs() < 0.01 {
            return self.write_raw(&build_zoom_stop()).await;
        }
        let cmd = if zoom > 0.0 {
            build_zoom_tele(speed)
        } else {
            build_zoom_wide(speed)
        };
        self.write_raw(&cmd).await
    }

    async fn send_pan_tilt_absolute(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        let pan_pos = (pan.clamp(-1.0, 1.0) * 32767.0 + 32767.0) as u32;
        let tilt_pos = (tilt.clamp(-1.0, 1.0) * -32767.0 + 32767.0) as u32;
        let cmd = build_pan_tilt_absolute(pan_pos, tilt_pos, speed);
        self.write_raw(&cmd).await
    }

    async fn send_zoom_absolute(&self, zoom: f64, speed: f64) -> TransportResult<()> {
        self.send_zoom_relative(zoom, speed).await
    }

    async fn recall_preset(
        &self,
        pan: f64,
        tilt: f64,
        zoom: f64,
        _focus: f64,
    ) -> TransportResult<()> {
        let pan_pos = (pan.clamp(-1.0, 1.0) * 32767.0 + 32767.0) as u32;
        let tilt_pos = (tilt.clamp(-1.0, 1.0) * -32767.0 + 32767.0) as u32;
        let cmd = build_pan_tilt_absolute(pan_pos, tilt_pos, 0.5);
        self.write_raw(&cmd).await?;

        if zoom.abs() > 0.01 {
            self.send_zoom_absolute(zoom, 0.5).await?;
        }

        Ok(())
    }

    async fn send_command(&self, command: Vec<u8>) -> TransportResult<()> {
        self.write_raw(&command).await
    }

    async fn query_pose(&self) -> TransportResult<Option<(f64, f64, f64)>> {
        self.write_raw(&build_pan_tilt_position_inq()).await?;
        let mut pan = 0.0;
        let mut tilt = 0.0;
        let mut got_pt = false;
        for _ in 0..6 {
            match self.read_visca_message(150).await? {
                Some(msg) => {
                    if let Some((p, t)) = parse_pan_tilt_position_reply(&msg) {
                        pan = p;
                        tilt = t;
                        got_pt = true;
                        break;
                    }
                }
                None => break,
            }
        }
        if !got_pt {
            tracing::debug!(port = %self.port_name, "VISCA serial pan/tilt inquiry: no reply");
            return Ok(None);
        }

        self.write_raw(&build_zoom_position_inq()).await?;
        let mut zoom = 0.0;
        for _ in 0..6 {
            match self.read_visca_message(150).await? {
                Some(msg) => {
                    if let Some(z) = parse_zoom_position_reply(&msg) {
                        zoom = z;
                        break;
                    }
                }
                None => break,
            }
        }

        info!(
            port = %self.port_name,
            pan,
            tilt,
            zoom,
            "VISCA serial live pose inquiry ok"
        );
        Ok(Some((
            pan.clamp(-1.0, 1.0),
            tilt.clamp(-1.0, 1.0),
            zoom.clamp(0.0, 1.0),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_from_settings_empty_port_fails() {
        let settings = ControlConnectionSettings {
            serial_port: String::new(),
            ..Default::default()
        };
        let result = ViscaSerialTransport::from_settings(&settings).await;
        assert!(result.is_err());
        match result.unwrap_err() {
            AppError::SerialError(msg) => assert!(msg.contains("No serial port specified")),
            other => panic!("Expected SerialError, got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_from_settings_nonexistent_port_fails() {
        let settings = ControlConnectionSettings {
            serial_port: "COM_DOES_NOT_EXIST_9999".to_string(),
            ..Default::default()
        };
        let result = ViscaSerialTransport::from_settings(&settings).await;
        assert!(result.is_err());
        match result.unwrap_err() {
            AppError::SerialError(msg) => assert!(msg.contains("Failed to open")),
            other => panic!("Expected SerialError, got: {other:?}"),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn read_visca_frame_returns_terminated_frame() {
        let (mut reader, mut writer) = tokio::io::duplex(64);
        let frame = [0x90_u8, 0x50, 0x00, 0x01, 0xFF];
        writer.write_all(&frame).await.unwrap();
        let got = read_visca_frame(&mut reader, 150).await.unwrap();
        assert_eq!(got.as_deref(), Some(&frame[..]));
    }

    #[tokio::test(start_paused = true)]
    async fn read_visca_frame_two_back_to_back_returns_first_then_second() {
        let (mut reader, mut writer) = tokio::io::duplex(64);
        let first = [0x90_u8, 0x50, 0x01, 0xFF];
        let second = [0x90_u8, 0x50, 0x02, 0xFF];
        writer.write_all(&first).await.unwrap();
        writer.write_all(&second).await.unwrap();

        let got_first = read_visca_frame(&mut reader, 150).await.unwrap();
        assert_eq!(got_first.as_deref(), Some(&first[..]));

        let got_second = read_visca_frame(&mut reader, 150).await.unwrap();
        assert_eq!(got_second.as_deref(), Some(&second[..]));
    }

    #[tokio::test(start_paused = true)]
    async fn read_visca_frame_65_bytes_without_terminator_hits_cap() {
        let (mut reader, mut writer) = tokio::io::duplex(128);
        // One past the `len > 64` check, plus a tail that must stay unread.
        let mut payload = vec![0x11_u8; 70];
        payload[69] = 0x22;
        writer.write_all(&payload).await.unwrap();

        let got = read_visca_frame(&mut reader, 5_000).await.unwrap();
        assert_eq!(got.as_deref(), Some(&payload[..65]));
    }

    #[tokio::test(start_paused = true)]
    async fn read_visca_frame_eof_with_no_bytes_is_none() {
        let (mut reader, writer) = tokio::io::duplex(64);
        drop(writer);
        let got = read_visca_frame(&mut reader, 150).await.unwrap();
        assert_eq!(got, None);
    }

    #[tokio::test(start_paused = true)]
    async fn read_visca_frame_partial_then_timeout_returns_partial() {
        let (mut reader, mut writer) = tokio::io::duplex(64);
        let partial = [0x90_u8, 0x50, 0x01];
        writer.write_all(&partial).await.unwrap();
        let got = read_visca_frame(&mut reader, 150).await.unwrap();
        assert_eq!(got.as_deref(), Some(&partial[..]));
    }

    #[tokio::test(start_paused = true)]
    async fn read_visca_frame_pan_tilt_reply_parses_to_pose() {
        use crate::transports::visca_commands::{visca_raw_pan_to_norm, visca_raw_tilt_to_norm};

        let (mut reader, mut writer) = tokio::io::duplex(64);
        // pan = tilt = 0x8000 (center). Same fixture as visca_commands.
        let reply = [
            0x90, 0x50, 0x08, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0xFF,
        ];
        writer.write_all(&reply).await.unwrap();

        let frame = read_visca_frame(&mut reader, 150)
            .await
            .unwrap()
            .expect("terminated reply");
        assert_eq!(frame, reply);

        let (pan, tilt) = parse_pan_tilt_position_reply(&frame).expect("pose");
        assert!((pan - visca_raw_pan_to_norm(0x8000)).abs() < 1e-9);
        assert!((tilt - visca_raw_tilt_to_norm(0x8000)).abs() < 1e-9);
    }
}
