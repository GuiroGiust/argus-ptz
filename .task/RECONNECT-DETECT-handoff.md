# RECONNECT-DETECT handoff

- branch: `task/RECONNECT-DETECT`
- base: `main` @ `891237f`
- impl: `9bbf4888f4e526a73c3f534147a013d71ca536a3`
- model: grok-4.7

## What changed

- `start_video` UVC resolve failure writes manager `Error` before emit (`record_uvc_resolve_failure`). It used to stay `Connecting`, which the 5s loop does not retry.
- `reconnect_pass` is still 5s and does not call `start_video`. UVC video (canonical `Uvc` or blank, any control protocol including None) must pass `uvc_device_present` before `Connected`. Absent stays `Error`. Identity is `cam.uvc`, not only `with_uvc_identity`. `lib.rs` unchanged.

## Tests

- `cargo test --lib`: 421 passed, 0 failed.
- `cargo clippy --all-targets -- -D warnings`: exit 0.
- `cargo clippy --all-targets --features e2e-mock-video -- -D warnings`: exit 0.
- Paused tokio (no real 5s sleep): resolve failure leaves `Error` and the next pass is eligible; after capture failure, control-ok / video-absent stays `Error` and does not emit `Connected`; the next pass with video present emits `Error`→`Connected` once; protocol None does not auto-`Connected` while the UVC device is missing; user Disconnect is never probed. Existing reconnect, capture-failure, user-disconnect, and preview-excluded tests stayed green.
- Frontend untouched, so tsc/vitest were not run.

## Residual

- Laptop hw retest is still required: unplug/replug, active and non-active, pip and grid, no selection change.
- Empty `device_name` still matches by index. A different device at that index looks present.
- `usb` / `webcam` are not treated as UVC until save normalizes them to `Uvc` (same gate as `start_video`).
- Presence is the same sync nokhwa enumerate `start_video` already does, once per eligible UVC camera per pass, and only after control would flip to `Connected`.
- Stale PTZ coords after replug are a separate brief. §8.4 text does not mention the video gate.

## argus-rust review (12-05 01:44 ET)

- verdict: fixed, sha `56e6ff6` (impl review of 88a74e0)
- ok vs brief: Error written before emit on resolve fail (no lock held across emit); presence gate (enumerate-only) before Connected, skipped when control down; no device open in loop; 5s interval kept; scope = video_commands/camera_manager/uvc_resolve.
- fix: presence check ran sync nokhwa enumerate on the tokio worker inside reconnect_pass. now injected as async `Fn(String,u32)->Future<bool>`; prod wraps `spawn_blocking` (join err = absent). tests updated to match.
- box gates: `cargo test --lib` 421 passed exit 0; `clippy --all-targets -D warnings` exit 0; `--features e2e-mock-video` clippy exit 0. rustfmt clean on touched lines. merge-tree vs origin/main (fd3cbca): clean.
- qa: laptop gate (GD-NITRO5 test+clippy, build exe, unplug/replug active + non-active, pip + grid, no selection change).
