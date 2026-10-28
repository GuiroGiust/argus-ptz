# Task B-001-1 — Fix controller detection at startup & connect/disconnect sounds

**Status:** Completed
**Bug:** B-001 — Controller not detected at app startup & no connect/disconnect sounds
**Plan:** `task_b_001_1_implementation_plan.md`

---

## Checklist

### Core: Silent startup + display-name matching

- [x] **Step 1 — Keep initial scan, emit list before main loop** — Snapshot `gilrs.gamepads()` into `known_controllers`/`known_names`, build `ControllerInfo` list, emit `CONTROLLER_LIST_CHANGED` immediately, then enter the main loop. This avoids the race where gilrs fires a spurious `Disconnected` event during the first event drain.
- [x] **Step 2 — Add `first_iteration` flag** — Guard sound playback with `if !first_iteration { ... }` to keep startup silent
- [x] **Step 3 — New shared state** — Add `configured_controller_names: Arc<RwLock<HashSet<String>>>` to `AppState` in `state.rs`
- [x] **Step 4 — Populate on save** — In `save_controller_profile`, after writing the profile, insert `profile.controller_id` (display name) into `configured_controller_names`
- [x] **Step 5 — Refactor `is_configured`** — Change signature to accept `&HashSet<String>` and check membership (instead of comparing against single `active_profile`)
- [x] **Step 6 — Frontend: store display name** — In `controller-remap-dialog.tsx` line 117, change `controllers[0].id` → `controllers[0].display_name` so `controller_id` saves the display name

---

## Verification Results

| Check | Status |
|-------|--------|
| `cargo build` | ✅ Passed |
| Manual: startup with controller → dialog shows it, no startup sound | ✅ Passed |
| Manual: disconnect configured controller → DeviceConnect sound | ✅ Passed |
| Manual: reconnect configured controller → DeviceDisconnect sound | ✅ Passed |
| Manual: disconnect unconfigured controller → no sound | ✅ Passed |
| Folder icon button opens profiles directory | ✅ Passed |

---

## Notes

- **3 files** to modify: `input_service.rs`, `state.rs`, `controller_commands.rs`
- **1 frontend file**: `controller-remap-dialog.tsx`
- The `configured_controller_names` set holds `gamepad.name()` display names (e.g. `"Xbox Wireless Controller"`) — not gilrs GamepadIds
- Matching by display name means: if you save a profile for an "Xbox Wireless Controller", any Xbox Wireless Controller (regardless of USB port / bluetooth slot) will trigger the connect/disconnect sound
