# Bug B-034 — Fullscreen/maximized mode causes FPS drops and controller command slowdown

**Status:** fixed
**Priority:** medium
**Component:** `uvc_source` / `use-camera-cell-size` / `ptz_controller` / `input_service_windows`
**Opened:** 2026-07-19

---

## Description

When the app window is in fullscreen (maximized), the video frame rate drops noticeably, and camera movement commands become sluggish. Performance recovers shortly after the window is restored to windowed mode (default 1280x720).

## Expected Behavior

Fullscreen/maximized mode should maintain the same performance level as the default windowed state. Camera commands should remain responsive regardless of window state.

## Actual Behavior

- FPS drops perceptibly when the window is maximized with a 1920x1080 camera as the one active.
- PTZ commands lag or are delayed.
- Performance recovers once the window is restored to windowed mode (default 1280x720).

## Steps to Reproduce

1. Launch the app in the default 1280x720 window.
2. Observe smooth video and responsive PTZ controls.
3. Click the maximize button (or use OS shortcut).
4. Video stutters or drops frames.
5. Move the camera via controller — commands feel sluggish.
6. Stop moving — performance recovers after a brief delay.

## Environment

- OS: Windows 11
- Build: dev
- Controller/Camera: any controller + any camera

## Root Cause Analysis

The app has no true "fullscreen" mode — only maximize (toggleMaximize). The root cause is a CPU contention cascade triggered by window resize:

1. **ResizeObserver fires** (`use-camera-cell-size.ts:71-118`): When the window maximizes, the hero camera container resizes. After a 300ms debounce, `invoke("set_camera_desired_resolution")` is called with new (larger) dimensions.

2. **Software scale path activated** (`uvc_source.rs:282-328`): The UVC source compares the camera's native resolution against the desired resolution. When the desired resolution is larger (maximized window), `needs_software_scale` returns true. Every incoming frame undergoes: JPEG decode → RGBA conversion → bilinear scale. This is CPU-intensive per-frame work.

3. **Tokio runtime starvation**: The UVC software scaling runs on a capture thread, but the frame forwarding and IPC channels go through the tokio runtime. Heavy CPU usage from scaling steals cycles from tokio's thread pool.

4. **PTZ control loop slips** (`ptz_controller.rs:240-516`): The loop runs on tokio at 50ms intervals. With tokio threads starved of CPU, `interval.tick().await` may not return in time, causing PTZ commands to be delayed or processed less frequently.

5. **HID poller unaffected but reads stale** (`input_service_windows.rs:750-786`): The HID poller runs on a dedicated `std::thread` (not tokio), so it continues writing `joystick_values` at 50ms. But the PTZ loop reading those values may lag due to tokio starvation, creating the perception that controller commands are "slowing the whole app."

6. **Self-recovery**: When the window is restored to windowed mode (default 1280x720), CPU usage drops, and the PTZ loop stop reduces lock contention, and short commands don't fully saturate the CPU — hence the "app recovers if the command is short" behavior.

## Correction (2026-10-28)

Step 2 above is inverted. `needs_software_scale` is a **downscale** gate: it is true when capture exceeds 125% of the request, and `fit_inside` / `scale_rgba` never upscale. Maximize does not flip that gate on.

What maximize does change is the output size while the gate stays on. Capture stays at the mode opened at start (profile size, often 1920×1080). The hero request steps from about 640×360 (default window) to 960×540 (1080p maximize) or 1280×720 (1440p maximize). All three are still over the 125% line against 1080p, so every frame was still JPEG-decoded to RGBA, and the scaled buffer got larger (~0.9 MB → ~2.1 MB → ~3.7 MB). That decode and the larger copy run on the capture thread and the tokio frame forwarder, which is the same runtime as the PTZ loop. `ptz_controller` was not the source of the lag.

The UI already caps the active hero at 1920×1080 and cannot see the captured size, so it cannot turn this path off by itself. A 1920×1080 request is the only hero step that already cleared the 125% gate.

## Resolution (2026-10-28)

`should_decode_scale` keeps the 125% test for small cells (request ≤640×480: thumbnail, grid, default-window hero) and leaves larger live targets on MJPEG passthrough. Maximize no longer decode-scales just because the hero cell grew. The browser scales the JPEG. No frontend change.
