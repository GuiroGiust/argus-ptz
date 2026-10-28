# Bug B-033 — App window cannot be dragged by "Argus PTZ" title bar

**Status:** open
**Priority:** high
**Component:** `menu-bar` / Tauri window drag region
**Opened:** 2026-07-19

---

## Description

The custom title bar displaying "Argus PTZ" cannot be used to drag the window. The window is configured with `decorations: false` (no native title bar), so dragging must work through the custom title bar — but it does not respond to mouse drag.

## Expected Behavior

Clicking and dragging on any non-button area of the title bar (header background, "Argus PTZ" text, icon) should move the window.

## Actual Behavior

Mouse drag on the title bar has no effect. The window cannot be repositioned.

## Steps to Reproduce

1. Launch the app (window appears centered on screen).
2. Click and drag on the "Argus PTZ" text or the header area.
3. The window does not move.

## Environment

- OS: Windows 11
- Build: dev
- Controller/Camera: any

## Analysis

The `data-tauri-drag-region` attribute is placed on four elements in `menu-bar.tsx`:

- `<header>` (line 122)
- Left `<div>` (line 126) — contains icon + "Argus PTZ"
- `<span>` (line 128) — "Argus PTZ" text
- `<nav>` (line 133) — button area (theming, layout, window controls)

The CSS in `styles.css:33-38` only sets `user-select: none` and `-webkit-user-select: none` — it does **not** include `-webkit-app-region: drag`, which is required for `data-tauri-drag-region` to function in Tauri 2 on Windows.

Additionally, the `<nav>` element should not have `data-tauri-drag-region` since it contains interactive buttons (theme toggle, layout toggle, minimize, maximize, close). The button clicks and drag initiation may conflict.

**Root cause:** Missing `-webkit-app-region: drag` in the CSS for `[data-tauri-drag-region]`. Without it, the attribute has no effect on the webview's drag behavior on Windows.
