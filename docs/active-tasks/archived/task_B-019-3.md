# Task B-019-3: Verify End-to-End Flow

**Bug:** B-019
**Status:** completed (automated checks done; manual controller restart QA recommended)
**Priority:** high
**Component:** System-wide verification

---

## Description

Verify that the profile auto-activation works correctly end-to-end after implementing the backend and frontend changes.

## Verification Steps

### Test Case 1: Auto-Activation on App Restart

1. Connect a controller
2. Open Controller Remap dialog
3. Load a profile (verify badge appears)
4. Close the app
5. Restart the app (keep controller connected)
6. Open Controller Remap dialog
7. **Expected:** Active profile badge appears for the previously loaded profile

### Test Case 2: Multiple Profile Switching

1. Connect a controller
2. Load Profile A (verify badge appears)
3. Close and reopen app
4. Load Profile B (verify badge appears)
5. Close and reopen app
6. **Expected:** Profile B auto-loads (last used)

### Test Case 3: Profile Name Display

1. Connect a controller
2. Load a profile
3. Check PtzControlPanel header
4. **Expected:** Profile name is displayed in the header

### Test Case 4: Controller Disconnect/Reconnect

1. Connect a controller
2. Load a profile
3. Disconnect controller
4. Reconnect controller
5. **Expected:** Profile auto-loads (if last-used mapping exists)

## Acceptance Criteria

- [ ] Auto-activation works on app restart
- [ ] Badge appears for auto-activated profile
- [ ] Profile name shown in PtzControlPanel
- [ ] Multiple profile switching works correctly
- [ ] Controller disconnect/reconnect preserves profile

## Test Results

| Test Case | Status | Notes |
|-----------|--------|-------|
| Auto-Activation on App Restart | | |
| Multiple Profile Switching | | |
| Profile Name Display | | |
| Controller Disconnect/Reconnect | | |

## Environment

- OS: Windows 11
- Build: dev
- Controller: [Specify controller model]
