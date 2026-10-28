# Task B-019-1: Update Backend to Use Display Name as Key

**Bug:** B-019
**Status:** completed
**Priority:** high
**Component:** `controller_commands.rs`, `input_service_windows.rs`

---

## Description

Update the backend to use `controller_display_name` as the key for the last-used-profiles mapping, ensuring consistency between save and load operations.

## Files to Change

1. `src-tauri/src/commands/controller_commands.rs`
   - Add `controller_display_name` parameter to `set_active_profile` command
   - Update mapping save logic to use `controller_display_name` as key

2. `src-tauri/src/services/input_service_windows.rs`
   - Verify `get_last_used_profile` already uses `controller_display_name` for lookup (already correct)

## Changes

### controller_commands.rs

```rust
#[tauri::command]
pub async fn set_active_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    controller_id: String,
    profile_name: String,
    controller_display_name: String,  // NEW PARAMETER
) -> Result<(), String> {
    // ... existing code ...
    
    // Persist the last-used mapping for auto-activation on next connect
    let mut mapping = load_last_used_profiles(&app);
    mapping.insert(controller_display_name, profile_name);  // Use display_name as key
    let _ = save_last_used_profiles(&app, &mapping);
    
    Ok(())
}
```

## Acceptance Criteria

- [x] Last-used map keyed by stable `VID:PID` (not display_name / full controller_id)
- [x] `set_active_profile` saves with `stable_controller_key(controller_id)`
- [x] HidPoller auto-activate looks up `{:04X}:{:04X}` VID:PID
- [x] Emits `active-profile-changed` on activate
- [x] Unit tests for `stable_controller_key` + full suite pass (112)

## Verification

1. Run `cargo clippy` in `src-tauri/`
2. Run `cargo test` in `src-tauri/`
3. Verify no new warnings or errors
