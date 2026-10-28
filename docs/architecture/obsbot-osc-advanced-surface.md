# OBSBOT OSC — Advanced Control Surface (as-built + stretch plan)

**Status:** Implemented (US-003-7.2 / 7.3 code 2026-07-16; HW smoke 2026-07-16 — panel surface reduced)  
**Story:** EPIC-003 **US-003-7** (residual stretch)  
**Created:** 2026-07-16  
**Last Updated:** 2026-07-16  
**Skills:** Hardware Protocol Specialist · React + Zustand UI Engineer · Tauri Rust Architect

## Purpose

Document the **as-built** OBSBOT WebCam OSC builders and which are already product-facing, then define a **minimal, first-class** stretch for white-balance and remaining high-value helpers.

This does **not** re-open EPIC-003 core close. It is optional product polish after core PTZ/config work.

---

## Protocol baseline (as-built)

| Item | Value |
|------|--------|
| Port | **16284** UDP |
| Address roots | `/OBSBOT/WebCam/General/*`, `/OBSBOT/WebCam/Tiny/*` |
| Transport | `src-tauri/src/transports/obsbot_osc.rs` |
| Discrete actions | `ObsbotOscTransport::apply_controller_action` ← `ButtonActionService` / `dispatch_button_action` |
| UI buttons | `CAMERA_CONTROL_ACTIONS` in `src/lib/constants.ts` → `PtzControlPanel` |
| Remap | `DEFAULT_ACTIONS` (same exact strings) |
| Software pose | Relative PTZ steps + `last_ptz_pose` seed (no hardware inquiry in the hot path) |

Reference: legacy Argus_PTZ C# (`ObsbotOscControls` / `ObsbotOscTransport`).

---

## Builder inventory vs product surface

| Builder | OSC path (summary) | Unit-tested encode | `apply_controller_action` | PTZ panel / remap |
|---------|--------------------|--------------------|---------------------------|-------------------|
| `build_connect` / `build_wake_sleep` | Connected / WakeSleep | ✅ | (session) | probe / connect |
| `build_set_gimbal_motor_degree` | SetGimMotorDegree | ✅ | PTZ trait | joystick / loop |
| `build_set_zoom` | SetZoom | ✅ | PTZ trait | joystick / loop |
| `build_reset_gimbal` | ResetGimbal | ✅ | **Reset Camera Position** | ✅ |
| `build_trigger_preset` | Tiny/TriggerPreset | (via path) | **Preset Load N** | presets / remap |
| `build_set_auto_focus` | SetAutoFocus | partial | **Auto Focus** / Near/Far → AF off | ✅ |
| `build_set_auto_exposure` | SetAutoExposure | partial | **Auto Exposure** | ✅ |
| `build_set_exposure_compensate` | SetExposureCompensate | partial | **Exposure Up/Down** | ✅ |
| `build_set_auto_white_balance` | SetAutoWhiteBalance | partial | **White Balance One Shot** | ✅ |
| `build_set_color_temperature` | SetColorTemperature | ✅ + clamp 2800–6500 K | **White Balance NNNNK** | ✅ |
| `build_set_ai_mode` | Tiny/SetAiMode | ✅ | **AI Mode *** | ✅ |
| `build_set_tracking_mode` | Tiny/SetTrackingMode | ✅ | **Tracking Mode *** | ✅ |
| `build_toggle_ai_lock` | Tiny/ToggleAILock | ✅ | **AI Lock On/Off** | ✅ |
| `build_set_zoom_speed` / max / min | Zoom helpers | encode only | ❌ | ❌ |
| Directional gimbal up/down/left/right | SetGimbal* | encode only | ❌ (relative uses motor degrees) | ❌ |
| `build_get_gimbal_pos_info` | GetGimbalPosInfo | encode only | ❌ | ❌ — **rejected** (see below) |

### Already first-class (no re-work required for “basic” WB)

- **White Balance One Shot** → `SetAutoWhiteBalance` is already on PTZ panel + remap + backend.
- Focus / exposure discrete set is already product-facing for OBSBOT OSC.

### Shipped in US-003-7 (2026-07-16)

1. **Manual white balance** — Kelvin builders + one-shot (encode + actions).
2. **Advanced OSC helpers** — AI mode, tracking mode, AI lock (encode + actions).
3. **Still deferred:** ZoomMax / ZoomMin / ZoomSpeed; live position query (rejected).

### Tiny 2 HW smoke (2026-07-16) — PTZ panel hide list

| Action area | On Tiny 2 | Panel | Bugs |
|-------------|-----------|-------|------|
| Focus Near | Wrong direction | Hidden | B-024 |
| Focus Far / Auto Focus | OK | Shown | — |
| Exposure * | No effect | Hidden | B-025 |
| Kelvin WB | No effect | Hidden | B-026 |
| White Balance One Shot | (operator) | Shown | — |
| AI Mode / Tracking Mode | No effect | Hidden | B-027 |
| AI Lock On/Off | OK | Shown | — |
| Default Speed ± | N/A for OSC coords | Hidden | B-028 |
| Reset | (unchanged) | Shown | — |

Full action strings remain in **Controller Remap** (`DEFAULT_ACTIONS`).

### Official OSC enum table (Tiny 2 family)

Source: OBSBOT OSC Definition spreadsheet (Tiny 2 / Lite / SE notes).

| Action string | Builder | Arg |
|---------------|---------|-----|
| `White Balance 3200K` … `6500K` | `SetColorTemperature` | Kelvin **2800–6500** (clamped) |
| `White Balance One Shot` | `SetAutoWhiteBalance` | auto |
| `AI Mode Off` | `SetAiMode` | **0** No Tracking |
| `AI Mode Normal Tracking` (alias `AI Mode Human Tracking`) | `SetAiMode` | **1** Normal Tracking |
| `AI Mode Upper Body` | `SetAiMode` | **2** |
| `AI Mode Group` | `SetAiMode` | **9** |
| `Tracking Mode Headroom` | `SetTrackingMode` | **0** (not on all Tiny Lite/SE) |
| `Tracking Mode Standard` | `SetTrackingMode` | **1** |
| `Tracking Mode Motion` | `SetTrackingMode` | **2** |
| `AI Lock On` / `AI Lock Off` | `ToggleAILock` | 1 / 0 |

Other AI modes (Close-up, Hand, Desk, …) remain encode-only until requested.

---

## Explicit non-goals

### Live position query (`GetGimbalPosInfo`) — **rejected**

**Operator / engineering note (2026-07-16):** Live position query over OBSBOT OSC is **not suitable** for product use:

| Problem | Impact |
|---------|--------|
| **Too slow** | RTT and reply cadence do not support a tight control loop or “save current PTZ” from hardware |
| **Noisy response** | Parsed pose can jitter; unreliable for software pose seed or preset capture |

**Decision:** Do **not** implement a product path that blocks on `GetGimbalPosInfo` for:

- PTZ loop continuity  
- Preset save “from head”  
- Latency monitor / RTT  
- UI “live pose” readouts  

**Keep instead:** software-tracked pose (`OscMotionState` + `AppState.last_ptz_pose`) seeded on connect / absolute / preset recall. Absolute UI coords remain best-effort software estimates.

`build_get_gimbal_pos_info` may remain as a low-level encode helper for diagnostics/experiments only; **no UI, no command, no story acceptance** depends on it.

### Out of this stretch

- Full OBSBOT companion app parity  
- Continuous manual focus (no solid OSC continuous focus on Tiny General path)  
- NDI control  
- EPIC-006 in-app AI (separate from OBSBOT camera AI modes)

---

## Proposed product surface (US-003-7)

### A–C. Product surface (as-built)

| Area | Implementation |
|------|----------------|
| Kelvin WB | `White Balance 3200K/4300K/5600K/6500K` → `build_set_color_temperature` (clamp 2800–6500) |
| Auto WB | `White Balance One Shot` unchanged |
| AI / tracking / lock | See enum table above |
| Wiring | `DEFAULT_ACTIONS` + `CAMERA_CONTROL_ACTION_GROUPS` → `dispatch_button_action` → `apply_controller_action` |
| PTZ UI | Grouped rows: Focus / Exposure / WB / AI / Other |
| Non-OBSBOT | Soft debug no-op (same as other camera-control actions) |

**Still deferred:** free-form Kelvin slider; ZoomMax/Min/Speed; extra AI modes (Close-up, Hand, …).

### D. Tests

| Layer | Coverage |
|-------|----------|
| Unit | `parse_white_balance_kelvin_action`, color temp clamp, AI/tracking encode addresses |
| Typecheck | `tsc --noEmit` |
| Runtime `cargo test` | May hit host `STATUS_ENTRYPOINT_NOT_FOUND` (known env) |
| Manual HW | Optional: Tiny 2 family smoke |

---

## Task breakdown

| ID | Name | Effort | Status | Artifacts |
|----|------|--------|--------|-----------|
| **003-7.1** | Gap doc + rejected position query | S | ✅ | this document |
| **003-7.2** | WB product surface (Kelvin) | M | ✅ code | `task_003_7.2.md` |
| **003-7.3** | AI / tracking / lock actions + UI | M | ✅ code | `task_003_7.3.md` |
| **003-7.4** | Spec / epic / HW closeout | S | ✅ docs; HW optional | `task_003_7.4.md` |

---

## Acceptance (stretch)

1. [x] Manual Kelvin WB assignable and clickable  
2. [x] AI mode / tracking / lock first-class  
3. [x] No product dependency on `GetGimbalPosInfo`  
4. [x] `tsc --noEmit`; unit tests compile (runtime env may fail)  
5. [x] Spec §4.4 updated  
6. [ ] HW smoke on real OBSBOT (optional)

---

## Related files (implementation phase)

| Path | Role |
|------|------|
| `src-tauri/src/transports/obsbot_osc.rs` | Builders + `apply_controller_action` |
| `src-tauri/src/services/button_action_service.rs` | Action dispatch allow-list |
| `src-tauri/src/commands/ptz_commands.rs` | `dispatch_button_action` |
| `src/lib/constants.ts` | `DEFAULT_ACTIONS`, `CAMERA_CONTROL_ACTIONS` |
| `src/components/ptz/ptz-control-panel.tsx` | Button row |
| `SPECIFICATION-TAURI.md` §4.4 | Protocol matrix |
| `docs/epics/EPIC-003-Discovery-Protocols.md` | US-003-7 |
