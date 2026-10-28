# Task B-004-1 — Improve app cold start / UI initialization time

**Bug:** B-004 (extended for full cold-start budget)
**Status:** completed
**Created:** 2026-07-10
**Skill:** Performance & Debugging Specialist

---

## Objective

Bring app initialization toward the spec target of **cold start < 2s** (currently reported >10s). First paint of interactive UI should not wait on HID enumeration, heavy dialog modules, or store rehydration.

---

## Acceptance Criteria

- [x] Shell (title bar + sidebar + placeholder) paints without loading controller/remap/config module graphs
- [x] `list_controllers` is not on the first-paint critical path
- [x] Zustand persist rehydration does not block first render
- [x] HID poller starts after window setup returns (does not contend with WebView boot)
- [x] Empty-controller rediscovery does not call `refresh_devices()` every 200ms
- [x] `tsc --noEmit` and `cargo test` pass (109 tests)
- [x] Spec target remains documented: cold start < 2s (production/release)

---

## Scope

### Frontend
1. React.lazy + Suspense for `PtzControlPanel`, `ControllerRemapDialog`, `CameraConfigPanel`
2. Mount remap dialog only when open
3. Defer `list_controllers` IPC via `requestIdleCallback` / timeout
4. `skipHydration: true` + post-paint rehydrate for `ui-store`
5. Minimal splash text in `index.html` until React mounts

### Backend
1. Defer `InputService::start` off the Tauri setup critical path
2. Remove setup sleep; time `HidApi::new()`
3. Demote full HID device list logs to `debug`
4. Back off empty rediscovery interval (seconds, not 200ms)

---

## Files

| File | Action |
|------|--------|
| `src/components/layout/app-shell.tsx` | MODIFY — lazy panels |
| `src/hooks/use-controller-poll.ts` | MODIFY — defer IPC |
| `src/stores/ui-store.ts` | MODIFY — skipHydration |
| `src/App.tsx` / `src/main.tsx` | MODIFY — rehydrate + StrictMode prod |
| `index.html` | MODIFY — splash |
| `src-tauri/src/lib.rs` | MODIFY — defer input start |
| `src-tauri/src/services/input_service.rs` | MODIFY — remove setup sleep |
| `src-tauri/src/services/input_service_windows.rs` | MODIFY — timing, logs, rediscovery backoff |
| `docs/bugs/bug_B-004.md` | MODIFY — status after fix |
