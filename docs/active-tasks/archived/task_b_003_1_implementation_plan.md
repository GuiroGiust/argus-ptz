# Implementation Plan — Fix B-003: PS4 Controller Axis Values on Windows

**Bug:** PS4 controller axis values not detected on Windows (B-003)
**Task:** task_b_003_1.md
**Status:** Draft → Ready
**Updated:** 2026-06-12
**Skill:** Tauri Rust Architect

---

## 1. Objective

Add a Windows polling backend using `Windows.Gaming.Input.RawGameController`
(WinRT API) alongside the existing `gilrs`-based backend. The new backend reads
raw axis values from PS4/PS5/any controllers that WGI's `Gamepad` class fails
to map. On non-Windows platforms the existing `gilrs` backend is unchanged.

**Why `RawGameController` over `Gamepad`:** The PS4 controller is enumerated by
WGI but not successfully mapped to the `Gamepad` class (firmware/revision quirk).
`RawGameController` bypasses the Gamepad classification layer and reads raw axis
switch values directly from the driver. Unlike legacy DirectInput, WGI's
`RawGameController` does **not** require window focus for polling — it reads
driver state directly. No window focus dependency = safe for PTZ camera control.

---

## 2. Scope

### In Scope

- Add `windows` crate dependency with `Gaming_Input` feature
- Create `input_service_windows.rs` — a polling loop using
  `Windows::Gaming::Input::RawGameController`
- Controller detection via polling `RawGameController::RawGameControllers()` and
  diffing the list each tick (no dispatcher-queue needed — manual poll)
- Emit same Tauri events (`controller-axis-changed`, `controller-list-changed`,
  `controller-disconnected`)
- Remove temporary diagnostic instrumentation (console.log, tracing info lines)
- Fix known `is_configured` bug at lines 191, 208 (B-001 overlap)

### Out of Scope

- Button mapping (later feature)
- Force feedback / vibration
- SDL3 integration

---

## 3. Files

| File | Action | Description |
|------|--------|-------------|
| `src-tauri/Cargo.toml` | **MODIFY** | Add `windows` crate dep with `Gaming_Input` |
| `src-tauri/src/services/input_service_windows.rs` | **CREATE** | `RawGamepadPoller` using `RawGameController` |
| `src-tauri/src/services/input_service.rs` | **MODIFY** | Integrate RawGamepadPoller on Windows, remove diag logs, fix `is_configured` |
| `src-tauri/src/services/mod.rs` | **MODIFY** | Export `input_service_windows` |
| `src/hooks/use-controller-poll.ts` | **MODIFY** | Remove `console.log` |
| `src/components/controller/controller-remap-dialog.tsx` | **MODIFY** | Remove `console.log` |

---

## 4. Design

### 4.1 Windows Backend (`input_service_windows.rs`)

- Module gated with `#[cfg(target_os = "windows")]`
- `RawGamepadPoller` struct with `start()` / `stop()` methods
- Internal thread:
  1. Initialize COM: `RoInitialize(RO_INIT_MULTITHREADED)`
  2. Poll `RawGameController::RawGameControllers()` at 50 Hz
  3. For each controller, call `GetCurrentReading()` to get raw axis values
  4. Map known axis indices by trial (PS4: axis 0 = LeftX, axis 1 = LeftY,
     axis 3 = RightY — confirm and log at init)
  5. Diff controller list each tick → emit `controller-list-changed` /
     `controller-disconnected` on change
  6. Emit `controller-axis-changed` per controller
- Writes values to `Arc<RwLock<JoystickValues>>` (same shared state)
- Emits identical Tauri events (`controller-axis-changed` with `AxisUpdate`)

### 4.2 Integration into `InputService`

- **Windows only:**
  - Start `RawGamepadPoller` first
  - If at least one RawGameController is found → skip gilrs entirely
  - If zero RawGameControllers found → fall back to gilrs
- **Non-Windows:**
  - Always use gilrs (unchanged)
- Both backends write to the same `joystick_values`, `controllers`, and emit
  the same events — frontend is agnostic.

### 4.3 is_configured Fix (B-001 overlap)

While modifying `input_service.rs`, also fix the existing bug at lines 191 and
208 where `is_configured(name, …)` should be `is_configured(id_str, …)`. The
function compares against `profile.controller_id` which stores the `id_str`
format (e.g. `GamepadId(0)`), not the display `name`.

### 4.4 Diagnostics Removal

After confirming the fix works:
- Remove the consolidated `poll_loop drained=...` log line (added for diagnosis)
- Remove `console.log` in `use-controller-poll.ts` (line 28)
- Remove `console.log` in `controller-remap-dialog.tsx` (line 94)
- Keep `tracing::info!("gilrs initialized…")` and `tracing::warn!(…)` — those
  are useful startup logs

---

## 5. Steps

### Step 1 — Add `windows` crate to Cargo.toml
```toml
windows = { version = "0.58", features = [
    "Gaming_Input",
    "Foundation_Collections",
    "Foundation",
]}
```
No other dependencies change. `gilrs` and `winapi` remain (gilrs for non-Windows
fallback, winapi for `PlaySoundW`).

### Step 2 — Create `input_service_windows.rs`
- `RawGamepadPoller` struct with fields:
  - `running: Arc<AtomicBool>`
  - `handle: Mutex<Option<JoinHandle<()>>>`
- `start(app_handle, active_profile, joystick_values, controllers)`:
  - Spawn thread: COM init → poll loop (50 Hz)
  - On each tick:
    - Query `RawGameController::RawGameControllers()`
    - For each, `GetCurrentReading()` → extract axis values at known indices
    - Build `ControllerInfo` list from `DisplayName` / `NonRoamableId`
    - Emit `controller-list-changed` if list changed
    - Emit `controller-axis-changed` for each controller
    - Write to shared `joystick_values`
- `stop()`: set flag, join thread
- Axis index detection:
  - During first tick, if one controller found, log all axis indices + values
  - This helps identify which raw index maps to LeftStickX/Y for any controller

### Step 3 — Integrate into `InputService`
- Add `raw_poller: Option<RawGamepadPoller>` field (Windows only)
- `InputService::start()`:
  ```
  #[cfg(target_os = "windows")]
  {
      let raw = RawGamepadPoller::default();
      raw.start(app_handle.clone(), active_profile.clone(), ...);
      // give it one tick to populate controllers
      thread::sleep(Duration::from_millis(50));
      if !raw.controllers.is_empty() {
          self.raw_poller = Some(raw);
          return; // skip gilrs
      }
      raw.stop();
  }
  // fallback: start gilrs (unchanged)
  ```
- `InputService::stop()`: also stop `raw_poller`

### Step 4 — Update `mod.rs`
```rust
#[cfg(target_os = "windows")]
mod input_service_windows;
```
No `pub use` — accessed through `InputService` only.

### Step 5 — Remove diagnostic instrumentation
Wait until verification passes, then:
```rust
// input_service.rs — remove the consolidated log line
```
```typescript
// use-controller-poll.ts — remove line 28
```
```typescript
// controller-remap-dialog.tsx — remove line 94
```

### Step 6 — Verify
- `cargo check` — 0 errors on Windows
- `npm run build` — 0 errors
- PS4 controller: connect → open Control Panel → move stick → JoystickPreview dot moves
- Xbox controller: still works (gilrs fallback path)
- Focus test: launch app, minimize, restore — axis values still update
- Disconnect/reconnect: controller disappears/appears in list, sounds play

---

## 6. Edge Cases

| Case | Handling |
|------|----------|
| No RawGameControllers found | Fall back to gilrs (Xbox controllers still work) |
| Controller disconnected mid-use | Poll-diff: list shrinks → emit `controller-list-changed` + `controller-disconnected` |
| Unknown axis layout | Log all axis indices on first tick for debugging |
| Windows 10 vs 11 | `RawGameController` available since Win 10 1607 — no concern |
| Linux build | `#[cfg(not(windows))]` — gilrs only, unchanged |
| Window minimized | WGI polling unaffected (driver-level, no focus required) |
| Both PS4 + Xbox connected | RawGamepadPoller handles both; gilrs fallback unused |
