# Bug B-004 — UI initialization is slow (white/blank screen persists too long)

**Status:** fixed
**Priority:** medium
**Component:** App.tsx, main.tsx, use-controller-poll.ts, ui-store.ts, app-shell.tsx, lib.rs, input_service*
**Opened:** 2026-06-14
**Fixed:** 2026-07-10
**Fix Task:** `docs/active-tasks/task_b_004_1.md`

---

## Description

After the white flash is eliminated (B-002), the UI still takes noticeable time to become interactive. The window shows a black/blank screen while the JS bundle loads, React renders, and the first IPC calls complete.

---

## Expected Behavior

The UI should become visible and interactive within ~500ms of window creation on a modern machine.

---

## Actual Behavior

The first visual frame (black from B-002 fix) persists for 1–3 seconds (dev build) before the React UI renders, during which:
- No loading indicator or splash is shown
- The window appears hung/empty
- First IPC call (`list_controllers`) blocks the initial render path

---

## Environment

- OS: Windows 11 23H2
- Build: debug/dev (production build is ~30% faster)
- Machine: Modern laptop with SSD

---

## Analysis

### Bottleneck 1 — No code-splitting (highest impact)

`App.tsx` eagerly imports every component in the app:
- `PtzControlPanel` — PTZ controls
- `ControllerRemapDialog` — full remap dialog
- `CameraConfigPanel` — config forms
- `ControllerByteMapper`, `BezierCurveEditor`, `RawBytesGrid`, etc.

These are all loaded/parsed before React can render the first `<div>`. With React.lazy() and Suspense, only the initial shell components (`TitleBar` + `AppShell` sidebar) would block first paint.

### Bottleneck 2 — IPC call before first paint

`use-controller-poll.ts:25` calls `invoke("list_controllers")` immediately in a `useEffect`. This adds a Tauri IPC round-trip (Rust → HID enumeration → response) before the component tree can stabilize. The call is not needed for first paint — only for the Controller tab.

### Bottleneck 3 — Zustand persist middleware hydration

`ui-store.ts` uses `zustand/middleware/persist` which rehydrates state from `localStorage` asynchronously. The default `skipHydration` is `false`, meaning the store blocks until localStorage is read on first access. This can delay the theme sync and other early state reads.

### Bottleneck 4 — CSS via JS import (related to B-002)

Already documented in B-002, but worth noting: all CSS is loaded as JS module imports, meaning the entire stylesheet is unavailable until Vite serves the JS module tree.

### Bottleneck 5 — React.StrictMode double-render

`main.tsx:8` wraps `<App />` in `<React.StrictMode>`, which intentionally double-renders in development mode. This doubles the initial render time during development.

---

## Suggested Fixes

1. **Code-split with React.lazy()** — Wrap `PtzControlPanel`, `ControllerRemapDialog`, `CameraConfigPanel`, and controller components.
2. **Defer `list_controllers` IPC** — Use `requestIdleCallback` or `setTimeout(0)` to move it off the critical path.
3. **Skip hydration on startup** — Add `skipHydration: true` to the persist config, manually rehydrate after first render.
4. **Remove StrictMode in production** — Conditional wrapper in main.tsx.
5. **Add a loading indicator** — Show a minimal spinner/text before React mounts (inline in index.html).

---

## Resolution (2026-07-10)

Implemented as task B-004-1 (Performance & Debugging Specialist):

| Fix | Implementation |
|-----|----------------|
| Code-split | `app-shell.tsx` lazy-loads PTZ, settings, remap; remap mounts only when open |
| Defer IPC | `use-controller-poll.ts` uses `requestIdleCallback` / timeout after first paint |
| skipHydration | `ui-store` + `App` rehydrate after mount |
| StrictMode | Dev-only in `main.tsx` |
| Splash | `#boot-splash` in `index.html`, removed on React mount |
| Backend | Input/HID start deferred 100ms off setup; empty rediscovery 2s; HidApi timing logs; release LTO |

**Note:** Windows `HidApi::new()` can still take 2–5s with Bluetooth HID present; that work no longer blocks UI paint. Measure production with `npm run tauri build` (debug/`tauri dev` is expected slower). Spec target remains cold start < 2s for release.

### Phase 2 (2026-07-11) — still >10s for user

Measured: Rust setup ~350ms, HidApi ~43ms on this machine. Remaining multi-second delay was **WebView waiting on Vite dev server** (`localhost:1420` cold transform / missing server ≈ 10s) plus HID competing with first paint.

Additional fixes:
- HID starts only after `notify_frontend_ready` (or 3s fallback)
- Default `beforeDevCommand` uses `vite build` + `vite preview` (static assets; use `npm run tauri-dev-hmr` for HMR)
- `dev.opt-level=1`, platform-split gilrs/hidapi, quieter HID logs, startup milestone logs (`argus_startup`)
