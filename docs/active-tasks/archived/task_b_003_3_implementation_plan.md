# Implementation Plan — HID Report Descriptor as Primary Discovery Path

**Bug:** B-003
**Task:** task_b_003_3.md
**Status:** planned

---

## 1. Objective

Replace the dual-path discovery system (static `KNOWN_PROFILES` + runtime `discover_profile()` fallback) with a **single universal path**: HID report descriptor discovery via `HidP_GetValueCaps` / `HidP_GetUsageValue`. This removes all hardcoded byte-offset profiles and makes every HID gamepad work without a code change.

Secondary objective: capture **button count** from HID descriptors (UsagePage 0x09) and expose it to the frontend for user information and future button mapping.

---

## 2. Changes

### Rust backend

| File | Action | Description |
|---|---|---|
| `src-tauri/src/services/hid_report_parser.rs` | **MODIFY** | Expand `discover_profile()` to scan all UsagePages for Generic Desktop axes (not just whitelist) + discover button count from UsagePage 0x09. Add `button_count` to `RuntimeProfile`. |
| `src-tauri/src/services/input_service_windows.rs` | **MODIFY** | Remove `KNOWN_PROFILES`, `AxisDescriptor`, `AxisEncoding`, all axis arrays, `extract_axis`/`extract_all_axes`, `match_profile`, `ProfileSource::Static`. Make `discover_profile()` the only path. |
| `src-tauri/src/models/camera.rs` | **MODIFY** | Add `button_count: u16` to `ControllerInfo`. |

### Frontend (TypeScript)

| File | Action | Description |
|---|---|---|
| `src/lib/constants.ts` | **MODIFY** | Add `button_count: number` to `ControllerInfo` interface. |
| `src/components/controller/controller-remap-dialog.tsx` | **MODIFY** | Display button count in controller info section. Verify dropdowns work with runtime-discovered axis names. Ensure `z_axis` fallback if not in discovered list. |

---

## 3. Design

### 3.1 Expanded `discover_profile()`

**Current behavior** (filtered whitelist):
```
for each value_cap:
  if UsagePage != 0x01: skip
  if usage not in [0x30..0x35]: skip
  → add as DiscoveredAxis
```

**New behavior** (universal):
```rust
let mut axes: Vec<DiscoveredAxis> = Vec::new();
let mut button_count = 0u16;

for cap in &value_caps {
    match cap.UsagePage {
        USAGE_GENERIC_DESKTOP => {   // 0x01
            // Still only capture known directional axes (0x30-0x35)
            // for the runtime parsing. Other Generic Desktop usages
            // are discovered for UI but not parsed in the poll loop.
            if let Some(name) = HID_USAGE_AXES_LOOKUP.get(&usage) {
                axes.push(DiscoveredAxis { ... });
            }
        }
        USAGE_BUTTON => {            // 0x09
            // Count buttons: ReportCount gives number of buttons
            // in this value cap (range or not-range)
            if cap.IsRange {
                button_count += (range.UsageMax - range.UsageMin) + 1;
            } else {
                button_count += 1;
            }
        }
        _ => {} // ignore other usage pages
    }
}
```

Key points:
- We **keep** the axis name mapping (0x30→left_x, etc.) because `HidP_GetUsageValue` needs the usage value
- We **add** button counting from UsagePage 0x09
- We **do not** change the `DiscoveredAxis` struct or the `RuntimeHandle::read_value()` logic
- The `RuntimeProfile` gains `button_count: u16`

### 3.2 Removing static profiles

**Before:**
```
api.device_list()
  ├─ match_profile(vid, pid) → Some → Static profile
  │   + extract_axis(buf, AxisDescriptor) — byte-offset parsing
  └─ no match → if usage(1):usage(5) → discover_profile()
```

**After:**
```
api.device_list()
  └─ if usage(1):usage(5) → discover_profile()
      → RuntimeProfile { axes, ui_axes, button_count, report_size }
```

All `AxisDescriptor`, `AxisEncoding`, `extract_axis`, `extract_all_axes`, `match_profile`, `HidProfile`, `ProfileSource::Static` are deleted.

The `ProfileSource` enum is replaced by directly storing `RuntimeProfile` in `HidPollEntry`.

### 3.3 `ProfileSource` simplification

```rust
enum ProfileSource {  // REMOVED — just use RuntimeProfile directly
    Static(&'static HidProfile),
    Dynamic(DynamicProfile),
}

struct HidPollEntry {
    device: HidDevice,
    source: ProfileSource,  // → profile: RuntimeProfile (owned, not reference)
    id: String,
    name: String,
}
```

Remove `DynamicProfile` wrapper too — store `RuntimeProfile` directly.

### 3.4 `ControllerInfo` update

```rust
pub struct ControllerInfo {
    pub display_name: String,
    pub id: String,
    pub controller_type: String,
    pub available_axes: Vec<String>,
    pub button_count: u16,         // NEW
}
```

### 3.5 Frontend: `z_axis` fallback

The default profile in `ControllerRemapDialog` sets `zoom_axis = "z_axis"`. The runtime-discovered axes from `HID_USAGE_AXES` are `["left_x", "left_y", "lt", "right_x", "right_y", "rt"]` — `z_axis` is **not** in that list. It's a synthetic axis computed from `(rt - lt)` in the Rust backend.

The `ui_axes` logic in `discover_profile()` already handles this:
```rust
// If both lt AND rt are present → use "z_axis" in the UI list
// If only one trigger → use "lt" / "rt" separately
// If neither → no trigger axis in UI
```

So `RuntimeProfile.ui_axes` already includes `z_axis` when both triggers exist. The frontend `available_axes` comes from `ui_axes()`. This should work as-is. Verifying this is on the checklist.

### 3.6 Poll loop unchanged

The poll loop (`HidPoller` inner loop) stays the same — it calls `entry.source.extract_all(&buf)` which dispatches to `RuntimeHandle::extract_all()` → `RuntimeHandle::read_value()` → `HidP_GetUsageValue()`. No change needed.

---

## 4. Data flow (after)

```
HID device
  → HidApi::device_list()
    → if usage(1):usage(5)
      → discover_profile(device_path)
        → CreateFileW → HidD_GetPreparsedData → HidP_GetCaps → HidP_GetValueCaps
          → scan Generic Desktop axes → DiscoveredAxis[] (usage, link_collection, logical_min/max, bit_size)
          → scan Button usage → button_count
          → RuntimeProfile { axes, ui_axes, button_count, report_size, preparsed_data }

  → Poll loop (10ms):
    → read_timeout(&mut buf, 10)
    → RuntimeHandle::read_value(axis, buf) → HidP_GetUsageValue → normalize → [-1, 1]
    → store in JoystickValues, emit AxisUpdate event
```

---

## 5. Files removed / cleaned up

Removed from `input_service_windows.rs`:
- `AxisEncoding` enum (~6 lines)
- `AxisDescriptor` struct (~7 lines)
- All `*_AXES` and `*_UI_AXES` arrays (~70 lines)
- `HidProfile` struct (~10 lines)
- `extract_axis` fn (~18 lines)
- `extract_all_axes` fn (~3 lines)
- `match_profile` fn (~4 lines)
- `ProfileSource::Static` variant and its methods (~10 lines static branches)
- `KNOWN_PROFILES` table (~12 lines)
- `DynamicProfile` wrapper struct (replace with direct `RuntimeProfile`)

Total removed: ~140 lines of hardcoded profiles.

---

## 6. Risks & mitigations

| Risk | Mitigation |
|---|---|
| `HidP_GetUsageValue` fails for some devices when all axes are discovered (not just whitelist) | Whitelist 0x30-0x35 still applies — we only discover, not regress. Non-standard axes are discovered for UI but `read_value` is only called for whitelisted ones. |
| Button count may be zero on some devices | Handle gracefully — `button_count: 0` is valid and displayed as "0 buttons". |
| PS4 v1 DS4 works via static profile but fails via runtime discovery | Test on real hardware. If `HidP_GetUsageValue` fails, the static profile was masking a real issue. DS4 v2 (0x09CC) is already on this path and works. |
| Performance regression from removing byte-offset parsing | `HidP_GetUsageValue` is a WIN32 syscall (~microseconds). At 100Hz with 6 axes = 600 calls/sec — negligible. |
