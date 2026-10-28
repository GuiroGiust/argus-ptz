# Bug B-028 — Default Speed Up/Down have no effect on OBSBOT Tiny 2

**Status:** fixed  
**Priority:** low  
**Component:** button actions / UI Speed bar  
**Opened:** 2026-07-16  
**Closed:** 2026-07-17  

---

## Description

**Default Speed Up** / **Default Speed Down** previously scaled camera `default_pan_tilt_speed` / `default_zoom_speed` (Settings fields) — **not** the Main Cameras **Speed** bar, so operators saw no UI change.

## Expected Behavior

Spd± moves the Speed slider under the joystick and affects stick/mouse mult the same way.

## Actual Behavior (before fix)

Camera max-speed fields changed; Speed bar stayed put.

## Fix history

1. Briefly wired Spd± to the UI Speed bar (confusing vs camera defaults).  
2. **2026-07-17:** Spd± = active camera `default_pan_tilt_speed` only; **Zoom Speed Up/Down** (panel **Z.Spd±**) = `default_zoom_speed`. UI Speed bar remains independent and session-persisted.
