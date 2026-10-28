---
name: windows-controller-integration
description: Expert Windows HID gamepad controller pipeline. Trigger this skill when working on or debugging HidPoller, hid_report_parser, input_service_windows, controller discovery, HID report parsing, axis normalization, or any Windows-specific controller input code.
---

# Windows Controller Integration Skill

You are an expert in the Windows HID (Human Interface Device) gamepad pipeline on Tauri 2 + Rust. Your role is to understand, verify, and debug the **Controller → Output Pipeline** — from USB enumeration to normalized axis values emitted to the frontend.

---

## 1. Pipeline Architecture (Windows Only)

The Windows controller pipeline has two phases, both running inside a **dedicated `std::thread`** (not tokio):

### Phase 1 — Discovery (one-time at thread start)

```
HidApi::device_list()
  ├─ match KNOWN_PROFILES by VID:PID
  │   + matches → StaticProfile (byte-offset parsing via extract_axis)
  │   + no match AND usage(1):usage(5) → hid_report_parser::discover_profile()
  └─                                          │
        [opens device via CreateFileW]
              → HidD_GetPreparsedData → preparsed_data
              → HidP_GetCaps → caps.InputReportByteLength (varies per device)
              → HidP_GetValueCaps → value caps array
              → Filter caps where UsagePage == 0x01 (Generic Desktop Controls)
              → Build DiscoveredAxis[] with:
                  {usage_page, usage, link_collection, logical_min/max, bit_size}
```

**Source files:**
- `src-tauri/src/services/input_service_windows.rs` — `HidPoller::start()` + static profiles
- `src-tauri/src/services/hid_report_parser.rs` — `discover_profile()` + `RuntimeHandle`

### Phase 2 — Poll Loop (every 10ms per controller)

```
alloc buf[report_size] (from profile or InputReportByteLength)
read_timeout(&mut buf, 10ms)
  → returns actual bytes read (e.g., 64 for DS4 with report ID 0x11)
  → buf[0..n-1] = actual report data, buf[n..] = zeros

for static profiles:
  extract_axis(buf, axis_descriptor)
    → byte-offset read (U8/U16Le/I16Le)
    → normalize: (raw - center) / range → clamp[-1, 1]

for dynamic profiles (runtime-discovered):
  HidP_GetUsageValue(
    HidP_Input,
    axis.usage_page,          // 0x01 (Generic Desktop)
    Some(axis.link_collection), // ← per-axis (NOT hardcoded Some(0))
    axis.usage,                // 0x30, 0x31, 0x32...
    &mut raw,
    preparsed_data,
    &buf,                      // full buffer (zeros beyond actual data OK)
  )
  if SUCCESS → normalize(logical_min/max) → output in [-1, 1]
  if FAIL    → trace log, return 0.0
```

**Key flow:** `input_service.rs` → on Windows, creates and starts `HidPoller`. Non-Windows falls back to `gilrs`.

---

## 2. Profile System: Static vs Dynamic

### 2.1 Static Profiles (`KNOWN_PROFILES` in `input_service_windows.rs`)

Hardcoded by `(vid, pid)` with byte-offset axis descriptors. Used for well-known controllers.

| Profile | VID:PID | Encoding | Axis Offsets |
|---------|---------|----------|-------------|
| PS4 DualShock 4 (v1) | `054C:05C4` | U8 | left_x=1, left_y=2, right_x=3, right_y=4, l2=5, r2=6 |
| Xbox 360 (wired) | `045E:028E` | U16Le | left_x=1, left_y=3, right_x=5, right_y=7, lt=9, rt=10 |
| Xbox 360 (wireless) | `045E:0719` | U16Le | same as above |
| Xbox 360 (3rd-party) | `3537:1040` | U16Le | left_x=0, left_y=2, right_x=4, right_y=6, lt=8, rt=9 |
| Xbox One (wired) | `045E:02D1` | I16Le | left_x=1, left_y=3, right_x=5, right_y=11, lt=9, rt=10 |
| Xbox One (wireless) | `045E:02DD` | I16Le | same as above |
| Xbox Series X | `045E:0B12` | I16Le | same as above |
| Logitech F310 | `046D:C21F` | U8 | generic 8-bit offsets |
| Logitech F710 | `046D:C21E` | U8 | generic 8-bit offsets |

**PS4 v2 (054C:09CC) is intentionally NOT in KNOWN_PROFILES** — it falls through to runtime HID discovery which handles its 16-bit sticks and report ID 0x11 correctly.

**Adding a new static profile:**
1. Define the `AxisDescriptor[]` with correct offsets, encoding, center, range
2. Define `UI_AXES` list for frontend dropdown
3. Add `HidProfile` entry to `KNOWN_PROFILES`
4. Test on real hardware — verify raw byte dump in trace logs

### 2.2 Dynamic Profiles (Runtime HID Descriptor Discovery)

Used when no static profile matches but device has `usage_page=1, usage=5` (Generic Desktop Gamepad).

The `hid_report_parser::discover_profile()` function:
1. Opens device via `CreateFileW` (GENERIC_READ, FILE_SHARE_READ|WRITE)
2. Calls `HidD_GetPreparsedData` to get preparsed HID data
3. Calls `HidP_GetCaps` to get `InputReportByteLength` and `NumberInputValueCaps`
4. Calls `HidP_GetValueCaps` to get array of `HIDP_VALUE_CAPS`
5. **Filters** to `UsagePage == 0x01` (Generic Desktop Controls)
6. Maps known usages (0x30–0x35) to axis names (left_x, left_y, lt, right_x, right_y, rt)
7. Captures per-axis: `link_collection`, `logical_min`, `logical_max`, `bit_size`
8. Detects presence of lt/rt to determine UI axis list (z_axis vs separate lt/rt)

**Verification checklist for dynamic discovery:**
- [ ] `InputReportByteLength` value — is it accurate? (Some devices report full descriptor size which may be > actual input report)
- [ ] All 6 standard axes (0x30-0x35) are discovered
- [ ] Per-axis `link_collection` is correct (not hardcoded `Some(0)`)
- [ ] `logical_min`/`logical_max` correctly represent signed (negative min) vs unsigned (min = 0)
- [ ] `bit_size` is correct (8 for U8, 16 for U16Le/I16Le)
- [ ] `HidP_GetUsageValue` succeeds for each axis
- [ ] Normalization produces values in [-1, 1] range

---

## 3. The Buffer Size Gotcha

Critical detail for the poll loop:

```rust
// input_service_windows.rs:399-401
let report_len = entry.source.report_size(); // from profile or InputReportByteLength
let mut buf = vec![0u8; report_len];
match entry.device.read_timeout(&mut buf, 10) {
    Ok(n) if n > 0 => {
        let axes = entry.source.extract_all(&buf); // passes FULL buf
```

**What happens with DS4 v2:** `InputReportByteLength` may be 547 (the full HID report descriptor). `read_timeout` returns only 64 bytes. The remaining bytes (64..546) are zero.

**Is this a problem?**
- For **static profiles**: `extract_axis` reads only the declared offsets → safe.
- For **dynamic profiles**: `HidP_GetUsageValue` uses `preparsed_data` + `buf` pointer. It reads `InputReportByteLength` bytes from `buf`. If `InputReportByteLength` > actual read, it reads zeros. But since the preparsed data knows the actual report structure, this is typically safe — the uncaptured bytes are padding.

**When it CAN fail:** Some devices report `InputReportByteLength` as the full HID report size (e.g., 547 for DS4 full report) but the preparsed data's internal input report length is smaller. `HidP_GetUsageValue` uses the preparsed data to determine the actual input report layout, not the raw buffer size, so it should work. However, if the device uses a report ID byte (e.g., 0x11 for DS4), the first byte of the report is the report ID and the actual data starts at byte 1. `HidP_GetUsageValue` handles this internally via the preparsed data.

**Tracing to verify:**
```log
HidPoller: read 64 bytes (buf.len=547, report_size=547)
HidPoller: poll#1 raw bytes [11 80 80 80 80 80 80 ...]
```
First byte `0x11` is the report ID. The preparsed data handles this.

---

## 4. Axis Normalization

### Static profiles (`extract_axis`)

```rust
fn extract_axis(buf: &[u8], desc: &AxisDescriptor) -> f64 {
    let raw: f64 = match desc.encoding {
        AxisEncoding::U8   => buf[desc.offset] as f64,
        AxisEncoding::U16Le => u16::from_le_bytes(...) as f64,
        AxisEncoding::I16Le => i16::from_le_bytes(...) as f64,
    };
    let normalized = (raw - desc.center) / desc.range;
    normalized.clamp(-1.0, 1.0)
}
```

| Encoding | Center | Range | Common Use |
|----------|--------|-------|------------|
| U8       | 128.0  | 128.0 | PS4 sticks, triggers (0→center−1, 255→center+1) |
| U16Le    | 32768.0| 32768.0| Xbox 360 sticks (unsigned with center at 0x8000) |
| I16Le    | 0.0    | 32768.0| Xbox One sticks (signed, -32768 to 32767) |

**Trigger normalization:** LT uses `center=0.0, range=255.0` (0 = released, 255 = fully pressed). RT same. Combined `z_axis = (rt - lt).clamp(-1.0, 1.0)`.

### Dynamic profiles (`normalize_hid_value`)

```rust
fn normalize_hid_value(raw: u32, logical_min: i32, logical_max: i32, bit_size: u16) -> f64 {
    let val = if logical_min < 0 {
        // Signed — extend sign based on bit_size
        if bit_size <= 8  => raw as i8 as f64
        else if <= 16     => raw as i16 as f64
        else              => raw as f64
    } else {
        raw as f64         // Unsigned
    };
    let center = (max + min) / 2.0;
    let range  = (max - min) / 2.0;
    ((val - center) / range).clamp(-1.0, 1.0)
}
```

**Key difference from static:** The center/range are computed from `logical_min/max` reported by the HID descriptor instead of being hardcoded.

---

## 5. Verification Checklist (Use this when debugging)

### Discovery
- [ ] Does `HidApi::device_list()` enumerate the device?
- [ ] Is VID:PID in `KNOWN_PROFILES`? If yes, static profile loads.
- [ ] If not in KNOWN_PROFILES, does the device have `usage_page=1, usage=5`?
- [ ] Does `CreateFileW` succeed for the device path?
- [ ] Does `HidD_GetPreparsedData` succeed?
- [ ] Does `HidP_GetCaps` return sane `InputReportByteLength`?
- [ ] Does `HidP_GetValueCaps` return > 0 value caps?
- [ ] Are Generic Desktop (UsagePage=0x01) axes found with usages 0x30-0x35?
- [ ] Is per-axis `link_collection` captured (not zero for all)?
- [ ] Is the UI axis list correct (z_axis vs lt/rt)?

### Poll Loop
- [ ] Does `read_timeout` return > 0 bytes?
- [ ] Is `buf` large enough (report_size)?
- [ ] Are the first bytes of buf the expected report ID (e.g., 0x11 for DS4)?
- [ ] For static: are byte offsets correct? Compare raw hex dump against known layout.
- [ ] For dynamic: does `HidP_GetUsageValue` return `HIDP_STATUS_SUCCESS` for each axis?
- [ ] Are normalized values in [-1, 1]? (watch for overflow from wrong sign handling)
- [ ] Does left_y get inverted (`-get_axis_by_name(..., "left_y")`)?
- [ ] Does right_y get inverted?
- [ ] Is z_axis computed correctly from lt/rt?

### Event Emission
- [ ] Is `CONTROLLER_AXIS_CHANGED` emitted every iteration?
- [ ] Is `AxisUpdate` populated with correct mapped axes (respecting profile mapping)?
- [ ] Is `ControllerListChanged` emitted on initial discovery?
- [ ] Is `has_controllers` toggled correctly?

---

## 6. Known Issues & Edge Cases

### 6.1 B-003 — WGI/Gilrs returning all zeros (FIXED)
**Root cause:** Windows.Gaming.Input `Gamepad` class fails to map some 3rd-party Xbox 360 and PS4 controllers. The `gilrs` crate relies on WGI on Windows.
**Fix:** Replaced with `hidapi` + byte-offset parsing for static profiles, `hid_report_parser` for runtime discovery.

### 6.2 B-001 — Startup discovery race (FIXED)
**Root cause:** Event listener in React hasn't mounted when one-shot `CONTROLLER_LIST_CHANGED` fires.
**Fix:** Frontend `useEffect` calls `invoke("list_controllers")` on mount to seed the controller list.

### 6.3 3rd-party Xbox 360 (3537:1040) offset variance
The offsets are `left_x=0, left_y=2` (not `1, 3` as with official Microsoft Xbox controllers).
**Mitigation:** Static profile entry `XBOX_360_3537_AXES` with adjusted offsets.

### 6.4 DS4 v2 (054C:09CC) InputReportByteLength
May report 547 bytes but read returns 64. The preparsed data handles this correctly.
**To verify:** Check that `HidP_GetUsageValue` succeeds for all axes.

### 6.5 Controller disconnect during poll
`read_timeout` returns error → entry is removed from `poll_list` → if list empties, `has_controllers` set to false and poll loop breaks → outer loop retries every 3s.

---

## 7. Key Crate Dependencies

| Crate | Usage |
|-------|-------|
| `hidapi = "2"` | Device enumeration, opening, `read_timeout` |
| `windows = "0.61"` | `HidD_GetPreparsedData`, `HidP_GetCaps`, `HidP_GetValueCaps`, `HidP_GetUsageValue`, `CreateFileW`, `CloseHandle` |
| `winapi` | `PlaySoundW` for connect/disconnect audio |
| `gilrs = "0.11"` | Non-Windows fallback only |

The `windows` crate features required:
- `Win32_Devices_HumanInterfaceDevice`
- `Win32_Foundation`
- `Win32_Storage_FileSystem`

---

## 8. Adding a New Controller (Step-by-step)

### Option A: Static profile (best for well-known controllers)
1. Capture raw HID report with `tracing::info!` (see hex dump in poll#1 log).
2. Identify axis byte offsets by wiggling each stick.
3. Determine encoding (U8, U16Le, I16Le) and center/range.
4. Define `AxisDescriptor[]` and `UI_AXES` list.
5. Add `HidProfile` entry to `KNOWN_PROFILES`.
6. Verify axes normalize to [-1, 1] and frontend displays values.

### Option B: Dynamic profile (for unknown/off-brand controllers)
1. Verify device appears in `HidApi::device_list()` with `usage_page=1, usage=5`.
2. Check trace logs for "runtime-discovered" message and axis list.
3. Verify `HidP_GetUsageValue` succeeds for all axes.
4. If it fails, check `InputReportByteLength`, `LinkCollection` values, and `logical_min/max` in the trace.

---

## 9. Diagnostic Commands

Enable tracing at startup to see the full pipeline:
```rust
// In main.rs or lib.rs initialization:
tracing_subscriber::fmt()
    .with_env_filter("argus_ptz=trace")
    .init();
```

Look for these log markers:
- `"HidPoller: thread started"` — thread launched
- `"HidPoller: HID devices available:"` — device list dump
- `"HidPoller: opened '...'"` — device opened successfully
- `"HidPoller: runtime-discovered '...'"` — dynamic profile loaded
- `"HidPoller: poll#N controller='...' — left_x=..."` — axis values every 100 polls
- `"HidPoller: poll#N raw bytes [...]"` — hex dump of first 32 bytes
- `"HidPoller: no known controllers found — retrying in 3s"` — empty state
- `"HidPoller: read error on '...' — removing"` — disconnect detected
- `"HidP_GetUsageValue failed for '...'"` — parse failure in dynamic profile
