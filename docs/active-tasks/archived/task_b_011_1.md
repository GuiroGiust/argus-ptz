# Task B-011-1 — Fix cross-report bit cursor pollution in button byte offset computation

**Bug:** B-011
**Status:** completed
**Created:** 2026-06-17

---

## Objective

Make `button_byte_offsets` computed by `discover_profile()` correctly reflect the button positions within their own HID report, instead of being polluted by bit counts from unrelated reports.

---

## Acceptance Criteria

- [ ] `report_bit_positions` array replaces single `current_bit` cursor
- [ ] Value caps only increment their own report ID's slot
- [ ] Axis byte_offset uses the correct per-report bit position
- [ ] Button byte_offset uses the button cap's `ReportID` to select the correct cursor
- [ ] Button cap dump includes `ReportID` for debugging
- [ ] Build compiles without warnings
- [ ] For known controller dumps, `button_byte_offsets` values are reasonable (e.g., [7,8,9] not [145,146,147])

---

## Files to Change

| File | Change |
|------|--------|
| `src-tauri/src/services/hid_report_parser.rs` | Replace `current_bit` with per-report-ID tracking |

## Dependencies

None.

## Verification

1. `cargo build -p argus` succeeds
2. Run app with a multi-report controller (e.g., Xbox Wireless)
3. Open HID Byte Mapping dialog
4. Verify buttons appear in the overview table with live activity
5. Check trace logs show reasonable button byte offset values
