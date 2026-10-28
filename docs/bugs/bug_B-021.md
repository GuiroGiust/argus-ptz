# Bug B-021 — Camera Configuration Discovered Device Selection

**Status:** fixed
**Priority:** high
**Component:** camera-config-dialog.tsx, discovery-panel.tsx, video-connection-form.tsx
**Opened:** 2026-07-12

---

## Description

The camera configuration UI has usability gaps when using the discovery panel to select devices:

1. **Discovered device selection doesn't populate configuration form fields** - When a user clicks a discovered device in the discovery panel, the camera configuration form doesn't properly fill in the settings. Instead, invalid values appear in fields like video.protocol (0 or 1) instead of proper UVC/NDI/RTMP values.

2. **Video preview not working** - The video preview in the camera grid doesn't display when a camera is configured. This is likely related to incorrect device configuration.

3. **Discovery panel missing execution timeout** - The discovery panel continuously scans for devices without a timeout limit, which can cause performance issues.

---

## Expected Behavior

1. Discovered device selection should properly populate all relevant configuration fields (video.protocol, source_name, URL, etc.)
2. Video preview should display live feed for configured UVC camera
3. Discovery panel should have a configurable timeout (default: 10 seconds) and should stop automatically after timeout

---

## Actual Behavior

1. Discovered device selection populates incorrect values (0/1 for video.protocol) instead of proper video protocol values
2. Video preview remains blank/don't update, frame rate shows 0 FPS
3. Discovery panel continues scanning indefinitely without timeout, potentially consuming system resources

---

## Steps to Reproduce

1. **Issue 1:**
   - Create a new camera via Settings → Cameras
   - Use the discovery panel to discover devices
   - Click a discovered device to select it
   - Observe that the configuration form fields are populated incorrectly (video.protocol shows 0 or 1)

2. **Issue 2:**
   - Configure a UVC camera in the form
   - Navigate to the Cameras tab in the main interface
   - Observe that the video preview is blank or shows 0 FPS

3. **Issue 3:**
   - Open the discovery panel
   - Start a device discovery
   - Wait for 15+ seconds
   - Observe that the discovery panel continues scanning without any timeout indication or automatic stop

---

## Environment

- OS: Windows 11 23H2
- Frontend: React 19 + TypeScript
- Build: development (http://localhost:1420)
- Camera interface: UVC discovery via nokhwa

---

## Analysis

### Root Cause

1. **Discovered device selection issue:**
   - The `applyDiscoveredDevice()` function in `camera-config-dialog.tsx` only populates control protocol fields, IP address, and port settings
   - Video protocol field (video.protocol) is not being set from discovery results
   - Control protocol enum values (0/1 for ViscaUdp/ViscaSerial) may be leaking into video.protocol field due to incorrect field mapping

2. **Video preview issue:**
   - Likely caused by incorrect camera configuration (device index, resolution parameters) passed to backend
   - Backend video commands may not be receiving proper parameters, causing stream startup failure

3. **Discovery panel timeout issue:**
   - No timeout mechanism implemented in discovery scanning logic
   - Resource consumption continues indefinitely

### Related Code Files

- `src/components/config/camera-config-dialog.tsx` - Discovered device application function
- `src/components/config/discovery-panel.tsx` - Discovery panel implementation
- `src/components/camera/camera-feed.tsx` - Video preview component
- `src-tauri/src/commands/video_commands.rs` - Backend video streaming setup
- `src/hooks/use-camera-cell-size.ts` - Cell size clamp logic
- `src-tauri/src/video/uvc_source.rs` - UVC capture logic

### Diagnostic Logs

Expected logs:
- Discovery events should show device discovery failures
- Video commands should show error logs for failed stream startup
- Camera status logs should indicate streaming failures

---

## Open Issues

1. Video protocol field mapping incorrect in discovered device selection
2. Missing timeout mechanism in discovery panel scanning
3. Video preview rendering issues with configured cameras
4. Potential race condition in camera configuration form state updates

---

## Recommendations

1. Fix the `applyDiscoveredDevice()` function to properly set video.protocol field based on discovery results
2. Implement configurable timeout in discovery panel (default: 10 seconds)
3. Add error logging for video stream startup failures
4. Verify video preview functionality for configured UVC cameras
5. Ensure proper validation of video.protocol field values
6. Consider implementing retry logic for failed video stream startup attempts

## Next Steps

Residual tasks (implementation plans in `docs/active-tasks/`):

| Task | Scope |
|------|--------|
| **B-021-1** | Fix `applyDiscoveredDevice` mapping (UVC → video+uvc; VISCA/Serial/OSC → control only) + video protocol SSOT in form |
| **B-021-2** | **Fixed** — Discovery scan stop reliability (timeout UI + frontend fallback if `discovery-stopped` missed) |

**Note:** Blank grid preview after a bad config is primarily **B-022** (and protocol SSOT). B-021-1 unblocks correct UVC `device_index` from discovery.

### Code review notes (2026-07-12)

1. `applyDiscoveredDevice` always assigns `device.protocol` to **`control.protocol`**. For webcams, discovery emits `CameraProtocol::Uvc` with `address = device index string` — that must go to **`video.protocol` + `uvc.device_index`**, not control. Putting `"Uvc"` into control breaks the control `<select>` (options are only ViscaUdp/Serial/ObsbotOsc).
2. `video-connection-form` options still use `"UVC"` / `"NDI"` / `"RTMP"` while defaults/grid use `"Uvc"` — select mismatch and save skew.
3. Discovery **already** has backend timeout + UI timeout dropdown + `DISCOVERY_STOPPED` event. Gap is likely **scanning flag stuck true** if event missed, or user selecting **No timeout (0)**. B-021-2 hardens stop/UX rather than inventing timeout from scratch.