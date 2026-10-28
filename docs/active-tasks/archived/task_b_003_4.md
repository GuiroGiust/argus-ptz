# Task B-003-4 — PS4 axis values: vendor report fallback

**Bug:** B-003
**Status:** in progress
**Skill:** Windows Controller Integration

---

## Checklist

### Done

- [x] **A0** — Button counting via `HidP_GetButtonCaps` (Phase 7).
- [x] **A1** — Capabilities table in dialog with full axis detail.
- [x] **A2** — `HidD_GetInputReport(0x01)` added — PS4 returns `false`.
- [x] **A3** — `HidD_SetOutputReport(0x05)` init sequence — PS4 returns `false`.
- [x] **A4** — Discovery dump file (`hid_discovery_*.txt`) written to app data dir.
- [x] **A5** — Diagnosed root cause: PS4 only sends vendor report 0x11, which has NO HID value caps.
- [x] **B1** — Added `vendor_id: u16` + `product_id: u16` to `RuntimeProfile`.
- [x] **B2** — Pass VID:PID from `input_service_windows.rs` to `discover_profile()`.
- [x] **B3** — Replaced hardcoded `VENDOR_AXIS_LAYOUTS` const with external JSON profiles (`controller-profiles/`, embedded at compile time via `include_str!`, copied to app data dir on first run).
- [x] **B4** — Added `try_vendor_extract()` fallback in `read_value()`.
- [x] **B5** — Added PS4 DS4 v1 (054C:05C4) and v2 (054C:09CC) vendor layouts: LX@3, LY@4, RX@5, RY@6, lt@8, rt@9.
- [x] **B6** — `cargo check` — 0 errors.
- [x] **B7** — User test: stick axes WORK (non-zero), left Y display fixed.

### Remaining (not done)

- [x] **R1** — Removed hardcoded Y-axis normalization from `input_service_windows.rs`. Y-axis inversion is now handled solely by the profile's `invert_tilt` flag in `ptz_controller.rs::process_axis`. Backend passes raw values through without modification.
- [ ] **R2** — lt/rt (Z axis) still 0 — byte offsets 8/9 are wrong for this 3rd-party PS4 controller's triggers. Need to identify correct offsets by pressing L2/R2 and checking raw bytes.
- [x] **R3** — Profile files not written due to Windows ADS issue. Colon `:` in `054C:09CC.json` is the NTFS Alternate Data Stream delimiter — writes create a 0-byte file `054C` instead of the profile. Fixed: replaced `:` with `_` in filenames (`054C_09CC.json`), converted back to `VID:PID` key on load. Cleaned up corrupted files from `%APPDATA%\com.argus-ptz.app\controller-profiles\`.
- [ ] **R4** — Interactive axis/button mapping wizard requested (UI-driven mapping instead of config files).
- [ ] **R5** — Test other controllers: Xbox 360, Xbox One, Logitech.

### Cleanup

- [ ] **C1** — After user approval, update bug B-003 status to `fixed`.
- [ ] **C2** — Archive task_b_003_4 files to `docs/active-tasks/archived/`.
