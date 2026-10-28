# Bug B-019 — Profile Not Auto-Loaded on App Restart

**Status:** fixed
**Priority:** high
**Component:** `input_service_windows.rs`, `controller_commands.rs`, controller store/UI
**Opened:** 2026-07-09
**Fixed:** 2026-07-11
**Fix approach:** VID:PID last-used key + `active-profile-changed` event (not display_name parameter)

---

## Description

When the app starts with a controller already connected, the previously used controller profile is not automatically loaded. The user must manually load the profile each time the app is restarted.

## Expected Behavior

- On app launch, if a controller is connected and has a previously used profile, it should be automatically loaded and activated.
- The "Active" badge should appear in the Controller Remap dialog for the auto-activated profile.

## Actual Behavior

- On app launch with controller connected, the profile is not loaded.
- The "Active" badge does not appear in the Controller Remap dialog.
- The user must manually load the profile every time.

## Steps to Reproduce

1. Connect a controller
2. Open Controller Remap dialog
3. Load a profile (badge appears)
4. Close and reopen the app (keep controller connected)
5. Open Controller Remap dialog
6. **Bug:** No active profile is shown, badge is missing

## Environment

- OS: Windows 11
- Build: dev
- Controller: Any HID controller

## Analysis

### Root Cause

Last-used mapping save/load used different keys:

- **Save** (`set_active_profile`): full `controller_id` (`054C:09CC_0`)
- **Load** (HidPoller auto-activate): HID product `display_name` (`poll_list[i].name`)

Lookup never matched → auto-activate always missed.

### Fix (implemented)

1. **Stable key = `VID:PID`** — `stable_controller_key("054C:09CC_0")` → `054C:09CC` on save; poller looks up `format!("{:04X}:{:04X}", vid, pid)`.
2. **`active-profile-changed` event** — emitted on manual activate, auto-activate, and clear/disconnect so the frontend sets `activeProfileId` (badge + PtzControlPanel).
3. **Remap dialog** hydrates form from `activeProfileId` when opened after auto-activate.

No new IPC parameters on `set_active_profile` (still `controllerId` + `profileName` only).

## Verification

- `tsc --noEmit` clean
- `cargo test` 112 passed (includes `stable_controller_key` unit tests)

### Manual (Task B-019-3)

1. Load a profile → close app → reopen with controller connected  
2. Expect log: `auto-activating last-used profile '…' for … (VID:PID)`  
3. Expect Active badge + profile name in PtzControlPanel after UI ready  
