# EPIC-007 — UVC Image Controls (Exposure, AWB, ProcAmp)

**Status:** Implemented (Windows MVP)  
**Priority:** Low  
**Estimated Effort:** 1–2 weeks  
**Dependencies:** EPIC-003 (UVC control MVP), EPIC-004 (video sessions; dual-open awareness)  
**Last Updated:** 2026-07-17  
**Skills:** Hardware Protocol Specialist · Tauri Rust Architect · React + Zustand UI Engineer  

## Description

Extend USB webcam support beyond **pan/tilt/zoom** (`IAMCameraControl`) to **image pipeline** controls that most fixed webcams actually expose: exposure (auto/manual/EV), white balance (auto/Kelvin), and common Video Processing Amplifier (ProcAmp) properties (brightness, contrast, gain, etc.).

Today Argus treats generic webcams as **video-only** (`control: None`). USB PTZ uses **UVC control** for PTZ only. Operators who want exposure/AWB on a laptop cam or USB PTZ must use Windows Camera settings or OBSBOT Center — not Argus.

This epic is **optional**. It does **not** block launch if PTZ + UVC preview are enough. Prefer it when operators need in-app image matching across multi-cam grids.

## Explicitly out of scope

| Item | Why |
|------|-----|
| Fixing OBSBOT OSC exposure/Kelvin/AI (B-024…B-027) | Different stack (UDP OSC); track under those bugs |
| Full vendor camera SDK parity | Keep to standard DirectShow / MF surfaces |
| Non-Windows UVC image control | MVP Windows only (mirror US-003-6); stub elsewhere |
| EPIC-006 in-app AI tracking | Separate epic |
| Real NDI/RTMP | EPIC-004 stubs / later |

## Problem / context

| API surface (Windows) | Typical contents | Argus today |
|----------------------|------------------|-------------|
| `IAMCameraControl` | Pan, tilt, zoom, focus, sometimes exposure | **PTZ (+ focus caps)** only |
| `IAMVideoProcAmp` | Brightness, contrast, saturation, sharpness, **white balance**, gain, backlight, gamma, hue | **Not used** |
| Media Foundation `VideoDeviceController` | Similar, often exclusive with capture | Not used (dual-open risk) |

**Dual-open risk:** Same as UVC PTZ — nokhwa capture may hold the device. Design must reuse Test Connection “stop preview” / soft-stop patterns and surface busy errors. Optional later: shared session with `VideoManager` (design S2 from US-003-6).

## Operator model

| Camera | Video | Control | Image controls (this epic) |
|--------|--------|---------|----------------------------|
| Fixed webcam | Uvc | None | **New:** optional “UVC Image” path without requiring PTZ |
| USB PTZ | Uvc | Uvc (PTZ) | **New:** ProcAmp + AE/AWB alongside PTZ |
| OBSBOT | Uvc + ObsbotOsc | OSC for gimbal/AI | Prefer OSC for vendor features; UVC image only if useful |

Image controls should work even when PTZ is **None** (fixed webcam).

## User stories

### US-007-1: Capability probe & data model

**As a** system  
**I want** to detect which image properties a UVC device supports  
**So that** the UI only shows working sliders/toggles.

**Acceptance Criteria:**
- [x] Probe returns a structured capability list (property id, min/max/step/default, auto flag if any).
- [x] Covers at least: exposure (or exposure-time), white balance temperature + auto, brightness, contrast, gain (skip missing props).
- [x] Windows: DirectShow `IAMVideoProcAmp` (+ CameraControl exposure if present); non-Windows clear stub.
- [x] Unit tests for DTO serialization; HW matrix optional.

**Tasks:**

| ID | Name | Effort |
|----|------|--------|
| **7.1.1** | Spike DS ProcAmp vs MF controller; dual-open with nokhwa | S |
| **7.1.2** | `UvcImageCaps` / property DTOs + probe command | M |
| **7.1.3** | Persist last image settings per camera (optional JSON fields) | S |

---

### US-007-2: Set property commands (backend)

**As a** camera operator  
**I want** Argus to set AE/AWB and ProcAmp values on the active UVC device  
**So that** I can match looks without leaving the app.

**Acceptance Criteria:**
- [x] Commands: `get_uvc_image_caps`, `set_uvc_image_prop` (value + optional auto).
- [x] All COM work in `spawn_blocking`; short lock holds.
- [x] Busy / exclusive-open errors are clear (same spirit as UVC PTZ probe); uses `uvc_device_gate` yield.
- [x] Does not break PTZ loop when control protocol is Uvc.

**Tasks:**

| ID | Name | Effort |
|----|------|--------|
| **7.2.1** | Backend set/get property implementation | M |
| **7.2.2** | Wire to active camera UVC identity (name/index) | S |
| **7.2.3** | Optional: apply saved image props on connect/start_video | S |

---

### US-007-3: Image controls UI + remap hooks

**As a** camera operator  
**I want** a compact panel (and optional button actions) for exposure/AWB  
**So that** I can adjust looks while watching the grid.

**Acceptance Criteria:**
- [x] UI panel under **Settings → Camera Configuration** (selected source, not active camera) shows only **supported** props; hidden when not UVC.
- [x] AWB auto toggle + Kelvin slider when supported (`white_balance`).
- [x] Exposure auto + manual when supported.
- [ ] Discrete remap actions only where they make sense (optional follow-up).
- [x] Disabled state when no UVC device / caps empty.

**Tasks:**

| ID | Name | Effort |
|----|------|--------|
| **7.3.1** | React panel + store bindings | M |
| **7.3.2** | Optional DEFAULT_ACTIONS for AWB/AE (device-gated in dispatch) | S |

---

## Architecture sketch

```
React ImageControlsPanel
        │ invoke set_uvc_image_prop / get_uvc_image_caps
        ▼
uvc_image_commands.rs
        │
        ▼
UvcImageService / extend uvc_control.rs
        │ spawn_blocking
        ▼
DirectShow: IAMVideoProcAmp (+ IAMCameraControl for exposure/focus if needed)
```

Prefer **extending** `uvc_control.rs` or a sibling `uvc_image.rs` rather than a second COM stack. Keep **video** (`UvcVideoSource`) separate; share only device identity resolution (`uvc_resolve`).

## Verification

| Check | Method |
|-------|--------|
| Caps on Acer laptop cam | At least brightness/contrast or empty with honest message |
| Caps on Tiny 2 UVC | Document what MF/DS exposes vs OSC |
| Set AWB auto off + Kelvin | Visual change when device supports |
| Live preview + set prop | No crash; busy error if exclusive |
| `cargo test` / `tsc --noEmit` | CI |

## Suggested sequencing relative to other work

1. Not before operator is happy with PTZ + presets + OBSBOT core path.  
2. Can run in parallel with EPIC-006 if different people.  
3. Prefer **after** any UVC dual-open S2 if image controls + live PTZ both needed on one device.

## As-built (2026-07-17)

| Piece | Path |
|-------|------|
| Backend | `transports/uvc_image.rs` |
| IPC | `get_uvc_image_caps`, `set_uvc_image_prop` |
| UI | `components/uvc/uvc-image-panel.tsx` → Camera Configuration (below 3 columns) |
| Dual-open | `uvc_device_gate` (same as PTZ) |

## Success definition (epic close)

Operators can adjust **exposure and white balance** on a supporting UVC webcam from Argus without using Windows Camera settings, with capabilities discovered at runtime and a minimal UI.

**MVP delivered** — remap action hooks optional.
