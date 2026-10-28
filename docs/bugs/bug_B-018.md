# Bug B-018 — Wizard "Edit in Byte Mapper" navigates to blank remap instead of Byte Mapper

**Status:** resolved
**Priority:** high
**Component:** `controller-setup-wizard.tsx` + `wizard-step-review.tsx` + `controller-remap-dialog.tsx` + `controller_commands.rs` + `input_service.rs` + `input_service_windows.rs`
**Opened:** 2026-07-07
**Resolved:** 2026-07-08

## Description

After completing the Quick Setup wizard and pressing "Edit in Byte Mapper", the app returns to the Controller Remap screen (with default/empty profile) instead of opening the HID Byte Mapping view with the saved vendor profile loaded.

## Current Behavior (Before Fix)

1. User completes all wizard steps and reaches the Review & Save screen.
2. User presses "Edit in Byte Mapper".
3. Wizard saves the vendor profile successfully (`save_vendor_profile`).
4. App navigates back to the Controller Remap screen with a blank default profile.
5. The "Detected Capabilities" section still shows the old data (`has_vendor_profile` remains `false`).

## Expected Behavior

1. User presses "Edit in Byte Mapper".
2. Wizard saves the vendor profile.
3. App opens the HID Byte Mapping view with the saved profile and the same controller selected.
4. Controller list in the store is refreshed so `has_vendor_profile` reflects the new state.

## Steps to Reproduce (Original)

1. Open Controller Remap for a controller without a vendor profile.
2. Click "Quick Setup".
3. Complete all wizard steps (calibration → axes → dpad → buttons).
4. On the Review screen, click "Edit in Byte Mapper".
5. Observe: returns to Controller Remap with empty profile, not the Byte Mapper.

## Root Cause (Complete)

Three distinct issues were found:

### Issue 1 — Rust `save_vendor_profile` never updates in-memory state

In `controller_commands.rs`, `save_vendor_profile` only wrote the profile JSON to disk. The `HidPoller` thread in `input_service_windows.rs` loads `vendor_profiles` into a local `HashMap` once at thread start via `seed_vendor_profiles()`. Since `save_vendor_profile` had no access to this in-memory map, `list_controllers` always returned `has_vendor_profile: false` for the just-saved controller.

The `HidPoller` thread also rebuilt the controller list on every re-discovery cycle using the stale local map, meaning even a transient fix would be overwritten on the next poll cycle.

### Issue 2 — Stale `useEffect` in `controller-remap-dialog.tsx`

A `useEffect` at line 144 had an inverted condition:
```typescript
if (selCtrl && selCtrl.has_vendor_profile && showByteMapper) {
    setShowByteMapper(false);
    setByteMapperControllerId(null);
}
```
The comment said "no vendor profile" but the condition checked `selCtrl.has_vendor_profile` (profile **exists**). Previously this never fired because `has_vendor_profile` was always `false` (Issue 1). Once Issue 1 was fixed, this effect immediately closed the byte mapper right after the wizard opened it.

### Issue 3 — Frontend store not refreshed after wizard save

The `handleSave` function in `wizard-step-review.tsx` called `invoke("list_controllers")` but discarded the return value, so the `useControllerStore` was never updated.

## Root Cause (Subsequent Session — 2026-07-08)

### Issue 4 — INV flag hardcoded to `false` in wizard review serialization

In `wizard-step-review.tsx`, the axis/dpad/button serialization loops hardcoded `inverted: false` instead of using the actual value from the wizard mappings (`ax.inverted`, `mappedDpad.inverted`, `btn.inverted`). This meant any INV toggle applied during the Quick Setup was silently dropped when saving the `VendorProfile`.

## Changes Made

### 2026-07-07 Fixes

**Rust side (`src-tauri/`):**
- `input_service.rs`: Added `vendor_profiles_dirty: Arc<AtomicBool>` field + public `set_vendor_profile_flag(&self, vid_pid, exists)` method to update `has_vendor_profile` on a specific controller.
- `input_service_windows.rs`: `HidPoller.start` now accepts `vendor_profiles_dirty` parameter and checks it before each re-discovery cycle, reloading `vendor_profiles` from disk when dirty.
- `controller_commands.rs`: `save_vendor_profile` now accepts `state: tauri::State<'_, AppState>`, calls `set_vendor_profile_flag`, sets the dirty flag, and emits `controller-list-changed` event after saving to disk.

**Frontend side (`src/`):**
- `wizard-step-review.tsx`: Added `setControllers` after `list_controllers` call, with a defensive patch to force `has_vendor_profile: true` on the saved controller.
- `controller-remap-dialog.tsx`: Fixed the inverted `useEffect` condition — now checks `!selCtrl` (controller disconnected) instead of `selCtrl.has_vendor_profile`.

### 2026-07-08 Fixes

- `wizard-step-review.tsx` lines 51, 62, 74: Changed `inverted: false` → `ax.inverted`, `mappedDpad.inverted`, `btn.inverted`.
- `wizard-step-idle.tsx`: Added "Recalibrate" button to the confirmation screen alongside "Next".
