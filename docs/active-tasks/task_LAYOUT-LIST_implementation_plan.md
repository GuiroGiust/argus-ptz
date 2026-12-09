# Implementation Plan — LAYOUT-LIST

## Goal

Compact list layout beside the existing pip hero. Drop `single`. Do not add Tauri commands or touch `src/App.tsx` or the #138 listener files.

## Steps

1. **ui-store** — Narrow `LayoutMode` to `grid | pip | list`. `toggleLayoutMode` walks that cycle. Persist `version: 1` migrates any other stored value, including `single`, to `pip`. `merge` applies the same normalization when the version already matches.
2. **camera-grid** — Extract the pip hero (feed + overlay context menu) and reuse it for list. List sidebar is one `h-9` button per camera: `StatusDot`, name, `video/control` protocol. The column is `overflow-y-auto` and spans both grid rows. Capture mode matches pip: active Live, others Thumbnail. No thumbnail `CameraFeed` in the list.
3. **app-shell** — Pip and list share the two-column shell. List's second row is `minmax(8rem, min(70vh, 520px))` and the dock is `overflow-y-auto` (not `overflow-hidden`), hosting the full `PtzControlPanel` so commands scroll instead of clipping.
4. **menu-bar** — The layout button's icon and title show the next mode in the cycle.
5. **spec §7.1** — Document grid, pip, list, the `single` → `pip` migration, and pop-out-to-window as a future feature.

## Out of scope

Rust, new invoke commands, `src/App.tsx`, `camera-feed.tsx`, `video-test-preview.tsx`, `controller/*`, `use-controller-raw-report.ts`, `use-tauri-event.ts`, `tauri-listen-owner.test.ts`.
