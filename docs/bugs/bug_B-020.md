# Bug B-020 — HID Byte Mapping performance drops with multiple report IDs

**Status:** fixed
**Priority:** medium
**Component:** `hid_report_parser.rs`, `controller-remap-dialog.tsx`
**Opened:** 2026-07-11
**Fixed:** 2026-07-11

---

## Description

When a controller has multiple report IDs, the `axes` Vec in `RuntimeHandle` grows large because each report ID contributes its own set of axis capabilities. This causes:

1. **Poll loop latency** — `extract_all()` calls `HidP_GetUsageValue` for every axis on every tick, even axes belonging to report IDs not present in the current report buffer. Failed calls waste CPU cycles.
2. **UI rendering** — The "Detected/Configured Capabilities" table renders all axis rows at once, which gets unwieldy with many report IDs.

## Expected Behavior

- Poll loop only processes axes relevant to the current report ID.
- The Detected Capabilities table paginates to a manageable number of rows per page (e.g., 4 rows at a time).

## Actual Behavior

- `extract_all()` iterates over all axes regardless of report ID, issuing `HidP_GetUsageValue` calls that fail for axes not in the current report buffer.
- The Detected Capabilities table renders every discovered axis in one long list.

## Steps to Reproduce

1. Connect a controller that uses multiple report IDs
2. Open Controller Remap dialog
3. Observe the long capabilities table
4. Observe increased poll loop latency in trace logs

## Environment

- OS: Windows 11
- Build: dev
- Controller: Any HID controller with multiple report IDs

## Analysis

- `hid_report_parser.rs` — `discover_profile()` adds axes from all report IDs into a single `axes` Vec without grouping by report ID.
- `hid_report_parser.rs` — `extract_all()` iterated every axis, calling `read_value()` which called `HidP_GetUsageValue` even when the report buffer doesn't contain that report ID's data.
- `controller-remap-dialog.tsx` — The Detected Capabilities table mapped over all axes without pagination.

## Resolution

1. **`extract_all` / dpad extract** — When multiple report IDs exist, only axes whose `report_id` matches `report[0]` are polled (`should_poll_axis` + `axes_for_report`). Unit tests cover the filter.
2. **Capabilities UI** — `CapabilitiesTable` paginates at **4 rows/page** with Prev/Next for both vendor-profile and HID auto-detect sources.

### Follow-up (2026-07-11) — still laggy multi-RID

Additional fixes for Controller Remap + HID Byte Mapper lag:

3. **`extract_for_control`** — When a vendor profile is loaded, the poll loop only evaluates **vendor-mapped** axes (byte offsets), not every HID value-cap via `HidP_GetUsageValue`.
4. **Raw report emit** — `controller-raw-report` only fires when bytes changed (or first few polls), cutting empty multi-RID spam.
5. **Axis events** — `controller-axis-changed` only after a successful HID read (non-empty axes).
6. **HID Byte Mapper** — Full report table restored (no byte pages); UI updates coalesced with `requestAnimationFrame`. Performance held by noise-mask + emit throttling + queue drain.
7. **HID queue drain** — Each poll drains queued reports and prefers the **primary/gamepad report ID** so high-rate secondary reports (touchpad/clocks) do not starve sticks.
8. **Noise mask** — Byte offsets that change nearly every poll are treated as noise (clocks); they no longer force full-rate raw UI emits / delta highlights.
