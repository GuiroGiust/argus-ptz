# Task LAYOUT-LIST — Compact camera list layout

**Status:** Done
**Priority:** Medium
**Effort:** S
**Skill:** React + Zustand UI Engineer
**Dependencies:** PiP hero in `camera-grid.tsx`, grid PTZ dock scroll from GRID-CMD-AREA
**Created:** 2026-12-06

## Description

Add a compact list layout for many cameras: the active camera stays large (same hero as pip) and the other cameras are a scrolling column of rows with no thumbnails. Remove the unused `single` layout mode. A persisted `single` value migrates to `pip`.

## Checklist

- [x] `ui-store.ts`: `LayoutMode` is `grid | pip | list`; toggle cycles that order; persisted `single` migrates to `pip`
- [x] `camera-grid.tsx`: `mode="list"` hero + one compact row per camera (name, status dot, protocol/type)
- [x] `menu-bar.tsx`: layout button cycles grid / pip / list
- [x] `app-shell.tsx`: list shell reuses the pip grid; PTZ dock scrolls so commands are not clipped
- [x] `SPECIFICATION-TAURI.md` §7.1: layouts are grid, pip, list; pop-out active camera is a future feature
- [x] `npx tsc --noEmit` and `npx vitest run`

## Files

| Action | Path |
|--------|------|
| MODIFY | `src/stores/ui-store.ts` |
| MODIFY | `src/stores/ui-store.test.ts` |
| MODIFY | `src/components/camera/camera-grid.tsx` |
| MODIFY | `src/components/camera/camera-grid.test.tsx` |
| MODIFY | `src/components/layout/app-shell.tsx` |
| MODIFY | `src/components/layout/app-shell.test.tsx` |
| MODIFY | `src/components/layout/menu-bar.tsx` |
| MODIFY | `src/components/layout/menu-bar.test.tsx` |
| MODIFY | `SPECIFICATION-TAURI.md` |

## Acceptance

1. List shows one ~36px row per camera (name, status dot, protocol/type) and no thumbnail/`<video>` in the list. The active feed stays large.
2. Clicking a row selects that camera.
3. The title-bar toggle cycles grid → pip → list → grid.
4. A stored `layoutMode: "single"` rehydrates as `pip`.
5. The list PTZ dock is scrollable (`overflow-y-auto`, height cap) so command buttons are not clipped.
