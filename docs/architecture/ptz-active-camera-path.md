# PTZ Command Path → Active Camera (As-Built Review)

**Updated:** 2026-07-15  
**Status:** Implemented (US-001-7) — verify on hardware  
**SSOT:** `SPECIFICATION-TAURI.md` §4 (transports), §6.3 (PtzController), §9.8 (IPC)

## Product intent (non-negotiable)

Operators drive the **same active camera** from **three equal input channels**:

| Channel | Examples | What must reach the camera |
|---------|----------|----------------------------|
| **1. App buttons / UI** | On-screen joystick drag, zoom controls, future pan/tilt buttons, preset recall buttons | Relative PTZ (and later discrete actions like preset load) |
| **2. Keybinds** | Arrow keys, `+`/`−` zoom (and any future mapped keys) | Same relative PTZ / stop |
| **3. Connected controller** | Stick axes → pan/tilt/zoom; mapped buttons → select camera, presets, focus, etc. | Continuous motion via control loop + discrete button actions |

All three must:

1. Target **`CameraManager`’s active camera** only (no parallel “UI-only” target).  
2. Use that camera’s **`control` settings** → `TransportRegistry` → ViscaUdp / ViscaSerial / ObsbotOsc.  
3. No-op cleanly when control protocol is **`None`** (video-only).  
4. Feel consistent: stop-on-release, same speed scaling semantics where applicable.

If any channel fails while another works, the product is incomplete.

## Goal (engineering)

Wire those three channels so commands actually leave the process and hit the active camera’s control transport, with honest status and no silent failure.

## Intended architecture (spec)

```text
  ┌──────────────────┐  ┌──────────────────┐  ┌────────────────────────┐
  │ 1. App UI        │  │ 2. Keybinds      │  │ 3. Controller          │
  │ joystick / zoom  │  │ arrows / +/-     │  │ axes + button mappings │
  │ (+ future btns)  │  │                  │  │                        │
  └────────┬─────────┘  └────────┬─────────┘  └───┬──────────────┬─────┘
           │ invoke              │ invoke         │ JoystickValues│ ButtonActionService
           │ send_ptz_*          │ send_ptz_*     │ (continuous)  │ (discrete)
           ▼                     ▼                ▼               ▼
  ┌────────────────────────────────────┐   ┌──────────────────────────────┐
  │ One-shot commands                  │   │ PtzController loop (~50ms)   │
  │ send_ptz_one_shot / send_ptz_stop  │   │ curves + dispatch            │
  │ recall_preset (by camera id)       │   │ + button → active camera     │
  └────────────────┬───────────────────┘   └──────────────┬───────────────┘
                   │                                      │
                   └──────────────┬───────────────────────┘
                                  ▼
                   Active camera.control → TransportRegistry
                                  ▼
                   ViscaUdp / ViscaSerial / ObsbotOsc → hardware
```

**Merge rule:** continuous motion may arrive from UI/keys (one-shot at ~throttle) **or** from the gamepad loop (~20 Hz). Both always resolve **active camera** at send time. Discrete actions (presets, camera select) use the same active camera (or switch it first).

## Channel status (as-built)

| Channel | Continuous PTZ | Discrete actions | Status |
|---------|----------------|------------------|--------|
| **1. App UI** | Mouse drag on `JoystickPreview` → `send_ptz_one_shot` | No on-screen preset grid yet; recall API exists | **Partial** — works if active camera + valid control; no dedicated pan/tilt buttons beyond joystick |
| **2. Keybinds** | `useHotkeys` → hold axes / `dispatch_button_action` | Discrete via same pipeline | **Done (EPIC-008)** — see [hotkeys-runtime.md](./hotkeys-runtime.md); gated by `ptz_input_armed` |
| **3. Controller axes** | HID → `joystick_values` → `PtzController` | — | **Broken** — loop never started (`start_ptz_control` unused) |
| **3. Controller buttons** | — | `ButtonActionService`: camera select works; **Preset Load/Save / focus / exposure are stubs** (debug log only) | **Partial** |

## What already works (shared backend)

| Piece | Location | Notes |
|-------|----------|--------|
| Active camera SSOT | `CameraManager.active_camera_id` | `select_active_camera` + `is_active` on disk |
| Frontend selection | `camera-store.selectActiveCamera` | Grid click → backend + local `activeCameraId` |
| Transport trait + factories | `transports/*`, registered in `lib.rs` | ViscaUdp, ViscaSerial, ObsbotOsc |
| One-shot path | `send_ptz_one_shot` / `send_ptz_stop` | Ephemeral transport from **active** camera — **shared by UI + keybinds** |
| Keyboard / mouse UI | `useHotkeys` + PTZ panel mouse drag | Holds: `set_manual_ptz_axes` (release by key code); discrete: `dispatch_button_action`; mouse: same axes override |
| Controller → joystick | `input_service*` → `AppState.joystick_values` | Fills pan/tilt/zoom/speed from active profile |
| PTZ loop logic | `ptz_controller::run_loop` | Caches transport per active camera id; ~20 Hz — **not started** |
| Button action service | `button_action_service.rs` | Select/Next/Previous camera wired; presets/focus not |
| Control probe | `test_control_connection` | Real stop/probe (US-003-5.2 done) |
| Protocol None | `CameraProtocol::None` | Form + test skip (US-003-5.3 done) |

## Critical gaps (why PTZ may not move the head)

### G1 — Controller loop never starts

- `start_ptz_control` / `stop_ptz_control` are registered and constants exist.
- **No frontend (or Rust startup) call** to `start_ptz_control`.
- Gamepad values update UI / `joystick_values`, but **no loop consumes them for dispatch**.

**Impact:** Controller PTZ is dead until something starts `PtzController`.

### G2 — `connect_camera` is a stub

```rust
// camera_commands.rs — current behavior
mgr.update_camera_status(&uuid, CameraConnectionStatus::Connecting);
// never creates transport, never sets Connected, never probes
```

- Status can stick on **Connecting** forever if anything calls it.
- Reconnect loop still has `// TODO: Actual reconnection logic…` and flips Connecting → Disconnected.

**Impact:** Green “Connected” for **control** is unreliable; UI status ≠ control readiness.

### G3 — Connect is never used from the UI

- `connectCamera` / `disconnectCamera` exist on the store and `useTauri`.
- **No component calls them.** Control is “connectless”: one-shot only needs an active camera + valid `control` settings.

**Impact:** Operators have no explicit control-connect action; status dots often stay Disconnected even when UDP packets could send.

### G4 — Dual continuous-motion paths (by design, but incomplete)

| Channel | Continuous path today | Requires |
|---------|----------------------|----------|
| App UI (joystick) | FE → `send_ptz_one_shot` | Active camera + valid control |
| Keybinds | FE → `send_ptz_one_shot` | Same |
| Controller sticks | BE `PtzController` only | Active camera + **loop running** + profile |
| Controller sticks (UI chrome) | FE `axisValues` on SVG | Display only — does **not** send |

This split is intentional (low-latency FE throttle for UI/keys; 20 Hz curved loop for sticks). **Both must hit the same active camera.** Controllers do not use one-shot; UI/keys do not use the loop.

### G5 — Status events not bridged to React

- Backend emits `camera-status-changed`, `camera-selected`, `camera-added`, etc.
- No `useTauriEvent` bridge updates `camera-store` (unlike controller events).
- Store only updates optimistically on local actions / `fetchCameras`.

**Impact:** Even after a fixed `connect_camera`, the grid/PTZ header may not show Connected without a refresh.

### G6 — Protocol None / empty control not fully guarded on PTZ

- `test_control_connection` handles `None`.
- `send_ptz_one_shot` / loop still try `TransportRegistry` → `ProtocolNotSupported` or factory error.
- Loop logs warn and continues; one-shot returns error DTO (UI often ignores invoke errors).

**Impact:** Video-only cameras may spam errors if selected active during joystick use.

### G7 — Ephemeral transport per one-shot

- Each `send_ptz_one_shot` creates a new UDP/serial/OSC transport.
- Loop caches one transport per active camera id (better).
- Acceptable for MVP latency if sockets are cheap; not ideal for serial (port open/close thrash) or sequence-number continuity.

**Impact:** Serial one-shot from UI may fight loop; prefer shared handle long-term (optional).

### G8 — Discrete controller actions incomplete

- `ButtonActionService` camera select / next / previous updates active camera (backend).
- **Preset Load / Save / Focus / Exposure** only `tracing::debug` — no transport send.
- FE has `recallPreset` IPC helper but **no preset grid buttons** wired in main shell (EPIC-005).

**Impact:** “Controller buttons control the camera” is only true for camera switching until presets are finished.

## Design decision (recommended — simplest that works)

Prefer **stateless control readiness** over a heavy “always-open socket” session unless serial requires it.

### Principles

1. **One target:** active camera is the only PTZ/action target for UI, keys, and controller.  
2. **Three channels, two continuous pipelines (ok):**  
   - **UI buttons + keybinds** → `send_ptz_one_shot` / `send_ptz_stop` (and later shared discrete commands).  
   - **Controller axes** → auto-started `PtzController` loop.  
   - **Controller buttons** → `ButtonActionService` → same manager/transports as FE commands.  
3. **Same readiness rules for all channels** — None protocol quiet skip; empty IP/port clear error.  
4. **Start `PtzController` automatically** when the app is ready (with input service).  
5. **`connect_camera` = control probe + status** (reuse `test_control_connection`); not a gate that blocks one-shot if settings are valid.  
6. **Auto-connect on select** when `control.protocol != None` for honest UI status.  
7. **Bridge camera status / selected events** into `camera-store` so UI, keys, and controller-driven camera switches stay in sync.  
8. **No multi-controller→multi-camera matrix yet** — first active profile + one active camera.

### US-001-7 scope by channel

| Must land in US-001-7 | Deferred |
|----------------------|----------|
| UI joystick + keybinds reliably send to active camera | Full on-screen preset grid (EPIC-005) |
| Controller axes send via auto-started loop | Patrol / latency dashboard |
| connect/status honest for all channels | Persistent transport pool |
| None protocol guards on all continuous paths | — |
| Button camera-select FE sync (event bridge) | Wire Preset Load/Save/Focus in `ButtonActionService` if not already done under EPIC-005 — **prefer minimal wire of Preset Load to `recall_preset` if cheap** |

**Minimum bar for “done”:** holding a UI stick, holding an arrow key, and holding a gamepad stick each move the **same** active Visca/OBSBOT camera.

## Operator success path (after implementation)

1. Add/save camera with VISCA UDP IP:port (or Serial / OBSBOT).  
2. Select camera in grid (or controller “Select Camera N”) → active; control probe → Connected.  
3. **App UI:** drag on-screen joystick / zoom → head moves.  
4. **Keybinds:** arrows / zoom keys → head moves.  
5. **Controller:** stick → head moves (loop running); optional buttons switch camera / later presets.  
6. Video-only (`None`) camera: video works; all three continuous channels quiet / disabled.

## Manual verification checklist

- [ ] **UI:** mouse joystick + zoom on active ViscaUdp → camera moves / packets.  
- [ ] **Keybinds:** arrows + zoom keys → same camera moves.  
- [ ] **Controller:** stick with active profile → same camera moves (no manual `start_ptz_control`).  
- [ ] Switch active camera (grid or controller Select/Next) → all three channels retarget within one tick / next one-shot.  
- [ ] Protocol None: UI/keys disabled or no-op; loop quiet.  
- [ ] Wrong IP: connect Error; one-shot surfaces error.  
- [ ] `cargo clippy` / `cargo test` / `tsc --noEmit`.

## Related docs

| Doc | Role |
|-----|------|
| `docs/epics/EPIC-001-Foundation.md` US-001-7 | Story + acceptance |
| `docs/active-tasks/task_001_7.*` | Implementation tasks |
| `docs/active-tasks/task_003_5.2*` | Probe pattern (done; reuse) |
| `SPECIFICATION-TAURI.md` | Update § connect semantics when implementing |
