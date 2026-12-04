# EPIC-003 Implementation Audit — 2026-07-15

**Result:** Epic is **fully implemented** for all committed user stories (US-003-1 … US-003-5).  
**Roadmap status:** `✅ Complete` (aligned).  
**Task docs:** Archived under `docs/active-tasks/archived/task_003_*`.

## Story verification

| Story | Verdict | Evidence |
|-------|---------|----------|
| US-003-1 Discovery | Pass | `discovery_service.rs` — VISCA UDP broadcast 52381, `serialport` COM enum, `nokhwa` UVC; events `device-discovered` / `device-removed` / `discovery-stopped`; UI `discovery-panel` + store |
| US-003-2 VISCA Serial | Pass | `visca_serial.rs` — tokio-serial 9600 8N1; relative/absolute/preset; unit tests empty/missing port |
| US-003-3 OBSBOT OSC | Pass (core) | `obsbot_osc.rs` — rosc, port 16284, 50ms debounce, PTZ trait methods; builders + unit tests |
| US-003-4 Config dialog | Pass | 3-column `camera-config-dialog.tsx`; video + control forms; discovery click-to-populate |
| US-003-5 Completeness | Pass | Real `test_control_connection` / `probe_control_connection`; `CameraProtocol::None`; Add Camera id + error UX |

## Spec gaps (non-blocking)

| Gap | Severity | Notes |
|-----|----------|-------|
| Import/export cameras UI | Low | Commands registered; no buttons in config dialog (§7.4 wording soft-updated) |
| OBSBOT white balance / position query | Low | Feature-matrix over-claim; core PTZ shipped; optional stretch |
| Advanced OSC helpers not in UI | Low | Auto-tracking/focus builders exist; not first-class actions |
| UVC *control* transport | **Done** (Windows MVP 2026-07-16) | `uvc_control.rs` + UI; [uvc-control-transport.md](../architecture/uvc-control-transport.md) |
| NDI *control* transport | **Implemented**, hw-unverified | `ndi_control.rs`, registered in lib.rs; never hw-verified |

## Docs refreshed this audit

- `docs/epics/EPIC-003-Discovery-Protocols.md` → Complete + gap matrix  
- `docs/epics/EPIC-005-Advanced-Features.md` → residual table marked done  
- `SPECIFICATION-TAURI.md` → `None` protocol, UVC `device_name`, command inventory, OBSBOT matrix accuracy, dialog wording  
- All `task_003_*` (US-003-1…5) → archived with Complete status  

## Follow-up (2026-07-15): UVC control planned

UVC as **PTZ/control** was only a one-line PLANNED row with no story. Added:

- Design: `docs/architecture/uvc-control-transport.md`
- Story: **US-003-6** on EPIC-003
- Tasks: `docs/active-tasks/task_003_6.1` … `6.5`
- Spec §4.3–4.5 + ROADMAP backlog residual

## Manual checks still recommended on hardware

1. VISCA network discovery with a real responder.  
2. VISCA Serial COM open + Test Connection.  
3. OBSBOT OSC Test Connection on port 16284.  
4. Webcam + None control: add, stream video, no PTZ errors.
