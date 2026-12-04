# Bug B-003 — PS4 / Xbox 360 controller axis values not detected on Windows

**Status:** resolved
**Priority:** critical
**Component:** input_service (Rust)
**Opened:** 2026-06-12
**Resolved:** 2026-07-11 — The vendor profile solution (HID report descriptor discovery + ControllerByteMapper wizard) provides universal controller support. Any controller can now be mapped via the Quick Setup wizard (auto-detection) or the Byte Mapper (manual assignment), replacing the need for hardcoded per-controller profiles. The root cause — WGI returning zero axis values — is fully bypassed via hidapi + HID descriptor parsing.

---

## Description

Both PS4 DualShock 4 and Xbox 360 controllers connected via USB are detected by
the app (appear in the controller list), but `axisValues.pan` / `.tilt` / `.zoom`
always read `0.0`. Joystick movements produce no values.

## Expected Behavior

Moving the left stick should produce non-zero `pan` / `tilt` values that update
the `JoystickPreview` dot position in real time.

## Actual Behavior

All axis values remain `0.0`. Both `gilrs` (WGI Gamepad) and
`RawGameController::GetCurrentReading()` return zero for all axes.

## Steps to Reproduce

1. Connect a PS4 or Xbox 360 controller to Windows via USB
2. Run `npm run tauri-dev`
3. Open the Controller page → "Configure Controller"
4. Move the left stick
5. Observe the JoystickPreview dot stays centered; console logs show `pan: 0, tilt: 0`

## Environment

- OS: Windows 11
- Build: debug/dev
- Controller: PS4 (DualShock 4) via USB, Xbox 360 via USB

## Analysis

Traced the data path across three backends:

### Phase 1 — gilrs (WGI `Gamepad`)
- Controller enumerated as `GamepadId(0)`
- All `gamepad.value(Axis::*)` return `0.0`
- `next_event()` never returns `Some` (`drained=0` always)
- UUID all zeros: `No mapping found for UUID 00000000-0000-0000-0000-000000000000`

### Phase 2 — `RawGameController` (WGI `RawGameController`)
- `CoInitializeEx(COINIT_MULTITHREADED)` returns 0x00000000
- Controller enumerated with hwid `{wgi/nrid/...}`
- `GetCurrentReading()` returns `Ok(timestamp)` but all 6 axes = `0.000`
- Persisted across 947 polls (32 seconds) — not a timing issue
- Both PS4 and Xbox 360 exhibit identical behavior

### Phase 3 — `RoInitialize` (proper WinRT init)
- `RoInitialize(RO_INIT_MULTITHREADED)` succeeded
- Same result: all axes = `0.000`

### Root cause

**WGI (Windows.Gaming.Input) is broken on this Windows 11 system.** The WGI
driver stack enumerates controllers and accepts `GetCurrentReading` calls, but
returns zero for all axis data. This affects both `Gamepad` (gilrs) and
`RawGameController` classes, and both PS4 and Xbox 360 controllers.

The controllers work in DirectInput mode ("Game Controllers" panel in Windows)
and are functional HID devices. But WGI's abstraction layer cannot translate
HID state into axis values on this system.

### Fix

Replaced the WGI-based polling entirely with **hidapi**, which reads raw HID
reports directly from the USB HID driver stack — bypassing WGI, XInput, and
all Windows Gaming Input APIs.

On Windows, `HidPoller` replaces `RawGamepadPoller`:
- Enumerates HID devices by known VID/PID (PS4, Xbox 360, Xbox One, Logitech)
- Opens matching devices via hidapi
- Reads raw HID input reports at ~100Hz
- Parses axis bytes using known per-controller report layouts
- Normalizes to [-1, 1] and emits same `controller-axis-changed` events
- Handles hotplug via an outer re-enumeration loop (retries every 1s when empty)

On non-Windows, gilrs is unchanged (no WGI dependency there).

HID report formats supported:

| Controller | VID:PID | Report layout | Axis range |
|---|---|---|---|
| PS4 DS4 v1 | 054C:05C4 | byte[1]=LX, [2]=LY, [4]=RY | 0-255 (u8) |
| PS4 DS4 v2 | 054C:09CC | byte[1]=LX, [2]=LY, [4]=RY | 0-255 (u8) |
| Xbox 360 wired | 045E:028E | LE u16 at bytes 1,3,7 | 0-65535 |
| Xbox 360 wireless | 045E:0719 | LE u16 at bytes 1,3,7 | 0-65535 |
| Xbox 360 (3rd-party) | 3537:1040 | LE u16 at bytes 0,2,6 | 0-65535 |
| Xbox One wired | 045E:02D1 | i16 LE at bytes 1,3,11 | -32768-32767 |
| Xbox One/XSX | 045E:02DD/0B12 | i16 LE at bytes 1,3,11 | -32768-32767 |
| Logitech F310/F710 | 046D:C21F/C21E | byte[1]=LX, [2]=LY, [4]=RY | 0-255 (u8) |

### Verdict so far

HidPoller successfully identifies the 3rd-party Xbox 360 controller (3537:1040)
and opens it. HID reports arrive at ~100Hz (20 bytes per report). The initial
extract function used wrong byte offsets (`[1,2],[3,4],[7,8]` from standard
Microsoft Xbox 360) — produced 0.996 for all axes with centered sticks.
Corrected in `extract_3537_1040` to offsets `[0,1],[2,3],[6,7]`. Awaiting user
verification.

### Phase 4 — Axis descriptor catalog

Replaced per-controller `extract_*` functions with a **data-driven axis descriptor
system**. Each controller profile declares its axis layout declaratively:

```rust
struct AxisDescriptor {
    name: &str,       // "left_x", "left_y", "right_x", "right_y", "lt", "rt"
    offset: usize,    // byte offset in HID report
    encoding: enum    // U8, U16Le, I16Le
    center: f64,      // 128.0 for u8, 32768.0 for u16, 0.0 for i16
    range: f64,       // 128.0 for u8, 32768.0 for u16, 32768.0 for i16
}
```

A generic `extract_axis()` function handles all controllers — adding a new
controller is just a new entry in `KNOWN_PROFILES` with the right descriptors.

**Axis mapping is now wired end-to-end:**
- HidPoller sends ALL raw axes (`left_x`, `left_y`, `right_x`, `right_y`, `lt`, `rt`)
  in `AxisUpdate` events + writes to `JoystickValues`
- Pan/tilt/zoom are computed from raw axes using the active profile's
  `pan_axis` / `tilt_axis` / `zoom_axis` mapping
- The frontend remap dialog shows live values based on the UNSAVED mapping
  dropdown selection (not just the saved profile)
- `ptz_controller::derive_speed` handles all axis names including
  `left_stick`, `right_stick`, `lt`, `rt`

**Trigger (LT/RT) support added** for all controller profiles:
| Controller | LT offset | RT offset | Encoding |
|---|---|---|---|
| PS4 DS4 | 5 (L2) | 6 (R2) | u8, center=0 |
| Xbox 360 wired/wireless | 9 | 10 | u8, center=0 |
| Xbox 360 3rd-party (3537:1040) | 8 | 9 | u8, center=0 |
| Xbox One / Series X|S | 9 | 10 | u8, center=0 |
| Logitech F310/F710 | 5 | 6 | u8, center=0 |

### Phase 5 — Dynamic UI axes + combined Z-axis (current)

Replaced hardcoded `AXIS_OPTIONS` with a **dynamic per-controller axis list**:

- Each `HidProfile` declares `ui_axes: &[&str]` listing the axis names exposed
  in the frontend dropdown
- `ControllerInfo.available_axes: Vec<String>` is sent to the frontend on connect
- The remap dialog builds dropdown options from the connected controller's list
- **Adding new controller types**: define the HID axis descriptors + a UI name
  list. The frontend automatically shows only the relevant axes.

**Xbox-style controllers** (Xbox 360, Xbox One, Logitech):
- Triggers are a **combined Z-axis** computed as `z_axis = (rt - lt).clamp(-1, 1)`
- Neutral = 0, LT = negative, RT = positive
- UI shows: `left_x, left_y, right_x, right_y, z_axis`

**PS4 DualShock 4**:
- Triggers are separate analog channels (`l2`, `r2`)
- UI shows: `left_x, left_y, right_x, right_y, l2, r2`

**Other controller types** (e.g. Steam Controller):
- Define a new `HidProfile` entry with the right descriptors and UI axis names
- The system is purely data-driven — no Rust function or frontend code changes
  needed to support a new layout

### Phase 6 — HID report descriptor as primary path (current)

**Problem with the current approach:** `KNOWN_PROFILES` requires manual entry per VID:PID with hardcoded byte offsets. Each new controller (including variants of existing ones like 3537:1040) requires a code change. The `discover_profile()` fallback in `hid_report_parser.rs` already solves this generically by reading the HID report descriptor at runtime — but it's only used as a fallback when no static profile matches.

**What the HID report descriptor already gives us:**
- All Generic Desktop axes (UsagePage 0x01) — not just the 6 we whitelist
- Button count (UsagePage 0x09) — completely ignored today
- Per-axis `logical_min`/`logical_max`/`bit_size` — used only in fallback path
- Per-axis `link_collection` — used only in fallback path

**What we could remove:** The entire `KNOWN_PROFILES` system (~100 lines of `AxisDescriptor` + `HidProfile` tables, 9 profiles) — replaced by universal HID descriptor discovery.

### Next steps (task_b_003_3)

1. Make `discover_profile()` the **primary** (not fallback) discovery mechanism
2. Remove `KNOWN_PROFILES`, all `AxisDescriptor`, `AxisEncoding`, `extract_axis`, `extract_all_axes` — entire static profile system
3. Expand `discover_profile()` to capture buttons (UsagePage 0x09) — expose `button_count` in `ControllerInfo`
4. Discover all Generic Desktop axes, not just whitelist — build dynamic axis list from device
5. Expose discovered axis names and button count to frontend via `ControllerInfo`
6. Update frontend `ControllerRemapDialog` to show the dynamically discovered axes (already partially dynamic via `available_axes`, but needs button awareness and may need UI for button mapping)
7. Verify on real hardware: PS4 v1/v2, Xbox 360 (official + 3rd-party), Xbox One, Xbox Series X, Logitech F310/F710

### Phase 7 — Button count always 0

**Problem:** After removing `KNOWN_PROFILES` and making `discover_profile()` the primary path, `button_count` was always `0` for all controllers.

**Root cause:** The button counting loop iterated over `value_caps` (from `HidP_GetValueCaps`) filtering for `UsagePage == 0x09`. Most gamepads report buttons as **button caps** (accessed via `HidP_GetButtonCaps`), not value caps. The value caps loop never found any button entries, so `button_count` remained `0`.

**Fix:** Added `HidP_GetButtonCaps` call. Button caps use range `(UsageMax - UsageMin) + 1` for IsRange, else `ReportCount`.

**Status:** Fixed. PS4 DS4 now reports 14 buttons.

### Phase 8 — PS4 axis values: vendor report fallback (2026-06-14)

**Problem:** All standard axis values (left_x, left_y, right_x, right_y, lt, rt) remain `0.0` for PS4 DS4 v2 (054C:09CC).

**Root cause:** PS4 only sends vendor report 0x11 via `ReadFile`. Report 0x11 has NO HID value descriptors in the preparsed data, so `HidP_GetUsageValue` cannot extract anything from it. `HidD_GetInputReport` and `HidD_SetOutputReport` both fail to enable the standard report 0x01.

**Fix implemented:**
- **Step 1 (hardcoded):** Added `VENDOR_AXIS_LAYOUTS` const table with PS4 byte offsets (LX@3, LY@4, RX@5, RY@6, lt@8, rt@9). `read_value()` falls back to raw byte extraction when `HidP_GetUsageValue` fails.
- **Step 2 (external profiles):** Replaced the hardcoded const with external JSON profiles loaded from `app_data_dir/controller-profiles/` and embedded at compile time via `include_str!`. Profiles written to app data dir on first run. See `src-tauri/controller-profiles/` for schema.
  - **Removed (#29, DS4-BUILTIN-OFF `38c83b5`):** the bundled DS4 profiles and their `include_str!` embedding are gone; DS4 is mapped like any other controller (runtime discovery or the wizard).
- **Y-axis display fix:** `JoystickValues.left_y` and `AxisUpdate.left_y` now use raw (non-inverted) values. The PTZ tilt still uses the inverted value (up=positive), so camera movement stays correct.
- **Right Y not fixed** — still inverted in JoystickPreview.

**Result:**
- Stick axes (LX, LY, RX, RY) read correctly via vendor fallback
- Left Y display direction fixed in JoystickPreview
- Right Y display still inverted (same fix needs applying to `right_y`)
- lt/rt (Z axis) still 0 — byte offsets 8/9 are wrong for this controller's trigger positions

**Profile files not found at expected location on first run** — likely due to `app_data_dir()` returning a path based on the Tauri identifier (`com.argus-ptz.app`) rather than `argus-ptz`. Check `%APPDATA%\com.argus-ptz.app\controller-profiles\`.

### Phase 9 — Remaining issues / future work

- **Right Y inverted in JoystickPreview:** `JoystickValues.right_y` and `AxisUpdate.right_y` still use the inverted value from `mapped_axes`. Fix: use `raw_right_y` instead (same as left_y fix).
- **Z axis / triggers (lt/rt) not working:** Need to identify correct byte offsets for this 3rd-party PS4 controller's L2/R2 triggers in report 0x11.
- **App data dir path:** Confirm `app_data_dir()` returns `%APPDATA%\com.argus-ptz.app\` (based on Tauri identifier). Discovery dumps and controller profiles should be there.
- **Interactive axis mapping wizard:** User requested an in-app wizard to map controller axes (and buttons) to standard names like "Left X", "Left Y", "Right X", etc. instead of relying on config files. This would replace/displace the need for external JSON profiles.
- **Other controllers untested:** Xbox 360, Xbox One, Logitech F310/F710 not tested yet.
- **Button mapping not exposed:** Buttons are counted but not mappable in the UI.
- **Capabilities table in dialog:** Shows all discovered axes — useful for debugging but not interactive for mapping.

**Status:** investigating — vendor fallback works for sticks, triggers pending, profiles not yet user-accessible.
