# Bug B-034 — Fullscreen/maximized mode causes FPS drops and controller command slowdown

**Status:** open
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
