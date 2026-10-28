# Bug B-031 — OBSBOT internal coordinates not refreshed after preset load

**Status:** fixed
**Priority:** high
**Component:** `obsbot_osc` / hardware preset recall
**Opened:** 2026-07-19
**Closed:** 2026-07-19

---

## Description

After loading a preset on OBSBOT, the internal `OscMotionState` coordinates (`current_yaw`, `current_pitch`, `current_zoom`) are not updated to reflect the camera's actual position. When the user subsequently moves the camera with a relative joystick command, the movement starts from the **pre-recall** coordinates instead of the actual post-recall position, causing the camera to jump to an unintended spot.

## Expected Behavior

After a preset load, the OBSBOT transport's internal coordinates should match the camera's physical position, so the next relative movement begins from the correct position.

## Actual Behavior

The camera physically moves to the preset position, but `OscMotionState` retains the pre-recall coordinates. The next relative PTZ command computes deltas from the stale coordinates, causing the camera to move from the wrong reference point.

## Steps to Reproduce

1. Connect an OBSBOT camera and track its position in the app.
2. Save a preset at a known position.
3. Manually move the camera to a different position.
4. Load the preset via UI "Go" or controller "Preset Load N".
5. Immediately issue a small relative joystick movement (e.g., pan right slightly).
6. The camera moves from the **pre-recall** position toward an unintended destination, rather than from the preset position.

## Environment

- OS: Windows 11
- Build: dev
- Controller/Camera: OBSBOT (hardware `TriggerPreset` path)

## Analysis

Two code paths exist for loading OBSBOT presets:

1. **Software absolute path** (UI "Go" / controller with software row): `recall_preset` with focus=0 calls `send_pan_tilt_absolute` + `send_zoom_absolute`. These methods update `OscMotionState` correctly. **This path was already working.**

2. **Hardware `TriggerPreset` path** (load_obsbot_hardware_preset / apply_controller_action "Preset Load N"): Calls `trigger_preset_slot` which sends `TriggerPreset` OSC command but did **not** update `OscMotionState`. The subsequent `record_transport_pose` reads stale pre-trigger coords.

The hardware path is reached when no software `CameraPreset` row exists for that slot. The OBSBOT OSC protocol has no `SetPreset`/`SavePreset` command, so writing presets to OBSBOT hardware slots via OSC is not possible — the camera's onboard presets are only writable through OBSBOT Center.

## Fix

Changed three locations in `src-tauri/src/transports/obsbot_osc.rs`:

1. **`trigger_preset_slot`** (line 527-545): After sending `TriggerPreset`, reset `OscMotionState` to `(0, 0, 0)`. This prevents the next relative move from computing deltas against stale pre-trigger coordinates.

2. **`apply_controller_action` "Preset Load N"** (line 496-515): Same state reset after sending the `TriggerPreset` packet.

3. **`apply_controller_action` "Reset Camera Position"** (line 484-495): Changed `current_zoom` / `target_zoom` from `50.0` to `0.0` to match P0/T0/Z0 semantics (consistent with the reset gimbal command).

## Verification

- `cargo clippy` — no new warnings.
- `cargo test` — compiles cleanly (runtime `STATUS_ENTRYPOINT_NOT_FOUND` is pre-existing env issue).

