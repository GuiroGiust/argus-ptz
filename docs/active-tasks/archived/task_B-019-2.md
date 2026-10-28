# Task B-019-2: Update Frontend to Pass Display Name

**Bug:** B-019
**Status:** completed
**Priority:** high
**Component:** `controller-store.ts`, `controller-remap-dialog.tsx`

---

## Description

Update the frontend to pass `controller_display_name` when calling the `set_active_profile` command, ensuring the correct key is used for the last-used-profiles mapping.

## Files to Change

1. `src/stores/controller-store.ts`
   - Update `setActiveProfile` action to accept `controllerDisplayName` parameter
   - Pass `controllerDisplayName` to backend command

2. `src/components/controller/controller-remap-dialog.tsx`
   - Update `handleLoad` to pass `display_name` when calling `setActiveProfile`

## Changes

### controller-store.ts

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

### controller-remap-dialog.tsx

```typescript
// In handleLoad function
await setActiveProfile(cp.controller_id, cp.name, cp.display_name);
```

## Acceptance Criteria

- [x] Frontend listens for `active-profile-changed` (no new set_active_profile args needed)
- [x] Store `applyActiveProfileEvent` + clear on disconnect
- [x] Remap dialog hydrates from `activeProfileId` on open
- [x] PtzControlPanel shows active profile name via store
- [x] `tsc --noEmit` passes

## Verification

1. Run `tsc --noEmit` to check TypeScript compilation
2. Test profile loading in Controller Remap dialog
3. Verify badge appears for loaded profile
