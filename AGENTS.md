# Agent Instructions — Argus PTZ

**Stack:** Tauri 2 (Rust, tokio) + React 19 (TypeScript, Tailwind, Zustand 5 + Immer)
**SSOT:** `SPECIFICATION-TAURI.md` | **Roadmap:** `ROADMAP.md` + `docs/epics/`
**Start:** Read `OPENCODE.md` then `docs/last-session-notes.md` (or root `last-session-notes.md`, kept in sync) first.

## Skills

Load the matching skill before deep implementation.

| # | Skill | Use When |
|---|-------|----------|
| 1 | **Tauri Rust Architect** | Backend, transports, services; ONE RwLock/Mutex for shared state (not one per field); NO blocking calls on tokio threads; commands/events; Arc usage carefully |
| 2 | **Hardware Protocol Specialist** | VISCA (UDP/Serial), OBSBOT OSC byte commands, timing |
| 3 | **Real-time Video Engineer** | nokhwa pipeline, IPC Channel, WebCodecs canvas rendering |
| 4 | **NDI Integration Specialist** | NDI via FFI, sidecar, or bindings |
| 5 | **React + Zustand UI Engineer** | Components, stores, hooks, dialogs, SVG joystick |
| 6 | **Agile Documentation & Epic Breaker** | Task breakdown, roadmapping |
| 7 | **Performance & Debugging Specialist** | Memory, latency, lock contention |
| 8 | **Testing & QA Specialist** | Rust unit/integration tests only |
| 9 | **Windows Controller Integration** | hidapi HID pipeline, report parsing, axis normalization |

## Principles

1. **Spec-first** — Read `SPECIFICATION-TAURI.md` before writing code. Deviations need spec update first.
2. **Document work** — Create `docs/active-tasks/task_<epic>_<story>.<task>.md` + `_implementation_plan.md` + `.metadata.json` before starting. Archive flat dir when epic done.
3. **Log bugs** — `docs/bugs/bug_B-<id>.md` + `.metadata.json` for build failures, regressions, user reports, nontrivial self-anneal errors.
4. **Self-anneal** — Error → diagnose → bug doc (if nontrivial) → fix root → update spec/roadmap if gap → test.
5. **Performance targets** — <250 MB with 4 cameras, PTZ latency <100ms, control loop budget ~32ms per camera/tick (aim for no work >10ms under lock).
6. **Efficient code** — Do not over-engineer in any situation, be it a new development or a bug fix. Use the simplest solution that works. Check for existing solutions before creating new ones. Ask the user if no simple solution is found and you think a more complex solution is needed.
7. **Always** — Be objective and logic, without favoring your own opinion. Break down user inputs into small steps without ignoring any of them and clarify if any step is not understood.

## Commands

| Action | Command | Notes |
|--------|---------|-------|
| Frontend dev server | `npm run dev` | Vite on `localhost:1420` |
| Frontend build | `npm run build` | To `dist/` |
| Tauri dev (window) | `npm run tauri dev` | Auto-starts Vite (`beforeDevCommand`) |
| Tauri production build | `npm run tauri build` | Frontend + Rust |
| Rust build | `cargo build` | In `src-tauri/` |
| Rust test | `cargo test` | Unit + integration |
| Rust lint | `cargo clippy` | Runs on save (`.opencode/settings.json`) |
| TypeScript check | `tsc --noEmit` | No npm script — run manually |
| Frontend unit tests | `npm test` | Vitest pure tests under `src/**/*.test.ts` |

After Rust changes: `cargo clippy --all-targets -- -D warnings` and `cargo test --lib`. After TS changes: `npx tsc --noEmit` and `npm test` (guard tests live in `src/lib/*-owner.test.ts` and `src/lib/*-ratchet.test.ts`).

## Architecture (Not Obvious from Filenames)

- **Entrypoints:** `src-tauri/src/main.rs` → `argus_ptz_lib::run()`. Frontend: `index.html` → `src/main.tsx`.
- **Two input backends** (conditional compile): Windows `input_service_windows.rs` (hidapi, raw HID), others `input_service.rs` (gilrs).
- **AppState** — one RwLock around unified `AppState` (not one lock per field). `TransportRegistry` registers 4 trait impls (ViscaUdp, ViscaSerial, ObsbotOsc, Uvc).
- **GILRS Safety**: hidapi via gilrs is synchronous — it must run in a dedicated std::thread, NEVER on a tokio runtime thread (would stall others). Use tokio mpsc to communicate between it and the async backend.
- **Lock Strategy**: Favor a single RwLock around `AppState`; multiple nested locks are a deadlock risk. Keep sync lock holds short — release before any await.
- **Commands:** 30 in `commands/` (camera, ptz, controller, curve, discovery). **Event names** centralized in `events.rs` (Rust) and `constants.ts` (TS) — add new names to both.
- **Controller layers:** Raw HID (VendorProfile) → named axes (ControllerProfile). Layer 2 remap blocked until `has_vendor_profile`.
- **Not implemented:** `video/` module, E2E browser tests.
- **Frontend Test**: Vitest via `npm test` — pure utils in `src/**/*.test.ts` (joystick-math, speed-multiplier, hotkeys, axis-rest). Expand as needed; no E2E framework yet.
- **Phase:** EPIC-001…005 + EPIC-008 hotkeys **implemented**. Optional: EPIC-006 AI, EPIC-007 UVC image. PTZ path: `docs/architecture/ptz-active-camera-path.md`.

## Conventions

- **Window:** borderless (`decorations: false`), dark, orange accent `#e27500`, CSS vars on `document.documentElement.dataset.theme`.
- **Tailwind:** custom colors via CSS vars — use `bg-surface-primary`, `text-content-primary`, `accent`.
- **Types**: Build an up-to-date TypeScript type file from the Rust structs (serde_json + ts-rs or similar) rather than manual duplication in constants.ts. This prevents the bit_index null / undefined mismatch at build time.
- **IPC:** React `invoke()` commands, Rust fires Tauri events. No polling.
- **`VendorAxisDef.mapping_type`:** one of `"axis"`, `"button"`, `"dpad"`.
- **`bit_index: null`** serializes as JSON `null`; JS check uses `!= null`.
- **Docs:** `docs/README.md` is project README. Bugs in `docs/bugs/`, epics in `docs/epics/`, active tasks in `docs/active-tasks/`.

## Rules and what enforces them

Add a row when a mistake repeats. A rule with no enforcer is a wish; fix it at the highest level that works.

| Rule | Enforced by |
|------|-------------|
| Tauri event listeners go through `useTauriEvent` (unlisten a listener that resolves after unmount) | `src/lib/tauri-listen-owner.test.ts` (`npm test`; legacy list may only shrink) |
| No std lock held across `.await` | `#![deny(clippy::await_holding_lock)]` in `src-tauri/src/lib.rs` |
| Lint and type suppressions (`#[allow(..)]`, `#[expect(..)]`, `eslint-disable`, `@ts-ignore` / `@ts-expect-error`) in `src/` and `src-tauri/src/` can only shrink; fix the warning or delete dead code, and lower the baseline when you remove one | `src/lib/suppression-ratchet.test.ts` (`npm test`; per-file count) |
| No new non-test `fs::write(` (incl. `std::fs::write(`) in `src-tauri/src/`; persisted files go through `crate::models::persist::write_atomic`. The two existing allowlisted calls may only shrink. Non-test `.corrupt-` quarantine literals are allowed only in `src-tauri/src/models/persist.rs`; corrupt files are quarantined via `crate::models::persist` | `src/lib/fs-write-ratchet.test.ts` (`npm test`; per-file count) |
| `nokhwa::query` runs only in `list_uvc_devices_blocking` (async wrappers `list_uvc_devices` / `resolve_uvc_device` use `spawn_blocking`) | `clippy.toml` `disallowed-methods` + `#![deny(clippy::disallowed_methods)]` in `src-tauri/src/lib.rs` |
| Camera-list events are applied to the camera store only by `useCameraEvents`; other windows read `useCameraStore` instead of keeping a second camera list | `src/lib/camera-event-owner.test.ts` (`npm test`) |
| Caught errors become text only through `getErrorMessage(err)` (`src/lib/error-message.ts`), never `String(err)` or `` `${err}` `` (Tauri rejects with an AppErrorDto object, which prints "[object Object]") | `src/lib/error-message-owner.test.ts` (`npm test`) |
| Every theme color built from a CSS variable in `tailwind.config.js` wraps it as `color-mix(in srgb, var(--x) calc(<alpha-value> * 100%), transparent)` so Tailwind `/NN` opacity modifiers emit CSS | `src/lib/tailwind-theme-alpha.test.ts` (`npm test`) |
| Every `invoke("...")` names a command registered in `generate_handler!`, and `EVENTS`/`COMMANDS` in `src/lib/constants.ts` match Rust `events.rs`/`lib.rs` | `src/lib/ipc-contract.test.ts` (`npm test`) |
| An `invoke(...)` reply applied through `.then(<store/state setter>)` in `src/hooks/` or `src/stores/` is guarded against stale replies with `createLatestGuard()` (`src/lib/latest-request.ts`): `begin()` before the invoke, `isCurrent(token)` in the callback. The same applies to `async` methods in `src/stores/` that `await invoke(...)` and then call `set(` without checking `isCurrent(`. In `src/components/`, an `invoke(...)` or use-tauri helper reply (`.then` or `await`) that reaches React state must likewise be guarded (`isCurrent(` or a `cancelled`/`mountedRef` check) | `src/lib/invoke-reply-guard.test.ts` (`npm test`; per-file count may only shrink) |
| Before adding a helper, list, listener, or emit path, reuse the existing owner (search for the nearest existing one); do not copy a component's local state pattern into a second window | review (judgment; the owner tests above catch the known cases) |
| Do not commit screenshots, videos, or other binaries outside `src-tauri/icons/`, and do not add one-off scripts that depend on tools installed outside the repo (e.g. `/tmp/...`) | review (judgment) |
