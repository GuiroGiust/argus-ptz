# Bug B-015 — Byte value not centered in byte table cell

**Status:** fixed
**Priority:** low
**Component:** `raw-bytes-grid.tsx`
**Opened:** 2026-06-21
**Fixed:** 2026-07-04

---

## Description

In the RawBytesGrid, the hex value text inside each byte cell is not visually centered — it is slightly offset. This is a cosmetic issue affecting the overall polish of the HID Byte Mapping UI.

## Expected Behavior

The hex value (e.g., `7F`, `00`, `FF`) should be perfectly centered both horizontally and vertically within each byte cell.

## Actual Behavior

The hex text appears slightly off-center, likely due to the monospace font not having equal bearing or missing explicit centering CSS (`text-align: center`, `flex` centering, or padding adjustments).

## Steps to Reproduce

1. Open HID Byte Mapping.
2. Observe any byte cell in the RawBytesGrid.
3. The hex text appears slightly off-center within its container.

## Environment

- OS: Windows 11
- Build: dev

## Analysis

CSS issue. Fix: added `text-align: center` to the byte `<td>` element in `raw-bytes-grid.tsx`.

## Resolution (2026-07-04)

**Frontend** (`raw-bytes-grid.tsx`): Added `text-center` class to byte `<td>` elements to center hex values horizontally within each cell.
