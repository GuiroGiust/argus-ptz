# Bug B-022 — Video Connection Preview Not Working

**Status:** fixed
**Priority:** high
**Component:** camera-feed.tsx, video_commands.rs, events.rs, uvc_source.rs, frame.rs
**Opened:** 2026-07-12

---

## Description

The video preview in the camera grid is not displaying after configuring UVC cameras. This impacts user experience as they cannot verify that cameras are properly captured.

## Expected Behavior

Video preview should display live feed from configured UVC camera in the camera grid, showing the camera video feed with proper scaling and display settings.

## Actual Behavior

- Video preview remains blank or shows no frame updates
- Frame counter shows 0 FPS
- No error messages or debugging information in the console
- Camera status shows 'Streaming' but no video content is rendered

## Steps to Reproduce

1. Configure a UVC camera in the Camera Configuration dialog
   - Set video protocol to 'Uvc'
   - Provide valid device index, resolution, and frame rate
2. Navigate to the Cameras tab in the main interface
3. Wait for camera to start streaming (typically 2-5 seconds)
4. Observe the camera feed cell - preview is blank
5. Check browser developer tools for console errors or network requests
6. Verify that camera status shows 'Streaming' (green indicator)

## Environment

- OS: Windows 11 23H2
- Frontend: React 19 + TypeScript + Tailwind
- Backend: Rust (Tauri 2, Tokio)
- Video pipeline: nokhwa 0.10.11 with input-msmf backend
- Build: development environment (http://localhost:1420)

## Analysis

### Root Cause

The video preview failure likely occurs due to:

1. **Incorrect FramePacket Format**: The `FramePacket` struct in Rust may have an issue with the data field (Vec<u8>) format compatibility with frontend
2. **Channel Communication**: Issues with the Tauri Channel communication between Rust and frontend
3. **Video Rendering**: Problems in the camera-feed.tsx component with parsing or rendering of JPEG/RGBA frames
4. **Camera Configuration**: Missing or incorrect device configuration parameters preventing video stream start

### Relevant Code Investigation

- `src-tauri/src/commands/video_commands.rs` - Video streaming setup and frame transmission
- `src-tauri/src/video/uvc_source.rs` - UVC camera capture and frame generation
- `src/components/camera/camera-feed.tsx` - Frontend video rendering and canvas operations
- `src/lib/frame-packet.ts` - Frame packet structure and parsing
- `src/components/config/camera-config-dialog.tsx` - Camera configuration form handling

### Diagnostic Steps

1. **Check Backend Video Command Logs**: Look for errors in `video_commands.rs` when starting video
2. **Inspect FramePacket Structure**: Verify that FramePacket.format and data fields are correctly populated
3. **Frontend Debug**: Check browser console for any JavaScript errors in camera-feed.tsx
4. **Network Tab**: Verify that video frames are being transmitted via the Tauri Channel
5. **Canvas Operations**: Check if canvas width/height settings are correct in camera-feed.tsx

### Expected Logs (Post-Fix)

- Success: `[CameraFeed] <camera-id>: Video stream started successfully`
- Error: `[CameraFeed] <camera-id>: Video stream startup failed: <error reason>`
- Frame reception: `[CameraFeed] <camera-id>: Received frame: <width>x<height>`

## Open Issues

1. Video preview remains blank on camera startup
2. No error messages indicate what went wrong
3. Frame rate cannot be verified (shows 0 FPS)
4. Camera status shows as 'Streaming' but no video content
5. Potential race condition between camera startup and preview rendering

## Recommendations

1. **Immediate Debugging Steps**:
   - Add detailed logging for video startup and frame reception
   - Check Channel communication integrity
   - Verify frame format parsing logic

2. **Long-term Fixes**:
   - Implement retry logic for failed video stream startups
   - Add more granular error handling and user feedback
   - Consider video preview fallback to static image when camera fails to provide frames
   - Add diagnostic tools for video stream troubleshooting

3. **Testing Strategy**:
   - Create unit tests for video preview components
   - Implement integration tests for UVC camera streaming
   - Add end-to-end tests for camera configuration and preview functionality

## Next Steps

Residual tasks (implementation plans in `docs/active-tasks/`):

| Task | Scope |
|------|--------|
| **B-022-1** | Fix `PixelFormat` + frame DTO deserialize so JPEG path runs; add frame/error diagnostics |
| **B-022-2** | Video protocol SSOT (`Uvc` not `UVC`) so `CameraGrid` mounts `CameraFeed`; align with task 004-4.1 |

### Code review notes (2026-07-12)

1. **Likely primary bug:** Rust `PixelFormat` serializes as **string variants** (`"Jpeg"` / `"Rgba8"`) by default serde; TS uses **numeric** `PixelFormat.Jpeg = 1`. Then `frame.format === PixelFormat.Jpeg` is false → code treats JPEG bytes as RGBA `putImageData` → blank/garbage canvas while stream is “live”.
2. **Secondary:** `video.protocol` saved as `"UVC"` from form options while grid requires exact `"Uvc"` → placeholder “No UVC video source” (not a feed at all).
3. Transport is already base64 `FramePacketDto` (not integer arrays). Focus B-022 on format enum + protocol + diagnostics, not redoing 004-4.6 binary work.
4. Related residual epic tasks: **004-4.1** (protocol), **004-4.4** (status/errors) — prefer fixing under B-022-* and marking 004-4.1 done if fully covered.

## Priority Assessment

**High Priority**:
- This issue directly impacts the core functionality of the video capture feature
- Users cannot verify camera operation without working previews
- Directly impacts onboarding and user experience for camera configuration

**Near-term Impact**:
- Must be resolved before moving to any additional EPIC implementations
- Critical for video capture feature acceptance testing
- Affects all user stories related to video preview functionality