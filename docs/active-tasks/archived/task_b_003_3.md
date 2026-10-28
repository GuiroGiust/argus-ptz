# Task B-003-3 — HID report descriptor as primary discovery path

**Bug:** B-003
**Status:** in progress
**Plan:** `task_b_003_3_implementation_plan.md`
**Skill:** Windows Controller Integration

---

## Checklist

### Phase A — Backend: `hid_report_parser.rs` expansion

- [ ] **A1** — Expand `discover_profile()` to scan all UsagePages, not just 0x01. Add `button_count` discovery from UsagePage 0x09 (Button). Collect **all** Generic Desktop axes (not just whitelist).
- [ ] **A2** — Add `button_count: u16` field to `RuntimeProfile`. Add `all_axes: Vec<DiscoveredAxis>` (not filtered) or keep the existing filtered `axes` plus a raw catalog. Design decision: expose a `ui_axes` list for dropdowns (the directional axes) + `button_count` for info.
- [ ] **A3** — Verify `HidP_GetUsageValue` works for all discovered axes on real hardware (PS4, Xbox 360, Xbox One, Logitech).

### Phase B — Backend: `input_service_windows.rs` cleanup

- [ ] **B1** — Remove `KNOWN_PROFILES` constant and all static profile data:
  - `HidProfile` struct, `AxisDescriptor` struct, `AxisEncoding` enum
  - All axis descriptor arrays: `PS4_AXES`, `XBOX_360_STD_AXES`, `XBOX_360_S16_AXES`, `XBOX_360_3537_AXES`, `XBOX_ONE_AXES`, `GENERIC_8BIT_AXES`, `GENERIC_16BIT_AXES`, `PS4_UI_AXES`, `XBOX_UI_AXES`, `GENERIC_UI_AXES`
  - `extract_axis()`, `extract_all_axes()`, `match_profile()`
  - `ProfileSource::Static` variant (keep only `Dynamic`)
- [ ] **B2** — Make `discover_profile()` the **only** path — every device with `usage(1):usage(5)` goes through it. Remove the `match_profile()` branch entirely.
- [ ] **B3** — Simplify `ProfileSource` enum to only `Dynamic` (or remove it entirely and use `RuntimeProfile` directly). Update `HidPollEntry.source` accordingly.
- [ ] **B4** — Update `build_info_list()` to pass `button_count` to `ControllerInfo`.
- [ ] **B5** — Update `ControllerInfo` model (`camera.rs`) to include `button_count: u16`.
- [ ] **B6** — `cargo build` — 0 errors on Windows.
- [ ] **B7** — Test on real PS4 controller (054C:05C4). Verify axes populate, `HidP_GetUsageValue` succeeds for all axes.
- [ ] **B8** — Test on Xbox 360 (045E:028E). Verify.
- [ ] **B9** — Test on 3rd-party Xbox 360 (3537:1040). Verify.
- [ ] **B10** — Test on Xbox One / Series X (045E:02D1/0B12). Verify.

### Phase C — Frontend: TypeScript types update

- [ ] **C1** — Add `button_count: number` to `ControllerInfo` interface in `src/lib/constants.ts`.
- [ ] **C2** — Verify `AxisPayload` in `use-controller-poll.ts` still matches `AxisUpdate` struct.

### Phase D — Frontend: UI review

- [ ] **D1** — Review `ControllerRemapDialog`: currently shows `available_axes` in dropdowns (already dynamic). Verify it works correctly with runtime-discovered axis names (they come from `HID_USAGE_AXES` mapping — `left_x`, `left_y`, `lt`, `right_x`, `right_y`, `rt`). The dialog default profile hardcodes `pan=left_x, tilt=left_y, zoom=z_axis` with `invertTilt=true` — ensure `z_axis` exists in the discovered list or add fallback.
- [ ] **D2** — Add button count display to the dialog (show `X buttons` next to controller name or in info section).
- [ ] **D3** — Ensure `z_axis` is exposed as a synthetic axis in `RuntimeProfile.ui_axes` (it's computed from lt/rt).
- [ ] **D4** — Ensure `npm run build` succeeds with 0 errors.

---

## Verification

- [ ] Controller connects and appears in dropdown on first launch (no disconnect/reconnect needed)
- [ ] All axes show live values in `AxisValueIndicator` when sticks are moved
- [ ] Button count is displayed somewhere in the UI
- [ ] PS4 v2 (054C:09CC) works via runtime discovery (the `HID_USAGE_AXES` whitelist check: 0x30-0x35 are used for DS4 sticks and triggers as Generic Desktop)
- [ ] `z_axis` computed from lt/rt still works (Xbox controllers)
- [ ] Separate l2/r2 still works (PS4 controllers)
- [ ] Logs show "runtime-discovered" (not "opened from static profile")
- [ ] No `KNOWN_PROFILES` references remain in the codebase
