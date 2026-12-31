# Argus PTZ — Agile Roadmap

A cross-platform desktop application for independent control of multiple PTZ cameras via gaming controllers, keyboard, or mouse. Built on Tauri 2 with a Rust backend (async tokio runtime) and a React 19 frontend using Zustand + Immer for state management and Tailwind CSS.

## Project Status
- **Current Phase:** Phase 4 — Video Capture & NDI Foundation
- **Overall Status:** `In Progress`
- **Target Launch:** Q3 2026

---

## Epics Master Index

| Epic ID | Title | Status | Priority | Est. Effort | Link |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **EPIC-001** | Foundation: Rust Backend Core & Minimal UI | `✅ Complete` | **High** | 2 Weeks | [EPIC-001-Foundation.md](./docs/epics/EPIC-001-Foundation.md) |
| **EPIC-002** | Game Controller Integration & PTZ Loop | `✅ Complete` | **High** | 2 Weeks | [EPIC-002-Controller-Integration.md](./docs/epics/EPIC-002-Controller-Integration.md) |
| **EPIC-003** | Discovery Protocols & Extra Protocols | `✅ Complete` (US-003-7 OBSBOT stretch optional) | **Medium** | 2 Weeks + residual | [EPIC-003-Discovery-Protocols.md](./docs/epics/EPIC-003-Discovery-Protocols.md) |
| **EPIC-004** | Video Capture & NDI Foundation | `✅ Complete` (HW verify open; afpk binary is the hot path) | **High** | 3 Weeks + harden | [EPIC-004-Video-NDI.md](./docs/epics/EPIC-004-Video-NDI.md) |
| **EPIC-005** | Advanced Camera Features (Presets, Patrols, Latency, OBS) | `Implemented` | **Medium** | 2 Weeks | [EPIC-005-Advanced-Features.md](./docs/epics/EPIC-005-Advanced-Features.md) |
| **EPIC-006** | AI Tracking & Auto-Framing | `In Progress` (US-006-1 detector landed; US-006-2/3 open) | **Low** | 3 Weeks | [EPIC-006-AI-Tracking.md](./docs/epics/EPIC-006-AI-Tracking.md) |
| **EPIC-007** | UVC Image Controls (Exposure, AWB, ProcAmp) | `Implemented` (Windows MVP) | **Low** | 1–2 Weeks | [EPIC-007-UVC-Image-Controls.md](./docs/epics/EPIC-007-UVC-Image-Controls.md) |
| **EPIC-008** | Keyboard Hotkey Mapping | `Implemented` | **Medium** | 1–1.5 Weeks | [EPIC-008-Keyboard-Hotkeys.md](./docs/epics/EPIC-008-Keyboard-Hotkeys.md) |

---

## Current Sprint & Next Milestones

### Sprint 1: Foundational Scaffold & Key Fallbacks (Complete)
* **Goal:** Initialize the project repository, build the Rust-first camera state management, implement VISCA over UDP, and verify end-to-end control via keyboard overrides and a custom joystick component.
* **Scope:** Complete all user stories in [EPIC-001-Foundation.md](./docs/epics/EPIC-001-Foundation.md).

### Milestone 1: Keyboard-driven VISCA UDP PTZ Controller
* **Completed:** 2026-06-08
* **Success Criteria:**
  - [x] App launches into custom borderless app shell with dark mode theme.
  - [x] Camera CRUD operates on `CameraSources.json` in local storage.
  - [x] Operator can select a camera and drive it via keyboard arrows / zoom keys.
  - [x] Mouse dragging the SVG joystick sends proportional commands via VISCA UDP.
  - [x] Rust application logs diagnostic spans via the `tracing` framework to a local file.
  - [ ] 50ms PTZ command latency target met. _(PR #14: uvc dispatch 29.72 + mock ack 1.10 = 30.8ms; real visca still unmeasured — [ptz-latency.md](./docs/verification/ptz-latency.md))_
  - [x] **Residual US-001-7:** live PTZ dispatch to active camera (control connect + auto-start PTZ loop) — see [ptz-active-camera-path.md](./docs/architecture/ptz-active-camera-path.md).

---

### Sprint 2: Game Controller Integration (Complete)
* **Goal:** Integrate `gilrs` for native gamepad detection, build the 50Hz axis polling loop with Tauri event emission, and create frontend store/hooks for controller state. Complete Layer 2 (Controller Profile → PTZ Control) activation, management, and button bindings.
* **Scope:** Complete all user stories in [EPIC-002-Controller-Integration.md](./docs/epics/EPIC-002-Controller-Integration.md) (US-002-1 through US-002-10).

### Milestone 2: Gamepad-driven PTZ Control
* **Completed:** 2026-07 (controller integration + remap polish)
* **Success Criteria:**
  - [x] Gamepad connect/disconnect detected and events emitted.
  - [x] Axis polling at ~50Hz with normalized [-1, 1] values.
  - [x] PTZ control loop (~20Hz) applies sensitivity curves and dispatches commands.
  - [x] **Residual:** loop auto-starts on frontend ready (US-001-7.2).
  - [x] Dead zones, curve types (Linear/Exponential/Bezier), and axis inversion configurable.
  - [x] Controller remap dialog with interactive Bezier editor.
  - [x] Profiles persist to disk and reload on request.
  - [x] Live axis feedback in remap dialog with zoom bar.
  - [x] Two-layer architecture: HID byte mapping (Layer 1) + controller profile (Layer 2).
  - [x] `ControllerByteMapper` UI shows raw hex grid with live delta highlighting.
  - [x] Users can name byte offsets and save vendor profiles.
  - [x] `controller-raw-report` event emitted at ~20Hz.
  - [x] Guided Controller Setup Wizard (US-002-6) — step-by-step auto-detection alternative to manual Byte Mapper.
  - [x] 16-bit axis support (read 2 bytes, normalized correctly) — US-002-5.
  - [x] Configurable dpad encoding (hat switch + bitfield) — US-002-5.
  - [x] Button action bindings — 22 actions assignable to controller buttons, record mode (US-002-7).
  - [x] Speed axis selection — panTiltSpeedAxis + zoomSpeedAxis dropdowns with live indicators (US-002-8).
  - [x] Re-run Quick Setup — pre-populated wizard for existing vendor profiles (US-002-9).
  - [x] Profile activation pipeline — auto-activate on connect/select/load (US-002-10).

---

### Sprint 4: Video Capture & NDI Foundation (Complete)
* **Goal:** Live UVC video MVP + residual hardening + config Test Video preview.
* **Scope (done):** US-004-1 … US-004-5 (+ PiP layout task 004-6.1) — see [EPIC-004](./docs/epics/EPIC-004-Video-NDI.md) + [design decisions](./docs/architecture/design-decisions-epic-004.md).
* **As-built transport:** afpk binary is the hot path (SPEC §5.8); `FramePacketDto`/`data_b64` removed from src/src-tauri.
* **Next (optional tracks):** operator UI/memory smoke; open OBSBOT bugs B-024…B-027; **EPIC-006** AI; **EPIC-007** UVC image controls (optional). VISCA live pose landed 2026-07-17; PR #11 added UVC `query_pose` save. afpk binary details — [video-binary-ipc-design.md](./docs/architecture/video-binary-ipc-design.md).
* **EPIC-008 Keyboard Hotkeys:** Implemented + operator polish (hold release by key code, physical modifier latch, tilt sign, joystick no longer owns arrows). As-built: [hotkeys-runtime.md](./docs/architecture/hotkeys-runtime.md).
* **Studio pair (2026-07-17):** VISCA live pose on preset save; **NDI video receive MVP** (Windows Runtime DLL → grid). See [ndi-integration-notes.md](./docs/architecture/ndi-integration-notes.md).

### Milestone 4: Multi-camera UVC preview under memory budget
* **Expected Date:** Late July 2026
* **Success Criteria:**
  - [x] UVC capture on dedicated thread; ring buffer size 1.
  - [x] Canvas rAF render (no per-frame React re-renders); Channel transport (afpk binary hot path).
  - [x] Camera grid / PiP in AppShell; self-managed feed lifecycle + soft-stop reattach.
  - [x] ResizeObserver → desired resolution; software scale fallback when Closest is large.
  - [x] 30s idle → ≤2 FPS thumbnail pacing; active cam stays Live.
  - [x] NDI video receive MVP is live; only RTMP is Coming Soon.
  - [x] Efficient (non integer-array) frame transport — **004-4.6** afpk binary hot path.
  - [x] Protocol/cell-size/forwarder/status — **004-4.1–4.4**.
  - [ ] Memory with 4 grid cameras &lt; 250 MB; first frame &lt; 1s — **hardware verify** (`task_004_4.8_hw.md` / `docs/verification/epic-004-residual.md`).

---

### Residual delivered: US-003-6 UVC / USB PTZ Control Transport
* **Status:** Implemented 2026-07-16 (Windows DirectShow `IAMCameraControl` MVP).
* **Docs:** [EPIC-003](./docs/epics/EPIC-003-Discovery-Protocols.md) · [uvc-control-transport.md](./docs/architecture/uvc-control-transport.md)
* **Follow-up (optional):** shared UVC video+control session if dual-open blocks live PTZ. NDI **control** is implemented (`ndi_control.rs`), hw-unverified (Windows only).

---

## Benchmarking & Verification Checklist

To ensure all non-functional budgets (§8 in specification) are met, each phase must pass the following checks before being marked complete:

| Phase | Metric | Target | Verified Status |
| :--- | :--- | :--- | :--- |
| **Phase 1** | Idle Memory (No Feeds) | < 100 MB | [ ] Measured FAIL — tree 443 MiB (2026-07-17; keep spec §8.1) |
| **Phase 1** | PTZ Command Latency | < 100 ms | [ ] PR #14: uvc dispatch 29.72 + mock ack 1.10 = 30.8ms; real visca still unmeasured |
| **Phase 2** | Controller Input to IPC Event | < 16 ms | [ ] PR #16 merged (`stage=input`); measure blocked (DS4 off) |
| **Phase 4** | First frame open→buffer | < 1 s | [~] Partial: Acer ~410 ms PASS; OBSBOT warm ~100 ms / cold ~1.6 s FAIL (`hw_smoke`) |
| **Phase 4** | Memory with 1 Camera Feed | < 130 MB | [ ] Measured FAIL — tree 503 MiB (2026-07-17; keep spec §8.1) |
| **Phase 4** | Memory with 4 Camera Feeds | < 250 MB | [ ] SKIP host — only 2 UVC devices |
| **Phase 6** | AI Tracking Inference | < 30 ms / frame | [ ] Pending |

---

> [!NOTE]
> This roadmap is aligned with [SPECIFICATION-TAURI.md](./SPECIFICATION-TAURI.md) version 1.0. For technical details on traits, IPC events, or architecture designs, please refer directly to the specification.
