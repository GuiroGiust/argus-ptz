# Task B-003-2 — Fix axis values with hidapi (WGI bypass) + Axis Catalog

**Bug:** B-003
**Status:** V3 deployed — awaiting user verification
**Plan:** `task_b_003_2_implementation_plan.md`
**Skill:** Tauri Rust Architect

---

## Checklist

- [x] **Step 1** — Add `hidapi = "2"` to Cargo.toml, remove unused windows features
- [x] **Step 2** — Rewrite `input_service_windows.rs`: `RawGamepadPoller` → `HidPoller`
- [x] **Step 3** — Update `input_service.rs`: Windows uses HidPoller, non-Windows uses gilrs
- [x] **Step 4** — `cargo build` (0 errors), `npm run build` (0 errors)
- [x] **Step 4b** — Add 3537:1040 profile, add device listing logging, change retry to 3s
- [x] **Step 4c** — Fix byte offsets: discovered controller has NO report ID, axes at [0,1],[2,3],[6,7]
- [x] **Step 4d** — Refactor to axis descriptor catalog: per-controller extract_* replaced by data-driven AxisDescriptor system. All 6 axes (left_x, left_y, right_x, right_y, lt, rt) are parsed from HID reports. Pan/tilt/zoom now computed from active profile's axis mapping.
- [x] **Step 4e** — Wire axis mapping end-to-end: HidPoller reads active_profile, pans/tilts/zooms use profile.pan_axis/tilt_axis/zoom_axis. Frontend remap dialog shows live values from unsaved dropdown selection.
- [x] **Step 4f** — Add LT/RT trigger support for all controller profiles (byte offsets determined per standard HID report layouts).
- [x] **Step 4g** — Update derive_speed to handle all axis names (left_x, left_y, left_stick, right_stick, lt, rt).
- [x] **Step 4h** — Replace lt/rt with computed z_axis (combined trigger axis = rt - lt). Add ui_axes to HidProfile for dynamic frontend dropdowns. PS4 keeps separate l2/r2.
- [x] **Step 4i** — ControllerInfo.available_axes sent to frontend. Remap dialog builds dynamic axis options per controller.
- [ ] **Step 5** — User verifies axis values respond correctly

---

## Verification

- [x] `cargo build` — 0 errors on Windows
- [x] `npm run build` — 0 errors
- [ ] Zoom set to "Right X" → right stick left/right moves zoom bar
- [ ] LT/RT trigger values update in the AxisValueIndicator
- [ ] JoystickPreview dot moves with the pan/tilt axes selected in dropdown
- [ ] Focus loss does not interrupt axis polling (minimize/restore app)
- [ ] Diagnostic logging cleaned up (raw byte dump, device listing) after verified
