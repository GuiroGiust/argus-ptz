# Bug B-007 — HID event listener active during controller-byte-mapper loading state

**Status:** fixed
**Priority:** low
**Component:** controller-byte-mapper.tsx
**Opened:** 2026-06-17

---

## Description

In `ControllerByteMapper`, the raw report event listener is subscribed immediately on mount via `useEffect`, even though the component renders a "Loading profile..." placeholder during profile load. HID reports arriving during this window update component state that is not rendered until loading completes, causing unnecessary re-renders and a brief period where data is accumulated but invisible.

---

## Expected Behavior

The event listener should either be deferred until loading completes, or the loading state should incorporate incoming data gracefully without wasteful intermediate re-renders.

---

## Actual Behavior

1. Component mounts with `loadingProfile = true`
2. `useEffect` at line 222 immediately subscribes to `controller-raw-report` events
3. HID events arrive every ~10ms, calling `handleRawReport` which updates:
   - `bytes` state
   - `deltas` state
   - `recentBitChanges` state (with timeouts)
   - `observedRange` state
4. These state updates trigger re-renders, but the early return at line 390 shows only "Loading profile..."
5. When loading completes, all accumulated state is finally rendered

---

## Steps to Reproduce

1. Connect a controller that has `has_vendor_profile = true` (so profile loading takes measurable time)
2. Open the HID Byte Mapping dialog
3. Observe that "Loading profile..." is shown while HID data is already being received

---

## Environment

- OS: Windows 11 23H2
- Build: debug/dev

---

## Analysis

**File:** `controller-byte-mapper.tsx`, lines 221-245 (event listener effect) vs line 390-396 (early return during loading)

The `cancelled` flag in the event listener effect correctly prevents stale state updates after unmount. However, there is no coordination between the loading effect and the event listener effect. They run independently.

The `handleRawReport` callback is stable (wrapped in `useCallback` with `[]` deps), so it doesn't cause re-subscription. The issue is purely about wasteful re-renders and the UX gap of receiving data but not displaying it.

**Impact:** Low. Loading completes within <100ms in most cases (local file read). The wasted re-renders are negligible. This is primarily a UX polish issue.

---

## Resolution

Fixed via #27 (`1dc66af` / `94b80d8`): defer the HID raw-report listen until byte-mapper profile load finishes.
