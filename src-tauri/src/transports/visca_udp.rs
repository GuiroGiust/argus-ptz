use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::net::UdpSocket;
use tracing::{debug, info};

use crate::models::{AppError, ControlConnectionSettings};
use crate::services::latency_window::LatencyWindow;
use crate::transports::traits::{CameraTransport, TransportResult};
use crate::transports::visca_commands::{
    build_pan_tilt_absolute, build_pan_tilt_drive, build_pan_tilt_position_inq,
    build_pan_tilt_stop, build_zoom_position_inq, build_zoom_stop, build_zoom_tele,
    build_zoom_wide, parse_pan_tilt_position_reply, parse_zoom_position_reply,
};

/// Opt-in send→ACK timing (`ARGUS_PTZ_LAT_ACK=1`), see docs/verification/ptz-latency.md.
const ACK_PROBE_ENV: &str = "ARGUS_PTZ_LAT_ACK";
/// Time every Nth pan/tilt drive command (loop runs at 50 ms → one sample per ~0.5 s).
const ACK_SAMPLE_EVERY: u32 = 10;
const ACK_TIMEOUT: Duration = Duration::from_millis(150);
const ACK_LOG_EVERY: u64 = 20;

#[derive(Debug)]
struct AckProbe {
    window: LatencyWindow,
    timeouts: u64,
    drive_count: u32,
}

/// True if `payload` holds a VISCA ACK (`z0 4y FF`), completion (`z0 5y FF`) or error (`z0 6y ..`).
/// `z` is the camera address + 8 (`9`..=`F`); `80` would be the controller itself.
fn is_visca_reply(payload: &[u8]) -> bool {
    payload
        .windows(2)
        .any(|w| (0x90..=0xF0).contains(&w[0]) && w[0] & 0x0F == 0 && matches!(w[1] >> 4, 4..=6))
}

/// Sony VISCA-over-IP command payload type.
pub(crate) const VISCA_IP_COMMAND: u16 = 0x0100;
/// Sony VISCA-over-IP inquiry payload type.
pub(crate) const VISCA_IP_INQUIRY: u16 = 0x0110;
/// Sony VISCA-over-IP reply payload type.
const VISCA_IP_REPLY: u16 = 0x0111;

/// Frame `payload` with the 8-byte VISCA-over-IP header.
///
/// Layout: payload type `u16` BE (`0x0100` command, `0x0110` inquiry), payload
/// length `u16` BE (payload bytes only), sequence `u32` BE, then `payload`.
pub(crate) fn frame_visca_ip(payload_type: u16, seq: u32, payload: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(8 + payload.len());
    packet.extend_from_slice(&payload_type.to_be_bytes());
    packet.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    packet.extend_from_slice(&seq.to_be_bytes());
    packet.extend_from_slice(payload);
    packet
}

/// A raw VISCA reply: `9x .. FF`.
fn is_raw_visca_reply(payload: &[u8]) -> bool {
    payload.len() >= 3 && payload[0] & 0xF0 == 0x90 && payload[payload.len() - 1] == 0xFF
}

/// Strip an 8-byte VISCA-over-IP header, or accept a raw `9x .. FF` reply.
///
/// Command (`0x0100`), inquiry (`0x0110`), and reply (`0x0111`) headers are
/// recognized. Truncated frames and non-reply junk return `None`.
pub(crate) fn unframe_visca_ip(packet: &[u8]) -> Option<&[u8]> {
    let framed = packet.len() >= 2
        && packet[0] == 0x01
        && matches!(
            u16::from_be_bytes([packet[0], packet[1]]),
            VISCA_IP_COMMAND | VISCA_IP_INQUIRY | VISCA_IP_REPLY
        );
    if framed {
        if packet.len() < 8 {
            return None;
        }
        let payload_len = u16::from_be_bytes([packet[2], packet[3]]) as usize;
        if payload_len == 0 || packet.len() < 8 + payload_len {
            return None;
        }
        let payload = &packet[8..8 + payload_len];
        return is_raw_visca_reply(payload).then_some(payload);
    }
    is_raw_visca_reply(packet).then_some(packet)
}

/// VISCA-over-UDP transport.
///
/// Frames raw VISCA bytes with an 8-byte VISCA-over-IP header:
/// ```text
/// 01 00  00 LL  00 00 00 SS  [81 ... FF]   command
/// 01 10  00 LL  00 00 00 SS  [81 09 ... FF] inquiry
/// ```
///
/// `LL` is the payload length (payload bytes only). Sequence is a `u32` and
/// increments per send. Port default: `52381`.
#[derive(Debug)]
pub struct ViscaUdpTransport {
    socket: UdpSocket,
    sequence_number: AtomicU32,
    target_addr: SocketAddr,
    /// Present only when `ARGUS_PTZ_LAT_ACK=1`; lock held only for counter/sample updates.
    ack_probe: Option<Mutex<AckProbe>>,
}

impl ViscaUdpTransport {
    /// Create a new transport bound to `bind_addr` and sending to `target_addr`.
    pub async fn new(bind_addr: SocketAddr, target_addr: SocketAddr) -> TransportResult<Self> {
        let socket = UdpSocket::bind(bind_addr)
            .await
            .map_err(|e| AppError::UdpError(format!("Failed to bind UDP socket: {e}")))?;

        socket
            .connect(target_addr)
            .await
            .map_err(|e| AppError::UdpError(format!("Failed to connect UDP socket: {e}")))?;

        info!(
            target = %target_addr,
            local = %socket.local_addr().map_or_else(|_| "?".into(), |a| a.to_string()),
            "ViscaUdpTransport created"
        );

        Ok(Self {
            socket,
            sequence_number: AtomicU32::new(1),
            target_addr,
            ack_probe: std::env::var_os(ACK_PROBE_ENV)
                .filter(|v| v == "1")
                .map(|_| {
                    Mutex::new(AckProbe {
                        window: LatencyWindow::new(200),
                        timeouts: 0,
                        drive_count: 0,
                    })
                }),
        })
    }

    /// Convenience constructor from `ControlConnectionSettings`.
    pub async fn from_settings(settings: &ControlConnectionSettings) -> TransportResult<Self> {
        let bind_addr: SocketAddr = "0.0.0.0:0"
            .parse()
            .map_err(|e| AppError::UdpError(format!("Invalid bind address: {e}")))?;

        let target_addr: SocketAddr = format!("{}:{}", settings.ip_address, settings.port)
            .parse()
            .map_err(|e| {
                AppError::UdpError(format!(
                    "Invalid target address {}:{}: {e}",
                    settings.ip_address, settings.port
                ))
            })?;

        Self::new(bind_addr, target_addr).await
    }

    /// Wrap raw VISCA bytes in an 8-byte VISCA-over-IP frame and send.
    ///
    /// Inquiry payloads (`8x 09 ..`) use type `0x0110`; everything else is a command.
    async fn send_packet(&self, raw: &[u8]) -> TransportResult<()> {
        let seq = self.sequence_number.fetch_add(1, Ordering::AcqRel);
        let payload_type = if raw.get(1) == Some(&0x09) {
            VISCA_IP_INQUIRY
        } else {
            VISCA_IP_COMMAND
        };
        let packet = frame_visca_ip(payload_type, seq, raw);

        let sent = self
            .socket
            .send(&packet)
            .await
            .map_err(|e| AppError::UdpError(format!("Failed to send UDP packet: {e}")))?;

        debug!(
            target = %self.target_addr,
            seq = seq,
            len = sent,
            raw = %raw.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "),
            "VISCA packet sent"
        );

        Ok(())
    }

    /// Receive one VISCA reply (8-byte frame or raw `9x .. FF`) within `timeout_ms`.
    /// Rejected datagrams (junk, truncated, control) are skipped; timeout soft-fails.
    async fn recv_visca_payload(&self, timeout_ms: u64) -> TransportResult<Option<Vec<u8>>> {
        let mut buf = vec![0u8; 256];
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(left, self.socket.recv(&mut buf)).await {
                Ok(Ok(n)) => {
                    if let Some(payload) = unframe_visca_ip(&buf[..n]) {
                        return Ok(Some(payload.to_vec()));
                    }
                }
                Ok(Err(e)) => {
                    return Err(AppError::UdpError(format!("VISCA UDP recv failed: {e}")))
                }
                Err(_) => return Ok(None), // timeout
            }
        }
    }

    /// Counts a drive command; true when this one should be ACK-timed.
    fn should_sample_ack(&self) -> bool {
        let Some(probe) = &self.ack_probe else {
            return false;
        };
        let mut p = probe.lock().unwrap_or_else(|e| e.into_inner());
        p.drive_count = p.drive_count.wrapping_add(1);
        p.drive_count % ACK_SAMPLE_EVERY == 0
    }

    /// Send `raw` and wait (≤ ACK_TIMEOUT) for the first VISCA reply; records send→ACK RTT.
    /// Fire-and-forget moves never read replies, so stale ACKs are discarded first (non-blocking).
    async fn send_timed_ack(&self, raw: &[u8]) -> TransportResult<()> {
        let mut buf = [0u8; 256];
        for _ in 0..64 {
            if self.socket.try_recv(&mut buf).is_err() {
                break;
            }
        }

        let start = Instant::now();
        self.send_packet(raw).await?;
        let rtt = loop {
            let left = ACK_TIMEOUT.saturating_sub(start.elapsed());
            if left.is_zero() {
                break None;
            }
            // Recv errors (e.g. Windows ICMP reset) count as no ACK; the send itself succeeded.
            match self
                .recv_visca_payload(left.as_millis().max(1) as u64)
                .await
            {
                Ok(Some(p)) if is_visca_reply(&p) => break Some(start.elapsed()),
                Ok(Some(_)) => continue,
                _ => break None,
            }
        };
        self.record_ack(rtt);
        Ok(())
    }

    fn record_ack(&self, rtt: Option<Duration>) {
        let Some(probe) = &self.ack_probe else {
            return;
        };
        let (summary, timeouts) = {
            let mut p = probe.lock().unwrap_or_else(|e| e.into_inner());
            match rtt {
                Some(d) => p.window.record(d),
                None => p.timeouts += 1,
            }
            if (p.window.total() + p.timeouts) % ACK_LOG_EVERY != 0 {
                return;
            }
            (p.window.summary(), p.timeouts)
        };
        let (n, p50_ms, p95_ms, max_ms) =
            summary.map_or((0, 0.0, 0.0, 0.0), |s| (s.n, s.p50_ms, s.p95_ms, s.max_ms));
        info!(
            target: "argus_ptz_lat",
            stage = "visca_ack",
            camera = %self.target_addr,
            n,
            p50_ms,
            p95_ms,
            max_ms,
            timeouts,
            "PTZ send->ack latency"
        );
    }

    /// Drain stale datagrams so inquiry reply is current.
    async fn drain_rx(&self) {
        let mut buf = [0u8; 256];
        while let Ok(Ok(_)) = tokio::time::timeout(
            std::time::Duration::from_millis(5),
            self.socket.recv(&mut buf),
        )
        .await
        {}
    }
}

#[async_trait]
impl CameraTransport for ViscaUdpTransport {
    async fn send_async(&self, command: Vec<u8>, delay_ms: u64) -> TransportResult<()> {
        if delay_ms > 0 {
            tokio::time::sleep(tokio::time::Duration::from_millis(delay_ms)).await;
        }
        self.send_packet(&command).await
    }

    async fn send_pan_tilt_relative(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        // Near-zero on both axes → send stop
        if pan.abs() < 0.01 && tilt.abs() < 0.01 {
            return self.send_packet(&build_pan_tilt_stop()).await;
        }
        let cmd = build_pan_tilt_drive(pan, tilt, speed, speed);
        if self.should_sample_ack() {
            return self.send_timed_ack(&cmd).await;
        }
        self.send_packet(&cmd).await
    }

    async fn send_zoom_relative(&self, zoom: f64, speed: f64) -> TransportResult<()> {
        if zoom.abs() < 0.01 {
            return self.send_packet(&build_zoom_stop()).await;
        }
        let cmd = if zoom > 0.0 {
            build_zoom_tele(speed)
        } else {
            build_zoom_wide(speed)
        };
        self.send_packet(&cmd).await
    }

    async fn send_pan_tilt_absolute(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        // Clamp to VISCA absolute position range [0, 65535].
        let pan_pos = (pan.clamp(-1.0, 1.0) * 32767.0 + 32767.0) as u32;
        let tilt_pos = (tilt.clamp(-1.0, 1.0) * -32767.0 + 32767.0) as u32;
        let cmd = build_pan_tilt_absolute(pan_pos, tilt_pos, speed);
        self.send_packet(&cmd).await
    }

    async fn send_zoom_absolute(&self, zoom: f64, speed: f64) -> TransportResult<()> {
        // Fallback: map absolute zoom to tele/wide/stop.
        self.send_zoom_relative(zoom, speed).await
    }

    async fn recall_preset(
        &self,
        pan: f64,
        tilt: f64,
        zoom: f64,
        _focus: f64,
    ) -> TransportResult<()> {
        // Send absolute position recall using the coordinate values.
        let pan_pos = (pan.clamp(-1.0, 1.0) * 32767.0 + 32767.0) as u32;
        let tilt_pos = (tilt.clamp(-1.0, 1.0) * -32767.0 + 32767.0) as u32;
        let cmd = build_pan_tilt_absolute(pan_pos, tilt_pos, 0.5);
        self.send_packet(&cmd).await?;

        // Map zoom as a separate zoom tele/wide command if significant.
        if zoom.abs() > 0.01 {
            self.send_zoom_absolute(zoom, 0.5).await?;
        }

        Ok(())
    }

    async fn send_command(&self, command: Vec<u8>) -> TransportResult<()> {
        self.send_packet(&command).await
    }

    async fn query_pose(&self) -> TransportResult<Option<(f64, f64, f64)>> {
        self.drain_rx().await;

        self.send_packet(&build_pan_tilt_position_inq()).await?;
        let mut pan = 0.0;
        let mut tilt = 0.0;
        let mut got_pt = false;
        // Cameras may send ACK then completion; accept first parseable completion within window.
        for _ in 0..6 {
            match self.recv_visca_payload(120).await? {
                Some(payload) => {
                    if let Some((p, t)) = parse_pan_tilt_position_reply(&payload) {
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
            tracing::debug!(target = %self.target_addr, "VISCA pan/tilt inquiry: no reply");
            return Ok(None);
        }

        self.drain_rx().await;
        self.send_packet(&build_zoom_position_inq()).await?;
        let mut zoom = 0.0;
        for _ in 0..6 {
            match self.recv_visca_payload(120).await? {
                Some(payload) => {
                    if let Some(z) = parse_zoom_position_reply(&payload) {
                        zoom = z;
                        break;
                    }
                }
                None => break,
            }
        }

        info!(
            target = %self.target_addr,
            pan,
            tilt,
            zoom,
            "VISCA live pose inquiry ok"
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
    use tokio::net::UdpSocket as TokioUdpSocket;

    /// Helper: bind a listen socket, create a transport sending to it, return (transport, listener).
    async fn setup() -> (ViscaUdpTransport, TokioUdpSocket) {
        let listener = TokioUdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind listener");
        let target_addr = listener.local_addr().expect("listener addr");

        let transport = ViscaUdpTransport::new("127.0.0.1:0".parse().unwrap(), target_addr)
            .await
            .expect("create transport");

        (transport, listener)
    }

    /// Receive one command packet from the listener, return (seq, raw_visca).
    async fn recv_packet(listener: &TokioUdpSocket) -> (u32, Vec<u8>) {
        let mut buf = vec![0u8; 1024];
        let n = listener.recv(&mut buf).await.expect("recv");
        assert!(n >= 8, "packet too short: {n}");
        assert_eq!(&buf[..2], &[0x01, 0x00], "command payload type");
        let payload_len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
        assert_eq!(payload_len, n - 8, "length is payload bytes only");
        let seq = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
        let raw = buf[8..n].to_vec();
        (seq, raw)
    }

    #[test]
    fn test_frame_command_and_inquiry_headers() {
        let payload = [0x81, 0x01, 0x04, 0x07, 0x00, 0xFF];
        let cmd = frame_visca_ip(VISCA_IP_COMMAND, 1, &payload);
        assert_eq!(
            &cmd[..8],
            &[
                0x01,
                0x00,
                0x00,
                payload.len() as u8,
                0x00,
                0x00,
                0x00,
                0x01
            ]
        );
        assert_eq!(&cmd[8..], &payload);

        let inq = [0x81, 0x09, 0x00, 0x02, 0xFF];
        let framed = frame_visca_ip(VISCA_IP_INQUIRY, 2, &inq);
        assert_eq!(
            &framed[..8],
            &[0x01, 0x10, 0x00, inq.len() as u8, 0x00, 0x00, 0x00, 0x02]
        );
        assert_eq!(&framed[8..], &inq);
    }

    #[test]
    fn unframe_accepts_8_byte_framed_reply() {
        let payload = [0x90, 0x41, 0xFF];
        let packet = frame_visca_ip(VISCA_IP_REPLY, 7, &payload);
        assert_eq!(unframe_visca_ip(&packet), Some(payload.as_slice()));
    }

    #[test]
    fn unframe_accepts_raw_reply() {
        let payload = [0x90, 0x51, 0xFF];
        assert_eq!(unframe_visca_ip(&payload), Some(payload.as_slice()));
    }

    #[test]
    fn unframe_rejects_truncated() {
        let payload = [0x90, 0x50, 0x00, 0xFF];
        let mut packet = frame_visca_ip(VISCA_IP_REPLY, 1, &payload);
        packet.pop();
        assert_eq!(unframe_visca_ip(&packet), None);
        assert_eq!(unframe_visca_ip(&[0x01, 0x11, 0x00, 0x04]), None);
    }

    #[test]
    fn unframe_rejects_junk() {
        assert_eq!(unframe_visca_ip(&[0x00, 0x11, 0x22, 0x33]), None);
        assert_eq!(
            unframe_visca_ip(&[0x81, 0x01, 0x04, 0x07, 0x00, 0xFF]),
            None
        );
        let framed_command = frame_visca_ip(VISCA_IP_REPLY, 1, &[0x81, 0x01, 0xFF]);
        assert_eq!(unframe_visca_ip(&framed_command), None);
    }

    #[test]
    fn test_is_visca_reply() {
        assert!(is_visca_reply(&[0x90, 0x41, 0xFF]));
        assert!(is_visca_reply(&[0x90, 0x51, 0xFF]));
        assert!(is_visca_reply(&[0x90, 0x60, 0x02, 0xFF]));
        assert!(!is_visca_reply(&[0x81, 0x01, 0x06, 0x01, 0xFF]));
        assert!(!is_visca_reply(&[]));
        assert!(
            !is_visca_reply(&[0x80, 0x41, 0xFF]),
            "0x80 is the controller"
        );
        assert!(!is_visca_reply(&[0x80, 0x51, 0xFF]));
        assert!(is_visca_reply(&[0xF0, 0x41, 0xFF]));
    }

    #[tokio::test]
    async fn recv_skips_rejected_datagrams_until_reply() {
        let (transport, listener) = setup().await;
        let me = transport.socket.local_addr().expect("transport addr");
        listener
            .send_to(&[0x00, 0x11, 0x22], me)
            .await
            .expect("junk");
        let mut truncated = frame_visca_ip(VISCA_IP_REPLY, 1, &[0x90, 0x41, 0xFF]);
        truncated.pop();
        listener.send_to(&truncated, me).await.expect("truncated");
        let reply = frame_visca_ip(VISCA_IP_REPLY, 2, &[0x90, 0x51, 0xFF]);
        listener.send_to(&reply, me).await.expect("reply");
        let got = transport.recv_visca_payload(500).await.expect("recv");
        assert_eq!(got.as_deref(), Some([0x90, 0x51, 0xFF].as_slice()));
        assert_eq!(transport.recv_visca_payload(20).await.expect("recv"), None);
    }

    #[tokio::test]
    async fn test_inquiry_frame_type() {
        let (transport, listener) = setup().await;
        let inq = build_pan_tilt_position_inq();
        transport.send_command(inq.clone()).await.expect("inquiry");
        let mut buf = vec![0u8; 1024];
        let n = listener.recv(&mut buf).await.expect("recv");
        assert!(n >= 8, "packet too short: {n}");
        assert_eq!(&buf[..2], &[0x01, 0x10], "inquiry payload type");
        let payload_len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
        assert_eq!(payload_len, n - 8);
        let seq = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
        assert_eq!(seq, 1);
        assert_eq!(&buf[8..n], &inq);
    }

    #[tokio::test]
    async fn test_packet_framing() {
        let (transport, listener) = setup().await;
        transport
            .send_command(vec![0x81, 0x01, 0x04, 0x07, 0x00, 0xFF])
            .await
            .expect("send_command");
        let (seq, raw) = recv_packet(&listener).await;
        assert_eq!(seq, 1);
        assert_eq!(raw, vec![0x81, 0x01, 0x04, 0x07, 0x00, 0xFF]);
    }

    #[tokio::test]
    async fn test_sequence_increments() {
        let (transport, listener) = setup().await;
        for expected_seq in 1..=5 {
            transport
                .send_command(vec![0x81, 0xFF])
                .await
                .expect("send_command");
            let (seq, _) = recv_packet(&listener).await;
            assert_eq!(seq, expected_seq);
        }
    }

    #[tokio::test]
    async fn test_send_pan_tilt_relative_right_up() {
        let (transport, listener) = setup().await;
        transport
            .send_pan_tilt_relative(0.5, 0.5, 0.5)
            .await
            .expect("pan_tilt_relative");
        let (_, raw) = recv_packet(&listener).await;
        // raw should be a pan/tilt drive command
        assert_eq!(raw[0], 0x81);
        assert_eq!(raw[3], 0x01); // drive
        assert_eq!(raw[6], 0x02); // pan right
        assert_eq!(raw[7], 0x01); // tilt up
    }

    #[tokio::test]
    async fn test_send_pan_tilt_relative_stop_on_zero() {
        let (transport, listener) = setup().await;
        transport
            .send_pan_tilt_relative(0.0, 0.0, 0.5)
            .await
            .expect("pan_tilt_relative");
        let (_, raw) = recv_packet(&listener).await;
        assert_eq!(raw, build_pan_tilt_stop());
    }

    #[tokio::test]
    async fn test_send_zoom_tele() {
        let (transport, listener) = setup().await;
        transport
            .send_zoom_relative(1.0, 0.5)
            .await
            .expect("zoom_tele");
        let (_, raw) = recv_packet(&listener).await;
        assert_eq!(raw[0], 0x81);
        assert_eq!(raw[4] & 0xF0, 0x20); // tele prefix
    }

    #[tokio::test]
    async fn test_send_zoom_wide() {
        let (transport, listener) = setup().await;
        transport
            .send_zoom_relative(-1.0, 0.5)
            .await
            .expect("zoom_wide");
        let (_, raw) = recv_packet(&listener).await;
        assert_eq!(raw[0], 0x81);
        assert_eq!(raw[4] & 0xF0, 0x30); // wide prefix
    }

    #[tokio::test]
    async fn test_send_zoom_stop_on_zero() {
        let (transport, listener) = setup().await;
        transport
            .send_zoom_relative(0.0, 0.5)
            .await
            .expect("zoom_stop");
        let (_, raw) = recv_packet(&listener).await;
        assert_eq!(raw, build_zoom_stop());
    }

    #[tokio::test]
    async fn test_send_pan_tilt_absolute() {
        let (transport, listener) = setup().await;
        transport
            .send_pan_tilt_absolute(0.0, 0.0, 0.5)
            .await
            .expect("pan_tilt_absolute");
        let (_, raw) = recv_packet(&listener).await;
        assert_eq!(raw[0], 0x81);
        assert_eq!(raw[3], 0x02); // absolute type
    }

    #[tokio::test]
    async fn test_send_command_raw() {
        let (transport, listener) = setup().await;
        let raw_cmd = vec![0x81, 0x01, 0x04, 0x3F, 0x02, 0x01, 0xFF];
        transport.send_command(raw_cmd.clone()).await.expect("send");
        let (_, raw) = recv_packet(&listener).await;
        assert_eq!(raw, raw_cmd);
    }

    #[tokio::test]
    async fn test_recall_preset_issues_commands() {
        let (transport, listener) = setup().await;
        transport
            .recall_preset(0.0, 0.0, 0.0, 0.0)
            .await
            .expect("recall_preset");
        let (_, raw) = recv_packet(&listener).await;
        // Should be an absolute position command
        assert_eq!(raw[0], 0x81);
        assert_eq!(raw[3], 0x02);
    }

    #[tokio::test]
    async fn test_send_async_with_delay() {
        let (transport, listener) = setup().await;
        let start = std::time::Instant::now();
        transport
            .send_async(vec![0x81, 0xFF], 50)
            .await
            .expect("send_async");
        let elapsed = start.elapsed();
        assert!(elapsed >= std::time::Duration::from_millis(50));
        let (_, raw) = recv_packet(&listener).await;
        assert_eq!(raw, vec![0x81, 0xFF]);
    }

    #[tokio::test]
    async fn test_from_settings() {
        let listener = TokioUdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();

        let settings = ControlConnectionSettings {
            ip_address: "127.0.0.1".to_string(),
            port,
            ..Default::default()
        };

        let transport = ViscaUdpTransport::from_settings(&settings)
            .await
            .expect("from_settings");
        transport
            .send_command(vec![0x81, 0xFF])
            .await
            .expect("send");
        let (_, raw) = recv_packet(&listener).await;
        assert_eq!(raw, vec![0x81, 0xFF]);
    }
}
