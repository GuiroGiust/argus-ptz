# Bug B-013 — LIVE bar max is 0x8000 instead of 0xFFFF for unsigned 16-bit axes

**Status:** fixed
**Priority:** high
**Component:** `overview-table.tsx` (value display + bar normalization), `hid_report_parser.rs`
**Opened:** 2026-06-21
**Fixed:** 2026-07-04

---

## Description

For 16-bit unsigned axes (e.g., `logicalMin=0, logicalMax=65535`), the VALUE column shows `0x8000` when the joystick is at maximum physical position, and the LIVE bar fills to 100%. The expected max value is `0xFFFF`.

## Expected Behavior

When a 16-bit unsigned axis is at maximum physical position, the VALUE column should display `0xFFFF` and the bar should normalize correctly to 100%.

## Actual Behavior

The VALUE column shows `0x8000` (32768) at max physical position (half of full static range). The bar fills to 100%, suggesting the normalization range is [0, 0x8000] instead of [0, 0xFFFF].

## Steps to Reproduce

1. Connect a controller with a 16-bit unsigned axis (e.g., `logical_min=0, logical_max=65535`).
2. Open HID Byte Mapping → Overview Table.
3. Move the joystick to maximum position.
4. Observe the VALUE column showing `0x8000` instead of `0xFFFF` with the bar at 100%.

## Environment

- OS: Windows 11
- Build: dev
- Controller: any with 16-bit unsigned HID axis

## Analysis

The overview table computes value from raw bytes:
```ts
const raw = (bytes[offset] ?? 0) | ((bytes[offset + 1] ?? 0) << 8);
```
then displays as `0x{value.toString(16).padStart(4, "0").toUpperCase()}`.

The bar normalization uses `logicalMax - logicalMin` as the range. If `logicalMax` from the HID descriptor is 0x7FFF (32767, the signed 16-bit max) rather than 0xFFFF (65535), then values > 32767 are clamped to 100% and the raw value 0x8000 is displayed but treated as full-range.

Root cause: `normalize_hid_value` used `logical_max` from the HID descriptor as-is. Two cases:
1. HID descriptor reports `LogicalMax = 0x7FFF` (signed 16-bit convention) for physically unsigned 0-65535 axes → normalization range was [0, 32767] instead of [0, 65535].
2. Windows HID API stores `LogicalMax = 65535` as `LONG` = `-1` → `max = -1.0` caused garbage normalization.

## Resolution (2026-07-04)

**Backend** (`hid_report_parser.rs:normalize_hid_value`): For unsigned axes (`logical_min >= 0`), compute effective max as `max(logical_max, (1 << bit_size) - 1)`. Handles both the signed-convention descriptor (0x7FFF → corrected to 65535) and the LONG wrapping (65535 → -1 → corrected to 65535).

**Frontend** (`overview-table.tsx`): Same logic applied to bar normalization via `effectiveMax = Math.max(logicalMax, 2^bitSize - 1)` for `bitSize >= 16`, so saved profiles with wrong `logical_max` also render correct bars.
