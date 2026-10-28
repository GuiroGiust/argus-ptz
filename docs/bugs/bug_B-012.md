# Bug B-012 — Debug log slice panic on controllers with small HID reports

**Status:** fixed
**Priority:** critical
**Component:** `input_service_windows.rs`
**Opened:** 2026-06-21

---

## Description

`buf[1..17]` in the debug tracing section hardcodes a 16-byte range, panicking when a controller's HID input report is smaller than 17 bytes. The Xbox 360 3rd-party controller (3537:1040) sends 15-byte reports, triggering:

```
thread '<unnamed>' panicked at src\services\input_service_windows.rs:354:57:
range end index 17 out of range for slice of length 15
```

## Expected Behavior

Controllers with HID reports smaller than 17 bytes should be polled without panicking. Debug log should gracefully handle whatever report size the device sends.

## Actual Behavior

The poll thread panics at poll cycle #5 (first iteration that enters the verbose debug path). The thread terminates, no more controller events are emitted, and the HID Byte Mapping UI shows "Waiting for HID report data..." with no live data.

## Steps to Reproduce

1. Connect an Xbox 360 controller (VID:PID 3537:1040 or any controller with < 17-byte HID input report).
2. Launch Argus PTZ.
3. Open Controller Remap → HID Byte Mapping.
4. Observe the poll thread crash and the Byte Mapper grid remain empty.

## Environment

- OS: Windows 11
- Build: dev
- Controller: Xbox 360 3rd-party (3537:1040)

## Analysis

**Root cause:** `input_service_windows.rs:354` unconditionally slices `buf[1..17]` for a debug U16LE dump. When `buf.len()` < 17, this panics. The buffer length derives from `InputReportByteLength` in the HID report descriptor (15 bytes for this controller).

**User-facing symptoms:**
1. HID Byte Mapping shows "Waiting for HID report data..." — poll thread is dead, no `controller-raw-report` events arrive.
2. Switching to this controller in the remap dialog still shows it in the list (cached from discovery), but the Byte Mapper never receives live data.

**Fix:** Cap the slice range to `buf.len()`:
```rust
let end = buf.len().min(17);
let w: Vec<String> = buf[1..end].chunks(2).map(|c| {
```
