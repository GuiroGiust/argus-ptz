# Task B-006-1 — Fix ~6 second lag in controller input pipeline

**Bug:** B-006
**Status:** pending
**Created:** 2026-06-14

---

## Objective

Eliminate the ~6 second delay between HidPoller thread start and the first controller events reaching the frontend HID Byte Mapping dialog.

---

## Acceptance Criteria

- [ ] Controller raw bytes appear in the HID Byte Mapping dialog within <200ms of opening it
- [ ] CONTROLLER_LIST_CHANGED event fires within <200ms of HidPoller thread start
- [ ] CONTROLLER_RAW_REPORT events fire at a consistent ~100Hz (10ms interval)
- [ ] No double-handle contention on HID devices
- [ ] All existing transport tests pass

---

## Implementation Steps

### Step 1: Cache HidApi instance

**File:** `src-tauri/src/services/input_service_windows.rs`

**Changes:**
- Move `HidApi::new()` out of the `outer` loop into the thread entry point (before the loop)
- On disconnect/reconnect cycles, call `api.refresh_devices()` instead of recreating HidApi
- Pass `&api` into the discovery block instead of re-creating it

**Rationale:** `HidApi::new()` on Windows enumerates all HID devices via SetupAPI, which can block for 2-5s when Bluetooth HID devices are present.

### Step 2: Remove HidD_GetInputReport from hot poll path

**File:** `src-tauri/src/services/input_service_windows.rs` (lines 279-313)
**File:** `src-tauri/src/services/hid_report_parser.rs` (keep `read_report` for one-shot use)

**Changes:**
- Simplify the poll loop read to always use `entry.device.read_timeout(&mut buf, 1)` 
- Remove the `if rid > 0 && read_report(...)` branch from the poll loop
- Keep `RuntimeHandle::read_report()` for one-shot initialization reads only (e.g., post-discovery sync)

**Rationale:** `HidD_GetInputReport` is a synchronous blocking call through the HID driver stack. On Bluetooth devices this can take 100-500ms, stalling the 10ms poll loop.

### Step 3: Reuse CreateFileW handle (or eliminate double-open)

**File:** `src-tauri/src/services/input_service_windows.rs` (line 194)

**Changes:**
- Instead of `api.open_path()`, create a synthetic `HidDevice` wrapper that wraps the existing `device_handle` from `RuntimeHandle`
- OR: refactor the poll loop to use `RuntimeHandle` for reads directly, removing the need for hidapi's open entirely

**Rationale:** Two `CreateFileW` handles to the same HID device cause Windows HID driver contention, adding latency to HidD_* calls.

---

## Files to Change

| File | Change |
|------|--------|
| `src-tauri/src/services/input_service_windows.rs` | Cache HidApi; remove HidD_GetInputReport from poll; eliminate double-open |
| `src-tauri/src/services/hid_report_parser.rs` | Keep `read_report()` for one-shot use (no changes needed if polls stop calling it) |

## Dependencies

None. These are isolated changes to the Windows HID poll loop.

## Verification

1. Build and run in debug mode
2. Connect a PS4 DS4 controller (or any HID gamepad)
3. Open the Controller Remap dialog and verify raw bytes appear immediately
4. Check trace logs for poll timing consistency
