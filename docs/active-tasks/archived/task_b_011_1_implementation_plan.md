# Implementation Plan — Fix cross-report bit cursor pollution (B-011)

**Bug:** B-011
**Task:** task_b_011_1
**Status:** draft
**Created:** 2026-06-17

---

## Problem

A single `current_bit: u16` accumulator is shared across all value caps regardless of `ReportID`. Vendor-specific reports (e.g., `rid=0x11–0x19`) inflate the cursor from ~52 to ~23,684 bits, causing button byte offset computation to yield out-of-bounds values (145–147) that truncate badly as `u8`.

## Solution

Replace the single `current_bit: u16` with a **per-report-ID array** `[u16; 256]`, indexed by `cap.ReportID`. Each report tracks its own bit position independently.

## Changes

### `src-tauri/src/services/hid_report_parser.rs`

| # | Location (line) | Change |
|---|-----------------|--------|
| 1 | 367 | Replace `let mut current_bit: u16 = 0;` with `let mut report_bit_positions = [0u16; 256];` |
| 2 | 391, 405 | In IsRange axis extraction: use `report_bit_positions[cap.ReportID as usize]` instead of `current_bit` for `cap_bit` base and byte_offset |
| 3 | 426 | In non-range axis extraction: use `report_bit_positions[cap.ReportID as usize]` instead of `current_bit` for byte_offset |
| 4 | 433 | Replace `current_bit += total_bits;` with `report_bit_positions[cap.ReportID as usize] += total_bits;` |
| 5 | 487 | Add `rid=0x{:02X}` to button cap dump format string |
| 6 | 512–519 | In button byte offset computation: use `cap.ReportID` to index `report_bit_positions` instead of `current_bit`; update the per-report slot instead of `current_bit` |

## Verification

1. Build passes (`cargo build -p argus`)
2. For the provided HID dump:
   - `report_bit_positions[0x01]` = 52 after all 7 report-0x01 caps
   - Button bytes = [7, 8, 9] (52/8+1 = 7, (52+14-1)/8+1 = 9)
   - Vendor caps at rid 0x11–0x19 only affect their own slots, not slot 0x01
3. Manual test: connect a controller with multiple HID reports, open HID Byte Mapping, verify buttons appear in the overview table with live activity
