//! PTZ dispatch baseline over loopback: VISCA build, UDP send, send→ACK round-trip.
//! Real-camera numbers come from the `argus::ptz_lat` logs (docs/verification/ptz-latency.md).

#[path = "../src/services/latency_window.rs"]
#[allow(dead_code, unused_imports)] // bench has no test harness, so the modules' unit-test imports go unused
mod latency_window;
#[path = "../src/transports/visca_commands.rs"]
#[allow(dead_code, unused_imports)] // bench has no test harness, so the modules' unit-test imports go unused
mod visca_commands;

use std::net::{SocketAddr, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

use criterion::{black_box, criterion_group, criterion_main, Criterion};
use latency_window::LatencyWindow;

fn frame(seq: u8, raw: &[u8]) -> Vec<u8> {
    let mut out = vec![0x01, 0x00, (1 + raw.len()) as u8, seq];
    out.extend_from_slice(raw);
    out
}

fn spawn_fake_camera() -> SocketAddr {
    let cam = UdpSocket::bind("127.0.0.1:0").expect("bind fake camera");
    let addr = cam.local_addr().expect("fake camera addr");
    thread::spawn(move || {
        let mut buf = [0u8; 1024];
        loop {
            if let Ok((n, peer)) = cam.recv_from(&mut buf) {
                let seq = if n > 3 { buf[3] } else { 0 };
                let reply = frame(seq, &[0x90, 0x41, 0xFF]);
                let _ = cam.send_to(&reply, peer);
            }
        }
    });
    addr
}

fn connect(cam: SocketAddr) -> UdpSocket {
    let sock = UdpSocket::bind("127.0.0.1:0").expect("bind client");
    sock.connect(cam).expect("connect client");
    sock.set_read_timeout(Some(Duration::from_millis(200)))
        .expect("set read timeout");
    sock
}

fn loopback_percentiles(_c: &mut Criterion) {
    let cam = spawn_fake_camera();
    let client = connect(cam);
    let drive = visca_commands::build_pan_tilt_drive(0.5, -0.3, 0.6, 0.6);
    let packet = frame(0, &drive);
    let mut window = LatencyWindow::new(500);
    let mut buf = [0u8; 1024];

    for seq in 0..500u16 {
        let mut req = packet.clone();
        req[3] = (seq % 256) as u8;
        let start = Instant::now();
        client.send(&req).expect("send");
        client.recv(&mut buf).expect("recv ack");
        window.record(start.elapsed());
    }

    let s = window.summary().expect("summary");
    println!(
        "ptz_dispatch loopback send->ack: n={} p50={:.3}ms p95={:.3}ms max={:.3}ms",
        s.n, s.p50_ms, s.p95_ms, s.max_ms
    );
}

fn ptz_dispatch(c: &mut Criterion) {
    loopback_percentiles(c);

    let cam = spawn_fake_camera();
    let client = connect(cam);
    let drive = visca_commands::build_pan_tilt_drive(0.5, -0.3, 0.6, 0.6);
    let packet = frame(0, &drive);
    let mut buf = [0u8; 1024];

    let mut group = c.benchmark_group("ptz_dispatch");

    group.bench_function("build_pan_tilt_drive", |b| {
        b.iter(|| black_box(visca_commands::build_pan_tilt_drive(0.5, -0.3, 0.6, 0.6)));
    });

    // Separate silent sink so unread ACKs don't pile up on `client` and skew send_to_ack.
    let sink = UdpSocket::bind("127.0.0.1:0").expect("bind sink");
    let sender = connect(sink.local_addr().expect("sink addr"));
    group.bench_function("send_only", |b| {
        b.iter(|| {
            sender.send(&packet).expect("send");
        });
    });

    group.bench_function("send_to_ack_loopback", |b| {
        b.iter(|| {
            client.send(&packet).expect("send");
            let n = client.recv(&mut buf).expect("recv ack");
            black_box(n);
        });
    });

    group.finish();
}

criterion_group!(ptz_dispatch_bench, ptz_dispatch);
criterion_main!(ptz_dispatch_bench);
