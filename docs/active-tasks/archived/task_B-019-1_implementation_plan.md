# Implementation Plan: Task B-019-1

## Goal

Update the backend `set_active_profile` command to use `controller_display_name` as the key for the last-used-profiles mapping, ensuring consistency with the `get_last_used_profile` function.

## Current State

- `set_active_profile` saves mapping using `controller_id` as key
- `get_last_used_profile` loads mapping using `controller_display_name` as key
- Key mismatch causes auto-activation to fail

## Target State

- Both save and load use `controller_display_name` as key
- Auto-activation works correctly on app restart

## Implementation Steps

### Step 1: Update Command Signature

**File:** `src-tauri/src/commands/controller_commands.rs`

Add `controller_display_name` parameter to `set_active_profile`:

```rust
#[tauri::command]
pub async fn set_active_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    controller_id: String,
    profile_name: String,
    controller_display_name: String,  // ADD THIS
) -> Result<(), String> {
```

### Step 2: Update Mapping Save Logic

**File:** `src-tauri/src/commands/controller_commands.rs`

Change line 267 from:

```rust
mapping.insert(controller_id, profile_name);
```

To:

```rust
mapping.insert(controller_display_name, profile_name);
```

### Step 3: Verify Lookup Logic

**File:** `src-tauri/src/services/input_service_windows.rs`

Verify `get_last_used_profile` already uses `controller_display_name` for lookup:

```rust
pub fn get_last_used_profile(app_handle: &AppHandle, controller_display_name: &str) -> Option<String> {
    let mapping = load_last_used_profiles(app_handle);
    mapping.get(controller_display_name).cloned()
}
```

This is already correct - no changes needed.

## Testing

### Unit Tests

1. Run existing tests to ensure no regressions:
   ```bash
   cargo test
   ```

2. Verify no new warnings:
   ```bash
   cargo clippy
   ```

### Integration Tests

1. Start app with controller connected
2. Load a profile
3. Close and reopen app
4. Verify profile auto-loads

## Dependencies

- None

## Risks

- Frontend must be updated to pass `controller_display_name` parameter
- Existing profiles saved with `controller_id` as key will need to be re-saved

## Rollback

If issues arise, revert changes to `set_active_profile` command signature and mapping save logic.
