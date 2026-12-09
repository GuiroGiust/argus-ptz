# PTZ-SEND-FAIL

Consecutive PTZ send errors are counted in `SendFailTracker`. At `PTZ_SEND_FAIL_LIMIT` (10 ticks, ~0.5 s while moving) the loop drops the cached transport without a stop, sets that camera to Error, emits `camera-status-changed`, and clears its last pose.
A successful send resets the count. The first failure in a 5 s window logs one warn per camera.
The existing 5 s reconnect loop probes Error cameras and flips them back to Connected; the next tick then rebuilds the transport.
Tests cover the five new `ptz_controller` cases. Existing switch-stop and cancel-stop tests stay in this file.
Laptop gate: unplug a USB-serial adapter or the OBSBOT mid-move and the camera shows Error within about a second; replug and it returns to Connected and moves without selecting another camera. VISCA UDP is out of scope.

## argus-rust review (fbb8024 -> fix)
- verdict: fixed (2 misses). brief cases all covered: consecutive count, reset on success, limit 10 (9 vs 10 tested), drop transport without stop, Error written before emit, pose cleared, 10 x 50 ms = 0.5 s matches PTZ_LOOP_INTERVAL.
- fix 1: mark_control_link_dead overwrote any status. a user Disconnect racing a failing tick became Error (auto_reconnect off, so it stuck), and an Error camera re-driven by the loop re-emitted Error every ~0.5 s. now mark_error_if_live only flips Connected/Streaming; emit only on change; pose still cleared.
- fix 2: streak survived a new transport (disarm/re-arm, recreate). clear_streak() on transport create.
- tests +2: a_new_transport_clears_the_failure_streak, dead_link_marks_only_live_cameras_error. scope still ptz_controller.rs only.
- notes (no change): idle stops at rest count as sends, so a dead link at rest trips in ~3 s (0.8 s + 9 x 0.3 s). loop still retries create on an Error active camera (pre-existing, rate-limited warn). Streaming->Error on control loss is per brief; frontend restarts video on Error->Connected.
- gates (box): test --lib 438/0 exit 0; e2e-mock-video 446/0 exit 0; both clippy -D warnings exit 0. no cfg-gated new items.
- laptop gate: argus-qa, exe id com.argus-ptz.app.ptzfailsmoke. extra check: user Disconnect while stick moving stays Disconnected.
