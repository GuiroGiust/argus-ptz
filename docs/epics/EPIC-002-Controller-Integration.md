# EPIC-002 - Game Controller Integration & PTZ Loop

**Status:** ✅ Complete  
**Priority:** High  
**Estimated Effort:** 2 weeks  
**Dependencies:** EPIC-001  
**Last Updated:** 2026-11-10

> **Poll Interval Decision (B-006 fix):** The HID poll interval was reduced from 10ms (100 Hz) to 50ms (20 Hz) to align with the PTZ control loop rate. Original 10ms was unnecessarily fast — the PTZ loop runs at 20 Hz (50ms) and the curve engine interpolation handles smooth motion. 50ms reduces CPU usage, USB/BT bus contention, and Tauri IPC event pressure with no perceptible difference in controller responsiveness. 20ms (non-Windows gilrs poll) left unchanged.

## Description
This epic focuses on integrating native gamepad controllers. It implements a two-layer architecture:
- **Layer 1 (HID Byte Mapping):** Maps raw byte offsets in HID input reports to named axes/buttons via the `ControllerByteMapper` wizard. Supports controllers with vendor-specific report formats (e.g., PS4 DS4) where standard HID descriptor parsing fails.
- **Layer 2 (Controller Profile):** Maps named axes to PTZ controls with sensitivity curves (Linear, Exponential, Bezier), dead zones, invert, and a React mapping UI for customization.

Windows uses raw HID polling via `hidapi` + Win32 `HidP_*`. Non-Windows uses `gilrs` (WGI/Gamepad abstraction). Output is processed through an async PTZ control loop that applies curves and dispatches to transport instances.

## User Stories

### US-002-1: Gamepad Connection & Axis Polling ✅
**Status:** Complete  
**As a** camera operator  
**I want** to connect standard gaming controllers via USB/Bluetooth  
**So that** the application detects the device and maps joystick movement to PTZ command inputs.

**Acceptance Criteria:**
- [x] Connect/disconnect events for gamepads captured via `gilrs` in Rust.
- [x] Gamepad axis updates normalize to range [-1.0, 1.0] (Y-axes inverted to match camera conventions).
- [x] Rust sends normalized controller axis and button events to the React frontend.
- [x] Active controller assignments queryable via `list_controllers` command.

**Tasks:**

**Task 1.1 - Integrate `gilrs` Gamepad Crate** ✅
- Description: Configure the cargo dependencies and write the background task inside `InputService` to scan and list connected gamepad devices.
- Files: `src-tauri/Cargo.toml`, `src-tauri/src/services/input_service.rs` (new), `src-tauri/src/state.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/commands/controller_commands.rs`
- Dependencies: EPIC-001
- Acceptance: Running the app logs connected controllers on startup. `list_controllers` command returns devices.
- Estimated effort: S

**Task 1.2 - Establish High-Frequency Polling & Event Emitter** ✅
- Description: Implement the polling loop (~50Hz) using `thread::sleep(20ms)` to check axis values. Emits `controller-axis-changed` per gamepad and `controller-list-changed` with full device list. Y-axes inverted for camera conventions.
- Files: `src-tauri/src/services/input_service.rs`, `src-tauri/src/events.rs` (flattened, no nested module)
- Dependencies: Task 1.1
- Acceptance: Frontend receives normalized axis updates in real time. Full list sync prevents multi-controller corruption.
- Estimated effort: M

**Task 1.3 - Build useControllerPoll React Hook & Store Bridge** ✅
- Description: Create the Zustand `controller-store` and `useControllerPoll` hook. Listens for `controller-list-changed`, `controller-disconnected`, and `controller-axis-changed` events. Mounted at App root.
- Files: `src/stores/controller-store.ts` (new), `src/hooks/use-controller-poll.ts` (new), `src/App.tsx`, `src/lib/constants.ts`
- Dependencies: EPIC-001, Task 1.2
- Acceptance: Joystick axis state in Zustand updates on event emissions without main thread blocking.
- Estimated effort: S

**Task 1.4 - Play Windows System Sounds on Controller Connect/Disconnect** ✅
- Description: On live hotplug events, play `SystemDeviceConnect` and `SystemDeviceDisconnect` sounds via `PlaySoundW`. Connect sound only fires when the controller's display name matches a configured profile. Disconnect sound fires for any previously-connected configured controller.
- Files: `src-tauri/Cargo.toml`, `src-tauri/src/services/input_service.rs`
- Dependencies: Task 1.1
- Acceptance: Plugging a controller with a matching profile plays the Windows device connect sound. Unplugging it plays the disconnect sound. Unknown controllers produce no sound.
- Estimated effort: XS

---

### US-002-2: Active PTZ Control Loop & Curve Engine
**Status:** Complete
**As a** system  
**I want** to process joystick inputs through sensitivity curves and dead zones in a backend loop  
**So that** camera motion is smooth, precise, and responsive.

**Acceptance Criteria:**
- [x] PTZ loop runs in Rust at ~20Hz (50ms interval) to dispatch movement commands.
- [x] Dead zones filter out minor stick drift (inputs within 0.0 to 0.5 range).
- [x] Axis signals are scaled using Linear, Exponential, or custom Bezier equations.
- [x] Zero values send explicit stop command payload with debounces to prevent packet loss.

**Tasks:**

**Task 2.1 - Develop Rust Curve Engine Math** ✅
- Description: Implement the sensitivity calculations: Linear (passthrough), Exponential, and Bezier curve algorithms using Bernstein polynomials.
- Files to create/modify: `src-tauri/src/services/curve_engine.rs`
- Dependencies: EPIC-001
- Acceptance: Unit tests verify calculations across coordinates (-1.0, 0, 0.5, 1.0).
- Estimated effort: S

**Task 2.2 - Build Async PtzController Loop** ✅
- Description: Create the async scheduler loop reading joystick state, applying active curve calculations, and outputting to transport instances.
- Files to create/modify: `src-tauri/src/services/ptz_controller.rs`
- Dependencies: Task 2.1, EPIC-001
- Acceptance: Verified output to mock transport registers expected command rates.
- Estimated effort: M

---

### US-002-3: Controller Remap Dialog & Bezier Editor
**Status:** Complete
**As a** camera operator  
**I want** to customize button mappings, dead zones, and edit Bezier curves interactively  
**So that** I can calibrate the controller behavior for specific cameras or personal preferences.

**Acceptance Criteria:**
- [x] Dialog lists active controllers and mapping assignments.
- [x] Interactive SVG Bezier editor renders curves based on draggable control points.
- [x] Custom profile settings save to local files and persist on reboot.
- [x] Live axis feedback shows joystick values in real time within the dialog.
- [x] Zoom bar provides visual zoom feedback and draggable interaction.

**Tasks:**

**Task 3.1 - Create ControllerRemapDialog Layout** ✅
- Description: Build the main dialog UI to select controller profiles and trigger mapping updates.
- Files to create/modify: `src/components/controller/controller-remap-dialog.tsx`
- Dependencies: EPIC-001
- Acceptance: Dialog renders controls and allows selecting a device profile.
- Estimated effort: S

**Task 3.2 - Build Interactive SVG Bezier Curve Editor** ✅
- Description: Build an SVG-based interactive canvas rendering the Bezier curve, allowing control points dragging, and updating parameters in the profile.
- Files to create/modify: `src/components/controller/bezier-curve-editor.tsx`
- Dependencies: Task 3.1
- Acceptance: Graph renders, handles dragging P1/P2 smoothly, and prints evaluated coordinate results.
- Estimated effort: M

**Task 3.3 - Add Profile Loading & Save persistence** ✅
- Description: Bind frontend profiles to tauri backend file loading and saving.
- Files to create/modify: `src-tauri/src/commands/controller_commands.rs`, `src/stores/controller-store.ts`
- Dependencies: Task 3.1
- Acceptance: Profiles successfully write to disk and reload on request.
- Estimated effort: S

**Task 3.4 - Live Axis Feedback, Zoom Bar & AxisValueIndicator** ✅
- Description: Add real-time axis value indicators to AxisRow, zoom bar to JoystickPreview, fix speed bar direction, and wire live values into PtzControlPanel.
- Files to create/modify: `src/components/controller/axis-value-indicator.tsx` (new), `src/components/ptz/joystick-preview.tsx`, `src/components/controller/controller-remap-dialog.tsx`, `src/components/ptz/ptz-control-panel.tsx`
- Dependencies: Task 3.1, Task 3.3
- Acceptance: AxisValueIndicator shows live joystick values; zoom bar renders and is draggable; TypeScript and Rust compile with 0 errors.
- Estimated effort: S

---

### US-002-4: Controller HID Byte Mapping (ControllerByteMapper)
**Status:** Complete
**As a** user  
**I want** to map raw HID report byte offsets to named axes/buttons through an interactive wizard  
**So that** controllers with vendor-specific report formats (like PS4 DS4) are supported without manual JSON editing.

**Acceptance Criteria:**
- [x] Raw HID report bytes displayed in a live hex grid with delta highlighting.
- [x] Changing bytes pulse/highlight, helping the user identify active axes.
- [x] Clicking a byte opens an inline popup to assign a name (with common name suggestions).
- [x] Overview table shows all named mappings with live value bars.
- [x] Vendor profiles saved to `app_data_dir/controller-profiles/{VID}_{PID}.json`.
- [x] `ControllerRemapDialog` (Layer 2) shows gate message when `has_vendor_profile == false`, directing the user to the mapper.
- [x] Existing vendor profiles can be loaded and edited.

**Tasks:**

**Task 4.1 — Backend: Raw report event & vendor profile commands** ✅
- Description: Emit `controller-raw-report` event from the HID poll loop (~20Hz). Add `has_vendor_profile`, `load_vendor_profile`, `save_vendor_profile`, `list_common_axis_names` Tauri commands.
- Files: `src-tauri/src/services/input_service_windows.rs`, `src-tauri/src/commands/controller_commands.rs`, `src-tauri/src/models/camera.rs`, `src-tauri/src/services/hid_report_parser.rs`
- Dependencies: EPIC-001
- Acceptance: `controller-raw-report` fires with bytes + deltas. Commands create/read/check vendor profiles on disk. `cargo check` passes.
- Estimated effort: M

**Task 4.2 — Frontend: RawBytesGrid & ByteCellPopover** ✅
- Description: React components for the live hex grid with delta highlighting. `RawBytesGrid` renders bytes as cells with dynamic coloring (pulse on change). `ByteCellPopover` opens inline on click with name input + suggestions dropdown.
- Files: `src/components/controller/raw-bytes-grid.tsx` (new), `src/components/controller/byte-cell-popover.tsx` (new)
- Dependencies: Task 4.1
- Acceptance: Grid renders raw bytes from `controller-raw-report` event. Changing cells pulse visually. Clicking opens the popover.
- Estimated effort: M

**Task 4.3 — Frontend: OverviewTable & ControllerByteMapper dialog** ✅
- Description: Overview table of named mappings with live value bars. `ControllerByteMapper` dialog/wizard wrapping the grid + overview table + save button. Gate existing `ControllerRemapDialog` behind `has_vendor_profile`.
- Files: `src/components/controller/overview-table.tsx` (new), `src/components/controller/controller-byte-mapper.tsx` (new), `src/components/controller/controller-remap-dialog.tsx` (modify), `src/stores/controller-store.ts` (modify)
- Dependencies: Task 4.2
- Acceptance: Overview table shows named offsets with live values. Saving creates a valid JSON profile file. Dialog gating works.
- Estimated effort: M

---

---

### US-002-5: Flexible Byte Mapping for Diverse Controller Layouts ✅
**Status:** Complete  
**As a** user with a non-standard controller (e.g., Xbox 360 3rd-party with 16-bit axes, unusual HID layout)  
**I want** the HID Byte Mapper to correctly detect, display, and persist multi-byte axes and non-standard dpad encodings  
**So that** any USB HID gamepad with a unique report format can be mapped through the wizard without manual JSON editing.

**Acceptance Criteria:**
- [x] `try_vendor_extract` reads `bit_size` bytes from the report (1 or 2) and calls `normalize_hid_value` with the real bit size.
- [x] Profile save includes `bit_size` in each `VendorAxisDef` entry.
- [x] Frontend pre-population tags each axis with its `bit_size` from the HID descriptor.
- [x] Overview table displays multi-byte values correctly (reads 2 bytes for 16-bit axes, formats as 4 hex digits).
- [x] Dpad supports two encoding modes: `"hat"` (standard rotational 0-7) and `"bitfield"` (individual bits per direction, like Xbox 360).
- [x] For bitfield dpads, each direction has its own bit position and is decoded independently (multi-direction combos work).
- [x] Byte Mapper popover allows user to configure bit_size (8/16) and dpad encoding type when naming a cell.
- [ ] Xbox 360 3rd-party (3537:1040) works end-to-end through the Byte Mapper wizard.

**Tasks:**

**Task 5.1 — Backend: Add `bit_size` to `VendorAxisDef` / `VendorOverride`** ✅
- Description: Add `#[serde(default = "default_bit_size")] pub bit_size: u16` to `VendorAxisDef` (default 8). Add matching field to `VendorOverride`. Update `discover_profile` to pass `bit_size` when building overrides from saved profiles.
- Files: `src-tauri/src/models/camera.rs`, `src-tauri/src/services/hid_report_parser.rs`
- Dependencies: None
- Acceptance: `VendorProfile` JSON can be saved/loaded with `bit_size` field. Old profiles without `bit_size` default to 8.
- Estimated effort: XS

**Task 5.2 — Backend: Fix `try_vendor_extract` for multi-byte axes** ✅
- Description: Read `bit_size` bytes from the report (1 or 2 depending on bit_size). Assemble as `u16` in little-endian order. Call `normalize_hid_value` with the actual `bit_size` instead of hardcoded 8. Non-axis (button/dpad bit) paths unchanged.
- Files: `src-tauri/src/services/hid_report_parser.rs`
- Dependencies: Task 5.1
- Acceptance: `try_vendor_extract` reads correct number of bytes for 16-bit axes. `cargo test` passes.
- Estimated effort: S

**Task 5.3 — Frontend: `bit_size` in pre-population, state, and popover** ✅
- Description: Read `ax.bit_size` during pre-population. Tag each named axis entry with `bit_size`. Add bit_size toggle (8/16) to `ByteCellPopover` name dialog. Include `bit_size` in save output. Update `VendorAxisDef` TS interface with `bit_size?: number`.
- Files: `src/components/controller/controller-byte-mapper.tsx`, `src/components/controller/byte-cell-popover.tsx`, `src/lib/constants.ts`
- Dependencies: Task 5.2
- Acceptance: Pre-populated axes show correct bit_size. Popover allows toggling 8/16. Saved profile JSON includes `bit_size`. `tsc --noEmit` passes.
- Estimated effort: S

**Task 5.4 — Frontend: Multi-byte display in OverviewTable** ✅
- Description: For namedAxes entries with `bit_size > 8`, read 2 bytes from the raw report (`bytes[offset] | (bytes[offset+1] << 8)`) for the VALUE column. Format as 4 hex digits. Use full 16-bit range for the value bar normalization. Show `16bit` type badge.
- Files: `src/components/controller/overview-table.tsx`, `src/components/controller/controller-byte-mapper.tsx`
- Dependencies: Task 5.3
- Acceptance: Overview table shows correct 16-bit values when raw bytes are received. Value bar reflects full axis range.
- Estimated effort: S

**Task 5.5 — Backend: Configurable dpad encoding (hat vs bitfield)** ✅
- Description: Add `encoding` field to `VendorDpadDef` with two variants: `"hat"` (current rotational, default) and `"bitfield"` (individual bits per direction). For hat: existing nibble-read logic unchanged. For bitfield: each expanded `VendorOverride` gets its direction-specific `bit_index` instead of sharing `dpad.bit_index`. `try_vendor_extract` dpad branch reads a single bit when mapping_type is `"dpad"` and encoding is `"bitfield"`.
- Files: `src-tauri/src/models/camera.rs`, `src-tauri/src/services/hid_report_parser.rs`
- Dependencies: Task 5.1
- Acceptance: Dpad with `"bitfield"` encoding works with Xbox 360 3rd-party where each direction is an independent bit. Nibble offset is per-direction.
- Estimated effort: M

**Task 5.6 — Frontend: Dpad encoding configuration in Byte Mapper** ✅
- Description: When user sets mapping_type to "dpad" in the ByteCellPopover, show encoding selector (hat/bitfield). For hat: nibble offset remains the current behavior. For bitfield: show 4 direction inputs (Up/Right/Down/Left) where each direction has its own bit position selector. Save encoding type in `VendorDpadDef`. Load and reconstruct on edit. Expand to 4 VendorOverrides correctly in save path based on encoding.
- Files: `src/components/controller/byte-cell-popover.tsx`, `src/components/controller/controller-byte-mapper.tsx`, `src/lib/constants.ts`
- Dependencies: Task 5.3, Task 5.5
- Acceptance: User can configure a bitfield dpad in the mapper UI. Profile JSON saves encoding type. `tsc --noEmit` passes.
- Estimated effort: M

**Task 5.7 — Frontend: Bitfield dpad display in OverviewTable** ✅
- Description: For dpad entries with `"bitfield"` encoding, show each direction as an independent ON/OFF indicator (4 checkboxes or dots) instead of the hat compass. The bitfield dpad row should still be grouped (single row, 4 indicators side by side).
- Files: `src/components/controller/overview-table.tsx`
- Dependencies: Task 5.6
- Acceptance: Bitfield dpad shows 4 live direction states in the OVERVIEW table. `tsc --noEmit` passes.
- Estimated effort: XS

**Task 5.8 — Backend+Frontend: RawBytesGrid highlight for 16-bit paired bytes** ✅
- Description: When a named axis has `bit_size > 8`, highlight its start byte AND the next byte in the RawBytesGrid to indicate they form a 16-bit pair. Optionally show a bracket/merge indicator between the two byte cells.
- Files: `src/components/controller/raw-bytes-grid.tsx`, `src/components/controller/controller-byte-mapper.tsx` (pass namedAxes bit_size info to grid)
- Dependencies: Task 5.3
- Acceptance: Grid visually marks byte pairs for 16-bit axes. User can identify which two bytes belong together.
- Estimated effort: S

---

### US-002-6: Guided Controller Setup Wizard
**Status:** Complete
**As a** user setting up a new controller for the first time
**I want** a step-by-step wizard that automatically detects axes, dpad, and buttons from raw HID reports
**So that** I don't need to manually inspect hex bytes to create a vendor profile.

**Acceptance Criteria:**
- [x] Wizard accessible via "Setup Wizard" button when `has_vendor_profile == false` in ControllerRemapDialog gate screen.
- [x] Step 0: Idle calibration collects 2s of raw bytes, identifies noisy bits, shows count.
- [x] Step 1: Detects each axis by largest range (min/max over 2s sampling). LIVE bar preview persists during verification. User names (suggestions minus dpad names). Bit size trusted from HID parser (no auto 16-bit heuristic). INV toggle available.
- [x] Step 2: Detects dpad by finding 4 consecutive bits where ALL bits toggled (individual bit change analysis), eliminating overlapping-window false positives. Preview uses shared `DpadArrows` SVG component (diagonal direction support). Manual Offset field for `logicalMin` override. INV toggle available.
- [x] Step 3: Detects each button by single-bit XOR change. Waits for press+release before confirming. Shows live ON/OFF indicator during verification. User names/skips. "Finish" ends early.
- [x] Step 4: Review summary table, profile name (pre-filled `display_name`). "Save & Close" invokes `save_vendor_profile`. "Edit in Byte Mapper" saves then opens mapper for review.
- [x] Wizard saves a valid `VendorProfile` JSON identical in structure to what the Byte Mapper produces.
- [x] `tsc --noEmit` passes with 0 errors. No new Rust commands needed — all frontend-only.

**Tasks:**

**Task 6.1 — Build Guided Controller Setup Wizard** ✅
- Description: Create the 5-step wizard component (`controller-setup-wizard.tsx`) with sub-components for idle calibration, axis detection, dpad detection, button detection, and review/save. Add "Setup Wizard" button to `ControllerRemapDialog` gate screen. All detection logic uses `controller-raw-report` event (frontend-only). Includes US-002-5 scope: 16-bit axis detection and dpad encoding detection.
- Files: `src/components/controller/controller-setup-wizard.tsx` (new), `src/components/controller/wizard-step-idle.tsx` (new), `src/components/controller/wizard-step-axis.tsx` (new), `src/components/controller/wizard-step-dpad.tsx` (new), `src/components/controller/wizard-step-button.tsx` (new), `src/components/controller/wizard-step-review.tsx` (new), `src/components/controller/controller-remap-dialog.tsx` (modify), `src/lib/constants.ts` (modify)
- Dependencies: EPIC-002 US-002-4 (Byte Mapper + save_vendor_profile command), US-002-5 (16-bit axis + dpad encoding), B-016 fix (defaultDpadLogicalMin)
- Acceptance: Wizard completes all 5 steps for a physical controller. Generated `VendorProfile` JSON saves correctly. `has_vendor_profile` flips to `true`. `tsc --noEmit` passes.
- Estimated effort: M

**Task 6.2 — Refine wizard detection: range-based axis, bit-toggling dpad, press+release** ✅
- Description: Replace axis sustained-delta counting with range-based sampling (min/max per byte over 2s). Replace dpad nibble-analysis with per-bit toggle tracking — finds 4 consecutive bits where ALL bits changed. Extract shared detection utilities. Add INV toggle, Skip button, Offset field. Extract shared `DpadArrows` component. Back/Skip buttons available on both idle and verify screens.
- Files: `src/components/controller/wizard-step-axis.tsx` (modify), `src/components/controller/wizard-step-dpad.tsx` (modify), `src/components/controller/wizard-step-button.tsx` (modify), `src/components/controller/dpad-arrows.tsx` (new), `src/lib/detection-utils.ts` (new)
- Dependencies: US-002-6 Task 6.1
- Acceptance: All three detection steps work end-to-end. Dpad correctly identifies hat position (bits 2–5 vs 1–4). Live previews update during verification. Back/Skip buttons available in idle and verify modes. `tsc --noEmit` passes.
- Estimated effort: M

---

---

### US-002-7: Button Action Mapping
**Status:** Done (updated 2026-07-11 — combo Button 1 / Button 2 UX)
**As a** camera operator
**I want** to assign camera actions (preset recall, focus, exposure, camera select) to controller buttons
**So that** I can operate the PTZ system entirely from the gamepad.

**Acceptance Criteria:**
- [x] ControllerRemapDialog shows a compact editable **table** for button mappings (clickable cells/dropdowns).
- [x] Columns: **Action**, **Button 1**, **+**, **Button 2**, **Record** (labels; fields map to `primary_button` / `secondary_button` in the profile).
- [x] Named buttons / axes for remap inputs come **only** from the VendorProfile (Layer 1). Last Button, Record, Button 1/2 dropdowns, and Pan/Tilt/Zoom axis dropdowns ignore raw HID auto-detect names.
  - **Removed (#29):** bundled DS4 vendor profiles (`054C_05C4.json`, `054C_09CC.json`) are no longer shipped (DS4-BUILTIN-OFF `38c83b5`); DS4 is mapped like any other controller (runtime discovery or the wizard). New profiles no longer auto-fill axis sources; Pan/Tilt/Speed/Zoom axes start empty (—) until the user picks one (AUTOGUESS-OFF `f223043`).
- [x] D-pad directions are listed as individual buttons in 8-way form (`dpad_up`, `dpad_up_left`, `dpad_down_right`, …); hat/bitfield presses emit the same names for Record / actions.
- [x] **Detected/Configured Capabilities** shows vendor-profile mappings when a profile exists; otherwise shows HID auto-detected caps.
- [x] Action selector includes DEFAULT_ACTIONS (camera select, next/prev, preset load/save, focus, exposure).
- [x] Fixed rows **Combination Button 1** / **Combination Button 2** assign physical buttons used as combo modifiers.
- [x] **Button 2** is disabled unless **Button 1** is one of those combo-modifier buttons; when enabled, a **+** is shown between fields.
- [x] **Record** never completes on an isolated combo-modifier press — waits for a second press (e.g. `L1 + X`, `R1 + Circle`, `L1 + R1`). Non-modifier presses assign Button 1 alone.
- [x] Backend `button_action_service` dispatches using `primary_button` + optional `secondary_button` combos.
- [x] Mappings stored in `ControllerProfile.mappings` and persist through save/load.
- [x] `cargo clippy` + `tsc --noEmit` pass.

**Tasks:**

**Task 7.1 — Backend: Button action dispatch service**
- Description: Create `button_action_service.rs` that reads `active_profile.mappings` for the controller, maps button_name to action, and dispatches via CameraManager commands (select_camera, recall_preset, save_preset, focus, exposure). Support `primary_button` + `secondary_button` combos. Called from the HID poller on button press events.
- Files: `src-tauri/src/services/button_action_service.rs` (new), `src-tauri/src/services/mod.rs` (add module), `src-tauri/src/lib.rs` (register)
- Dependencies: US-002-10 (profile activation — active_profile must be set)
- Acceptance: Unit test verifies dispatch for 3+ action types. `cargo test` + `cargo clippy` pass.
- Estimated effort: M

**Task 7.2 — Frontend: Editable button mapping grid**
- Description: Compact table UI. Each action row: Action dropdown, **Button 1** (`primary_button`), **+** separator when combo-capable, **Button 2** (`secondary_button`, only active when Button 1 is a Combination Button 1/2 physical key). Combo-definition rows only set Button 1. "+ Add Mapping" button. Wire to `ControllerProfile.mappings`.
- Files: `src/components/controller/controller-remap-dialog.tsx` (modify), `src/lib/constants.ts` (`COMBO_ACTIONS`, `DEFAULT_ACTIONS`)
- Dependencies: Task 7.1, US-002-9 (vendor profile axis/button names loaded)
- Acceptance: User can create/edit/delete mappings; Button 2 gated correctly; save/load. `tsc --noEmit` passes.
- Estimated effort: M

**Task 7.3 — Frontend: Record/learn mode**
- Description: Per-row "Record" control. Combo-modifier presses (keys assigned to Combination Button 1/2) set pending Button 1 and keep listening for Button 2; never finish on that press alone. Completing a combo fills both fields. Non-modifier press fills Button 1 only. Highlight + status text while listening.
- Files: `src/components/controller/controller-remap-dialog.tsx` (modify)
- Dependencies: Task 7.2
- Acceptance: Combos like `L1 + X` / `L1 + R1` record correctly; isolated combo mods do not. `tsc --noEmit` passes.
- Estimated effort: S

---

### US-002-8: Speed Axis Selection UI
**Status:** Done
**As a** camera operator
**I want** to configure `panTiltSpeedAxis` and `zoomSpeedAxis` in the Axis Configuration section
**So that** I can control movement speed independently from direction.

**Acceptance Criteria:**
- [x] Two dropdowns added in Axis Configuration: "Pan/Tilt Speed Axis" and "Zoom Speed Axis".
- [x] Each dropdown is populated with all available axis names (HID-detected + VendorProfile keys).
- [x] Live value indicator shows the current raw axis value next to each speed selector.
- [x] Selected values persist in `ControllerProfile.pan_tilt_speed_axis` and `zoom_speed_axis`.
- [x] HID poller reads speed axis values from the active profile and populates `JoystickValues.pan_speed` and `zoom_speed`.
- [x] PTZ control loop applies speed values to command dispatch.
- [x] `cargo clippy` + `tsc --noEmit` pass.

**Tasks:**

**Task 8.1 — Frontend: Speed axis dropdowns + live indicators**
- Description: Add "Pan/Tilt Speed Axis" and "Zoom Speed Axis" rows in the Axis Configuration section of ControllerRemapDialog. Each row: axis name dropdown (same source as Pan/Tilt/Zoom dropdowns) + live value bar. Wire to `DialogProfile.pan_tilt_speed_axis` / `zoom_speed_axis`. Persist on save/load.
- Files: `src/components/controller/controller-remap-dialog.tsx` (modify)
- Dependencies: None (profile save/load already works)
- Acceptance: Speed axis dropdowns render with available axes. Selected value persists through save/load. `tsc --noEmit` passes.
- Estimated effort: S

**Task 8.2 — Backend: Speed axis routing through HID poller + PTZ controller**
- Description: In `input_service_windows.rs`, read `active_profile.pan_tilt_speed_axis` and `zoom_speed_axis`, extract raw values from named axes, populate `JoystickValues.pan_speed` / `zoom_speed`. In `ptz_controller.rs`, use `pan_speed` and `zoom_speed` in command dispatch (they already exist in the struct but are zero-filled).
- Files: `src-tauri/src/services/input_service_windows.rs` (modify), `src-tauri/src/services/ptz_controller.rs` (review)
- Dependencies: US-002-10 (profile activation — active_profile must be set)
- Acceptance: Setting a speed axis produces non-zero `pan_speed` / `zoom_speed` in `JoystickValues`. `cargo clippy` passes.
- Estimated effort: S

---

### US-002-9: Re-run Quick Setup Affordance
**Status:** Complete
**As a** user who already has a vendor profile
**I want** to re-run the Quick Setup wizard to refine the detected axes/buttons
**So that** I can improve detection without manually editing bytes.

**Acceptance Criteria:**
- [x] "Re-run Quick Setup" button visible in ControllerRemapDialog Device section when `has_vendor_profile == true`.
- [x] Wizard pre-populates with existing VendorProfile data (named axes, dpads, buttons, inverted flags, bit sizes) — skips to Review step.
- [x] On save, the wizard overwrites the existing vendor profile (same VID:PID → same file, already worked).
- [x] `tsc --noEmit` passes.

**Note:** Button intentionally omitted from Byte Mapper header; users access re-run from the Controller Remap screen's Device section.

**Tasks:**

**Task 9.1 — Frontend: Pre-populate wizard from existing vendor profile**
- Description: When opening the wizard for a controller that already has a vendor profile, load it via `load_vendor_profile`. Pass the existing axes/dpads/buttons into the wizard's detection steps as pre-populated defaults. The axis detection step recognizes already-named axes and skips re-detection for them. The review step shows existing data merged with any new detections. On save, call `save_vendor_profile` with the same VID:PID (overwrite).
- Files: `src/components/controller/controller-setup-wizard.tsx` (modify), `src/components/controller/wizard-step-axis.tsx` (modify), `src/components/controller/wizard-step-review.tsx` (modify)
- Dependencies: None (wizard + vendor profile commands exist)
- Acceptance: Opening the wizard with an existing profile shows pre-populated data. Save overwrites the existing file. `tsc --noEmit` passes.
- Estimated effort: S

**Task 9.2 — Frontend: Quick Setup button in gate + Byte Mapper**
- Description: In the ControllerRemapDialog gate screen (when `has_vendor_profile == false`), the "Setup Wizard" button already exists. When `has_vendor_profile == true`, add a second "Re-run Quick Setup" button alongside "Edit in Byte Mapper". Also add it to the `ControllerByteMapper` toolbar.
- Files: `src/components/controller/controller-remap-dialog.tsx` (modify), `src/components/controller/controller-byte-mapper.tsx` (modify)
- Dependencies: Task 9.1
- Acceptance: "Re-run Quick Setup" button visible when profile exists. Opens pre-populated wizard. `tsc --noEmit` passes.
- Estimated effort: XS

---

### US-002-10: Profile Activation Pipeline
**Status:** Complete
**As** the system
**I want** to automatically activate the correct controller profile when a configured controller connects, when the user selects a profile from the dropdown, or when a profile is loaded
**So that** named axes are mapped to PTZ controls without any manual "activate" step.

**Acceptance Criteria:**
- [x] `set_active_profile(controller_id, profile_name)` backend command stores a `ControllerProfile` into `AppState.active_profiles: HashMap<String, ControllerProfile>` (keyed by controller_id).
- [x] On controller connect: if a profile matching its `display_name` exists on disk, auto-activate it.
- [x] On profile dropdown selection in ControllerRemapDialog: auto-activate the selected profile.
- [x] On "Load" button: auto-activate the loaded profile.
- [x] HID poller reads the per-controller active profile to map named axes → `JoystickValues`.
- [x] PTZ control loop reads the active profile and applies curves/dead zones/inversion.
- [x] On controller disconnect, its active profile entry is removed from the map.
- [x] `cargo clippy` + `tsc --noEmit` pass.

**Tasks:**

**Task 10.1 — Backend: Per-controller active profile storage + auto-activation**
- Description: Change `AppState.active_profile: Arc<RwLock<Option<ControllerProfile>>>` to `active_profiles: Arc<RwLock<HashMap<String, ControllerProfile>>>`. Add `set_active_profile(controller_id, profile_name)` command that loads profile from disk and inserts into map. Add `clear_active_profile(controller_id)`. On controller connect (in `input_service_windows.rs`), auto-activate if a profile exists on disk matching the controller's `display_name`. On disconnect, clear. Fix HID poller to look up per-controller profile instead of `unwrap_or_default()`. Fix PTZ controller to use the per-controller profile.
- Files: `src-tauri/src/state.rs` (modify type), `src-tauri/src/commands/controller_commands.rs` (add/set_active_profile, clear_active_profile), `src-tauri/src/services/input_service_windows.rs` (modify poller + connect/disconnect handlers), `src-tauri/src/services/ptz_controller.rs` (modify profile lookup), `src-tauri/src/lib.rs` (register new commands), `src/lib/constants.ts` (add COMMAND constants)
- Dependencies: None (standalone backend change)
- Acceptance: `set_active_profile` stores profile. HID poller reads per-controller profile and produces non-zero `JoystickValues`. Auto-activate fires on connect. `cargo clippy` passes.
- Estimated effort: M

**Task 10.2 — Frontend: Auto-activate on profile select/load + active indicator**
- Description: In `controller-remap-dialog.tsx`, after profile Load or dropdown select, call `set_active_profile`. Add `activeProfileId: string | null` per `activeControllerId` in `useControllerStore`. Show a green "Active" badge next to the active profile in the dialog. Show active profile name in `PtzControlPanel`.
- Files: `src/stores/controller-store.ts` (modify), `src/components/controller/controller-remap-dialog.tsx` (modify), `src/components/ptz/ptz-control-panel.tsx` (modify)
- Dependencies: Task 10.1
- Acceptance: Selecting/loading a profile auto-activates it. Active badge shown in dialog and control panel. `tsc --noEmit` passes.
- Estimated effort: M

---

### US-002-11: Speed Axis Dead Zone & Sensitivity Curve ✅
**Status:** Complete
**As a** camera operator
**I want** dead zone filtering and sensitivity curves applied to the Pan/Tilt Speed and Zoom Speed axes
**So that** speed control feels precise and natural — small accidental trigger movements are filtered out, and the speed response follows a predictable curve.

**Acceptance Criteria:**
- [x] `ControllerProfile` stores `pan_tilt_speed_dead_zone`, `pan_tilt_speed_curve`, `pan_tilt_speed_bezier`, `zoom_speed_dead_zone`, `zoom_speed_curve`, `zoom_speed_bezier` fields (defaults: dead_zone=0.0, curve=Linear, bezier=identity).
- [x] `derive_speed` and `derive_zoom_speed` in `ptz_controller.rs` apply dead zone filter (`abs(value) < dead_zone → 0.0`) and curve (Linear/Exponential/Bezier) to the raw speed axis value before multiplying by `default_speed`. *(As-built, #28 `0c34dcd`: `resolve_speed_mult` at `src-tauri/src/services/ptz_controller.rs` l139–159 applies dead zone then `curve_engine::apply_curve`; a press at or under the dead zone falls back to the default multiplier instead of 0. Callers `derive_speed` l161–178, `derive_zoom_speed` l180–197; tests `speed_curve_*` l660–804.)*
- [x] Speed axis dead zone uses the same [0, 0.5] range slider as control axes.
- [x] Speed axis curve selector offers Linear/Exponential/Bezier options with Bezier editor.
- [x] All new fields serialize through profile save/load roundtrip.
- [x] `cargo clippy` + `tsc --noEmit` pass.

**Tasks:**

**Task 11.1 — Backend: Speed axis dead zone + curve processing**
- Description: Add 6 new fields to `ControllerProfile` in the Rust model. Add `process_speed_axis` helper to `ptz_controller.rs` that applies dead zone + curve to unipolar (abs) speed values. Update `derive_speed` and `derive_zoom_speed` to use it. Existing `curve_engine::apply_curve` handles positive [0,1] input correctly as-is.
- Files: `src-tauri/src/models/camera.rs`, `src-tauri/src/services/ptz_controller.rs`
- Dependencies: US-002-2 (curve engine exists), US-002-8 (speed axis routing exists)
- Acceptance: Speed axis values pass through dead zone filter and curve. `cargo clippy` + `cargo test` pass.
- Estimated effort: S

**Task 11.2 — Frontend: Speed axis dead zone + curve UI**
- Description: Add matching 6 fields to `ControllerProfile` TS interface and `DialogProfile`. Update `defaultProfile()`, save/load/auto-activate mappings. In `LiveAxisContent`, remove `hideDeadZone` from speed axis `AxisRow`, add dead zone slider (0–0.5). Add `CurveRow` for each speed axis (Linear/Exponential/Bezier + Bezier editor). Keep `hideInvert` (speed is magnitude-only).
- Files: `src/lib/constants.ts`, `src/components/controller/controller-remap-dialog.tsx`
- Dependencies: Task 11.1
- Acceptance: Speed axis rows show dead zone slider + curve selector + Bezier editor. Values persist through save/load. `tsc --noEmit` passes.
- Estimated effort: S

---

## Verification Plan

### Self-Annealing & Constraints
- **Self-Annealing:** If failures occur, diagnose honestly, fix the root cause, and update documentation (ROADMAP or Spec).
- **Performance:** Respect the memory budget (<250 MB) and latency targets (<100ms PTZ).


### Automated Tests
- **Rust Math:** Unit tests for all sensitivity curves in `curve_engine.rs`.
- **Serialization:** Profile parser checks for legacy mappings and default layouts.

### Manual Verification
1. **Remap Panel:** Load a profile, edit dead zones, drag Bezier points, and save profile. Verify that parameters write correctly to config files.
2. **PTZ Command Flow:** Connect gamepad, select active camera, push stick, and verify movement response.
