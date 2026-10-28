# EPIC-005 - Advanced Camera Features

**Status:** Implemented (2026-07-16) — hardware / OBS optional verification  
**Priority:** Medium  
**Estimated Effort:** 2 weeks  
**Dependencies:** EPIC-001, EPIC-002, EPIC-003  
**Last Updated:** 2026-07-16

## Description
This epic implements advanced controls including unlimited scrollable preset slots, a global spatial calibration offset (Pan, Tilt, Zoom offset) to recalibrate preset alignment, patrol automation loops with dwell-time settings, real-time VISCA latency diagnostics (RTT queries and graphical tracking), and OBS WebSocket integration for automated screen transitions.

## Explicitly out of scope (do not implement here)

These belong to **Camera Configuration** / video (not advanced features):

| Need | Home | Status |
|------|------|--------|
| Add Camera save reliability / error UX | **EPIC-003 US-003-5** | ✅ Done |
| Test Connection (real PTZ probe) | **EPIC-003 US-003-5** | ✅ Done |
| Control protocol **None** | **EPIC-003 US-003-5** | ✅ Done |
| UVC / USB PTZ **control** transport | **EPIC-003 US-003-6** | ✅ Done (Windows MVP) — [uvc-control-transport.md](../architecture/uvc-control-transport.md) |
| Test Video / live grid | **EPIC-004** | See EPIC-004 |

## User Stories

### US-005-1: Unlimited Presets & Offset Calibration ✅
**Status:** Implemented  

**Acceptance Criteria:**
- [x] Presets list is dynamic and scrollable (no 8-preset hardcap).
- [x] UI lists presets with visual names and edit/delete triggers (`PresetGrid`).
- [x] Calibration panel adjusts pan/tilt/zoom offset variables.
- [x] Offset applied on preset recall (`preset_math::apply_preset_offset`).
- [x] Controller **Preset Load N** recalls with offset; **Preset Save N** upserts slot.

**Key files:** `preset_math.rs`, `preset_commands.rs`, `preset-grid.tsx`, `button_action_service.rs`

---

### US-005-2: Patrol Sequences ✅
**Status:** Implemented  

**Acceptance Criteria:**
- [x] `PatrolService` loops presets with cancellable dwell (100ms slices).
- [x] Dwell clamped 1–300s.
- [x] `PatrolSequenceEditor` reorder (↑/↓), start/stop.
- [x] `patrol-progress` events drive UI.

**Key files:** `patrol_service.rs`, `patrol_commands.rs`, `patrol-sequence-editor.tsx`

---

### US-005-3: Latency Monitor Dashboard ✅
**Status:** Implemented  

**Acceptance Criteria:**
- [x] VISCA UDP version inquiry every 2s; RTT on reply (timeout reported).
- [x] min / max / avg stats.
- [x] SVG chart with 50ms and 100ms threshold lines.

**Key files:** `latency_monitor.rs`, `monitoring_commands.rs`, `latency-dashboard.tsx`

---

### US-005-4: OBS WebSocket Integration ✅
**Status:** Implemented  

**Acceptance Criteria:**
- [x] Minimal OBS WebSocket 5 client (identify + request; optional password).
- [x] Selecting a camera triggers mapped program scene switch when enabled.

**Key files:** `obs_service.rs`, `obs_commands.rs`, `obs-settings-panel.tsx`  
**Deps:** `tokio-tungstenite`, `futures-util`, `sha2`

---

## UI entry

Sidebar **Advanced** nav: patrol + latency + OBS panels.  
Presets also dock under the PTZ control panel on Cameras.

## Verification

| Check | Result |
|-------|--------|
| `tsc --noEmit` | Pass |
| `cargo check --lib` | Pass |
| `cargo test` | May fail STATUS_ENTRYPOINT_NOT_FOUND on some Windows envs |
| Manual | Preset recall with offset; patrol start/stop; latency with VISCA UDP; OBS with Studio running |

## Notes / follow-ups

- Preset **positions** are not read back from hardware yet (absolute query); UI saves/recalls stored coordinates (default 0 or prior values).
- Controller Preset Save does not capture live pan/tilt from the head (no position inquiry productized).
- OBS settings persist to `{app_data}/ObsSettings.json` (loaded on startup; saved on `set_obs_settings`).
