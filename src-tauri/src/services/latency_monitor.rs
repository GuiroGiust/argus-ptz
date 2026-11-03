//! VISCA UDP RTT sampling for the latency dashboard.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::net::UdpSocket;

use crate::models::{CameraProtocol, ControlConnectionSettings};
use crate::services::latency_window::LatencyWindow;
use crate::state::AppState;

type JoinHandle = tauri::async_runtime::JoinHandle<()>;

const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const RECV_TIMEOUT: Duration = Duration::from_millis(800);

/// VISCA version inquiry (safe read-only).
const VISCA_VERSION_INQ: &[u8] = &[0x81, 0x09, 0x00, 0x02, 0xFF];

#[derive(Debug, Clone, Serialize)]
pub struct LatencySamplePayload {
    pub camera_id: String,
    pub rtt_ms: Option<f64>,
    pub min_ms: f64,
    pub max_ms: f64,
    pub avg_ms: f64,
    /// Rolling p50/p95 over the last 100 successful samples (0 until the first one).
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub ok: bool,
    pub message: String,
}

pub struct LatencyMonitor {
    running: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle>>,
}

impl Default for LatencyMonitor {
    fn default() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            handle: Mutex::new(None),
        }
    }
}

impl LatencyMonitor {
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        if let Ok(mut h) = self.handle.lock() {
            h.take();
        }
    }

    pub fn start(&self, app: AppHandle) {
        if self.is_running() {
            return;
        }
        let running = self.running.clone();
        running.store(true, Ordering::SeqCst);
        let handle = tauri::async_runtime::spawn(async move {
            run_monitor(app, running).await;
        });
        *self.handle.lock().unwrap() = Some(handle);
    }
}

async fn run_monitor(app: AppHandle, running: Arc<AtomicBool>) {
    let mut min_ms = f64::MAX;
    let mut max_ms = 0.0_f64;
    let mut sum_ms = 0.0_f64;
    let mut count = 0_u64;
    let mut window = LatencyWindow::new(100);

    while running.load(Ordering::SeqCst) {
        let snapshot = {
            let state = app.state::<AppState>();
            let mgr = state
                .camera_manager
                .read()
                .unwrap_or_else(|e| e.into_inner());
            mgr.get_active_camera()
                .map(|c| (c.id.to_string(), c.control.clone()))
        };
        let Some((camera_id, control)) = snapshot else {
            tokio::time::sleep(SAMPLE_INTERVAL).await;
            continue;
        };

        let sample = measure_rtt(&control).await;
        let (rtt_ms, ok, message) = match sample {
            Ok(ms) => {
                min_ms = min_ms.min(ms);
                max_ms = max_ms.max(ms);
                sum_ms += ms;
                count += 1;
                window.record_ms(ms);
                (Some(ms), true, format!("{ms:.1} ms"))
            }
            Err(msg) => (None, false, msg),
        };

        let avg_ms = if count > 0 {
            sum_ms / count as f64
        } else {
            0.0
        };

        let _ = app.emit(
            crate::events::LATENCY_SAMPLE,
            &LatencySamplePayload {
                camera_id,
                rtt_ms,
                min_ms: if min_ms == f64::MAX { 0.0 } else { min_ms },
                max_ms,
                avg_ms,
                p50_ms: window.percentile(50.0).unwrap_or(0.0),
                p95_ms: window.percentile(95.0).unwrap_or(0.0),
                ok,
                message,
            },
        );

        tokio::time::sleep(SAMPLE_INTERVAL).await;
    }
}

async fn measure_rtt(control: &ControlConnectionSettings) -> Result<f64, String> {
    match &control.protocol {
        CameraProtocol::ViscaUdp => {
            let port = if control.port == 0 { 52381 } else { control.port };
            if control.ip_address.trim().is_empty() {
                return Err("No IP configured".into());
            }
            let target: std::net::SocketAddr = format!("{}:{}", control.ip_address.trim(), port)
                .parse()
                .map_err(|e| format!("Bad address: {e}"))?;

            let socket = UdpSocket::bind("0.0.0.0:0")
                .await
                .map_err(|e| format!("Bind failed: {e}"))?;
            socket
                .connect(target)
                .await
                .map_err(|e| format!("Connect failed: {e}"))?;

            // VISCA-over-UDP framing: 01 00 len seq payload
            let mut packet = vec![0x01, 0x00, (1 + VISCA_VERSION_INQ.len()) as u8, 0x01];
            packet.extend_from_slice(VISCA_VERSION_INQ);

            let start = Instant::now();
            socket
                .send(&packet)
                .await
                .map_err(|e| format!("Send failed: {e}"))?;

            let mut buf = [0u8; 256];
            match tokio::time::timeout(RECV_TIMEOUT, socket.recv(&mut buf)).await {
                Ok(Ok(_n)) => Ok(start.elapsed().as_secs_f64() * 1000.0),
                Ok(Err(e)) => Err(format!("Recv error: {e}")),
                Err(_) => {
                    // No reply: still report one-way send time as soft RTT upper bound
                    // but mark as timeout for honesty — use send-only time * 2 estimate
                    let one_way = start.elapsed().as_secs_f64() * 1000.0;
                    Err(format!("Timeout after {one_way:.1} ms (no VISCA reply)"))
                }
            }
        }
        CameraProtocol::ViscaSerial => Err("Serial RTT not supported (use VISCA UDP)".into()),
        CameraProtocol::ObsbotOsc => Err("OBSBOT OSC has no RTT inquiry".into()),
        CameraProtocol::None => Err("No control protocol".into()),
        other => Err(format!("Unsupported for latency: {other:?}")),
    }
}

