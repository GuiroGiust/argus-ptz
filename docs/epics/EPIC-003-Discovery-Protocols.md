# EPIC-003 - Discovery & Extra Protocols

**Status:** `✅ Complete` (including US-003-6 UVC control)  
**Priority:** Medium  
**Estimated Effort:** 2 weeks (+ residual polish) + ~1 week UVC control  
**Dependencies:** EPIC-001  
**Last Updated:** 2026-11-23 (NDI control status sync)
**Verified against code:** 2026-07-16 (core + US-003-6 Windows MVP); 2026-11-23 (NDI control)

## Description
This epic implements background device discovery for network cameras (VISCA UDP broadcast scans on port 52381), local serial ports, and UVC webcams. It expands camera control transports with VISCA over Serial, OBSBOT OSC (UDP port 16284), and **UVC USB PTZ** (`IAMCameraControl` on Windows). It also delivers the 3-column Camera Configuration Dialog (discovery, video, control), including residual completeness work (Add Camera reliability, real Test Connection, control protocol **None**).

**Not in this epic (see EPIC-004):** live grid video pipeline, multi-cam resolution/idle, NDI **video**.  
**Not in this epic (see EPIC-005):** presets UI/patrols/latency dashboard/OBS WebSocket.  
**Separate follow-up:** NDI **control** transport is implemented (`ndi_control.rs`), hw-unverified (Windows only). Shared UVC video+control session (design S2) is optional follow-up.

## Implementation status (as-built)

| Story | Status | Primary artifacts |
|-------|--------|-------------------|
| **US-003-1** Background Discovery | ✅ Done | `discovery_service.rs`, `discovery_commands.rs`, `discovery-store.ts`, `discovery-panel.tsx` |
| **US-003-2** VISCA Serial Transport | ✅ Done | `transports/visca_serial.rs` (9600 8N1) |
| **US-003-3** OBSBOT OSC Transport | ✅ Done (core PTZ) | `transports/obsbot_osc.rs` (`rosc`, 50ms debounce, port 16284) |
| **US-003-4** Camera Config Dialog UI | ✅ Done | `camera-config-dialog.tsx`, video/control forms, discovery panel |
| **US-003-5** Config Completeness (residual) | ✅ Done | `add_camera` hardening, `test_control_connection` / `probe_control_connection`, `CameraProtocol::None` |
| **US-003-6** UVC Control Transport | ✅ Done (Windows MVP) | `uvc_control.rs`, registry, probe, config UI — [design](../architecture/uvc-control-transport.md) |

**Roadmap:** EPIC-003 core complete. Optional stretch **US-003-7** planned (does not reopen epic close).

---

## User Stories

### US-003-1: Background Discovery Service
**As a** camera operator  
**I want** the system to scan and list available cameras on my network and local serial/UVC ports  
**So that** I don't need to manually configure IP addresses or COM ports.

**Acceptance Criteria:**
- [x] Scan sends UDP broadcast requests on VISCA port 52381 and detects responders.
- [x] Available serial (COM) ports enumerated asynchronously using `serialport` crate.
- [x] Available UVC webcam hardware parsed via `nokhwa` and output to frontend.
- [x] Discovered devices broadcasted via Tauri events: `device-discovered` and `device-removed`.

**Tasks:**

**Task 1.1 - Network VISCA UDP Discovery Scanner** ✅  
**Task 1.2 - Local Port & Webcam Enumerators** ✅  
**Task 1.3 - UI Discovery Panel & State Sync** ✅  

---

### US-003-2: VISCA Serial Transport
**As a** camera operator  
**I want** to control legacy cameras connected via physical RS-232/RS-422 serial links  
**So that** old camera hardware is supported by the new app.

**Acceptance Criteria:**
- [x] `ViscaSerialTransport` satisfies the async `CameraTransport` trait.
- [x] Uses `tokio-serial` at default 9600 baud rate, 8 data bits, no parity, 1 stop bit (8N1).
- [x] Supports relative, absolute, and preset commands with tele/wide zoom controls.

**Tasks:**

**Task 2.1 - Implement ViscaSerialTransport Async Client** ✅  

---

### US-003-3: OBSBOT OSC Transport
**As a** camera operator  
**I want** to control OBSBOT smart cameras using the OSC protocol  
**So that** I can trigger automated gimbal degrees, manual coordinates, focus presets, and AI tracking states.

**Acceptance Criteria:**
- [x] `ObsbotOscTransport` implements the async `CameraTransport` trait.
- [x] Connection formats OSC packets via `rosc` and dispatches to UDP port 16284.
- [x] Controls gimbal position (pan/tilt angles) via relative/absolute PTZ paths.
- [x] Command signals debounced at 50ms to prevent network saturation.
- [x] Packet builders exist for auto-tracking, focus, exposure compensate, presets (unit-tested).
- [x] Auto WB one-shot + focus/exposure discrete actions are first-class (panel + remap) — baseline already shipping.
- [x] *(Optional stretch → **US-003-7**)* Manual Kelvin WB + remaining AI/tracking helpers as first-class actions.
- [x] ~~Live position query API~~ — **Rejected** (2026-07-16): OBSBOT `GetGimbalPosInfo` is too slow and responses are noisy; software-tracked pose only. See [obsbot-osc-advanced-surface.md](../architecture/obsbot-osc-advanced-surface.md).

**Tasks:**

**Task 3.1 - Integrate `rosc` Crate & OSC Packet Builder** ✅  
**Task 3.2 - Implement ObsbotOscTransport client** ✅  

> **Note:** Core operator path is PTZ via `CameraTransport`. Focus / exposure / WB one-shot are product-facing. Manual Kelvin WB and Tiny AI/tracking/lock helpers remain encode-only until **US-003-7**.

---

### US-003-4: Camera Configuration Dialog UI
**As a** camera operator  
**I want** a unified interface to add, remove, test, and edit camera profiles  
**So that** I can manage multiple video sources and control protocols in a structured manner.

**Acceptance Criteria:**
- [x] 3-column layout: Discovery Panel (left), Video Settings (center), Control Settings (right).
- [x] Supports inputs for protocols (VISCA UDP, Serial, OBSBOT OSC, None), IP addresses, ports, and UVC indexes.
- [x] Contains "Test Connection" buttons that report real control probe status (not simulated).

**Tasks:**

**Task 4.1 - Create Configuration Forms** ✅  

---

### US-003-5: Camera Configuration Completeness (residual)

**As a** camera operator  
**I want** Add Camera, real control tests, and optional “no PTZ” profiles to work reliably  
**So that** I can onboard webcams and PTZ heads without broken or fake buttons.

**Acceptance Criteria:**
- [x] **Add Camera** persists a new camera (or shows a clear error); list updates immediately.
- [x] **Test Connection** opens a short-lived transport and reports real success/failure for VISCA UDP/Serial and OBSBOT OSC (`probe_control_connection` / `test_control_connection`).
- [x] Control protocol includes **None** for video-only devices (laptop webcam, fixed cameras).
- [x] With control **None**, Test Connection disabled (“No Control”); connect marks Connected without a socket; PTZ loop skips.
- [x] Config UI surfaces store/backend errors next to Add Camera / Save (no silent failure).

**Epic placement:** **EPIC-003 residual** (config dialog). **Not EPIC-005.**

**Tasks:**

| ID | Name | Effort | Status | Artifacts |
|----|------|--------|--------|-----------|
| **5.1** | Fix Add Camera + error UX | S | ✅ | `archived/task_003_5.1.md` |
| **5.2** | Real Test Connection (PTZ probe) | M | ✅ | `archived/task_003_5.2.md` |
| **5.3** | Control protocol None (no movement) | M | ✅ | `archived/task_003_5.3.md` |

**Related (video test preview):** EPIC-004 **US-004-5** / `task_004_5.1` — Test Video low-res preview (config dialog hosts the preview UI).

---

### US-003-6: UVC / USB PTZ Control Transport ✅

**As a** camera operator  
**I want** to drive USB PTZ webcams that expose UVC Camera Terminal pan/tilt/zoom  
**So that** I do not need VISCA or OBSBOT OSC for single-cable USB PTZ heads.

**Design (as-built):** [docs/architecture/uvc-control-transport.md](../architecture/uvc-control-transport.md)

**Acceptance Criteria:**
- [x] `UvcControlTransport` implements `CameraTransport` and is registered for `CameraProtocol::Uvc`.
- [x] Windows MVP: DirectShow `IAMCameraControl`; non-Windows stub with clear error.
- [x] Relative continuous control works with the PTZ loop / one-shot; stop-on-zero (no-op hold).
- [x] Absolute / preset when device reports ranges; otherwise clear error.
- [x] Test Connection probes real capabilities (PTZ cam OK; fixed webcam fails clearly).
- [x] Device identity reuses `UvcSettings` (name preferred, index fallback).
- [x] Dual-open: stop preview before probe; clear busy errors (shared session S2 deferred).
- [x] Control **None** and network protocols unchanged; discovery still defaults webcam control to **None**.

**Tasks:**

| ID | Name | Effort | Status | Artifacts |
|----|------|--------|--------|-----------|
| **6.1** | Spike MF vs DirectShow + dual-open | S | ✅ | DirectShow chosen (see design) |
| **6.2** | Transport + registry + probe | M | ✅ | `uvc_control.rs` |
| **6.3** | Config UI + Test Connection wiring | S | ✅ | control form + dialog |
| **6.4** | Live video coexistence | M | ✅ MVP (S1/S4) | preview stop + busy errors; S2 optional |
| **6.5** | Tests + hardware matrix | S | ✅ unit | hardware manual recommended |

---

### US-003-7: OBSBOT Advanced Controls Stretch (optional)

**Status:** Implemented (2026-07-16) — optional HW smoke remaining  
**Priority:** Low–Medium  
**Does not block** EPIC-003 close.

**As a** camera operator  
**I want** manual white balance and OBSBOT AI/tracking helpers as first-class UI and controller actions  
**So that** I can drive advanced camera features without encode-only builders.

**Design:** [obsbot-osc-advanced-surface.md](../architecture/obsbot-osc-advanced-surface.md)

**Acceptance Criteria:**
- [x] Manual Kelvin WB actions fire `SetColorTemperature` via `apply_controller_action` (3200/4300/5600/6500 K).
- [x] Kelvin + AI actions in `DEFAULT_ACTIONS` + `CAMERA_CONTROL_ACTION_GROUPS` (PTZ panel + remap).
- [x] Existing **White Balance One Shot** remains.
- [x] AI mode (Off, Normal Tracking, Upper Body, Group), tracking modes, AI lock on/off are first-class.
- [x] No product path uses `GetGimbalPosInfo` (rejected: slow + noisy).
- [x] Spec §4.4 updated; unit tests for Kelvin parse + builder encode addresses.
- [ ] Optional: HW smoke on real Tiny 2 family.

**Tasks:**

| ID | Name | Effort | Status | Artifacts |
|----|------|--------|--------|-----------|
| **7.1** | Gap doc + reject position query | S | ✅ | `task_003_7.1.md`, architecture note |
| **7.2** | Kelvin WB product surface | M | ✅ | `task_003_7.2.md` |
| **7.3** | AI / tracking / lock actions + UI | M | ✅ | `task_003_7.3.md` |
| **7.4** | Spec / epic / HW matrix closeout | S | ✅ docs | `task_003_7.4.md` |

---

## Spec comparison (gaps after core close)

Cross-check vs `SPECIFICATION-TAURI.md`. Core stories are done; open items below.

| Item | Spec / epic claim | As-built | Follow-up |
|------|-------------------|----------|-----------|
| `CameraProtocol::None` | Enum in code + config | Implemented | — |
| `test_control_connection` | Shared with `connect_camera` | Implemented | — |
| Import / export cameras | Dialog “import/export” (§7.4) | Backend only; no config UI. Import returns the count of cameras actually added; sources whose id already exists are skipped with a warning (#28, `243dde6`; `import_cameras_json` in `src-tauri/src/commands/ptz_commands.rs` l356–372, test l435) | Optional UX backlog |
| OBSBOT manual Kelvin WB + AI/tracking UI | Feature matrix | **US-003-7 implemented** (Kelvin + AI/tracking/lock) | Optional HW smoke |
| OBSBOT live position query | Historical stretch idea | **Rejected** (slow + noisy) | Software pose only |
| **USB/UVC control transport** | Spec DONE | **Implemented** (Windows) | US-003-6 |
| NDI control transport | Spec: implemented (`ndi_control.rs`), hw-unverified | Implemented (Windows), hw-unverified | Separate follow-up (not US-003-6) |
| UVC control + video shared session | Design S2 | Deferred | Optional if dual-open blocks live PTZ |
| Auto-reconnect 5s | Reliability NFR | Wired: loop spawned after load, aborted on close | — |

---

## Verification Plan

### Self-Annealing & Constraints
- **Self-Annealing:** If failures occur, diagnose honestly, fix the root cause, and update documentation (ROADMAP or Spec).
- **Performance:** Respect the memory budget (<250 MB) and latency targets (<100ms PTZ).

### Automated Tests
- **Serial Logic:** Empty / nonexistent port errors in `visca_serial` unit tests.
- **OSC Encoding:** `obsbot_osc` unit tests for packet structure and debounce-related builders.
- **Registry:** Transport registration for ViscaUdp / ViscaSerial / ObsbotOsc.

### Manual Verification
1. **Discovery scan:** Scan in UI → serial COM + webcams list; network VISCA responders when present.
2. **Camera Configuration:** Add UVC + None; add VISCA profile; Test Connection shows real OK/fail (not “simulated”).
3. **Protocol None:** Active camera with None does not spam PTZ errors; video path still works.
4. **Serial / OBSBOT:** Connect with real hardware when available; wrong IP/port fails honestly.

---

## Task archive

All EPIC-003 task docs live under `docs/active-tasks/archived/task_003_*` (US-003-1…5 archived 2026-07-15; US-003-6 archived 2026-07-16).
