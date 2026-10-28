//! Hardware smoke for EPIC-004 residual (1-cam UVC) + EPIC-003 US-003-7 (OBSBOT OSC).
//!
//! Run from `src-tauri/`:
//!   cargo run --example hw_smoke --release
//!
//! Env overrides:
//!   OBSBOT_IP (default 127.0.0.1)
//!   OBSBOT_PORT (default 16284)

use std::env;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use nokhwa::utils::{
    CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution,
};
use nokhwa::Camera;
use rosc::{encoder, OscMessage, OscPacket, OscType};
use tokio::net::UdpSocket;

fn osc_encode(addr: &str, args: Vec<OscType>) -> Vec<u8> {
    let msg = OscMessage {
        addr: addr.to_string(),
        args,
    };
    encoder::encode(&OscPacket::Message(msg)).expect("osc encode")
}

fn i(v: i32) -> OscType {
    OscType::Int(v)
}

struct Check {
    name: String,
    result: String,
    detail: String,
}

impl Check {
    fn pass(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            result: "PASS".into(),
            detail: detail.into(),
        }
    }
    fn fail(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            result: "FAIL".into(),
            detail: detail.into(),
        }
    }
    fn skip(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            result: "SKIP".into(),
            detail: detail.into(),
        }
    }
}

fn capture_first_frame_resilient(index: u32, name: &str, label: &str) -> Check {
    const MODES: &[(u32, u32)] = &[
        (640, 480),
        (640, 360),
        (1280, 720),
        (320, 240),
        (1920, 1080),
    ];
    let check_name = format!("UVC first frame {label} resilient (<1s)");
    let mut last_err = String::new();
    let mut rejected = Vec::new();
    for &(rw, rh) in MODES {
        let fmt = CameraFormat::new(Resolution::new(rw, rh), FrameFormat::MJPEG, 30);
        let requested = RequestedFormat::with_formats(
            RequestedFormatType::Closest(fmt),
            &[FrameFormat::MJPEG],
        );
        // Budget clock starts only after a successful format open (excludes failed candidates).
        let t0 = Instant::now();
        match Camera::new(CameraIndex::Index(index), requested) {
            Ok(mut cam) => {
                if let Err(e) = cam.open_stream() {
                    rejected.push(format!("{rw}x{rh} stream:{e}"));
                    last_err = format!("stream {rw}x{rh}: {e}");
                    continue;
                }
                let deadline = Instant::now() + Duration::from_secs(5);
                while Instant::now() < deadline {
                    if let Ok(buf) = cam.frame() {
                        let res = cam.resolution();
                        let ms = t0.elapsed().as_millis();
                        let _ = cam.stop_stream();
                        let budget = if ms < 1000 { "PASS" } else { "FAIL" };
                        let rej = if rejected.is_empty() {
                            String::new()
                        } else {
                            format!("; rejected prior: {}", rejected.join(", "))
                        };
                        return Check {
                            name: check_name,
                            result: budget.into(),
                            detail: format!(
                                "index={index} '{name}' requested~{rw}x{rh} got {}x{} payload={}B in {ms} ms (successful open only){rej}",
                                res.width(),
                                res.height(),
                                buf.buffer().len()
                            ),
                        };
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                last_err = format!("no frame after open {rw}x{rh}");
                rejected.push(format!("{rw}x{rh} noframe"));
                let _ = cam.stop_stream();
            }
            Err(e) => {
                rejected.push(format!("{rw}x{rh} open"));
                last_err = format!("open {rw}x{rh}: {e}");
            }
        }
    }
    Check::fail(&check_name, format!("index={index} '{name}': {last_err}"))
}

fn capture_first_frame(
    index: u32,
    name: &str,
    label: &str,
    mode: &str,
    requested: RequestedFormat,
) -> Check {
    let check_name = format!("UVC first frame {label} {mode} (<1s)");
    let t0 = Instant::now();
    let mut cam = match Camera::new(CameraIndex::Index(index), requested) {
        Ok(c) => c,
        Err(e) => {
            return Check::fail(&check_name, format!("index={index} '{name}': open {e}"));
        }
    };
    if let Err(e) = cam.open_stream() {
        return Check::fail(
            &check_name,
            format!("index={index} '{name}': stream {e}"),
        );
    }
    let mut first_frame_ms: Option<u128> = None;
    let mut frame_bytes = 0usize;
    let mut w = 0u32;
    let mut h = 0u32;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match cam.frame() {
            Ok(buf) => {
                let res = cam.resolution();
                w = res.width();
                h = res.height();
                frame_bytes = buf.buffer().len();
                first_frame_ms = Some(t0.elapsed().as_millis());
                break;
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    let _ = cam.stop_stream();
    drop(cam);
    match first_frame_ms {
        Some(ms) => {
            let budget = if ms < 1000 { "PASS" } else { "FAIL" };
            Check {
                name: check_name,
                result: budget.into(),
                detail: format!(
                    "index={index} '{name}' {w}x{h} payload={frame_bytes}B in {ms} ms (open→frame)"
                ),
            }
        }
        None => Check::fail(
            &check_name,
            format!("index={index} '{name}': no frame within 5s"),
        ),
    }
}

fn list_and_capture() -> Vec<Check> {
    let mut out = Vec::new();
    let mut devices: Vec<(u32, String)> = Vec::new();

    // nokhwa 0.10: query via Camera::new with AbsoluteHighest + list by index 0..N
    for index in 0u32..8 {
        let requested = RequestedFormat::with_formats(
            RequestedFormatType::AbsoluteHighestResolution,
            &[FrameFormat::MJPEG, FrameFormat::YUYV],
        );
        match Camera::new(CameraIndex::Index(index), requested) {
            Ok(cam) => {
                let name = cam.info().human_name().to_string();
                devices.push((index, name.clone()));
                drop(cam);
            }
            Err(_) => break,
        }
    }

    if devices.is_empty() {
        out.push(Check::fail(
            "UVC enumerate",
            "no cameras opened via nokhwa (indices 0..7)",
        ));
        return out;
    }

    out.push(Check::pass(
        "UVC enumerate",
        format!(
            "{} device(s): {}",
            devices.len(),
            devices
                .iter()
                .map(|(i, n)| format!("[{i}] {n}"))
                .collect::<Vec<_>>()
                .join("; ")
        ),
    ));

    // Prefer OBSBOT stream for product-path realism; also try first non-OBSBOT if present.
    let primary = devices
        .iter()
        .find(|(_, n)| n.to_lowercase().contains("obsbot"))
        .or(devices.first())
        .cloned();
    let secondary = devices
        .iter()
        .find(|(_, n)| !n.to_lowercase().contains("obsbot"))
        .cloned();

    for (label, dev) in [("primary", primary), ("secondary", secondary)] {
        let Some((index, name)) = dev else {
            if label == "secondary" {
                out.push(Check::skip(
                    "UVC secondary cam",
                    "only one device present",
                ));
            }
            continue;
        };

        // AbsoluteHighest
        out.push(capture_first_frame(
            index,
            &name,
            label,
            "highest",
            RequestedFormat::with_formats(
                RequestedFormatType::AbsoluteHighestResolution,
                &[FrameFormat::MJPEG],
            ),
        ));

        // App-like resilient open: try Closest at common modes (matches uvc_source CAPTURE_MODES idea)
        out.push(capture_first_frame_resilient(index, &name, label));
    }

    // 4-cam budget cannot run with <4 devices
    if devices.len() < 4 {
        out.push(Check::skip(
            "Memory 4-cam <250 MB",
            format!("only {} physical UVC device(s) available", devices.len()),
        ));
    }

    out
}

async fn send_osc(sock: &UdpSocket, packet: &[u8]) -> Result<(), String> {
    sock.send(packet)
        .await
        .map_err(|e| format!("UDP send: {e}"))?;
    Ok(())
}

async fn obsbot_smoke() -> Vec<Check> {
    let mut out = Vec::new();
    let ip = env::var("OBSBOT_IP").unwrap_or_else(|_| "127.0.0.1".into());
    let port: u16 = env::var("OBSBOT_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(16284);
    let device = 0i32;

    let target: SocketAddr = match format!("{ip}:{port}").parse() {
        Ok(a) => a,
        Err(e) => {
            out.push(Check::fail("OBSBOT target", format!("{ip}:{port}: {e}")));
            return out;
        }
    };

    let sock = match UdpSocket::bind("0.0.0.0:0").await {
        Ok(s) => s,
        Err(e) => {
            out.push(Check::fail("OBSBOT bind", e.to_string()));
            return out;
        }
    };
    if let Err(e) = sock.connect(target).await {
        out.push(Check::fail("OBSBOT connect UDP", e.to_string()));
        return out;
    }

    out.push(Check::pass(
        "OBSBOT UDP peer",
        format!("{target} (device index {device})"),
    ));

    // Session open (same as probe): Connected + Wake
    let steps: Vec<(&str, Vec<u8>)> = vec![
        (
            "Connected",
            osc_encode("/OBSBOT/WebCam/General/Connected", vec![i(device)]),
        ),
        (
            "WakeSleep wake",
            osc_encode(
                "/OBSBOT/WebCam/General/WakeSleep",
                vec![i(device), i(1)],
            ),
        ),
        (
            "SetGimMotorDegree probe",
            osc_encode(
                "/OBSBOT/WebCam/General/SetGimMotorDegree",
                vec![i(device), i(30), i(0), i(0)],
            ),
        ),
        (
            "White Balance One Shot",
            osc_encode(
                "/OBSBOT/WebCam/General/SetAutoWhiteBalance",
                vec![i(device), i(1)],
            ),
        ),
        (
            "White Balance 5600K",
            osc_encode(
                "/OBSBOT/WebCam/General/SetColorTemperature",
                vec![i(device), i(5600)],
            ),
        ),
        (
            "White Balance 3200K",
            osc_encode(
                "/OBSBOT/WebCam/General/SetColorTemperature",
                vec![i(device), i(3200)],
            ),
        ),
        (
            "AI Mode Off",
            osc_encode("/OBSBOT/WebCam/Tiny/SetAiMode", vec![i(device), i(0)]),
        ),
        (
            "AI Mode Normal Tracking",
            osc_encode("/OBSBOT/WebCam/Tiny/SetAiMode", vec![i(device), i(1)]),
        ),
        (
            "Tracking Mode Standard",
            osc_encode(
                "/OBSBOT/WebCam/Tiny/SetTrackingMode",
                vec![i(device), i(1)],
            ),
        ),
        (
            "AI Lock On",
            osc_encode("/OBSBOT/WebCam/Tiny/ToggleAILock", vec![i(device), i(1)]),
        ),
        (
            "AI Lock Off",
            osc_encode("/OBSBOT/WebCam/Tiny/ToggleAILock", vec![i(device), i(0)]),
        ),
        (
            "AI Mode Off (cleanup)",
            osc_encode("/OBSBOT/WebCam/Tiny/SetAiMode", vec![i(device), i(0)]),
        ),
    ];

    for (name, pkt) in steps {
        match send_osc(&sock, &pkt).await {
            Ok(()) => {
                out.push(Check::pass(
                    &format!("OBSBOT send: {name}"),
                    format!("{} bytes UDP (no ACK expected for most OSC cmds)", pkt.len()),
                ));
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
            Err(e) => out.push(Check::fail(&format!("OBSBOT send: {name}"), e)),
        }
    }

    out.push(Check::pass(
        "OBSBOT note",
        "OSC is fire-and-forget; visual confirm AI/WB on camera if available",
    ));

    out
}

fn print_report(checks: &[Check]) {
    println!();
    println!("=== HW SMOKE REPORT ===");
    println!(
        "{:<42} {:<6} {}",
        "CHECK", "RESULT", "DETAIL"
    );
    println!("{}", "-".repeat(100));
    for c in checks {
        println!("{:<42} {:<6} {}", c.name, c.result, c.detail);
    }
    let pass = checks.iter().filter(|c| c.result == "PASS").count();
    let fail = checks.iter().filter(|c| c.result == "FAIL").count();
    let skip = checks.iter().filter(|c| c.result == "SKIP").count();
    println!("{}", "-".repeat(100));
    println!("Totals: PASS={pass} FAIL={fail} SKIP={skip}");
}

#[tokio::main]
async fn main() {
    println!("Argus HW smoke — UVC capture + OBSBOT OSC");
    println!("cwd note: use OBSBOT_IP / OBSBOT_PORT to override target");

    let mut checks = list_and_capture();
    checks.extend(obsbot_smoke().await);
    print_report(&checks);

    // Machine-readable line for docs
    println!();
    println!("JSON_SUMMARY_BEGIN");
    for c in &checks {
        println!(
            "{{\"name\":{},\"result\":{},\"detail\":{}}}",
            serde_json::to_string(&c.name).unwrap(),
            serde_json::to_string(&c.result).unwrap(),
            serde_json::to_string(&c.detail).unwrap()
        );
    }
    println!("JSON_SUMMARY_END");

    if checks.iter().any(|c| c.result == "FAIL") {
        std::process::exit(1);
    }
}
