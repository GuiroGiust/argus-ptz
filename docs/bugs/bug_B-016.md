# Bug B-016 — Manual Dpad Offset defaults to 0 instead of HID parser's logical_min

**Status:** fixed
**Priority:** medium
**Component:** `controller-byte-mapper.tsx` (popover nibbleLogicalMin fallback)
**Opened:** 2026-07-04
**Fixed:** 2026-07-04

---

## Description

When a user deletes the auto-mapped Dpad (at the HID parser's detected byte offset) and manually re-creates it at a different byte/bit, the Offset field in the ByteCellPopover defaults to `0` instead of the HID parser's discovered `logical_min` for the hat switch.

## Expected Behavior

The Offset field should default to the hat switch's `logical_min` from the HID descriptor (e.g., `1` for Xbox 360 shifted hats, `0` for standard hats), regardless of which byte the user assigns the Dpad to.

## Actual Behavior

The Offset field shows `0` because the fallback chain never reaches the HID parser's hat switch `logical_min`:

```
nibbleLogicalMin = axEntry.mappingType === "dpad"
  ? axEntry.logicalMin    // ← only if already saved as dpad
  : dpadHidAxis?.logical_min  // ← only matches hat_direction at popoverOffset ≠ new byte
```

Since the new byte offset has no `hat_direction` axis, `dpadHidAxis` is `undefined` → falls to `0`.

## Steps to Reproduce

1. Connect a controller with a hat switch (e.g., Xbox 360 with `logical_min=1`).
2. Open HID Byte Mapping → auto-mapping detects the hat at its detected byte offset.
3. Delete the auto-mapped Dpad entry from the Overview Table.
4. Click a different byte → expand bits → set a bit as Dpad.
5. Observe the Offset field shows `0` instead of `1`.

## Environment

- OS: Windows 11
- Build: dev

## Analysis

Root cause: the `nibbleLogicalMin` prop passed to `ByteCellPopover` only consulted the HID parser's discovered axes when they matched `popoverOffset` AND had `hat_direction != null`. It had no mechanism to extract the hat switch's `logical_min` for a *different* byte offset.

Fix adds `defaultDpadLogicalMin` — a `useMemo` that iterates `selectedController.axes` and returns `logical_min` from the first axis with `hat_direction != null`. Used as the final fallback in the `nibbleLogicalMin` chain.

## Resolution (2026-07-04)

**`controller-byte-mapper.tsx`**: Added `defaultDpadLogicalMin` memo (extracts `logical_min` from the first hat switch axis). Widened `nibbleLogicalMin` fallback from `dpadHidAxis?.logical_min` to `dpadHidAxis?.logical_min ?? defaultDpadLogicalMin`.
