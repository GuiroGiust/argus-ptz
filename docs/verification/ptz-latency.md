# PTZ command latency — verification (spec §8.2)

## Target

PTZ command round-trip p95 < 100 ms (ideal 50 ms), SPECIFICATION-TAURI.md §8.2.
ROADMAP l41 / l112 stay unchecked until measured.

## What is instrumented

Log target `argus_ptz_lat`, all at INFO (on by default: the app's default filter is `info`):

- `stage="dispatch"` (ptz_controller loop): tick start (input snapshot) → pan/tilt +
  zoom send returned (move and stop sends). Fields: `n`, `p50_ms`, `p95_ms`, `max_ms`,
  `total`. Rolling window of 200; logged every 100 dispatches (~5 s of driving at 50 ms loop).
  Note: input→tick wait adds 0–50 ms (PTZ_LOOP_INTERVAL); input timestamps are
  available via `stage=input` (PR #16). Measure blocked (DS4 off).
- `stage="visca_ack"` (visca_udp): send of a pan/tilt drive command → first VISCA
  ACK/completion/error reply on the same socket. Opt-in: env `ARGUS_PTZ_LAT_ACK=1`;
  samples every 10th drive command; ack wait timeout 150 ms (counted in field
  `timeouts`). Fields: `camera`, `n`, `p50_ms`, `p95_ms`, `max_ms`, `timeouts`. Rolling
  window of 200; logged every 20 samples (~10 s). Window resets when the transport is recreated.
  Note: while waiting for an ACK that tick is delayed by the RTT — measurement mode
  only, leave off in production.
- Latency dashboard event `latency-sample` now also carries `p50_ms` / `p95_ms`
  (rolling 100 version-inquiry RTTs, every 2 s).

## Input stage (controller → IPC, budget p95 < 16 ms, spec §8.2)

- `stage="input"` (input_service_windows HID poller, Windows only): HID queue drained
  (report in hand) → `controller-axis-changed` emit returned. Fields: `n`, `p50_ms`,
  `p95_ms`, `max_ms`, `total`. Rolling window of 200; logged every 100 axis emits
  (~5 s of stick at the 50 ms poll). Message: `controller input->ipc latency`.
- Not included: the 0–50 ms wait for the next poll (POLL_INTERVAL) and WebView delivery
  after emit returns.
- Measure: same run as below with a HID controller plugged in. Drive the stick ≥ 60 s,
  then `Select-String 'stage="input"' ptz-lat.log`. Take the last line; pass if
  `p95_ms < 16`. Record in ROADMAP l113.

## How to run the 60 s measure on GD-NITRO5 (Windows, PowerShell)

1. `cd src-tauri; cargo check; cargo clippy --all-targets; cargo test` (must be green).
2. From repo root: `$env:ARGUS_PTZ_LAT_ACK="1"; npm run tauri dev 2>&1 | Tee-Object ptz-lat.log`
   (if you set `RUST_LOG`, keep `argus_ptz_lat=info` in it).
3. Select the real VISCA UDP camera in Main Cameras, drive continuously ≥ 60 s with
   the controller (pan/tilt + zoom, include stops).
4. `Select-String argus_ptz_lat ptz-lat.log` (tracing writes to stdout); take the last
   `visca_ack` and `dispatch` lines.
5. Pass if `visca_ack` p95_ms + `dispatch` p95_ms < 100 and `timeouts == 0`.
   Record numbers in ROADMAP l41/l112 and tick them.
6. Optional: `cargo bench --bench ptz_dispatch` (loopback baseline; prints p50/p95).

## Status

PTZ dispatch/ack instrumentation merged to main (PR #14). UVC dispatch 29.72 + mock ack 1.10 = 30.8ms; real visca still unmeasured.
Input stage (`stage=input`) merged in PR #16; measure blocked (DS4 off).
