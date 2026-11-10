# Last Session Notes

**Updated:** 2026-10-28

## L3a WebView2 SharedBuffer AFPk

Windows live frames (and the settings preview) post one packed AFPk buffer via `ICoreWebView2Environment12::CreateSharedBuffer` + `ICoreWebView2_17::PostSharedBufferToScript(READ_ONLY)`, then the host `Close()`s. The page handles `sharedbufferreceived`, keeps the L0a one-in-flight ImageBitmap cap, and calls `releaseBuffer` after that decode settles. QI failure, non-Windows, or `ARGUS_SHARED_BUFFER=0|off|false|no|channel` keeps `Channel<Vec<u8>>` raw AFPk. ImageBitmap still copies; this is not a WebCodecs path.

### Remeasure (operator, release build)

This agent cannot sample WebView2 private bytes. On the same machine as the ~89 MiB/cam private baseline, restart between runs and stamp **idle → 1 live → 2 live** (tree WS and main private). Pass if private bytes do not climb while a camera stays live and the per-camera main-private delta drops versus ~89 MiB. Compare with `ARGUS_SHARED_BUFFER=channel` if the shared-buffer path is on. A miss does not block the Channel fallback.

## B-035 second UVC camera (1080p60)

On the GD-NITRO5, OBSBOT at **1080p60** plus a second camera fails with `MF_E_HW_MFT_FAILED_START_STREAMING` (`0xC00D3704`). The same pair at **1080p30** works. `uvc_source` now caps additional captures at 30 fps, asks the high-rate camera to reopen at 30, retries once, and emits a single `video-error` if that still fails. A lone camera can still open at 60. See `docs/bugs/bug_B-035.md`.

## B-034 (maximize FPS / PTZ lag)

Fixed in the capture gate, not the UI. `needs_software_scale` stays the 125% downscale test. `should_decode_scale` applies it only when the request is ≤640×480. Maximized hero steps (960×540, 1280×720) stay MJPEG passthrough so a larger cell does not JPEG-decode into a bigger RGBA buffer on the capture thread / tokio forwarder. Small-cell downscale is unchanged. `ptz_controller` was not modified.

## Status (2026-07-18)

## Status

| Area | Status |
|------|--------|
| Hero overlay context menu | **Done** — right-click menu on hero camera, grid + margin overlays, persisted |
| EPIC-007 UVC image | Settings / Camera Configuration (selected source) |
| Memory tooling | Tree WS includes WebView2 children |
| **004-4.8 samples** | Idle 443 / 1-cam 503 / 2-cam 610 MiB tree — **FAIL** vs &lt;250 |
| Grid multi-tile res | **≤640×360 Live** |
| Binary frame IPC | **L3a SharedBuffer AFPk** (Windows) + **Channel raw AFPk** fallback |
| HidPoller empty spam | **trace** (no more 2s info spam) |

## Memory samples (operator)

```
01:14:28  2 live:     tree 610.3 MiB (7 procs) · main 38.7 MiB
01:19:36  1 live UVC: tree 503.1 MiB (7 procs) · main 34.2 MiB
01:20:46  idle:       tree 443.2 MiB (7 procs) · main 30.4 MiB
```

### A. Is something logging / leaking?
- **Not a disk log** growing the tree — HidPoller was only console `info` every 2s (now `trace`).
- **~443 MiB idle** = WebView2 baseline (7 processes) with shell loaded.
- **Growth over long sessions** was partly **ImageBitmap** races (stale decode not closed) — fixed with decode generation counter.
- Per-cam add is ~60 MiB tree; restart for consistent measure is still good practice.

### B/C code shipped
1. Grid: `multiTile` → desired res 640×360, all tiles **Live** (no idle Thumbnail demotion).  
2. Binary IPC: `FramePacket::to_binary_wire` + FE `parseBinaryFrame`.  
3. HidPoller empty controller retry → `tracing::trace`.  

## Re-measure after rebuild
Idle / 1-cam / 2-cam tree WS again (expect lower IPC/string cost; WebView2 base still dominates).

## Still open
- Further memory (shared memory / WebCodecs) if tree still ≫250  
- OBSBOT B-024…B-027  
- EPIC-006 AI  
