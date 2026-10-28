# Implementation Plan — Task B-021-2

## Goal

Scanning UI state matches backend lifetime; no infinite “Scanning…” under normal 10s default.

## Backend audit

In `discovery_service.rs` thread end:

```rust
// already emits DISCOVERY_STOPPED after while loop
let _ = app_handle.emit(events::DISCOVERY_STOPPED, ());
```

Also ensure timeout branch at `total_elapsed_ms >= timeout_ms` sets `running.store(false)` before break (consistency with sleep-path).

`stop()` must set `running = false` and join thread (verify existing `stop` impl).

## Frontend fallback timer

Why: event can be missed if `useDiscoveryEvents` not mounted, or double-panel listeners race.

```ts
// discovery-store or panel
let stopTimer: ReturnType<typeof setTimeout> | null = null;

startScan: async (timeoutMs = 10_000) => {
  set({ scanning: true, error: null });
  if (stopTimer) clearTimeout(stopTimer);
  if (timeoutMs > 0) {
    stopTimer = setTimeout(() => {
      // belt-and-suspenders
      void get().stopScan();
      set({ scanning: false });
    }, timeoutMs + 500); // small grace after backend timeout
  }
  await invoke("start_discovery", { timeoutMs: timeoutMs || null });
},

// on DISCOVERY_STOPPED / stopScan:
if (stopTimer) clearTimeout(stopTimer);
set({ scanning: false });
```

Prefer single place for timer (store) so inline + full panel share behavior.

## UX

- Keep timeout `<select>` (already present).  
- Optional: disable “No timeout” or label “Continuous (advanced)”.

## Verification

1. Start scan 5s → indicator off by ~6s.  
2. Start scan → Stop immediately → indicator off.  
3. Logs: `discovery thread: timeout reached` then `discovery-stopped`.
