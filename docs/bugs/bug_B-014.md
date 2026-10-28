# Bug B-014 — Dpad neutral state not configurable in popover; HID Byte Mapping always sets logical [0,7] instead of detecting [1,8]

**Status:** fixed
**Priority:** high
**Component:** `hid_report_parser.rs` (discover_profile), `byte-cell-popover.tsx` (popover UI), `controller-byte-mapper.tsx`
**Opened:** 2026-06-21
**Fixed:** 2026-07-04

---

## Description

Two related issues:

1. **Frontend:** The bit-level popover does not allow the user to configure the neutral state (logical min/max) of a dpad. When configuring a hat switch dpad, the logical range is always displayed as [0,7] with no way to change it.

2. **Backend:** `discover_profile` in `hid_report_parser.rs` always sets `logical_min=0, logical_max=7` for hat switch dpads instead of using the actual `cap.LogicalMin`/`cap.LogicalMax` from the HID descriptor. This was partially fixed (uses actual cap values now for non-vendor paths), but the vendor profile pre-population for HID Byte Mapping still hardcodes [0,7] instead of propagating the detected range.

## Expected Behavior

- The popover should let the user change the dpad's logical min/max (neutral range bounds).
- When a hat switch is detected from the controller with `logical_min=1, logical_max=8` (Xbox 360 shifted hat), the pre-populated profile should preserve these values.

## Actual Behavior

- Pre-populated dpad entries always have `logical_min=0, logical_max=7`, even when the HID descriptor reports [1,8].
- The popover has no UI to adjust these values after naming.
- Xbox 360-style shifted hats (1=N, 8=NW, 0=neutral) are treated as standard hats, causing incorrect direction detection and neutral handling.

## Steps to Reproduce

1. Connect an Xbox 360 controller (or any controller with a shifted hat: `logical_min=1, logical_max=8`).
2. Open HID Byte Mapping → pre-populate named axes.
3. Observe the dpad entry has `logical_min=0, logical_max=7`.
4. Open the popover for the dpad cell — no UI exists to adjust the logical range.

## Environment

- OS: Windows 11
- Build: dev
- Controller: Xbox 360 3rd-party (3537:1040)

## Analysis

In `hid_report_parser.rs`, `discover_profile` maps `cap.LogicalMin`/`cap.LogicalMax` from the HID descriptor to the override. A previous fix made the `read_value` hat_direction path use the generic logical range, but the vendor fallback pre-population may still hardcode [0,7].

On the frontend side, `byte-cell-popover.tsx` has no inputs for `logicalMin`/`logicalMax` on dpad entries. Adding these controls and connecting them to the save path would allow the user to correct the range.

The `read_value` hat_direction path was fixed to use `axis.logical_min..axis.logical_max` generically (not hardcoded 0/7), but the vendor extraction path may still hardcode or not propagate the correct values.

## Resolution (2026-07-04)

**Popover UI** (`byte-cell-popover.tsx`): Replaced Min/Max number inputs with a single **Offset** field. The dpad range is always 8 values: `[offset, offset + 7]` (standard hat switches use 8 positions). Pre-populated from HID parser's `logical_min` (e.g., 0 for standard hat, 1 for Xbox 360 shifted hat). Falls back to 0 for new mappings. The `DpadArrows` preview and all arrow direction logic uses the corrected range.

**Save path** (`controller-byte-mapper.tsx:handleNameSave`): `handleNameSave` now accepts `logicalMin`/`logicalMax` from the popover and propagates them into the profile, instead of falling back to hardcoded `[0, 7]`.

**OverviewTable LIVE column** (`overview-table.tsx`): Dpad arrows and VALUE direction labels now use `adjusted = nibble - logicalMin` with idle detection (`nibble < logicalMin || nibble > logicalMax`), matching the `DpadArrows` logic in the popover.
