# Implementation Plan — Fix B-003: hidapi + Axis Catalog

**Bug:** Axis values not detected on Windows (B-003)
**Task:** task_b_003_2.md
**Status:** V3 deployed — axis catalog + trigger support

---

## 1. Objective

Replace the WGI-based `RawGamepadPoller` with a `HidPoller` that reads raw HID
reports via `hidapi`. This bypasses the broken WGI driver stack on this Windows
11 system where both `Gamepad` and `RawGameController` return zero for all axes.

Refactor to a **data-driven axis descriptor catalog** so that:
- Adding new controllers requires only a data entry (no new extract function)
- All 6 axes (left_x, left_y, right_x, right_y, lt, rt) are parsed from HID reports
- The active profile's pan_axis/tilt_axis/zoom_axis mapping is wired end-to-end
- Triggers (LT/RT) are exposed as mappable axes

## 2. Changes

| File | Action | Description |
|---|---|---|
| `src-tauri/Cargo.toml` | **MODIFY** | Add `hidapi = "2"`, remove unused windows features |
| `src-tauri/src/services/input_service_windows.rs` | **REWRITE** | HidPoller with axis descriptor catalog (no extract functions) |
| `src-tauri/src/services/input_service.rs` | **MODIFY** | Import HidPoller, update AxisUpdate with raw axis fields |
| `src-tauri/src/services/ptz_controller.rs` | **MODIFY** | derive_speed handles all axis names incl. left_stick, lt, rt |
| `src-tauri/src/models/camera.rs` | **MODIFY** | JoystickValues gets left_x, left_y, right_x, right_y, lt, rt |
| `src/lib/constants.ts` | **MODIFY** | TS JoystickValues interface matches Rust |
| `src/hooks/use-controller-poll.ts` | **MODIFY** | AxisPayload includes raw axis fields |
| `src/components/controller/controller-remap-dialog.tsx` | **MODIFY** | getAxisLiveValue shows unsaved mapping live preview |
| `docs/bugs/bug_B-003.md` | **UPDATE** | Document all phases |

## 3. Design

### 3.1 Axis Descriptor System

```rust
enum AxisEncoding { U8, U16Le, I16Le }
struct AxisDescriptor {
    name: &'static str,   // logical name: "left_x", "left_y", "right_x", "right_y", "lt", "rt"
    offset: usize,        // byte offset in HID input report
    encoding: AxisEncoding,
    center: f64,          // 128.0 for u8, 32768.0 for u16, 0.0 for i16
    range: f64,           // 128.0 for u8, 32768.0 for u16, 32768.0 for i16
}
```

Generic extraction: `extract_axis(buf, desc)` normalizes any descriptor to [-1, 1].
`extract_all_axes()` returns a HashMap<&str, f64> with all parsed axes.

### 3.2 Profile matching & Axis mapping

The HidPoller reads the active profile's pan_axis/tilt_axis/zoom_axis strings,
looks up the corresponding raw axis by name, and stores the result in
`JoystickValues.pan/tilt/zoom`. Raw Y-axes are pre-inverted (up = positive).
User preference inversion is applied separately in ptz_controller.

### 3.3 Data flow

```
HID report
  └─ extract_all_axes() → {left_x, left_y, right_x, right_y, lt, rt} (raw, [-1,1])
       └─ profile read → pan_axis="left_x", tilt_axis="left_y", zoom_axis="rt"
            └─ pan = raw_axes["left_x"]
            └─ tilt = raw_axes["left_y"]    (pre-inverted: up=positive)
            └─ zoom = raw_axes["rt"]        (right trigger)
                 └─ JoystickValues { pan, tilt, zoom, left_x, left_y, right_x, right_y, lt, rt }
                 └─ AxisUpdate event → frontend
                 └─ ptz_controller reads JoystickValues, applies deadzone/curve/invert
```

## 4. Profiles supported (with all 6 axes)

| VID | PID | Name | Report | Axis encoding | LT | RT |
|---|---|---|---|---|---|---|
| 0x054C | 0x05C4 | PS4 DS4 v1 | 64 | u8 @1,2,3,4 | u8 @5 | u8 @6 |
| 0x054C | 0x09CC | PS4 DS4 v2 | 64 | same | same | same |
| 0x045E | 0x028E | Xbox 360 wired | 20 | u16 @1,3,5,7 | u8 @9 | u8 @10 |
| 0x045E | 0x0719 | Xbox 360 wireless | 20 | same | same | same |
| 0x3537 | 0x1040 | Xbox 360 3rd-party | 20 | u16 @0,2,4,6 (no report ID) | u8 @8 | u8 @9 |
| 0x045E | 0x02D1 | Xbox One wired | 14 | i16 @1,3,5,11 | u8 @9 | u8 @10 |
| 0x045E | 0x02DD | Xbox One wireless | 14 | same | same | same |
| 0x045E | 0x0B12 | Xbox Series X|S | 14 | same | same | same |
| 0x046D | 0xC21F | Logitech F310 | 8 | u8 @1,2,3,4 | u8 @5 | u8 @6 |
| 0x046D | 0xC21E | Logitech F710 | 8 | same | same | same |
