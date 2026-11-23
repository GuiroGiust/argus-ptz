# Design Decisions — EPIC-004 Video Capture & NDI Foundation

**Created:** 2026-07-12  
**Last Updated:** 2026-07-16  
**Status:** As-built MVP + residual (afpk binary superseded former base64 interim; binary design separate)

This document records **what shipped in US-004-1…3**, intentional trade-offs, and **open revisions** tracked under residual tasks `004-4.x` in `docs/active-tasks/`.

It **does not** silently replace `SPECIFICATION-TAURI.md` §5/§8. Where MVP diverges from the spec, the divergence is explicit below and scheduled for fix.

---

## List of Tasks Managed by this Document

This design document tracks **fatal trade-offs** during EPIC-004’s active implementation phase:

| Orig Task | Status | Key Design Decision |
|-----------|--------|-------------------|
| 004-1–3   | **Completed — see each section above** |
| 004-4.1   | **Completed — Protocol SSOT** (PascalCase + case-insensitive gate) |
| 004-4.2   | **Completed — Cell size clamp** (indep. W × H, 320×180 min, 960×540 / 1920×1080 max, even) |
| 004-4.3   | **Completed — Forwarder cancel** (Arc<AtomicBool> on VideoSession, remove-first) |
| 004-4.4   | **Completed — Status + error events** (structured payload + AppHandle for video errors) |
| 004-4.5   | **Completed — Software scale fallback** (threshold + `image` JPEG decode + `scale_rgba`) |
| 004-4.6   | **Completed — Superseded by afpk binary transport (SPEC §5.8; former base64 interim removed)** |
| 004-4.7   | **Completed — Real get_webcam_resolutions** (camera formats, fallback, dedupe) |
| 004-4.8   | **Completed — Manual verification scaffold** |
| 004-4.8-HW | **Open — Operator HW budgets** (`task_004_4.8_hw.md`) |
| 004-B.0  | **Completed — Binary IPC design** ([video-binary-ipc-design.md](./video-binary-ipc-design.md)) |
| 004-B.1+ | **Gated** — implement binary only if HW budgets fail |
| B-023     | **Fixed — Discovery timeout** (configurable, default 10s) |

## Contents

1. Frame transport: JSON serde Channel (MVP — temporary)
2. CameraFeed lifecycle: Self-managed  
3. Grid layout: Fragment children in parent CSS grid  
4. Resolution change: Camera re-open (not software scale)
5. Thumbnail mode: Dual atomic resolution pairs  
6. Thumbnail pacing: Sleep 500 ms after frame
7. Idle detection: Window events + 1 s poll
8. NDI integration: Sidecar (Option A)
9. Stub protocol selection: Same `VideoSource` trait
10. Frontend types: Manual TS  

---

## 1. Frame Transport: Base64 Channel (US-004-4.6 interim — resolved)

**Decision (as-built residual):** `Channel<FramePacketDto>` with serde JSON metadata + **`data_b64`** (standard base64 of raw JPEG/RGBA bytes). Pixel payload is **not** a JSON integer array. **Superseded 2026-11-22 by afpk binary, SPEC l343.**

**Rationale:** Works with Tauri 2 `Channel::send` without a custom binary IPC path; ~1.33× overhead vs raw bytes (vs ~3–4× for number arrays).

**Trade-off:** Still not pure binary IPC; multi-cam budget depends more on resolution/pacing than wire format.

**Future:** Optional packed binary / shared-memory path post-MVP — design SSOT: [video-binary-ipc-design.md](./video-binary-ipc-design.md). Implementation **gated** on **004-4.8-HW** budget evidence (not automatic follow-up).

---

## 2. CameraFeed Lifecycle: Self-Managed

**Decision (as-built):** Each `CameraFeed` creates its own `Channel`, invokes `start_video` on mount and `stop_video` on unmount. **No** Zustand-level stream map.

**Rationale:** Grid unmounts when leaving Cameras nav → natural stop. Independent feeds.

**Trade-offs / gaps (mitigated in residual):**
- Remount races: **004-4.3** cancel flag + **soft-stop grace** + **session reattach** so PiP switches avoid UVC reopen.
- Task 1.5 originally described store lifecycle — **superseded by this decision**.

**Keep:** Yes, with forwarder cancel + reattach.

---

## 3. Grid Layout: Fragment Children in Parent CSS Grid

**Decision (as-built):** `CameraGrid` returns a fragment of cells (not a nested grid). Cells are direct children of `<main>` (`repeat(auto-fill, minmax(360px, 1fr))`).

**Keep:** Yes. Empty state uses `col-span-full`.

---

## 4. Resolution Change: Camera Re-Open (not software scale)

**Decision (as-built):** Capture thread compares `desired_w/h` to current open format; on change, **closes and re-opens** nokhwa `Camera` with `RequestedFormatType::Closest` at MJPEG. `scale_rgba` is **implemented and unit-tested** but **not** on the hot path.

**Rationale:** Stay on MJPEG → frontend `createImageBitmap` without Rust JPEG decode.

**Trade-offs:**
- ~100–500 ms black gap on resize / Live↔Thumbnail.
- **Closest may still be large** (e.g. request 320×180, get 640×480) → bandwidth not reduced (**Task 004-4.5** fallback).
- Thumbnail “320×180” is **desired target**, not guaranteed pixels; **2 FPS pacing** (Decision 6) is the reliable part.

**Revision:** **Task 004-4.5** — if achieved size still exceeds desired by a threshold, software path (decode → `scale_rgba` → RGBA or re-encode).

---

## 5. Thumbnail Mode: Dual Atomic Resolution Pairs

**Decision (as-built):**
- `user_desired_w/h` — last ResizeObserver request  
- `desired_w/h` — what the capture loop aims for  
- `thumbnail_active` — when true, force 320×180 into `desired_*` and ignore applying new user sizes until Live  

**Keep:** Yes. Policy: active camera stays Live; others Thumbnail when idle (frontend `CameraGrid`).

---

## 6. Thumbnail Pacing: Sleep 500 ms After Frame

**Decision (as-built):** After each successful frame push, if thumbnail: `thread::sleep(500ms)` → ≤2 FPS.

**Keep:** Yes for idle. Not a substitute for true low-res capture.

---

## 7. Idle Detection: Window Events + 1 s Poll

**Decision (as-built):** `useOperatorIdle` — `pointerdown` / `keydown` / `wheel` / throttled `mousemove`; poll every 1 s; default 30 s.

**Keep:** Yes.

---

## 8. NDI Integration: Sidecar (Option A)

**Decision (future):** Sidecar via `tauri-plugin-shell`; see `docs/architecture/ndi-integration-notes.md`.

**As-built:** Stubs only (`NdiVideoSource` / `RtmpVideoSource` return Err on start). UI “Coming Soon”.

**Keep:** Yes.

---

## 9. Stub Protocol Selection: Same `VideoSource` Trait

**Decision (as-built):** Stubs implement `VideoSource`. No factory registry yet.

**Keep:** Yes until real NDI/RTMP work.

---

## 10. Frontend Types: Manual TS

**Decision (as-built):** `frame-packet.ts` mirrors Rust structs by hand.

**Revision:** Optional later (`ts-rs`); do **after** wire format stabilizes in 4.6 so types are not generated twice. Not a blocker for 4.1–4.5.

---

## Known bugs / omissions (not "decisions")

These were **not** intentional product choices; fix under residual tasks.

| Issue | Task |
|-------|------|
| Protocol casing: form/default `"UVC"` vs grid/command `"Uvc"` (feeds never start for form-saved cams) | **004-4.1** |
| `useCameraCellSize` clamps using **width only** for both dims (ignores height / aspect) | **004-4.2** |
| Channel forwarder `tokio::spawn` loop has no cancel flag; only exits on `send` err | **004-4.3** |
| No `Streaming`/`Error` write on camera model; `video-error` never emitted | **004-4.4** |
| `get_webcam_resolutions` hardcoded stub | **004-4.7** |
| Memory / first-frame budgets not manually verified | **004-4.8** |

---

## Pixel path (as-built)

```
nokhwa (MJPEG) → FramePacket { format: Jpeg, data } → ring size 1
  → tokio forwarder → Channel (JSON) → CameraFeed
  → createImageBitmap(JPEG) → canvas drawImage via rAF
```

RGBA + `putImageData` path exists in the component for `PixelFormat.Rgba8` but UVC currently always sends JPEG.

---

## 11. Protocol SSOT: PascalCase + Case-Insensitive Gate

**Decision (004-4.1):** Canonical video protocol strings are PascalCase (`"Uvc"`, `"Ndi"`, `"Rtmp"`), matching Rust `CameraProtocol` serde serialization. Normalized on write in `add_camera`/`update_camera`. The `start_video` gate uses `eq_ignore_ascii_case("uvc")` as a safety net for legacy configs.

**Rationale:** Normalize on write keeps disk JSON clean. Case-insensitive gate handles any remnants that were written before normalization was added.

---

## 12. Cell Size Clamp: Independent Width × Height

**Decision (004-4.2):** `clampDims(cssW, cssH, isActive)` clamps each dimension independently to spec bounds (min 320×180, max grid 960×540 / active 1920×1080), rounded to even pixels. Not aspect-ratio-aware — the cell's CSS aspect determines the request.

**Rationale:** The grid can produce non-16:9 cells (especially in non-uniform layouts). Sending the actual cell dims gives the camera/driver maximum freedom to choose a fitting mode. Aspect ratio is preserved naturally when the cell is proportioned.

---

## 13. Forwarder Cancellation: Arc<AtomicBool> on VideoSession

**Decision (004-4.3):** `VideoSession` owns an `Arc<AtomicBool>` cancel flag. The forwarder loop checks it each iteration before polling the ring. `stop_video` removes the session from the map first, then sets cancel → stops source. Session replace in `start_video` does the same before creating a new session.

**Rationale:** The old forwarder only exited when `Channel::send` failed (frontend dropped the Channel). Backend-initiated stops (session replace, stop_video) now signal promptly. Remove-first ensures no race between new and old forwarder.

---

## 14. Camera Status: Structured Payload + AppHandle for Errors

**Decision (004-4.4):** `start_video` updates `CameraManager.status → Streaming` and emits a structured `{id, status}` payload on `camera-status-changed`. `stop_video` sets status to `Connected`. `UvcVideoSource` stores an `Option<AppHandle>`, cloned into the capture thread — on fatal `MAX_ERRORS` exit the thread emits `video-error` `{camera_id, message}` before returning. Frontend `CameraGrid` subscribes with `listen()` and calls `updateCameraStatus` in the store.

**Rationale:** Status was previously a bare string emitted with no listener; the green/red pill in `CameraFeed` never lit up. `AppHandle` is `Send + Sync` (backed by `Arc`) so it's safe to clone into a `std::thread`. Status changes are not persisted (`update_camera_status` does not `save()`) — streaming/error state is ephemeral.

---

## 15. Software Scale Fallback: Threshold + JPEG Decode + `scale_rgba`

**Decision (004-4.5):** When `needs_software_scale()` returns true (any dimension exceeds 125 % of desired), the capture path decodes the JPEG frame via the `image` crate, fits inside the desired size via `fit_inside()` (preserving aspect, even pixels), and sends an `Rgba8` packet. When the threshold is not exceeded, the existing pure JPEG path is used unchanged.

**Rationale:** Many cameras cannot open a true 320×180 mode; `Closest` may yield 640×360 or even 1280×720. Rather than abandon small-cell budgets, the software fallback kicks in only when needed. The `image` crate (jpeg-only feature) adds ~200 KB to the binary. The fallback is per-frame — no mode switching is needed.

**Revision (B-034):** `needs_software_scale` stays the 125% test. The hot path uses `should_decode_scale`, which is that test **and** a small-cell cap (request ≤640×480). A maximized hero asks for 960×540 or 1280×720 while capture stays at the opened mode (often 1920×1080). That request is still over the 125% line, so the old gate kept decoding and emitted a larger RGBA frame (~0.9 MB at 640×360, ~2.1 MB at 960×540, ~3.7 MB at 1280×720) through the tokio forwarder. Those hero steps now stay MJPEG. The browser already draws JPEG with `createImageBitmap`. Thumbnail, grid, and the default-window 640×360 hero still decode-scale.

---

## 16. Frame Transport: Base64 Interim (004-4.6)

**Decision (004-4.6):** Frame payloads are now base64-encoded strings in a `FramePacketDto` sent over `Channel<FramePacketDto>`. The `FramePacket` (internal) holds raw `Vec<u8>`; `to_dto()` encodes to base64 using the `base64` crate. Frontend `parseFramePacket()` decodes via `atob` → `Uint8Array`. JPEG and RGBA draw paths are unchanged — only the ingress decode changes. **Superseded 2026-11-22 by afpk binary, SPEC l343.**

**Rationale:** Tauri 2 Channel uses `serde_json` internally — `Vec<u8>` serializes as JSON integer arrays (~3-4× bloat). Base64 adds ~33 % overhead vs raw, dramatically better. A true binary path (Option A from plan) requires Tauri IPC research beyond MVP scope; file a follow-up in EPIC for shared-memory / WebCodecs transport.

---

## 17. Real Resolution Enumeration: Formats From Camera

**Decision (004-4.7):** On `get_webcam_resolutions(deviceIdx)`:
- Attempt `Camera::new` with `RequestedFormat::AbsoluteHighestResolution` (MJPEG-only).
- If open succeeds, call `compatible_camera_formats()` (or equivalent) and return a sorted, deduplicated list of (width, height, fps) tuples.
- On any error (open, decode, missing API), gracefully fall back to the static hardcoded list (4 entries) and log warning.
- Use a BTreeSet keyed by `(width, height, fps)` to avoid duplicates — image devices may return both 30 FPS and variable FPS variants.

**Rationale:** Provide realistic resolution budgets for settings UI while keeping the command cheap for single-camera discovery. The fallback keeps 004-4.7 safe for non‑UVC systems or rare nokhwa versions.

**Implementation note:** The remaining issue is nokhwa’s `RequestedFormatType::AbsoluteHighestResolution` shaping; if `RequestedFormat::with_formats` (like used in `UvcVideoSource`) is the official public API, that will be used.

---

## 18. Manual Verification: Epic-004 Residual

**Decision (004-4.8):** Produce a first‑person verification document under `docs/verification/epic-004-residual.md` that:
- Reproduces each MVP UI flow (camera feed on grid, resize, idle thumbnail)
- Logs policy for the accepted dev environment (e.g., nokhwa v0.10.11 on Windows using `input‑msmf`)
- Records memory usage (Task Manager) and first‑frame latency for 1‑cam and 4‑cam with packed base64 transport (once 4.6 is on)
- Notes any missing hardware (no UVC to experiment with) and test limitations
- Ends with a completion checklist matching the table in `docs/active-tasks/task_004_4.8.md` (Tested / Skipped / Pending)

**Rationale:** Legacy 2.2 + 2.3 test logs exist in active‑tasks; 4.8 consolidates and upgrades them with {{sp}}usage metrics and steps to reproducible on a fresh checkout.

**Verification acceptance criteria:**
- Numeric or screenshot evidence for each residual story 4.1–4.6.
- Any verification failures become `docs/bugs/` entries, documented and assigned to an epic scoper.

---

## 19. Discovery Timeout: Configurable with Default 10s

**Decision (B-023 fix):** `DiscoveryService` accepts an optional `timeout_ms` parameter (default 10 000 ms). The discovery thread tracks total elapsed time across scans and sleeps, and breaks the main loop when the timeout is reached. `start_discovery` Tauri command passes the timeout from the frontend. `discovery-panel.tsx` exposes a timeout selector dropdown (5s / 10s / 15s / 20s / 30s / No timeout) in both inline and full-panel modes.

**Rationale:** Without a timeout, discovery runs indefinitely — consuming CPU and network resources with no natural stopping point. A configurable timeout lets users balance thoroughness against resource usage. The 10s default is sufficient for local network + serial + webcam enumeration on typical hardware.

**Implementation details:**
- `DiscoveryService.timeout_ms: u64` stored on the struct, default 10 000
- `start()` signature: `start(&self, app_handle: AppHandle, timeout_ms: Option<u64>)` — `None` uses struct default
- Timeout is checked after each scan iteration and during the inter-scan sleep (100ms granularity)
- Frontend `startScan(timeoutMs?: number)` passes the value via `invoke("start_discovery", { timeoutMs })`
- Dropdown disabled while scanning to prevent mid-scan changes

---

## Change log

| Date | Note |
|------|------|
| 2026-07-12 | Initial “Final” write by implementing agent |
| 2026-07-12 | Review: reclassified As-built MVP; gaps + residual tasks linked |
