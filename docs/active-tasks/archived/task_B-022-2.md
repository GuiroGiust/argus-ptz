# Task B-022-2 — Video Protocol SSOT so CameraFeed Mounts

**Bug:** B-022  
**Status:** Planned  
**Priority:** High  
**Effort:** S  
**Skill:** React + Zustand UI Engineer  
**Dependencies:** None (do with or right after B-021-1 form fix)  
**Related:** Completes residual **004-4.1** for video path  
**Created:** 2026-07-12  
**Updated:** 2026-07-12

## Description

`CameraGrid` only mounts `CameraFeed` when `camera.video.protocol === "Uvc"`. Form options still write `"UVC"` / `"NDI"` / `"RTMP"`, so saved cameras show “No UVC video source” and never call `start_video` — looks like “preview broken” with 0 FPS.

Normalize video protocol on form, save/load, and grid check (case-insensitive or SSOT `"Uvc"` only).

## Checklist

- [x] Form option values: `Uvc`, `Ndi`, `Rtmp`
- [x] `normalizeVideoProtocol()` helper; use on save (`addCamera`/`updateCamera` path or dialog `handleSave`)
- [x] Grid: treat protocol case-insensitively as UVC **or** only after normalize
- [x] `start_video` already ignores case — leave or share helper on Rust if needed
- [x] Migrate display of legacy `"UVC"` configs without user re-entry
- [x] Manual: save from form → Cameras shows feed cell (not placeholder)
- [x] Mark **004-4.1** complete if fully covered
- [x] `tsc --noEmit`

## Files

| Action | Path |
|--------|------|
| MODIFY | `src/components/config/video-connection-form.tsx` |
| MODIFY | `src/components/camera/camera-grid.tsx` |
| MODIFY | `src/components/config/camera-config-dialog.tsx` (save normalize) |
| CREATE optional | `src/lib/video-protocol.ts` |
| MODIFY | `docs/active-tasks/task_004_4.1.md` (link/status if done here) |

## Acceptance

1. Camera saved via Settings with protocol UVC appears as live `CameraFeed` (combined with B-022-1 for pixels).  
2. Legacy JSON with `"UVC"` still mounts feed after normalize.  
3. NDI/Rtmp remain disabled Coming Soon with correct casing.

## Effort

S
