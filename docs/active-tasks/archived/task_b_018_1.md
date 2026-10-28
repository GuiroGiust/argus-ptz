# Task B-018-1 — Fix wizard "Edit in Byte Mapper" navigation + controller refresh

**Bug:** B-018
**Status:** completed
**Priority:** high

## Summary

Three-layer fix for post-wizard navigation + INV persisting + recalibrate button.

### Issues Fixed

1. **Wizard → Byte Mapper navigation**: `openByteMapper` flag was dropped; Rust `save_vendor_profile` never updated in-memory state; stale `useEffect` closed byte mapper.
2. **INV flag not persisted**: wizard review step hardcoded `inverted: false` in serialization.
3. **Recalibrate button**: idle calibration confirmation had no way to re-run calibration.

## Files Changed

### 2026-07-07 (First session)

| File | Action | Description |
|------|--------|-------------|
| `src-tauri/src/services/input_service.rs` | MODIFY | Added `vendor_profiles_dirty: Arc<AtomicBool>`, `set_vendor_profile_flag()` method, passed flag to `HidPoller.start()` |
| `src-tauri/src/services/input_service_windows.rs` | MODIFY | `HidPoller.start` accepts `vendor_profiles_dirty`, reloads profiles from disk before re-discovery when flag set |
| `src-tauri/src/commands/controller_commands.rs` | MODIFY | `save_vendor_profile` accepts `State<AppState>`, updates in-memory controllers + emits event after disk write |
| `src/components/controller/wizard-step-review.tsx` | MODIFY | `setControllers` after `list_controllers`; forward `openByteMapper` flag; patch `has_vendor_profile` |
| `src/components/controller/controller-remap-dialog.tsx` | MODIFY | Fixed inverted `useEffect` condition (was closing byte mapper when profile **existed**) |

### 2026-07-08 (Second session)

| File | Action | Description |
|------|--------|-------------|
| `src/components/controller/wizard-step-review.tsx` | MODIFY | Changed `inverted: false` → actual values (`ax.inverted`, `mappedDpad.inverted`, `btn.inverted`) in serialization |
| `src/components/controller/wizard-step-idle.tsx` | MODIFY | Added "Recalibrate" button next to "Next" on confirmation screen |

## Acceptance Criteria

- [x] Pressing "Edit in Byte Mapper" after wizard opens the HID Byte Mapping view with the same controller.
- [x] "Detected Capabilities" section shows `has_vendor_profile: true` after wizard saves.
- [x] "Save & Close" after wizard returns to Controller Remap (no behavior change for this path).
- [x] INV toggle from wizard is reflected in the Byte Mapper after "Edit in Byte Mapper".
- [x] Idle calibration confirmation has a "Recalibrate" button to re-run calibration.
- [x] `tsc --noEmit` passes with 0 errors.
- [x] `cargo clippy` passes with no new warnings.
