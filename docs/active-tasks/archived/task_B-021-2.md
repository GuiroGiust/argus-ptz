# Task B-021-2 — Discovery Scan Timeout / Stop Reliability

**Bug:** B-021  
**Status:** Planned  
**Priority:** Medium  
**Effort:** S  
**Skill:** React + Tauri  
**Dependencies:** None (can parallel B-021-1)  
**Created:** 2026-07-12  
**Updated:** 2026-07-12

## Description

Backend already supports `timeout_ms` and emits `discovery-stopped`. Harden the UX so the panel does not appear to scan forever: ensure `running=false` on all backend exit paths, frontend always clears `scanning` on timeout (event **or** local fallback timer), and default remains 10s (avoid leaving users on “No timeout” without awareness).

## Checklist

- [x] Audit `discovery_service.rs`: all break/stop paths emit `DISCOVERY_STOPPED` and clear `running`
- [x] Frontend: on `startScan(timeoutMs)`, start local `setTimeout` fallback to `setScanning(false)` + optional `stopScan()` when `timeoutMs > 0`
- [x] Clear fallback timer on manual Stop / unmount / `DISCOVERY_STOPPED`
- [ ] UI: show remaining time or "Stops in Xs" while scanning (optional polish)
- [x] Document that `0` = continuous scan
- [ ] Manual: 10s scan stops scanning indicator without clicking Stop
- [x] `tsc --noEmit` / `cargo clippy` if Rust touched

## Files

| Action | Path |
|--------|------|
| MODIFY | `src/stores/discovery-store.ts` and/or `discovery-panel.tsx` |
| MODIFY | `src-tauri/src/services/discovery_service.rs` (if emit/running gaps) |
| MODIFY | `src/hooks/use-discovery-events.ts` (if needed) |

## Acceptance

1. With default 10s timeout, “Scanning…” ends within ~10–12s without user action.  
2. Manual Stop still works immediately.  
3. Continuous mode (`0`) only if user explicitly selects “No timeout”.

## Effort

S
