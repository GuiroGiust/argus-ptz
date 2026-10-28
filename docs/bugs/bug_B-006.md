# Bug B-006 — ~6 second lag in HID Byte Mapping dialog (controller input to raw byte display)

**Status:** fixed
**Priority:** critical
**Component:** input_service_windows.rs, hid_report_parser.rs, input_service.rs
**Opened:** 2026-06-14
**Closed:** 2026-06-14
**Fix Task:** `docs/active-tasks/task_b_006_1.md`

---

## Description

When opening the HID Byte Mapping dialog (or when the app first starts with a controller connected), there is an approximately 6-second delay before raw bytes appear and joystick movements are reflected. The dialog shows "Waiting for HID report data..." for the duration. This makes the controller feel unresponsive and severely impacts the UX of the byte mapping workflow.

---

## Expected Behavior

Raw byte data should appear in the HID Byte Mapping dialog within ~100ms of opening it or connecting a controller. Joystick movements should be reflected in near-real-time (<50ms latency). The CONTROLLER_LIST_CHANGED and CONTROLLER_RAW_REPORT events should fire promptly after the HidPoller thread starts.

---

## Actual Behavior

The HidPoller thread blocks for approximately 5-6 seconds during initialization. During this time:
- No CONTROLLER_LIST_CHANGED event is emitted
- No CONTROLLER_RAW_REPORT event is emitted
- The HID Byte Mapping dialog shows "Waiting for HID report data..."
- Joystick input does nothing
- After ~6 seconds, events start flowing normally

---

## Steps to Reproduce

1. Open the app with a controller connected (PS4 DS4 or Xbox controller over USB/BT)
2. Open the Controller Remap dialog
3. Observe that the controller appears in the dropdown (may have a similar delay)
4. Note the 5-6 second wait before joystick movements appear in the HID Byte Mapper

---

## Environment

- OS: Windows 11 23H2
- Build: debug
- Controller: PS4 DualShock 4 v2 (054C:09CC) or similar HID gamepad

---

## Analysis

Three root causes were identified, each compounding the others:

### Root Cause 1: HidApi::new() blocks for 2-5s on Windows

**File:** `input_service_windows.rs:141`

`HidApi::new()` calls SetupDiGetClassDevs to enumerate ALL HID class devices. When Bluetooth is active, the Bluetooth HID driver must query each paired device. A non-responsive or slow Bluetooth device causes this call to block for 2-5 seconds.

This is called inside the `outer` loop of the HidPoller thread (line 141), which runs at startup AND whenever all controllers disconnect. There is no caching or reuse of the HidApi instance.

### Root Cause 2: HidD_GetInputReport blocks every 10ms poll cycle

**File:** `input_service_windows.rs:281-291`, `hid_report_parser.rs:170-182`

For devices with report IDs (e.g., PS4 DS4 with rid=0x11), `read_report()` calls `HidD_GetInputReport` — a synchronous blocking Windows API. On Bluetooth controllers, this can take 100-500ms PER CALL. Since this runs in the 10ms poll loop, the loop stalls. After several stalls, cumulative backpressure produces the 6-second window.

The fallback path (`read_timeout` with 1ms timeout) works fine on its own and should be used for all polls instead.

### Root Cause 3: Double-opening the HID device causes driver contention

**File:** `hid_report_parser.rs:258` (CreateFileW) + `input_service_windows.rs:194` (api.open_path)

`discover_profile()` opens the device via CreateFileW (stored in `RuntimeHandle.device_handle`). Then the poll loop opens the SAME device again via `hidapi::open_path()` (another CreateFileW). Two concurrent handles to the same HID device cause Windows HID driver contention on HidD_* calls.

### Root Cause 4 (Secondary): Discovery blocks event emission

The entire device discovery flow runs inline in the HidPoller thread before any events are emitted. The sequence is:
1. Seed vendor profiles (file I/O)
2. HidApi::new() (blocks 2-5s)
3. Iterate api.device_list() and log all devices
4. For each gamepad: discover_profile() — CreateFileW, GetPreparsedData, GetCaps, GetValueCaps
5. api.open_path() — second CreateFileW
6. Send output report (DS4 init)
7. Write discovery dump to disk
8. Finally emit events

Events only fire after steps 1-7 are complete.

---

## Fix Plan

Three targeted changes:

### Fix 1: Cache HidApi instance

Move `HidApi::new()` outside the `outer` loop. Create it once before entering the loop. If a disconnection/reconnection cycle is needed, call `api.refresh_devices()` instead of re-allocating the entire HidApi.

### Fix 2: Remove HidD_GetInputReport from hot poll path

Delete the `read_report()` call in the poll loop. Always use `read_timeout` (hidapi's interrupt read). The HID interrupt pipe naturally delivers reports with the correct report ID as the first byte.

Keep `read_report()` available for one-shot initialization reads (e.g., after discovery), but not in the per-cycle poll path.

### Fix 3: Reuse the CreateFileW handle

In `input_service_windows.rs`, instead of calling `api.open_path()` (which creates a SECOND CreateFileW handle), create a `HidDevice` wrapper that wraps the existing `device_handle` from `RuntimeHandle`. This eliminates double-handle contention.
