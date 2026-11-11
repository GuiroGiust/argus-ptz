# Bug B-032 — New Center offset only applied to first preset

**Status:** fixed
**Priority:** medium
**Component:** `preset_math` / `load_preset_for_active` / frontend preset list
**Opened:** 2026-07-19
**Closed:** 2026-11-10

---

## Description

Setting a "New Center" (preset offset) only affects the first preset in the camera's preset list, not all presets as expected.

## Expected Behavior

The preset offset is per-camera (`CameraSource.preset_offset: (f64, f64, f64)`) and should be applied uniformly to **all** presets on that camera at recall time, as implemented in `preset_math::apply_preset_offset`.

## Actual Behavior

Only the first preset receives the offset adjustment. Other presets recall without the offset.

## Steps to Reproduce

1. Connect a camera and save at least 3 presets at different positions.
2. Click "New Center" to set an offset (calibrate the current position as zero).
3. Recall preset 2 via UI "Go" — the offset is not applied (camera moves to raw preset position).
4. Recall preset 1 — the offset is applied correctly.
5. Recall preset 3 — the offset is not applied.

## Environment

- OS: Windows 11
- Build: dev
- Controller/Camera: any (code-path independent)

## Analysis

The math layer (`preset_math::apply_preset_offset`) correctly applies the same offset to all presets. The three recall code paths all read `camera.preset_offset` and pass it to `apply_preset_offset`:

- `preset_commands::recall_preset_with_offset` (UI Go)
- `patrol_service::recall_preset_for_patrol`
- `button_action_service::load_preset_for_active` (controller)

All three capture the offset from the same `camera.preset_offset` field and apply it identically regardless of preset number.

The bug is likely in the **frontend layer** — possibly the preset list UI only displays/shows the offset badge for the first preset, or the store only syncs the offset for the first preset. Investigate:

1. `src/components/ptz/preset-grid.tsx` — how presets are displayed and how recall is invoked per preset
2. `src/stores/camera-store.ts` — whether `patchPresetOffset` or related state updates only affect the first preset
3. `src/hooks/use-tauri.ts` — whether the `recallPreset` hook passes the offset correctly for non-first presets
4. The camera list dropdown / active camera selection — whether the offset is correctly loaded for non-primary cameras


## Resolution

Fixed and QA-passed; PR #17 merged (save presets in the New Center frame so every recall gets the offset once). Follow-ups already in flight: `nc-live`, `reset-btn`, `osc-slot-offset`.
