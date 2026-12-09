# Task — Pop-out window for the active camera

**Status:** Done
**Epic:** Video (spec §7.1)
**Skill:** Tauri Rust Architect, Real-time Video Engineer, React + Zustand UI Engineer, Testing & QA
**Dependencies:** video session lease, CameraFeed, title bar
**Created:** 2026-12-09
**Updated:** 2026-12-09

## Description

The Cameras title bar opens the active camera in a second native window. One capture session fans frames out to every subscriber, so the pop-out does not reopen the device or cancel the main feed. Closing the pop-out does not stop input or PTZ. Closing the main window closes the pop-out.

## Checklist

- [x] Session pump fans one encoded frame out to N subscribers
- [x] `start_video` on an open session subscribes and does not cancel other viewers
- [x] `stop_video` removes only its subscriber; the last one arms the existing soft-stop
- [x] Disconnect and capture failure cancel the pump and every subscriber
- [x] CloseRequested shutdown runs only for the `main` window; main also closes `popout`
- [x] Pop-out view loads cameras with `get_cameras` and does not call `notify_frontend_ready` or `connectCamera`
- [x] Spec §7.1 describes the built behaviour

## Files

| Action | Path |
|--------|------|
| Modify | `src-tauri/src/video/manager.rs` |
| Modify | `src-tauri/src/commands/video_commands.rs` |
| Modify | `src-tauri/src/commands/camera_commands.rs` |
| Create | `src-tauri/src/commands/window_commands.rs` |
| Modify | `src-tauri/src/lib.rs` |
| Modify | `src-tauri/capabilities/default.json` |
| Create | `src/lib/popout-view.ts` |
| Create | `src/components/popout/popout-app.tsx` |
| Modify | `src/main.tsx` |
| Modify | `src/components/layout/menu-bar.tsx` |
| Modify | `SPECIFICATION-TAURI.md` |

## Acceptance

`cargo test --lib` 449 passed. `cargo clippy --all-targets -- -D warnings` and the `e2e-mock-video` clippy both exit 0. `npx tsc --noEmit` exit 0. `npx vitest run` 495 passed.
