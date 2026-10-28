# Bug B-035 — Second UVC stream fails when another camera is at 1080p60

**Status:** fixed
**Priority:** high
**Component:** `src-tauri/src/video/uvc_source.rs`
**Opened:** 2026-10-28
**Closed:** 2026-10-28

---

## Description

With one UVC camera already streaming, starting a second UVC preview fails. The capture thread logs the same Media Foundation error until it gives up. Two cameras are not impossible: the failure tracks hardware-decoder budget, and it clears when the high-rate camera is brought down to 30 fps.

## Expected Behavior

A second UVC preview starts while the first is already streaming. If the GPU cannot also run a 1080p60 hardware decode, Argus should drop the extra load (lower fps) and retry, or stop with one clear error. It should not spam frame errors.

## Actual Behavior

The second stream's capture thread (`[uvc-preview]` on the settings Test Video session) repeats:

```
Frame error #30: Could not get device property MF_SOURCE_READER_FIRST_VIDEO_STREAM: Hardware MFT failed to start streaming due to lack of hardware resources. (0xC00D3704)
```

`0xC00D3704` is `MF_E_HW_MFT_FAILED_START_STREAMING`. Open itself succeeds; `Camera::frame()` fails on every sample because nokhwa refreshes the media type before each read, and that call surfaces the hardware-MFT start failure.

## Steps to Reproduce

1. On the GD-NITRO5, with both `Acer HD User Facing` and `OBSBOT Tiny2Lite` PnP-present, start Argus (`cargo run --no-default-features` at `09f18c0`).
2. Stream the OBSBOT at **1080p 60 fps**.
3. Enable a second camera (grid feed or Settings Test Video).
4. The second stream logs `0xC00D3704` and never delivers frames.
5. Stop, set the OBSBOT to **1080p 30 fps**, and start both again. Both streams run.

## Environment

- OS: Windows (GD-NITRO5 laptop)
- Build: debug, `cargo run --no-default-features`, commit `09f18c0`
- Cameras: Acer HD User Facing + OBSBOT Tiny 2 Lite

## Analysis

nokhwa's Media Foundation source reader uses a hardware MFT by default. On this laptop the hardware decoder can carry two 1080p30 streams and cannot carry 1080p60 plus a second camera. The preview that failed was already a low-rate open (`uvc-preview` is capped at 10 fps), so lowering the *new* stream does not help. The stream already running at 60 fps has to release that budget.

The capture loop treated the HRESULT as a transient read error and logged it 30 times before a generic `video-error`.

**Fix:** when a second UVC capture starts and any open capture is above 30 fps, publish a 30 fps cap, wait for that capture to reopen at 30, and open the new one at `min(requested, 30)`. A lone camera still opens at 60. If a later read still returns `0xC00D3704`, retry once after the same cap, then emit one user-facing `video-error` instead of frame-error spam. Two cameras that are already at or under 30 fps are left alone.

Not retested on the GD-NITRO5 from this environment (no Windows cameras here).
