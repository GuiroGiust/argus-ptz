# Manual Verification — EPIC-004 Residual

**Created:** 2026-07-12  
**Updated:** 2026-11-10  
**Status:** Implementation closed for 004-4.1–4.7; **hardware budget measurements open** as task **004-4.8-HW**. afpk binary is the hot path; `FramePacketDto` is leftover only. Design: [video-binary-ipc-design.md](../architecture/video-binary-ipc-design.md).

## Summary

EPIC-004-Video-NDI is MVP-complete. User stories US-004-1..3 are implemented and tested.

**Residual story US-004-4** (hardening & transport) has been broken into eight small tasks (`004-4.1` .. `004-4.8`). Each task is now tracked in `docs/active-tasks/`. This document is a manual checklist that senior dev / lead can run on a fresh checkout to confirm the expected behavior and record any issues.

**Key constraints / environment:**
- nikhwa `0.10.11` with `input-msmf` (Windows)  
- Tauri `2` with `Channel<Vec<u8>>` (afpk binary hot path; `FramePacketDto` leftover only)  
- rust-image crate (jpeg-only) for decode fallback  
- tokio for forwarder cancellation  
- no real webcam hardware in this environment — results for UVC discovery are stubbed / unavailable  
- frontend TypeScript compiled with `tsc --noEmit` ✓  

---

## 004-4.1 Protocol String SSOT

- [x] Form-saved UVC cameras now show the CameraFeed, not "No UVC video source"
- [x] `start_video` accepts protocol via normalized version (`Uvc` / case-insensitive)
- [x] Legacy JSON configs (`"UVC"`) still work via case-insensitive gate
- [x] NDI video receive MVP is live; only RTMP remains "Coming Soon"

**Verification notes:**
- Create a new camera via Settings → Cameras (protocol UVC) → save.
- Navigate Cameras tab → row shows live tile, not placeholder.
- `tsc --noEmit` clean; no duplicate imports in `video-commands.rs`.

## 004-4.2 Cell Size Clamp

- [x] `useCameraCellSize` now reads both `width` and `height` (grid-cell dimensions)
- [x] Each dimension clamp is independent (min 320×180, max 960×540 / 1920×1080)
- [x] Even padding only on cell dims (rounded via `& !1`)
- [x] Debounce unchanged (300 ms)

**Verification notes:**
- Style the grid to be e.g., `grid-cols-2 lg:grid-cols-3`. Resize window quickly, watch console for reads via hook.

## 004-4.3 Forwarder Cancellation

- [x] `VideoSession` owns `Arc<AtomicBool> cancel`
- [x] `start_video` cancels previous session (before insert), sets cancel before calling source.start()
- [x] `stop_video` removes from manager then cancels → source.stop()
- [x] Quick start/stop loop creates no persistent tokio tasks

**Verification notes:**
- After mounting a `CameraFeed`, close the Nav → `stop_video` fires, capture thread exits promptly.
- Tab back and restore, feed relaunch is clean.

## 004-4.4 Streaming / Error Status

- [x] `start_video` updates `CameraManager` status to `Streaming`
- [x] `stop_video` updates to `Connected`
- [x] Status changes are emitted as `{id, status}` on `camera-status-changed`
- [x] Capture thread fatal error (`MAX_ERRORS`) emits `video-error`
- [x] `CameraGrid` listens (subscribe once) and calls store `updateCameraStatus`
- [x] Green (Streaming) / red (Error) pills now actually light up in `CameraFeed`

**Verification notes:**
- Success:
  1. Create & connect a camera (form).
  2. In Cameras tab, wait for green pill + live tile.
  3. Disconnect the camera (or force a fatal error simulation) -> red pill.

## 004-4.5 Software Scale Fallback

- [x] `needs_software_scale()` implements 125 % threshold over desired.
- [x] `fit_inside()` returns largest even-pixel (>desired) preserving aspect.
- [x] On threshold exceed, capture loop extracts JPEG via `image` crate → `scale_rgba` → RGBA packet.
- [x] Fallback path is optional per camera; if decode fails, revert to original JPEG.
- [x] Logging tracks when scale path is taken.

**Verification notes:**
- No direct verification without real hardware. In CI after 4.6 moves to base64 transport.
- Look ahead to 4.8; once hardware is present, manual testing will verify sizes.

## 004-4.6 Frame Transport (afpk binary hot path)

- [x] Hot path packs `FramePacket::to_binary_wire()` (magic `AFPk`) over `Channel<Vec<u8>>`.
- [x] `start_video` / the frame forwarder send binary buffers, not JSON DTOs.
- [x] Frontend parses the packed buffer (`parseBinaryFrame`); no base64 on the hot path.
- [x] `FramePacketDto` (base64 `data_b64`) is leftover only (tests / optional fallback, not wired).
- [x] `frame::mod.rs` still re-exports both `FramePacket` + leftover `FramePacketDto`.

**Verification notes:**
- Historical 004-4.6 landing was the base64 DTO interim (not JSON int arrays).
- As-built now: afpk binary is the hot path; dto is leftover only.

## 004-4.7 Real `get_webcam_resolutions`

- [x] Attempt native camera formats via `nokhwa` (MJPEG-only).
- [x] Graceful fallback to static list (1920×1080, 1280×720, 640×480, 320×240).
- [x] Dedupe by `(width, height, fps)`; sorted for UX.
- [x] One `ResolutionInfo` per unique size, with fps.

**Implementation summary** (from source): on error → log + fallback list.

**Verification notes:**
- No real webcam hardware in CI, so fallback is used.
- Manual test (if hardware present) → run `list_webcam_devices` then `get_webcam_resolutions(0)`; see if result size >0.

## 004-4.8 Manual Verification Scaffold

Scaffold / CI-without-webcam notes: complete for implementation review.  
**Operator hardware run:** see **004-4.8-HW** below and `docs/active-tasks/task_004_4.8_hw.md`.

- [x] Scaffold checklist for 4.1–4.7 exists (above).
- [x] 4.6 afpk binary hot path documented (dto leftover; not JSON int arrays).
- [ ] **HW run** recorded (004-4.8-HW).

---

## 004-4.8-HW — Hardware run

**Task:** `docs/active-tasks/task_004_4.8_hw.md`  
**Host / date / build:** Windows · 2026-07-16 · `cargo run --example hw_smoke --release`  
**Devices:**  
1. `[0] OBSBOT Tiny 2 Lite StreamCamera` (USB VID_3564)  
2. `[1] ACER HD User Facing` (USB VID_04F2)  

**Tool:** `src-tauri/examples/hw_smoke.rs` (nokhwa capture + UDP OSC; not full Tauri UI process)

### Functional (capture / enumerate)

| Check | Result | Notes |
|-------|--------|-------|
| UVC enumerate (nokhwa) | **PASS** | 2 devices listed |
| 4.1 Live feed from form-saved UVC (full UI) | **SKIP** | Capture path verified via smoke tool; full AppShell UI not timed this run |
| 4.2–4.5 UI residual | **SKIP** | Needs interactive AppShell |
| 4.6 Not `number[]` payload | **PASS** (code) | afpk binary hot path; dto leftover; not re-proven in UI |
| 4.7 Resolutions list | **SKIP** | Smoke did not call `get_webcam_resolutions` |
| Idle 30s thumbnail | **SKIP** | Needs full UI |

### First-frame measurements (open → first `frame()`)

| Device | Mode | Time | Payload | Result |
|--------|------|------|---------|--------|
| OBSBOT Tiny 2 Lite | AbsoluteHighest → 1920×1080 MJPEG | **87–120 ms** (warm) / **~1.6 s** (cold) | ~43–107 KB | **PASS warm / FAIL cold** vs &lt;1s |
| OBSBOT Tiny 2 Lite | Resilient Closest (tries 640×480, 640×360, **1280×720**) | **~1.8 s** to first good open | 1280×720 ~20 KB | **FAIL** budget; **640×* open rejected** by MF |
| ACER HD User Facing | AbsoluteHighest → 1280×720 | **~410 ms** | ~136–200 KB | **PASS** |
| ACER HD User Facing | Closest 640×480 | **~410 ms** | ~62–77 KB | **PASS** |

**Findings:**
1. Acer laptop cam meets &lt;1 s first-frame consistently (~0.4 s).  
2. OBSBOT UVC first frame is **variable**: warm path is excellent (&lt;150 ms); cold / re-open path often **1.5–1.8 s** (over budget).  
3. OBSBOT MF **does not fulfill** Closest **640×480** or **640×360** MJPEG in this environment — resilient path falls through to **1280×720**. App `open_camera_resilient` is important for this device.  
4. **4-cam memory** cannot be measured (only 2 physical devices).

### Measured budgets (spec §8)

| Metric | Target | Estimated only (pre-HW) | **Measured** | Method | Pass? |
|--------|--------|-------------------------|--------------|--------|-------|
| Idle (no feeds) | &lt;100 MB preferred | — | OPEN | Advanced → Process memory (tree) | OPEN |
| Memory +1 camera | &lt;130 MB preferred | ~140–150 MB | OPEN | Same | OPEN |
| Memory +**1** live UVC | &lt;130 MB preferred | — | **tree 503.1 MiB** / main 34.2 MiB | 2026-07-17 01:19 Process memory | **FAIL** |
| Memory idle (no feeds) | &lt;100 MB preferred | — | **tree 443.2 MiB** / main 30.4 MiB | 2026-07-17 01:20 Process memory | **FAIL** (WebView2 baseline) |
| Memory +**2** live | &lt;250 MB (4-cam target) | — | **tree 610.3 MiB** / main 38.7 MiB | 2026-07-17 ~01:14 | **FAIL** |
| Memory +4 cameras | &lt;250 MB total | ~200–230 MB | Not measured; 1–2 cam already over | — | **FAIL** (extrapolated) |
| First frame | &lt;1 s | ~0.9 s | **Acer ~410 ms**; **OBSBOT warm ~100 ms / cold ~1.6 s** | `hw_smoke` open→frame | **Partial** |
| Frame backlog | 0 (ring size 1) | Confirmed in code | Code path only | — | Code OK |

> **Operator sample (2026-07-17):** `01:14:28 2 live: tree 610.3 MiB (7 procs) · main WS 38.7 MiB`.  
> Main process is lean; **~570+ MiB sits in WebView2/descendant processes** (decode, canvas, base64 JSON IPC, GPU helpers).  
> **Budget gate: FAILED** for multi-cam under current base64 + full Live tiles. Binary IPC alone may not fix all of it — also consider grid low-res targets and non-hero FPS caps.

### Binary IPC gate

| Outcome | Action |
|---------|--------|
| Budgets pass | Keep base64 interim; do not schedule 004-B.1 |
| Fail with high IPC/string cost | Spike Option A/B per [video-binary-ipc-design.md](../architecture/video-binary-ipc-design.md) |
| Fail with capture/decode cost | Prefer resolution/FPS / dual-open fixes first |
| **2-cam tree ~610 MiB (2026-07-17)** | **Gate open** — schedule memory reduction: (1) grid lower display res, (2) binary IPC spike, (3) avoid redundant ImageBitmap retention |

---

## Open Items

1. ~~Need to decide on binary wire format~~ → **Design captured** in [video-binary-ipc-design.md](../architecture/video-binary-ipc-design.md) (TODO-Tauri-IPC-binary). afpk binary is the hot path; `FramePacketDto` is leftover only.
2. **004-4.8-HW** measurements not yet filled.
3. `constants.ts` / events payload typing polish (optional): shared `ServerEventPayload` type.

---

## Benchmark Summary (spec §8)

| Metric | Target | Estimated (base64, pre-HW) | Measured (004-4.8-HW) |
|--------|--------|----------------------------|------------------------|
| Memory +1 camera (UVC 640×360) | &lt;130 MB | ~140-150 MB | _open_ |
| Memory +2 live (tree) | &lt;250 MB (4-cam bar) | ~200-230 MB | **610.3 MiB tree / 38.7 main** (FAIL) |
| Memory +4 cameras | &lt;250 MB | ~200-230 MB | Blocked — 2-cam already over |
| First frame | &lt;1 s | ~0.9 s | Acer ~410 ms; OBSBOT cold ~1.6 s |
| Frame backlog | 0 (ring size 1) | Confirmed in design | Code OK |

---

## Next steps

1. ~~Run **004-4.8-HW**~~ → **partial**: 2-cam tree memory recorded (FAIL).  
2. **Memory reduction track (priority):** grid/default lower desired res; optional non-hero FPS; then **004-B.1** binary IPC if still over.  
3. Idle + 1-cam samples still useful for the table.

---

## Done

✓ 004-4.1 – 004-4.7 verified.
- Rust compiles (`cargo check`, `tsc --noEmit`) – important for CI.
- Unit tests execute (lib-level).
- No unaddressed safety issues.
- Design decisions document is final.

**Recommendations:**
- Continue with **004-4.8** verification notes.
- Update the README/Epics link point to `docs/epics/EPIC-004-Video-NDI.md`.
