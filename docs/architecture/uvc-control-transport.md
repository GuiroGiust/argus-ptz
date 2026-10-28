# UVC / USB PTZ Control Transport — Design (as-built)

**Status:** Implemented (Windows MVP) — 2026-07-16  
**Story:** EPIC-003 **US-003-6**  
**Created:** 2026-07-15  
**Last Updated:** 2026-07-16  
**Skills:** Hardware Protocol Specialist · Tauri Rust Architect

## Problem (solved)

USB PTZ webcams that expose UVC Camera Terminal pan/tilt/zoom can be driven as a real `CameraTransport`, not only as video sources.

## As-built summary

| Area | Implementation |
|------|----------------|
| Transport | `src-tauri/src/transports/uvc_control.rs` → `UvcControlTransport` |
| Registry | `CameraProtocol::Uvc` factory in `lib.rs` |
| Windows backend | DirectShow `ICreateDevEnum` + moniker bind → `IBaseFilter` → `IAMCameraControl` |
| Non-Windows | Stub errors: “only supported on Windows” |
| Relative PTZ | Read current absolute value → step by fraction of range × stick × speed |
| Absolute / preset | Map normalized [-1,1] into device min/max |
| Stop-on-zero | No-op (absolute CT has no continuous motion stream) |
| Threading | All COM work in `spawn_blocking` (never on tokio worker) |
| Identity | `control.uvc_device_name` / `uvc_device_index`, merged from `UvcSettings` via `with_uvc_identity` |
| Probe | `probe_control_connection_with_uvc`; Test Connection passes optional `uvc` |
| UI | Control protocol **UVC (USB PTZ)**; shows video device; stops preview before probe |

## Operator model

| Camera | Video | Control |
|--------|--------|---------|
| Fixed webcam | Uvc | **None** (discovery default) |
| USB PTZ webcam | Uvc | **Uvc** (opt-in) |
| Network PTZ | … | VISCA / OBSBOT |

## Dual-open / video coexistence

**MVP (S1 + S4):** open filter per probe/command; Test Connection stops config preview first.

**S2 (2026-07-17):** `video/uvc_device_gate.rs` coordinates capture vs control:

1. Control tries `IAMCameraControl` open while video may be streaming.  
2. On **busy** bind error, gate sets `yield_for_control`; UVC capture thread drops the device.  
3. Control retries; then yield clears and capture reopens.  

Fast path (no yield) when the driver allows dual-open. PTZ loop uses the same gate via `UvcControlTransport::run_blocking`.

**Follow-up (optional epic):** image pipeline (exposure, AWB, ProcAmp via `IAMVideoProcAmp`) — [EPIC-007](../epics/EPIC-007-UVC-Image-Controls.md).

## Spike notes (MVP choice)

| Option | Result |
|--------|--------|
| DirectShow `IAMCameraControl` | **Chosen** — classic UVC CT surface, available in `windows` 0.61 |
| Media Foundation VideoDeviceController | Not used for MVP (heavier exclusive capture) |

## Files

| Path | Role |
|------|------|
| `src-tauri/src/transports/uvc_control.rs` | Transport + Windows backend |
| `src-tauri/src/models/camera.rs` | `uvc_device_*` fields + `with_uvc_identity` |
| `src-tauri/src/commands/camera_commands.rs` | Probe + connect merge |
| `src-tauri/src/commands/ptz_commands.rs` | One-shot identity merge |
| `src-tauri/src/services/ptz_controller.rs` | Loop identity merge |
| `src/components/config/control-connection-form.tsx` | Protocol option + help |
| `src/components/config/camera-config-dialog.tsx` | Test + save wiring |

## Acceptance (story)

- [x] `UvcControlTransport` implements `CameraTransport` and is registered for `CameraProtocol::Uvc`
- [x] Windows: pan/tilt/zoom via `IAMCameraControl`; non-Windows stub
- [x] Relative continuous control path for PTZ loop / one-shot
- [x] Absolute / preset when ranges exist
- [x] Test Connection real capability probe
- [x] Device identity from `UvcSettings`
- [x] Dual-open handled with preview stop + clear errors (shared session deferred)
- [x] Control **None** and network protocols unchanged
- [x] `cargo check` / `tsc --noEmit` clean

## Manual verification (hardware)

1. USB PTZ cam: control **UVC** → Test Connection → `OK — UVC PTZ controls on '…' (pan, tilt, …)`  
2. Laptop webcam: Test → “no pan/tilt/zoom” or no IAMCameraControl  
3. Joystick / one-shot moves head when video not exclusively locking the device  
4. Discovery still defaults webcam control to **None**
