CAMERA-SAVE-FAIL: a failed CameraSources.json write keeps the in-memory add, update, remove, or active-camera change, logs a warn, marks the manager dirty, and emits `camera-persist-failed` `{message}`. The command still returns Ok and emits camera-added, camera-updated, or camera-removed.
The next successful save clears dirty and emits `camera-persist-recovered` once. Duplicate-id and missing-camera errors still return Err and do not write.
`useCameraEvents` (already mounted from App with the other listeners) uses `useTauriEvent` and the toast store: error "Couldn't save camera settings to disk: <message>. Your changes are kept and Argus will retry." and info "Argus saved camera settings to disk."
Tests: the three camera_manager cases, `camera_event_still_emitted_on_persist_failure`, preset save still emits on a failed write, and vitest persist-failed / recovered / no raw listen. `cargo test --lib` 435 passed; both `cargo clippy --all-targets -D warnings` (plain and `--features e2e-mock-video`) passed; `npx tsc --noEmit` and `npx vitest run` passed.
Did not touch `ptz_controller.rs`, `menu-bar.tsx`, `camera-grid.tsx`, `ui-store.ts`, or `src/components/controller`.

## rust review (argus-rust)
- Race fix: save_preset_core and save_preset_for_active now return the PersistReport read under the same write-lock hold as their save (was: a second read lock after return, so a concurrent save could swap the report; duplicate Recovered / lost Failed). persist_report_of removed; save_preset, save_preset_v2, preset_save_action use the returned report.
- start_video: persist report only emitted when update_camera returned Ok (Err left a stale sticky report to re-emit).
- Test: save_preset_core_report_is_for_its_own_save. Gates: lib 436, e2e-mock-video 444, both clippies -D warnings exit 0.
- Open (not changed): save() does a sync fs write under the std RwLock inside async commands, same as before this PR.
