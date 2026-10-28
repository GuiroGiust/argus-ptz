# Implementation Plan: Task B-001-1 — Fix controller detection at startup & connect/disconnect sounds

**Status:** Draft
**Bug:** B-001 — Controller not detected at app startup & no connect/disconnect sounds
**Estimated Effort:** S
**Skill:** Tauri Rust Architect

---

## 1. Objective

Apply all fixes identified in the Bug B-001 analysis so that:
- Controllers already connected at app startup are detected and broadcast via `CONTROLLER_LIST_CHANGED`
- Startup remains **silent** — no connect/disconnect sounds during the first poll iteration
- Connect/disconnect system sounds play whenever a **configured** controller (by display name, e.g. `"Xbox Wireless Controller"`) is plugged or unplugged **after** startup

---

## 2. Scope

### In Scope
- Remove the initial scan (lines 87-90) that pre-populates `known_controllers`/`known_names`
- Add `first_iteration` flag to suppress sounds during the first poll cycle
- Add `configured_controller_names: Arc<RwLock<HashSet<String>>>` to `AppState` (new shared state tracking which controller display names have saved profiles)
- Refactor `is_configured` to check membership against all configured controller names (not just the single active profile)
- Update `save_controller_profile` to push display names into the set
- Frontend: change `controller_id` to store the display name (`c.display_name`) instead of GamepadId (`c.id`)

### Out of Scope
- Deleting profiles / removing names from the set (can be added later when profile deletion is implemented)
- Any changes to axis mapping logic or other `controller_id` usages

---

## 3. Files to Modify

| File | Action | Description |
|------|--------|-------------|
| `src-tauri/src/state.rs` | **MODIFY** | Add `configured_controller_names: Arc<RwLock<HashSet<String>>>` field |
| `src-tauri/src/services/input_service.rs` | **MODIFY** | Remove initial scan, add `first_iteration` guard, refactor `is_configured` to take the names set |
| `src-tauri/src/commands/controller_commands.rs` | **MODIFY** | In `save_controller_profile`, push saved display name into the shared set |
| `src/components/controller/controller-remap-dialog.tsx` | **MODIFY** | Line 117: `controllers[0].id` → `controllers[0].display_name` |

---

## 4. Design Decisions

### 4.1 Immediate initial emission + first_iteration guard

**Problem with removing the initial scan:** Gilrs can fire a spurious `Disconnected` event for a pre-connected controller during the first `next_event()` drain. By the time we read `gilrs.gamepads()`, the controller is gone — so `current` is empty and `CONTROLLER_LIST_CHANGED` fires with an empty list.

**Solution:** Keep the initial scan but also **immediately emit** `CONTROLLER_LIST_CHANGED` right after it, before entering the event/drain loop. This guarantees the frontend receives the controller list regardless of what events gilrs fires during the first poll cycle.

Code:

```rust
// Snapshot immediately-connected controllers
let mut known_controllers: Vec<GamepadId> = Vec::new();
let mut known_names: std::collections::HashMap<String, String> =
    std::collections::HashMap::new();

let mut initial_list: Vec<ControllerInfo> = Vec::new();
for (id, gamepad) in gilrs.gamepads() {
    let id_str = format!("{:?}", id);
    let name = gamepad.name().to_string();
    known_controllers.push(id);
    known_names.insert(id_str.clone(), name.clone());
    initial_list.push(ControllerInfo {
        display_name: name,
        id: id_str,
        controller_type: "Gamepad".to_string(),
    });
}
*controllers.lock().unwrap() = initial_list.clone();
let _ = app_handle.emit(events::CONTROLLER_LIST_CHANGED, initial_list);

let mut first_iteration = true;   // sounds suppressed until second cycle
```

Then guard each `play_system_sound` call:

```rust
if !first_iteration && is_configured(name, names) {
    play_system_sound("SystemDeviceDisconnect");
}
```

After the `known_names = current_names;` swap, set `first_iteration = false`.

**Behavior:**
- **Before main loop**: Initial list emitted → frontend populates dropdown immediately.
- **First iteration**: If gilrs fires a spurious Disconnected, the diff detects it and fires `CONTROLLER_LIST_CHANGED` (possibly empty). But `first_iteration` is `true` → no sounds play. The `known_controllers`/`known_names` are updated to reflect the new reality.
- **Subsequent iterations (if controller reconnects)**: Normal diff detects the reconnect, fires events, and sounds play normally.

### 4.2 Matching by display name against all configured profiles

Instead of comparing `profile.controller_id == name` against a single `active_profile`, we now:
1. Maintain a **set of display names** that have at least one saved profile in `configured_controller_names`
2. Check `gamepad.name()` against this set

This requires a new field in `AppState`:

```rust
// state.rs
pub configured_controller_names: Arc<RwLock<HashSet<String>>>,
```

The `is_configured` function changes from:

```rust
fn is_configured(name: &str, active_profile: &RwLock<Option<ControllerProfile>>) -> bool {
    active_profile.read().ok()
        .and_then(|guard| guard.as_ref().map(|profile| profile.controller_id == name))
        .unwrap_or(false)
}
```

To:

```rust
fn is_configured(name: &str, configured_names: &HashSet<String>) -> bool {
    configured_names.contains(name)
}
```

**Why display name and not GamepadId?**
- `gamepad.name()` returns a stable model string (e.g. `"Xbox Wireless Controller"`)
- GamepadId (`"GamepadId(0)"`) is a runtime slot index — unstable across app restarts
- Display name matching means any controller of the same model (e.g. any Xbox Wireless Controller on any USB/BT port) triggers the sound

**Populating the set:**
- On profile save: after writing the JSON file, read back the `controller_id` field and insert it into `configured_controller_names`
- Future: add a startup scan of all profile files to initialize the set (medium priority, can be separate task)

### 4.3 Frontend: store display name

Currently in `controller-remap-dialog.tsx` line 117:

```ts
updateProfile({ controllerId: controllers[0].id });
```

Here `controllers[0].id` is the gilrs GamepadId format (`"GamepadId(0)"`). Change to:

```ts
updateProfile({ controllerId: controllers[0].display_name });
```

This ensures `profile.controller_id` is saved as e.g. `"Xbox Wireless Controller"` rather than `"GamepadId(0)"`, which is what `gamepad.name()` returns and what `is_configured` will compare against.

---

## 5. Step-by-Step Implementation

### Step 1: Emit initial controller list before main loop
- `input_service.rs`: Keep the initial scan, build `ControllerInfo` list from it, emit `CONTROLLER_LIST_CHANGED` immediately, update `*controllers`
- Add `let mut first_iteration = true;` after the emit
- Guard both `play_system_sound` calls with `if !first_iteration { ... }`
- Add `first_iteration = false;` after `known_names = current_names;`

### Step 2: Add new shared state
- `state.rs`: Add `configured_controller_names: Arc<RwLock<HashSet<String>>>` to `AppState`
- Initialize as `Arc::new(RwLock::new(HashSet::new()))`
- Pass to `InputService::start()` as an additional parameter

### Step 3: Refactor `is_configured`
- `input_service.rs`: Change signature to `fn is_configured(name: &str, configured_names: &HashSet<String>) -> bool`
- Change body to `configured_names.contains(name)`

### Step 4: Wire the set through `save_controller_profile`
- `controller_commands.rs`: Accept `AppState` (or the set) in `save_controller_profile`, after saving:
  ```rust
  if let Ok(mut names) = state.configured_controller_names.write() {
      names.insert(profile.controller_id.clone());
  }
  ```

### Step 5: Fix frontend
- `controller-remap-dialog.tsx` line 117: `controllers[0].id` → `controllers[0].display_name`

### Step 6: Verify
- `cargo build` — 0 errors
- Manual: launch app with controller → dialog shows controller, **no sound on startup**
- Manual: disconnect configured controller → `SystemDeviceDisconnect` plays
- Manual: reconnect configured controller → `SystemDeviceConnect` plays
- Manual: disconnect unconfigured controller → no sound

---

## 6. Edge Cases & Risks

| Edge Case | Handling |
|-----------|----------|
| No controller connected at startup | `current` is empty, `known_controllers` is empty → no event emitted (same as before) |
| Multiple controllers at startup | All detected on first iteration, `CONTROLLER_LIST_CHANGED` fires once, no sounds |
| Profile has empty `controller_id` | `is_configured("Xbox Wireless Controller", ...)` → empty string not in set → `false` → no sound (correct) |
| Same display name has multiple profiles (e.g. two Xbox profiles) | `HashSet` deduplicates — sound plays once per connect, once per disconnect (correct) |
| Controller disconnected during first 20ms window | Handled by subsequent poll iterations (same as all other edge cases) |
| Display name contains special chars (e.g. `é`, `™`) | `gamepad.name()` returns them as-is; `HashSet` handles UTF-8 correctly |
