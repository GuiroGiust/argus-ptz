# Bug B-033 — App window cannot be dragged by "Argus PTZ" title bar

**Status:** fixed
**Priority:** high
**Component:** `menu-bar` / Tauri window drag region
**Opened:** 2026-07-19
**Closed:** 2026-10-28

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

Checked against Tauri **2.11.2** (`drag.js` in `crates/tauri/src/window/scripts/drag.js`) and wry **0.55** (WebView2 non-client regions enabled). The original CSS hypothesis does not match this runtime.

`data-tauri-drag-region` is not a CSS hook. On mousedown, Tauri's injected script calls `plugin:window|start_dragging` (double-click calls `internal_toggle_maximize`). `core:window:default` includes `allow-internal-toggle-maximize` and does **not** include `allow-start-dragging`. This app's capability granted close, minimize, and toggle-maximize, so the window buttons worked, and the drag invoke was rejected with no UI error.

`-webkit-app-region: drag` was not added. wry turns on WebView2 non-client hit testing, so that property consumes pointer events. Putting it on the header would steal clicks from the theme and window buttons. `styles.css` only disables text selection, which is correct.

A second gap remained after the permission: Tauri 2.11 treats a bare / `"true"` attribute (what React emits for `data-tauri-drag-region`) as **self-only**. The crosshair is an SVG, and `drag.js` skips non-`HTMLElement` nodes, so the icon never dragged. `"deep"` drags non-clickable descendants. `"false"` opts a subtree out. The `<nav>` previously carried the drag attribute next to the buttons; those buttons are `<button>` elements so the script already ignored them, but the nav is now explicitly opted out.

The header's React `onDoubleClick` → `toggleMaximize` was removed. `drag.js` already toggles maximize on a double-click in the drag region (`internal_toggle_maximize`, allowed via `core:default`). Keeping both handlers could toggle twice. The maximize glyph still tracks `onResized`.

## Fix

1. `src-tauri/capabilities/default.json` — `core:window:allow-start-dragging`.
2. `src/components/layout/menu-bar.tsx` — header `data-tauri-drag-region="deep"`; nav and window buttons `data-tauri-drag-region="false"`.
3. Spec §7.1 notes the same contract. No `app-region` CSS.

## Verification

- `tsc --noEmit`
- `npm test`
- Native window move was not exercised in this environment (no Windows WebView2). Confirm on a Windows dev build: drag the label, icon, and header background; theme, layout, minimize, maximize, and close still click; double-click on the title toggles maximize once.
