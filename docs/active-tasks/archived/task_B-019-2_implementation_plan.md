# Implementation Plan: Task B-019-2

## Goal

Update the frontend to pass `controller_display_name` when calling the `set_active_profile` command, ensuring the correct key is used for the last-used-profiles mapping.

## Current State

- Frontend calls `set_active_profile` with `controllerId` and `profileName`
- Backend saves mapping using `controllerId` as key (which is wrong)
- Frontend needs to pass `controllerDisplayName` instead

## Target State

- Frontend passes `controllerDisplayName` to backend
- Backend saves mapping using `controllerDisplayName` as key
- Auto-activation works correctly on app restart

## Implementation Steps

### Step 1: Update Store Action Signature

**File:** `src/stores/controller-store.ts`

Update `setActiveProfile` action to accept `controllerDisplayName` parameter:

```typescript
setActiveProfile: async (controllerId, profileName, controllerDisplayName) => {
  await invoke("set_active_profile", { 
    controllerId, 
    profileName,
    controllerDisplayName  // ADD THIS
  });
  set((state) => {
    state.activeProfileId = profileName;
  });
},
```

Also update the interface:

```typescript
interface ControllerActions {
  // ... other actions ...
  setActiveProfile: (controllerId: string, profileName: string, controllerDisplayName: string) => Promise<void>;
  // ... other actions ...
}
```

### Step 2: Update Dialog Call

**File:** `src/components/controller/controller-remap-dialog.tsx`

Update `handleLoad` function to pass `display_name`:

```typescript
// In handleLoad function
await setActiveProfile(cp.controller_id, cp.name, cp.display_name);
```

### Step 3: Verify TypeScript Compilation

Run TypeScript compiler to check for errors:

```bash
tsc --noEmit
```

## Testing

### Unit Tests

1. Verify TypeScript compilation passes:
   ```bash
   tsc --noEmit
   ```

### Integration Tests

1. Open Controller Remap dialog
2. Load a profile
3. Verify badge appears
4. Close and reopen dialog
5. Verify badge still appears (in-memory state)

## Dependencies

- Task B-019-1 (backend update) must be completed first

## Risks

- Need to ensure `display_name` is available in the profile object
- May need to update other places where `setActiveProfile` is called

## Rollback

If issues arise, revert changes to store action and dialog call.
