# Implementation Plan — task_008_hotkey_action_errors

## Approach

1. **Generic store** — `push(message, kind)` / `dismiss(id)`. Kinds: `info | success | warning | error`. No hotkey-specific fields, so camera-save can call the same function.
2. **Timers live in the store** so auto-dismiss is testable without rendering. `dismiss` and cap-eviction `clearTimeout`. The container clears every timer on unmount and re-arms any toast that lost its timer on mount.
3. **Coalesce** — same `message` as a visible toast whose last push was `< 1000 ms` ago refreshes that timestamp and does not add a row. A sliding window, so a mashed failing hotkey stays one toast.
4. **Cap** — a 4th distinct toast drops the oldest and clears its timer.
5. **Surface** — `ToastContainer` fixed top-right, `role="status"`, theme tokens (`bg-surface-primary`, `text-content-primary`, `accent`), per-toast Dismiss. Mounted next to `AppShell`.
6. **One call site** — `useHotkeys` discrete `invoke("dispatch_button_action").catch` pushes `getErrorMessage(err)` with kind `error`. The three hold-axis `.catch(() => {})` sites stay silent.

## Out of scope

Controller button failures (`button_action_service` log only), Rust, new events, and any other `invoke` catch.
