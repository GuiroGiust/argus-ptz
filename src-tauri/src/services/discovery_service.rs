use std::collections::HashSet;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::events;
use crate::models::{CameraProtocol, DiscoveredDevice};

const VISCA_PORT: u16 = 52381;
const BROADCAST_ADDR: &str = "255.255.255.255";
const SCAN_INTERVAL: Duration = Duration::from_secs(10);
const SCAN_TIMEOUT: Duration = Duration::from_secs(2);

/// Sony VISCA-over-IP header: payload type (u16), payload length (u16), sequence (u32).
const VISCA_IP_HEADER_LEN: usize = 8;
/// Inquiry payload type. Command is `0x0100`; reply is `0x0111`.
const VISCA_IP_INQUIRY: u16 = 0x0110;
/// CAM_VersionInq (`81 09 00 02 FF`). Cameras answer `90 50 … FF`, not another `81` packet.
const VISCA_VERSION_INQ: [u8; 5] = [0x81, 0x09, 0x00, 0x02, 0xFF];

fn visca_over_ip_packet(payload_type: u16, sequence: u32, payload: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(VISCA_IP_HEADER_LEN + payload.len());
    packet.extend_from_slice(&payload_type.to_be_bytes());
    packet.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    packet.extend_from_slice(&sequence.to_be_bytes());
    packet.extend_from_slice(payload);
    packet
}

fn visca_over_ip_inquiry() -> Vec<u8> {
    visca_over_ip_packet(VISCA_IP_INQUIRY, 1, &VISCA_VERSION_INQ)
}

fn is_visca_ip_payload_type(first: u8, second: u8) -> bool {
    matches!(
        (first, second),
        (0x01, 0x00 | 0x10 | 0x11) | (0x02, 0x00 | 0x01)
    )
}

/// ACK (`z0 4y FF`), completion (`z0 5y FF`), or error (`z0 6y … FF`).
/// `z` is the camera address + 8 (`9`..=`F`); `80` would be the controller itself.
fn is_visca_reply_payload(payload: &[u8]) -> bool {
    let Some((&addr, rest)) = payload.split_first() else {
        return false;
    };
    let Some((&terminator, body)) = rest.split_last() else {
        return false;
    };
    let Some(&kind) = body.first() else {
        return false;
    };
    terminator == 0xFF
        && (0x90..=0xF0).contains(&addr)
        && addr & 0x0F == 0
        && matches!(kind >> 4, 4..=6)
        && body.iter().all(|byte| *byte < 0x80)
}

/// Payload of a camera reply, either raw VISCA or behind an 8-byte VISCA-over-IP header.
fn extract_visca_reply(packet: &[u8]) -> Option<&[u8]> {
    if packet.len() >= VISCA_IP_HEADER_LEN + 3 && is_visca_ip_payload_type(packet[0], packet[1]) {
        let rest = &packet[VISCA_IP_HEADER_LEN..];
        let declared = u16::from_be_bytes([packet[2], packet[3]]) as usize;
        if (3..=rest.len()).contains(&declared) && is_visca_reply_payload(&rest[..declared]) {
            return Some(&rest[..declared]);
        }
        return is_visca_reply_payload(rest).then_some(rest);
    }
    is_visca_reply_payload(packet).then_some(packet)
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredDeviceEvent {
    pub device: DiscoveredDevice,
}

pub struct DiscoveryService {
    running: Arc<AtomicBool>,
    handle: Mutex<Option<thread::JoinHandle<()>>>,
    known_devices: Arc<Mutex<HashSet<String>>>,
    timeout_ms: u64,
}

impl Default for DiscoveryService {
    fn default() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            handle: Mutex::new(None),
            known_devices: Arc::new(Mutex::new(HashSet::new())),
            timeout_ms: 10_000, // Default 10 seconds
        }
    }
}

impl DiscoveryService {
    pub fn start(&self, app_handle: AppHandle, timeout_ms: Option<u64>) {
        let running = self.running.clone();
        let known_devices = self.known_devices.clone();
        let timeout_ms = timeout_ms.unwrap_or(self.timeout_ms);

        running.store(true, Ordering::SeqCst);

        let handle = thread::spawn(move || {
            let thread_id = std::thread::current().id();
            tracing::info!("discovery thread: started, id={:?}", thread_id);

            let socket_result = create_broadcast_socket();
            if let Ok(ref _sock) = socket_result {
                tracing::info!("discovery thread: UDP socket bound OK");
            } else {
                tracing::warn!("discovery thread: UDP socket creation failed — network discovery disabled");
            }

            let broadcast_target: Option<SocketAddr> = socket_result.as_ref().ok().and_then(|_| {
                match format!("{BROADCAST_ADDR}:{VISCA_PORT}")
                    .to_socket_addrs()
                    .and_then(|mut addrs| addrs.next().ok_or_else(|| {
                        std::io::Error::other("no address resolved")
                    })) {
                    Ok(addr) => Some(addr),
                    Err(e) => {
                        tracing::warn!("discovery thread: failed to resolve broadcast address: {e}");
                        None
                    }
                }
            });

            let mut scan_count: u64 = 0;
            let mut total_elapsed_ms: u64 = 0;

            while running.load(Ordering::SeqCst) {
                scan_count += 1;
                let iteration_start = std::time::Instant::now();
                tracing::debug!("discovery thread: scan #{scan_count} starting");

                let mut all_devices: Vec<DiscoveredDevice> = Vec::new();

                if let (Ok(ref socket), Some(target)) = (&socket_result, broadcast_target) {
                    match perform_udp_scan(socket, target) {
                        Ok(devices) => all_devices.extend(devices),
                        Err(e) => tracing::warn!("discovery thread: UDP scan #{scan_count} failed: {e}"),
                    }
                }

                match enumerate_serial_ports() {
                    Ok(devices) => all_devices.extend(devices),
                    Err(e) => tracing::warn!("discovery thread: serial enumeration #{scan_count} failed: {e}"),
                }

                match enumerate_webcams() {
                    Ok(devices) => all_devices.extend(devices),
                    Err(e) => tracing::warn!("discovery thread: webcam enumeration #{scan_count} failed: {e}"),
                }

                let mut known = known_devices.lock().unwrap();
                let mut seen: HashSet<String> = HashSet::new();

                for device in &all_devices {
                    seen.insert(device.id.clone());
                    if !known.contains(&device.id) {
                        tracing::info!(
                            "discovery thread: new device found — id='{}' name='{}' proto='{:?}' addr='{}'",
                            device.id, device.name, device.protocol, device.address
                        );
                        let _ = app_handle.emit(
                            events::DEVICE_DISCOVERED,
                            DiscoveredDeviceEvent {
                                device: device.clone(),
                            },
                        );
                    }
                }

                for prev_id in known.iter() {
                    if !seen.contains(prev_id) {
                        tracing::info!("discovery thread: device removed — id='{prev_id}'");
                        let _ = app_handle.emit(
                            events::DEVICE_REMOVED,
                            DiscoveredDeviceEvent {
                                device: DiscoveredDevice {
                                    id: prev_id.clone(),
                                    name: String::new(),
                                    protocol: CameraProtocol::Unknown,
                                    address: String::new(),
                                    port: None,
                                },
                            },
                        );
                    }
                }

                *known = seen;

                if scan_count == 1 {
                    tracing::info!(
                        "discovery thread: first scan complete — {} device(s) found",
                        all_devices.len()
                    );
                }

                // Record elapsed time for this iteration
                let elapsed = iteration_start.elapsed().as_millis() as u64;
                total_elapsed_ms += elapsed;

                // Check timeout
                if timeout_ms > 0 && total_elapsed_ms >= timeout_ms {
                    tracing::info!("discovery thread: timeout reached — {}ms elapsed", total_elapsed_ms);
                    running.store(false, Ordering::SeqCst);
                    break;
                }

                // Sleep between scans, but check for stop/timeout periodically
                for _ in 0..(SCAN_INTERVAL.as_millis() / 100) as u64 {
                    if !running.load(Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                    total_elapsed_ms += 100;
                    if timeout_ms > 0 && total_elapsed_ms >= timeout_ms {
                        tracing::info!("discovery thread: timeout reached during sleep — {}ms", total_elapsed_ms);
                        running.store(false, Ordering::SeqCst);
                        break;
                    }
                }
            }

            tracing::info!("discovery thread stopped — total scans: {scan_count}, total elapsed: {total_elapsed_ms}ms");
            let _ = app_handle.emit(events::DISCOVERY_STOPPED, ());
        });

        *self.handle.lock().unwrap() = Some(handle);
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(handle) = self.handle.lock().unwrap().take() {
            handle.join().ok();
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

fn create_broadcast_socket() -> std::io::Result<UdpSocket> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_read_timeout(Some(SCAN_TIMEOUT))?;
    socket.set_broadcast(true)?;
    Ok(socket)
}

fn perform_udp_scan(
    socket: &UdpSocket,
    target: SocketAddr,
) -> Result<Vec<DiscoveredDevice>, String> {
    let mut devices: Vec<DiscoveredDevice> = Vec::new();

    let inquiry = visca_over_ip_inquiry();
    socket
        .send_to(&inquiry, target)
        .map_err(|e| format!("send failed: {e}"))?;

    let mut buf = [0u8; 1024];
    loop {
        match socket.recv_from(&mut buf) {
            Ok((size, src)) => {
                let response = &buf[..size];
                if let Some(device) = parse_visca_response(response, src) {
                    if devices.iter().any(|known| known.id == device.id) {
                        continue;
                    }
                    devices.push(device);
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                break;
            }
            Err(e) => {
                tracing::warn!("discovery thread: recv error: {e}");
                break;
            }
        }
    }

    Ok(devices)
}

fn parse_visca_response(response: &[u8], src: SocketAddr) -> Option<DiscoveredDevice> {
    extract_visca_reply(response)?;

    let ip = src.ip().to_string();
    let name = format!("VISCA Camera ({ip})");
    let device_id = format!("visca-udp-{ip}:{VISCA_PORT}");

    Some(DiscoveredDevice {
        id: device_id,
        name,
        protocol: CameraProtocol::ViscaUdp,
        address: ip,
        port: Some(VISCA_PORT),
    })
}

fn enumerate_serial_ports() -> Result<Vec<DiscoveredDevice>, String> {
    let ports = serialport::available_ports().map_err(|e| format!("serialport error: {e}"))?;

    let devices: Vec<DiscoveredDevice> = ports
        .into_iter()
        .map(|info| {
            let port_name = info.port_name.clone();
            let device_id = format!("serial-{port_name}");
            DiscoveredDevice {
                id: device_id,
                name: format!("Serial Port ({port_name})"),
                protocol: CameraProtocol::ViscaSerial,
                address: port_name,
                port: None,
            }
        })
        .collect();

    tracing::debug!("discovery thread: found {} serial port(s)", devices.len());
    Ok(devices)
}

fn enumerate_webcams() -> Result<Vec<DiscoveredDevice>, String> {
    let cameras =
        nokhwa::query(nokhwa::utils::ApiBackend::Auto).map_err(|e| format!("nokhwa error: {e}"))?;

    let devices: Vec<DiscoveredDevice> = cameras
        .into_iter()
        .map(|info| {
            let name = info.human_name().to_string();
            let index = info.index();
            let device_id = format!("uvc-{index}");
            DiscoveredDevice {
                id: device_id,
                name: format!("Webcam ({name})"),
                protocol: CameraProtocol::Uvc,
                address: index.to_string(),
                port: None,
            }
        })
        .collect();

    tracing::debug!("discovery thread: found {} webcam(s)", devices.len());
    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_at(packet: &[u8], ip: &str) -> Option<DiscoveredDevice> {
        let src: SocketAddr = format!("{ip}:52381").parse().expect("addr");
        parse_visca_response(packet, src)
    }

    fn assert_camera(packet: &[u8]) {
        let device = parse_at(packet, "192.0.2.20").expect("camera reply");
        assert_eq!(device.address, "192.0.2.20");
        assert_eq!(device.protocol, CameraProtocol::ViscaUdp);
        assert_eq!(device.port, Some(VISCA_PORT));
        assert_eq!(device.id, "visca-udp-192.0.2.20:52381");
        assert_eq!(device.name, "VISCA Camera (192.0.2.20)");
    }

    #[test]
    fn discovery_inquiry_is_framed_version_inq() {
        assert_eq!(
            visca_over_ip_inquiry(),
            [0x01, 0x10, 0x00, 0x05, 0x00, 0x00, 0x00, 0x01, 0x81, 0x09, 0x00, 0x02, 0xFF,]
        );
    }

    #[test]
    fn discovery_parse_raw_version_reply() {
        assert_camera(&[0x90, 0x50, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x01, 0xFF]);
    }

    #[test]
    fn discovery_parse_raw_ack() {
        assert_camera(&[0x90, 0x41, 0xFF]);
    }

    #[test]
    fn discovery_parse_raw_completion() {
        assert_camera(&[0x90, 0x51, 0xFF]);
    }

    #[test]
    fn discovery_parse_raw_error_and_second_address() {
        assert_camera(&[0x90, 0x60, 0x02, 0xFF]);
        assert_camera(&[0xA0, 0x50, 0x00, 0xFF]);
    }

    #[test]
    fn discovery_parse_ip_header_version_reply() {
        let payload = [0x90, 0x50, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x01, 0xFF];
        assert_camera(&visca_over_ip_packet(0x0111, 1, &payload));
    }

    #[test]
    fn discovery_parse_ip_header_ack_ignores_trailing_bytes() {
        let mut packet = visca_over_ip_packet(0x0111, 7, &[0x90, 0x41, 0xFF]);
        packet.extend_from_slice(&[0x00, 0x11]);
        assert_camera(&packet);
    }

    #[test]
    fn discovery_parse_ip_header_accepts_length_mismatch_when_body_is_reply() {
        // Length field is 0, but the bytes after the header are a real completion.
        let mut packet = vec![0x01, 0x11, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01];
        packet.extend_from_slice(&[0x90, 0x51, 0xFF]);
        assert_camera(&packet);
    }

    #[test]
    fn discovery_parse_rejects_junk_and_commands() {
        assert!(parse_at(&[], "192.0.2.20").is_none());
        assert!(parse_at(&[0x00, 0x11, 0x22, 0x33, 0x44], "192.0.2.20").is_none());
        assert!(parse_at(&[0x81, 0x09, 0x00, 0x02, 0xFF], "192.0.2.20").is_none());
        assert!(parse_at(&[0x90, 0x41], "192.0.2.20").is_none());
        assert!(parse_at(&[0x90, 0x00, 0xFF], "192.0.2.20").is_none());
        assert!(parse_at(&[0x90, 0x41, 0xFF, 0x00], "192.0.2.20").is_none());
        assert!(parse_at(&visca_over_ip_inquiry(), "192.0.2.20").is_none());
        let junk = visca_over_ip_packet(0x0111, 1, &[0x00, 0x11, 0x22, 0xFF]);
        assert!(parse_at(&junk, "192.0.2.20").is_none());
        let buried = visca_over_ip_packet(0x0111, 1, &[0x00, 0x90, 0x41, 0xFF]);
        assert!(parse_at(&buried, "192.0.2.20").is_none());
    }

    #[test]
    fn discovery_parse_rejects_controller_source_address() {
        assert!(parse_at(&[0x80, 0x41, 0xFF], "192.0.2.20").is_none());
        assert!(parse_at(&[0x80, 0x50, 0x00, 0xFF], "192.0.2.20").is_none());
        let framed = visca_over_ip_packet(0x0111, 1, &[0x80, 0x51, 0xFF]);
        assert!(parse_at(&framed, "192.0.2.20").is_none());
        assert_camera(&[0xF0, 0x51, 0xFF]);
    }

    #[test]
    fn discovery_loopback_scan_on_127_0_0_1() {
        let camera = UdpSocket::bind("127.0.0.1:0").expect("bind mock camera");
        camera
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("camera timeout");
        let camera_addr = camera.local_addr().expect("camera addr");

        let client = UdpSocket::bind("127.0.0.1:0").expect("bind scanner");
        client
            .set_read_timeout(Some(Duration::from_millis(500)))
            .expect("scanner timeout");

        let server = thread::spawn(move || {
            let mut buf = [0u8; 256];
            let (n, peer) = camera.recv_from(&mut buf).expect("recv inquiry");
            let inquiry = buf[..n].to_vec();
            let ack = visca_over_ip_packet(0x0111, 1, &[0x90, 0x41, 0xFF]);
            camera.send_to(&ack, peer).expect("send framed ack");
            camera
                .send_to(&[0x90, 0x51, 0xFF], peer)
                .expect("send raw completion");
            inquiry
        });

        let devices = perform_udp_scan(&client, camera_addr).expect("scan");
        let inquiry = server.join().expect("mock camera");

        assert_eq!(inquiry, visca_over_ip_inquiry());
        assert_eq!(devices.len(), 1, "ack + completion are one camera");
        let device = &devices[0];
        assert_eq!(device.address, "127.0.0.1");
        assert_eq!(device.protocol, CameraProtocol::ViscaUdp);
        assert_eq!(device.port, Some(VISCA_PORT));
        assert_eq!(device.id, format!("visca-udp-127.0.0.1:{VISCA_PORT}"));
    }
}
