# Task B-022-1 — Fix Frame Format Deserialize + Preview Diagnostics

**Bug:** B-022  
**Status:** Planned  
**Priority:** High  
**Effort:** M  
**Skill:** Real-time Video Engineer / React  
**Dependencies:** None (works once a UVC feed mounts; pair with B-022-2)  
**Created:** 2026-07-12  
**Updated:** 2026-07-12

## Description

Camera status can show Streaming while canvas stays black / 0 FPS. Primary suspect: **`PixelFormat` wire mismatch** — Rust serde emits string `"Jpeg"`/`"Rgba8"`, TypeScript compares numeric `1`/`0`, so JPEG frames take the RGBA `putImageData` path and never call `createImageBitmap`.

Fix wire format (serialize format as u32 **or** parse string on TS), harden `parseFramePacket`, and add lightweight diagnostics when frames fail to decode.

## Checklist

- [x] Align `PixelFormat` on Rust and TS (prefer **numeric** on wire: 0=Rgba8, 1=Jpeg via `#[serde(repr)]` / explicit u32 field)
- [x] `parseFramePacket` tolerates missing/invalid `data_b64` without throwing silently
- [x] JPEG decode errors logged once; do not leave bitmap stuck
- [x] Dev diagnostics: log first successful frame size; optional FPS counter prop/debug
- [ ] Unit test: DTO with format 1 + tiny JPEG base64 parses and format === Jpeg
- [ ] Manual: UVC feed shows live image on Cameras tab
- [x] `tsc --noEmit` + `cargo test` / `cargo clippy`

## Files

| Action | Path |
|--------|------|
| MODIFY | `src-tauri/src/video/frame.rs` |
| MODIFY | `src/lib/frame-packet.ts` |
| MODIFY | `src/components/camera/camera-feed.tsx` |
| OPTIONAL | `src-tauri/src/commands/video_commands.rs` (error emit if start fails) |

## Acceptance

1. With valid UVC camera + correct protocol, canvas updates (not permanently black).  
2. `format` after parse is numeric Jpeg for MJPEG capture.  
3. Console shows clear error if `start_video` fails; first frame log optional in dev.  
4. RGBA path still works if 4.5 sends Rgba8 later.

## Effort

M
