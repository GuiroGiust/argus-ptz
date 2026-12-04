# Bug B-011 — HID button byte offsets computed from inflated cross-report bit cursor

**Status:** fixed
**Priority:** high
**Component:** hid_report_parser.rs
**Opened:** 2026-06-17
**Closed:** 2026-06-17

---

## Description

`discover_profile()` in `hid_report_parser.rs` uses a single global `current_bit: u16` cursor that advances through **all** value caps regardless of `ReportID`. When a device exposes multiple HID input reports (e.g., a main gamepad report at `rid=0x01` and vendor-specific feature reports at `rid=0x11–0x19`), the cursor accumulates thousands of bits from unrelated reports. The button cap byte offset computation then reads this inflated cursor, yielding `btn_byte` values that overflow `u8` via truncation and point to completely wrong report byte positions.

---

## Expected Behavior

Button byte offsets should be computed using only the bit position within the same report that contains the button controls. Different report IDs should have independent bit cursors.

---

## Actual Behavior

Given a controller with:
- 6 axis caps in report `0x01` (48 bits)
- 1 hat nibble cap in report `0x01` (4 bits)
- 8 vendor caps in reports `0x11–0x19` (23,632 bits)
- 1 button cap with 14 buttons (range `[1,14]`)

The `current_bit` cursor reaches **23,684** after all caps. The button byte computation:

```rust
let btn_byte = ((23684 / 8) + 1) as u8  // = 2961 as u8 = 145 (truncated!)
```

Produces `button_byte_offsets = [145, 146, 147]`, which are out of bounds for the actual report length (~10 bytes). The frontend reads `bytes[145]` → `undefined` → always shows 0 → **no button activity is ever displayed**.

---

## Steps to Reproduce

1. Connect a controller with multiple HID input reports (common on Xbox, PS4/5, Switch Pro controllers)
2. Open the HID Byte Mapping dialog
3. Observe that **no buttons** are automatically mapped in the overview table
4. Check `button_byte_offsets` in the `ControllerInfo` IPC payload — values will be >~100

---

## Environment

- OS: Windows 11 23H2
- Build: debug/dev
- Controller: Any gamepad with vendor-specific HID reports (Xbox Wireless, PS4 DS4, etc.)

---

## Analysis

**Root causes** (two issues):

### Issue 1: Cross-report bit cursor pollution (backend)
`hid_report_parser.rs:discover_profile()` line 433 — `current_bit += total_bits` runs for every value cap regardless of `ReportID`. Vendor caps at different report IDs (0x11–0x19) inflate the cursor from 52 to 23,684. Button byte offsets wrap at `u8` → [145,146,147].

### Issue 2: Vendor profile prevents button automapping (frontend)
> **Note:** the bundled DS4 vendor profile cited below was removed in #29 (DS4-BUILTIN-OFF `38c83b5`); a DS4 now only has a vendor profile if the user saves one.

When `has_vendor_profile` is true (e.g., PS4 DS4 v2 with VID:PID 054C:09CC), the frontend `useEffect` skips runtime automapping and loads the saved vendor profile instead. The vendor profile for 054C:09CC contains only axes (no `bit_index` entries), so `loadedBits` stays empty → zero buttons appear.

**Relevant code:**
- `hid_report_parser.rs:367` — `let mut current_bit: u16 = 0;`
- `hid_report_parser.rs:433` — `current_bit += total_bits;` (unconditional)
- `hid_report_parser.rs:512–513` — button byte offset computation using inflated cursor
- `controller-byte-mapper.tsx:76` — `if (!selectedController?.has_vendor_profile)` guard

---

## Fix

### Fix 1: Per-report-ID bit cursor (backend)
Replaced the single `current_bit: u16` cursor with `report_bit_positions: [u16; 256]`, indexed by `cap.ReportID`. Each HID report ID now tracks its own bit position independently. The button cap byte offset computation reads from `report_bit_positions[cap.ReportID as usize]` instead of the shared global cursor.

**File:** `src-tauri/src/services/hid_report_parser.rs`

**Changes:**
1. Line 367: `let mut current_bit: u16 = 0;` → `let mut report_bit_positions = [0u16; 256];`
2. Lines 391, 405: IsRange axis extraction uses `report_bit_positions[cap.ReportID as usize]`
3. Line 426: Non-range axis extraction uses per-report slot
4. Line 433: `report_bit_positions[cap.ReportID as usize] += total_bits;` instead of global increment
5. Lines 487–488: Button cap dump now includes `rid=0x{:02X}` for debugging
6. Lines 512–521: Button byte offset uses `report_bit_positions[cap.ReportID as usize]`

### Fix 2: Seed button entries even when vendor profile exists (frontend)
After loading the vendor profile axes, also seed `namedBits` from `selectedController.button_byte_offsets`. This ensures button seed entries always appear regardless of `has_vendor_profile`, giving the user starting points to work with in the bit bar.

**File:** `src/components/controller/controller-byte-mapper.tsx` (lines 131-156, inside the `try` block)

**Changes:**
- After processing `profile.axes`, iterate `selectedController.button_byte_offsets`
- Skip byte offsets already claimed by profile axes
- Create 8 bit entries per byte offset (same as runtime automapping)
- Merge with any vendor profile bit entries

For the PS4 DS4 v2 (054C:09CC): after fix, `button_byte_offsets = [7, 8, 9]` from report 0x01 are used to create 24 seed bit entries. The user can then use the delta/bit bar to find actual button positions in report 0x11.
