# Bug B-001 — Controller not detected at app startup & no connect/disconnect sounds

**Status:** fixed
**Priority:** high
**Component:** input_service.rs, state.rs, controller_commands.rs, use-controller-poll.ts, controller-remap-dialog.tsx
**Opened:** 2026-06-11
**Closed:** 2026-06-13
**Fix Task:** `docs/active-tasks/task_b_001_1.md`

---

## Description

Two related issues:

1. **Not recognized at startup**: When a controller is already connected to Windows before the app launches, `ControllerRemapDialog` shows no controller in the dropdown and the `useControllerPoll` hook never populates the controllers list. The controller only appears if it is disconnected and reconnected while the app is running.

2. **No connect/disconnect sounds**: When a controller is plugged in or unplugged while the app is running, no Windows system sounds play, even if a profile matching the controller is active.

---

## Expected Behavior

1. Controllers already connected at app startup should appear in the dialog's controller dropdown immediately, without needing to disconnect/reconnect.
2. Plugging a controller whose display name matches a configured profile should play `DeviceConnect`. Unplugging it should play `DeviceDisconnect`.

---

## Actual Behavior

1. The `controllers` array in `useControllerStore` stays empty until a disconnect/connect cycle occurs at runtime.
2. No sound ever plays on connect or disconnect, regardless of profile configuration.

---

## Steps to Reproduce

### Issue 1
1. Connect a gamepad via USB/BT before launching the app.
2. Launch the app and open `ControllerRemapDialog`.
3. Observe the controller dropdown — it is empty.
4. Disconnect and reconnect the controller while the app runs.
5. The controller now appears.

### Issue 2
1. Launch the app with a controller connected.
2. Open `ControllerRemapDialog` and save a profile (which captures the controller ID).
3. Disconnect the controller — no `SystemDeviceDisconnect` sound plays.
4. Reconnect the controller — no `SystemDeviceConnect` sound plays.

---

## Environment

- OS: Windows 11 23H2
- Build: debug
- Controller: Any gamepad (e.g., Xbox Wireless Controller)

---

## Analysis

### Root Causes

**Issue 1 — Event timing race at startup:** The initial scan populates `known_controllers` with all pre-connected controllers. The main loop reads the same data into `current`, so `current == known_controllers` and `CONTROLLER_LIST_CHANGED` never fires. Even when emitted explicitly during `.setup()`, the frontend's `listen()` handler hasn't mounted yet — one-shot events are lost.

**Issue 2 — Wrong sound alias:** The code passed `"SystemDeviceConnect"` / `"SystemDeviceDisconnect"` to `PlaySoundW` with `SND_ALIAS`, but the correct Windows registry alias names are `"DeviceConnect"` / `"DeviceDisconnect"` (no `System` prefix). Non-existent aliases cause `PlaySoundW` to fall back to the default beep.

**Issue 3 — Wrong controller ID format:** `profile.controller_id` stored the gilrs GamepadId (`"GamepadId(0)"`) instead of the display name (`"Xbox Wireless Controller"`). The `is_configured` function compared `gamepad.name()` against this value — never matched.

### Fix Applied

Eight changes across five files:

#### Backend

| # | File | Change |
|---|------|--------|
| 1 | `state.rs` | Added `configured_controller_names: Arc<RwLock<HashSet<String>>>` — tracks display names of controllers with saved profiles |
| 2 | `input_service.rs` | Kept initial scan, **emit `CONTROLLER_LIST_CHANGED` immediately** after scan (before main loop), plus `first_iteration` flag to suppress startup sounds |
| 3 | `input_service.rs` | Refactored `is_configured` to check membership in `configured_controller_names` by `gamepad.name()` instead of comparing against single active profile |
| 4 | `input_service.rs` | Fixed sound aliases: `"SystemDeviceConnect"` → `"DeviceConnect"`, `"SystemDeviceDisconnect"` → `"DeviceDisconnect"` |
| 5 | `input_service.rs` | Added `PlaySoundW` return value logging (`tracing::warn!` on failure) |
| 6 | `controller_commands.rs` | `save_controller_profile` now inserts `profile.controller_id` into `configured_controller_names` |
| 7 | `controller_commands.rs` | New `open_profiles_folder` command (opens profiles dir in file explorer) |

#### Frontend

| # | File | Change |
|---|------|--------|
| 8 | `use-controller-poll.ts` | Added `useEffect` with `invoke("list_controllers").then(setControllers)` — seeds store on mount, bypassing event listener race |
| 9 | `controller-remap-dialog.tsx` | Changed `controllers[0].id` → `controllers[0].display_name` so saved profiles store the display name |
| 10 | `controller-remap-dialog.tsx` | Added folder icon button invoking `open_profiles_folder` |

#### Additional
| 11 | `lib.rs` | Registered `open_profiles_folder` command |
| 12 | `constants.ts` | Added `OPEN_PROFILES_FOLDER` constant |
