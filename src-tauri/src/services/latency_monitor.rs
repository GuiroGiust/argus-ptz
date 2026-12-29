//! VISCA UDP RTT sampling for the latency dashboard.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::net::UdpSocket;

use crate::models::{CameraProtocol, ControlConnectionSettings};
use crate::services::latency_window::LatencyWindow;
use crate::state::AppState;
use crate::transports::visca_udp::frame_visca_ip;

type JoinHandle = tokio::task::JoinHandle<()>;

const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const RECV_TIMEOUT: Duration = Duration::from_millis(800);

/// VISCA version inquiry (safe read-only).
const VISCA_VERSION_INQ: &[u8] = &[0x81, 0x09, 0x00, 0x02, 0xFF];
/// Sequence stamped on the version-inquiry probe. A reply must echo it.
const PROBE_SEQUENCE: u32 = 1;

/// Reply to the probe: a VISCA ack (`9x 4y`), completion (`9x 5y`) or error
/// (`9x 6y`), either framed as a `0x0111` reply echoing `seq`, or raw `9x .. FF`
/// (cameras without the IP header, same as `visca_udp::unframe_visca_ip`).
fn is_probe_reply(datagram: &[u8], seq: u32) -> bool {
    let is_reply = |p: &[u8]| {
        p.len() >= 2
            && (0x90..=0xF0).contains(&p[0])
            && p[0] & 0x0F == 0
            && matches!(p[1] >> 4, 4..=6)
    };
    if datagram.first() == Some(&0x01) {
        let Some(header) = datagram.get(..8) else {
            return false;
        };
        let payload_len = u16::from_be_bytes([header[2], header[3]]) as usize;
        return u16::from_be_bytes([header[0], header[1]]) == 0x0111
            && u32::from_be_bytes([header[4], header[5], header[6], header[7]]) == seq
            && datagram.get(8..8 + payload_len).is_some_and(is_reply);
    }
    datagram.last() == Some(&0xFF) && is_reply(datagram)
}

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

/// One sample the monitor loop turns into a [`LatencySamplePayload`].
struct ProbeSample {
    camera_id: String,
    result: Result<f64, String>,
}

/// Side effects one monitor iteration needs. Production uses [`AppProbe`]; tests use a fake.
#[async_trait]
trait LatencyProbe: Send + Sync + 'static {
    /// Held until the loop returns. Tests count live runs; production returns a no-op.
    fn watch(&self) -> LoopWatch;
    /// `None` when no camera is active (the loop waits, and does not emit).
    async fn poll(&self) -> Option<ProbeSample>;
    fn emit_sample(&self, payload: &LatencySamplePayload);
}

/// Drops when the loop future ends, including cooperative exit after replace.
struct LoopWatch {
    live: Option<Arc<AtomicUsize>>,
    on_exit: Option<Arc<AtomicBool>>,
}

impl LoopWatch {
    fn noop() -> Self {
        Self {
            live: None,
            on_exit: None,
        }
    }
}

impl Drop for LoopWatch {
    fn drop(&mut self) {
        if let Some(live) = &self.live {
            live.fetch_sub(1, Ordering::SeqCst);
        }
        if let Some(flag) = &self.on_exit {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

struct AppProbe {
    app: AppHandle,
}

#[async_trait]
impl LatencyProbe for AppProbe {
    fn watch(&self) -> LoopWatch {
        LoopWatch::noop()
    }

    async fn poll(&self) -> Option<ProbeSample> {
        let snapshot = {
            let state = self.app.state::<AppState>();
            let mgr = state
                .camera_manager
                .read()
                .unwrap_or_else(|e| e.into_inner());
            mgr.get_active_camera()
                .map(|c| (c.id.to_string(), c.control.clone()))
        };
        let (camera_id, control) = snapshot?;
        let result = measure_rtt(&control).await;
        Some(ProbeSample { camera_id, result })
    }

    fn emit_sample(&self, payload: &LatencySamplePayload) {
        let _ = self.app.emit(crate::events::LATENCY_SAMPLE, payload);
    }
}

/// Cancel token for one latency-monitor run.
///
/// Each `start` installs a fresh `Arc`. The previous loop keeps the old one, so
/// a later start cannot store `true` into a loop that is already supposed to
/// exit. `replaced` marks a run a newer start took over; that run emits nothing.
struct RunToken {
    running: AtomicBool,
    replaced: AtomicBool,
}

impl RunToken {
    fn armed() -> Arc<Self> {
        Arc::new(Self {
            running: AtomicBool::new(true),
            replaced: AtomicBool::new(false),
        })
    }

    fn idle() -> Arc<Self> {
        Arc::new(Self {
            running: AtomicBool::new(false),
            replaced: AtomicBool::new(false),
        })
    }

    fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn cancel(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    fn mark_replaced(&self) {
        self.replaced.store(true, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
    }

    fn allow_emit(&self) -> bool {
        !self.replaced.load(Ordering::SeqCst) && self.is_running()
    }
}

struct Gate {
    token: Arc<RunToken>,
    handle: Option<JoinHandle>,
}

pub struct LatencyMonitor {
    gate: Mutex<Gate>,
}

impl Default for LatencyMonitor {
    fn default() -> Self {
        Self {
            gate: Mutex::new(Gate {
                token: RunToken::idle(),
                handle: None,
            }),
        }
    }
}

impl LatencyMonitor {
    pub fn is_running(&self) -> bool {
        self.gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .token
            .is_running()
    }

    pub fn stop(&self) {
        let mut gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        gate.token.cancel();
        // Detach. The loop leaves on its own token; aborting would drop it
        // mid-sample. A later start must not flip this token back to true.
        gate.handle.take();
    }

    pub fn start(&self, app: AppHandle) {
        self.start_with(AppProbe { app });
    }

    fn start_with<P: LatencyProbe>(&self, probe: P) {
        let mut gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        if gate.token.is_running() {
            return;
        }
        let token = RunToken::armed();
        let previous = std::mem::replace(&mut gate.token, Arc::clone(&token));
        previous.mark_replaced();
        gate.handle.take();
        // `tokio::spawn` (not the Tauri runtime helper) so a paused test clock
        // advances this sleep. Tauri commands already run on this runtime.
        gate.handle = Some(tokio::spawn(async move {
            run_monitor(probe, token).await;
        }));
    }
}

async fn run_monitor<P: LatencyProbe>(probe: P, token: Arc<RunToken>) {
    let _watch = probe.watch();
    let mut min_ms = f64::MAX;
    let mut max_ms = 0.0_f64;
    let mut sum_ms = 0.0_f64;
    let mut count = 0_u64;
    let mut window = LatencyWindow::new(100);

    while token.allow_emit() {
        let Some(sample) = probe.poll().await else {
            tokio::time::sleep(SAMPLE_INTERVAL).await;
            continue;
        };

        // Stop or a newer start can land while `poll` is measuring. This run's
        // token stays false; drop the sample so the replaced run emits nothing.
        if !token.allow_emit() {
            break;
        }

        let (rtt_ms, ok, message) = match sample.result {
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

        probe.emit_sample(&LatencySamplePayload {
            camera_id: sample.camera_id,
            rtt_ms,
            min_ms: if min_ms == f64::MAX { 0.0 } else { min_ms },
            max_ms,
            avg_ms,
            p50_ms: window.percentile(50.0).unwrap_or(0.0),
            p95_ms: window.percentile(95.0).unwrap_or(0.0),
            ok,
            message,
        });

        tokio::time::sleep(SAMPLE_INTERVAL).await;
    }
}

fn latency_udp_target(control: &ControlConnectionSettings) -> Result<std::net::SocketAddr, String> {
    let port = if control.port == 0 { 52381 } else { control.port };
    if control.ip_address.trim().is_empty() {
        return Err("No IP configured".into());
    }
    format!("{}:{}", control.ip_address.trim(), port)
        .parse()
        .map_err(|e| format!("Bad address: {e}"))
}

async fn measure_rtt(control: &ControlConnectionSettings) -> Result<f64, String> {
    match &control.protocol {
        CameraProtocol::ViscaUdp => {
            let target = latency_udp_target(control)?;

            let socket = UdpSocket::bind("0.0.0.0:0")
                .await
                .map_err(|e| format!("Bind failed: {e}"))?;
            socket
                .connect(target)
                .await
                .map_err(|e| format!("Connect failed: {e}"))?;

            // VISCA-over-IP inquiry: 8-byte header, payload type 0x0110.
            let packet = frame_visca_ip(0x0110, PROBE_SEQUENCE, VISCA_VERSION_INQ);

            let start = Instant::now();
            socket
                .send(&packet)
                .await
                .map_err(|e| format!("Send failed: {e}"))?;

            let mut buf = [0u8; 256];
            // One datagram, same timeout as before. Junk or a wrong sequence is
            // Err immediately; this does not keep reading until the timeout.
            match tokio::time::timeout(RECV_TIMEOUT, socket.recv(&mut buf)).await {
                Ok(Ok(n)) if is_probe_reply(&buf[..n], PROBE_SEQUENCE) => {
                    Ok(start.elapsed().as_secs_f64() * 1000.0)
                }
                Ok(Ok(_)) => Err("Not a VISCA reply".into()),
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use async_trait::async_trait;
    use tokio::net::UdpSocket;
    use tokio::sync::Notify;

    use super::{LatencyMonitor, LatencyProbe, LatencySamplePayload, LoopWatch, ProbeSample};
    use crate::models::{CameraProtocol, ControlConnectionSettings};
    use crate::transports::visca_udp::frame_visca_ip;

    struct ProbeInner {
        emits: Mutex<Vec<LatencySamplePayload>>,
        entries: Arc<AtomicUsize>,
        live: Arc<AtomicUsize>,
        on_exit: Option<Arc<AtomicBool>>,
        entered_poll: AtomicBool,
        release: AtomicBool,
        block: bool,
        wake: Notify,
    }

    #[derive(Clone)]
    struct FakeProbe {
        inner: Arc<ProbeInner>,
    }

    impl FakeProbe {
        fn counting(
            entries: Arc<AtomicUsize>,
            live: Arc<AtomicUsize>,
            on_exit: Option<Arc<AtomicBool>>,
        ) -> Self {
            Self::build(entries, live, on_exit, false)
        }

        fn blocking() -> Self {
            Self::build(
                Arc::new(AtomicUsize::new(0)),
                Arc::new(AtomicUsize::new(0)),
                None,
                true,
            )
        }

        fn ready() -> Self {
            Self::build(
                Arc::new(AtomicUsize::new(0)),
                Arc::new(AtomicUsize::new(0)),
                None,
                false,
            )
        }

        fn build(
            entries: Arc<AtomicUsize>,
            live: Arc<AtomicUsize>,
            on_exit: Option<Arc<AtomicBool>>,
            block: bool,
        ) -> Self {
            Self {
                inner: Arc::new(ProbeInner {
                    emits: Mutex::new(Vec::new()),
                    entries,
                    live,
                    on_exit,
                    entered_poll: AtomicBool::new(false),
                    release: AtomicBool::new(false),
                    block,
                    wake: Notify::new(),
                }),
            }
        }

        fn entered_poll(&self) -> bool {
            self.inner.entered_poll.load(Ordering::SeqCst)
        }

        fn release(&self) {
            self.inner.release.store(true, Ordering::SeqCst);
            self.inner.wake.notify_waiters();
        }

        fn emit_count(&self) -> usize {
            self.inner.emits.lock().unwrap().len()
        }

        fn emits(&self) -> Vec<LatencySamplePayload> {
            self.inner.emits.lock().unwrap().clone()
        }

        async fn wait_released(&self) {
            let wake = &self.inner.wake;
            let mut notified = std::pin::pin!(wake.notified());
            loop {
                if self.inner.release.load(Ordering::SeqCst) {
                    return;
                }
                notified.as_mut().enable();
                if self.inner.release.load(Ordering::SeqCst) {
                    return;
                }
                notified.as_mut().await;
                notified.set(wake.notified());
            }
        }
    }

    #[async_trait]
    impl LatencyProbe for FakeProbe {
        fn watch(&self) -> LoopWatch {
            self.inner.entries.fetch_add(1, Ordering::SeqCst);
            self.inner.live.fetch_add(1, Ordering::SeqCst);
            LoopWatch {
                live: Some(Arc::clone(&self.inner.live)),
                on_exit: self.inner.on_exit.clone(),
            }
        }

        async fn poll(&self) -> Option<ProbeSample> {
            if self.inner.block {
                self.inner.entered_poll.store(true, Ordering::SeqCst);
                self.wait_released().await;
            }
            Some(ProbeSample {
                camera_id: "cam-1".to_string(),
                result: Ok(4.0),
            })
        }

        fn emit_sample(&self, payload: &LatencySamplePayload) {
            self.inner.emits.lock().unwrap().push(payload.clone());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn stop_then_immediate_start_old_loop_exits_within_one_tick() {
        let mon = LatencyMonitor::default();
        let entries = Arc::new(AtomicUsize::new(0));
        let live = Arc::new(AtomicUsize::new(0));
        let old_exited = Arc::new(AtomicBool::new(false));

        mon.start_with(FakeProbe::counting(
            Arc::clone(&entries),
            Arc::clone(&live),
            Some(Arc::clone(&old_exited)),
        ));
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(live.load(Ordering::SeqCst), 1, "first loop did not start");

        let first = Arc::clone(&mon.gate.lock().unwrap().token);
        assert!(first.is_running());

        mon.stop();
        mon.start_with(FakeProbe::counting(
            Arc::clone(&entries),
            Arc::clone(&live),
            None,
        ));

        tokio::time::sleep(super::SAMPLE_INTERVAL).await;
        assert!(
            old_exited.load(Ordering::SeqCst),
            "previous loop still running after one sample interval"
        );
        assert_eq!(
            live.load(Ordering::SeqCst),
            1,
            "expected exactly one live loop, live={}",
            live.load(Ordering::SeqCst)
        );
        assert!(
            !first.is_running(),
            "stop then start revived the previous run"
        );
        assert!(mon.is_running(), "replacement run should be running");

        tokio::time::sleep(super::SAMPLE_INTERVAL).await;
        assert_eq!(
            live.load(Ordering::SeqCst),
            1,
            "old loop still alive after another tick, live={}",
            live.load(Ordering::SeqCst)
        );
        assert_eq!(
            entries.load(Ordering::SeqCst),
            2,
            "restart should enter a second loop and leave the first"
        );

        mon.stop();
        assert!(!mon.is_running());
        tokio::time::sleep(super::SAMPLE_INTERVAL).await;
        assert_eq!(
            live.load(Ordering::SeqCst),
            0,
            "stop should end the remaining loop"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn replaced_run_emits_zero_events_after_replacement() {
        let mon = LatencyMonitor::default();
        let old = FakeProbe::blocking();
        let replacement = FakeProbe::ready();

        mon.start_with(old.clone());
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert!(
            old.entered_poll(),
            "old run should be inside the sample that would be emitted"
        );
        assert_eq!(old.emit_count(), 0, "in-flight sample is not emitted yet");

        mon.stop();
        mon.start_with(replacement.clone());
        let at_replace = old.emit_count();
        old.release();

        tokio::time::sleep(super::SAMPLE_INTERVAL * 3).await;

        assert_eq!(
            old.emit_count(),
            at_replace,
            "replaced run must emit nothing after replacement, got {:?}",
            old.emits()
        );
        let emitted = replacement.emits();
        assert!(
            !emitted.is_empty(),
            "replacement run should publish samples"
        );
        assert!(
            emitted.iter().all(|sample| {
                sample.camera_id == "cam-1" && sample.ok && sample.rtt_ms == Some(4.0)
            }),
            "replacement samples should come from the live run: {emitted:?}"
        );
        assert_eq!(emitted[0].message, "4.0 ms");
        mon.stop();
    }

    fn udp_control(ip: &str, port: u16) -> ControlConnectionSettings {
        ControlConnectionSettings {
            protocol: CameraProtocol::ViscaUdp,
            ip_address: ip.to_string(),
            port,
            ..ControlConnectionSettings::default()
        }
    }

    fn framed_reply(seq: u32, payload: &[u8]) -> Vec<u8> {
        frame_visca_ip(0x0111, seq, payload)
    }

    /// Bind `bind`, answer once, and run `measure_rtt`.
    /// `control_port` overrides the bound port (`Some(0)` is the port-0 → 52381 case).
    async fn rtt_with_reply(
        bind: &str,
        control_port: Option<u16>,
        reply: &[u8],
    ) -> Result<f64, String> {
        let listener = UdpSocket::bind(bind).await.expect("bind mock");
        let port = control_port.unwrap_or_else(|| listener.local_addr().expect("addr").port());
        let reply = reply.to_vec();
        let serve = tokio::spawn(async move {
            let mut buf = [0u8; 256];
            let (_, src) = listener.recv_from(&mut buf).await.expect("recv inquiry");
            listener.send_to(&reply, src).await.expect("send reply");
        });
        let result = super::measure_rtt(&udp_control("127.0.0.1", port)).await;
        serve.await.expect("mock task");
        result
    }

    #[tokio::test]
    async fn reply_returns_ok_under_800ms() {
        let completion = [0x90, 0x50, 0x00, 0x01, 0x04, 0x14, 0x00, 0x01, 0xFF];
        for payload in [&[0x90, 0x41, 0xFF][..], &completion[..]] {
            let ms = rtt_with_reply(
                "127.0.0.1:0",
                None,
                &framed_reply(super::PROBE_SEQUENCE, payload),
            )
            .await
            .expect("VISCA reply");
            assert!((0.0..800.0).contains(&ms), "rtt {ms} ms");
        }
    }

    #[tokio::test]
    async fn raw_unframed_reply_counts() {
        // Cameras that answer without the IP header (accepted by visca_udp too).
        let ms = rtt_with_reply("127.0.0.1:0", None, &[0x90, 0x50, 0x00, 0x01, 0xFF])
            .await
            .expect("raw VISCA reply");
        assert!((0.0..800.0).contains(&ms), "rtt {ms} ms");
        let err = rtt_with_reply("127.0.0.1:0", None, &[0x90, 0x50, 0x00])
            .await
            .expect_err("raw reply without FF terminator");
        assert_eq!(err, "Not a VISCA reply");
    }

    #[tokio::test]
    async fn silence_is_timeout() {
        let listener = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let err = super::measure_rtt(&udp_control("127.0.0.1", port))
            .await
            .expect_err("silence");
        assert!(err.starts_with("Timeout"), "{err}");
    }

    #[tokio::test]
    async fn junk_and_wrong_sequence_are_not_replies() {
        let cases = [
            b"not-visca".to_vec(),
            framed_reply(99, &[0x90, 0x50, 0xFF]),
            frame_visca_ip(0x0110, super::PROBE_SEQUENCE, &[0x90, 0x50, 0xFF]),
            framed_reply(super::PROBE_SEQUENCE, &[0x81, 0x09, 0x00, 0x02, 0xFF]),
        ];
        for reply in cases {
            let err = rtt_with_reply("127.0.0.1:0", None, &reply)
                .await
                .expect_err("non-reply");
            assert_eq!(err, "Not a VISCA reply");
        }
    }

    #[tokio::test]
    async fn empty_ip_and_bad_address_are_err() {
        let empty = super::measure_rtt(&udp_control("   ", 52381))
            .await
            .expect_err("blank ip");
        assert_eq!(empty, "No IP configured");

        let bad = super::measure_rtt(&udp_control("not-an-ip", 52381))
            .await
            .expect_err("bad address");
        assert!(bad.starts_with("Bad address"), "{bad}");
    }

    #[tokio::test]
    async fn port_zero_uses_52381() {
        // Check the default without binding 52381, which Windows may allocate
        // as an ephemeral port to another parallel test or process.
        let target = super::latency_udp_target(&udp_control("127.0.0.1", 0)).unwrap();
        assert_eq!(target, "127.0.0.1:52381".parse().unwrap());
        let explicit = super::latency_udp_target(&udp_control("127.0.0.1", 12345)).unwrap();
        assert_eq!(explicit, "127.0.0.1:12345".parse().unwrap());

        let reply = framed_reply(super::PROBE_SEQUENCE, &[0x90, 0x50, 0x00, 0x01, 0xFF]);
        let ms = rtt_with_reply("127.0.0.1:0", None, &reply)
            .await
            .expect("explicit port reaches its UDP server");
        assert!((0.0..800.0).contains(&ms), "rtt {ms} ms");
    }

    #[tokio::test]
    async fn non_udp_protocols_are_err() {
        let cases = [
            (
                CameraProtocol::ViscaSerial,
                "Serial RTT not supported (use VISCA UDP)",
            ),
            (CameraProtocol::ObsbotOsc, "OBSBOT OSC has no RTT inquiry"),
            (CameraProtocol::None, "No control protocol"),
            (CameraProtocol::Uvc, "Unsupported for latency: Uvc"),
            (CameraProtocol::Ndi, "Unsupported for latency: Ndi"),
            (CameraProtocol::Rtmp, "Unsupported for latency: Rtmp"),
            (CameraProtocol::Unknown, "Unsupported for latency: Unknown"),
        ];
        for (protocol, expected) in cases {
            let control = ControlConnectionSettings {
                protocol,
                ..ControlConnectionSettings::default()
            };
            let err = super::measure_rtt(&control).await.expect_err("non-udp");
            assert_eq!(err, expected);
        }
    }
}
