# Task — Camera save failure stays in memory and tells the user

**Status:** Done
**Epic:** Reliability (spec §8.4)
**Skill:** Tauri Rust Architect, React + Zustand UI Engineer, Testing & QA
**Dependencies:** toast store (`push(message, kind)`), `useTauriEvent`
**Created:** 2026-12-09
**Updated:** 2026-12-09

## Description

`add_camera`, `update_camera`, `remove_camera`, and `set_active_camera` mutate memory and then `save()?`. A disk failure returned `Err`, so the command never emitted `camera-added` / `camera-updated` / `camera-removed`. The frontend kept the old view while the backend kept the new one until restart, and the user got no clear message.

Spec §8.4: failures logged, retry on next save, never lose in-memory state. The user must see an error when the write fails.

## Checklist

- [x] Persist failure keeps the in-memory change, logs a warn, marks the manager dirty, and does not fail the mutation
- [x] Commands still emit the normal camera event and `camera-persist-failed` `{message}`
- [x] The next successful save clears dirty and emits `camera-persist-recovered` once
- [x] Validation and other non-IO errors still return `Err`
- [x] Frontend toasts via `useTauriEvent` and the toast store
- [x] Rust and Vitest cases named in the brief
- [x] `cargo test --lib`, both clippies `-D warnings`, `tsc --noEmit`, `vitest run`

## Files

| Action | Path |
|--------|------|
| Modify | `src-tauri/src/services/camera_manager.rs` |
| Modify | `src-tauri/src/events.rs` |
| Modify | `src-tauri/src/commands/camera_commands.rs` |
| Modify | `src-tauri/src/commands/preset_commands.rs` |
| Modify | `src-tauri/src/commands/ptz_commands.rs` |
| Modify | `src-tauri/src/commands/video_commands.rs` |
| Modify | `src-tauri/src/services/button_action_service.rs` |
| Modify | `src-tauri/src/services/mod.rs` |
| Modify | `src/hooks/use-camera-events.ts` |
| Modify | `src/lib/constants.ts` |
| Modify | `SPECIFICATION-TAURI.md` |
| Create | `src/hooks/use-camera-persist.test.ts` |
| Create | `.task/CAMERA-SAVE-FAIL-handoff.md` |
