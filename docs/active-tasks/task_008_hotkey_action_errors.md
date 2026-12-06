# Task 008 — Hotkey action errors (toast)

**Status:** Done
**Epic:** EPIC-008 — Keyboard Hotkeys
**Skill:** React + Zustand UI Engineer
**Effort:** S
**Dependencies:** `getErrorMessage`, `useHotkeys` discrete `dispatch_button_action`
**Created:** 2026-12-06
**Updated:** 2026-12-06

## Description

A discrete hotkey whose command fails (no active camera, control None, transport error) did nothing and said nothing. Spec §7.3 `ToastContainer` and §9.3 (Rust command errors surface as toasts) were never built.

Build a generic toast store — `push(message, kind)` — and a top-right stack, and push `getErrorMessage(err)` when the discrete hotkey invoke rejects. Hold-axis invokes stay silent (they fire every 50 ms). No Rust, no new backend event. A later camera-save failure reuses the same `push`.

## Checklist

- [x] `toast-store`: id, message, kind; 4 s auto-dismiss; timer cleared on dismiss and surface unmount; cap 3 drops oldest; identical message within 1 s coalesced
- [x] `ToastContainer`: top-right, theme vars, `role="status"`, dismiss button, mounted beside `AppShell`
- [x] `useHotkeys` discrete `dispatch_button_action` catch pushes an error toast; hold invokes unchanged
- [x] Vitest cases named in the HOTKEY-ACTION-ERRORS brief
- [x] `npx tsc --noEmit` clean

## Files

| Action | Path |
|--------|------|
| Create | `src/stores/toast-store.ts` |
| Create | `src/stores/toast-store.test.ts` |
| Create | `src/components/ui/toast-container.tsx` |
| Create | `src/components/ui/toast-container.test.tsx` |
| Modify | `src/App.tsx` |
| Modify | `src/hooks/use-hotkeys.ts` |
| Modify | `src/hooks/use-hotkeys.test.ts` |
| Modify | `docs/architecture/hotkeys-runtime.md` |
