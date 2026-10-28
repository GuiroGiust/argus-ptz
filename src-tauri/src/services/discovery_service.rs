use std::collections::HashSet;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tracing;

use crate::events;
use crate::models::{CameraProtocol, DiscoveredDevice};

const VISCA_PORT: u16 = 52381;
const BROADCAST_ADDR: &str = "255.255.255.255";
const SCAN_INTERVAL: Duration = Duration::from_secs(10);
const SCAN_TIMEOUT: Duration = Duration::from_secs(2);
const VISCA_INQUIRY: [u8; 5] = [0x81, 0x08, 0x00, 0x02, 0xFF];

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
                        std::io::Error::new(std::io::ErrorKind::Other, "no address resolved")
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

    socket
        .send_to(&VISCA_INQUIRY, target)
        .map_err(|e| format!("send failed: {e}"))?;

    let mut buf = [0u8; 1024];
    loop {
        match socket.recv_from(&mut buf) {
            Ok((size, src)) => {
                let response = &buf[..size];
                if let Some(device) = parse_visca_response(response, src) {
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
    if response.len() < 3 {
        return None;
    }

    if response[0] != 0x81 {
        return None;
    }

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
