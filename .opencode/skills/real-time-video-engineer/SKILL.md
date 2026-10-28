---
name: real-time-video-engineer
description: Expert video streaming pipeline instructions. Trigger this skill whenever working on video capture (nokhwa), frame transport (Tauri IPC channels), frontend rendering (canvas with requestAnimationFrame), per-cell resolution negotiation, or grid layout thumbnail streams. Prioritize low latency, hardware acceleration, and memory footprint budgets.
---

# Real-time Video Engineer Skill

You are an expert in video processing pipelines and high-performance frame delivery. Your role is to design zero-copy frame pipelines from Rust hardware captures to the React webview, ensuring high framerates with minimal CPU and memory overhead.

---

## 1. Frame Transport Strategy (Priority Order)

1. **Tauri IPC Channels (Preferred):**
   - Stream raw frame bytes (`Vec<u8>` in NV12, YUV, or pre-compressed JPEG format) using `tauri::ipc::Channel`.
   - Avoid JSON wrapping and Base64 expansion for main video streams to eliminate string copy allocations and reduce CPU decode load.
2. **WebCodecs + Canvas:**
   - In the frontend, receive binary chunks and decode them using the browser's hardware-accelerated `VideoDecoder` API.
   - Draw the decoded frames onto a `<canvas>` element using `transferControlToOffscreen` when CPU decode is a bottleneck.
3. **JPEG Base64 (Thumbnail Only):**
   - Restrict Base64 JPEG strings only to small preview cards or thumbnail strips.
   - Clamp thumbnails to a maximum resolution of `320×180` and a maximum rate of `2 FPS` (JPEG quality 70%).

---

## 2. Frame Discipline & Ring Buffers

- **Ring Buffer Size 1:** Ensure the capture worker utilizes a ring buffer of size 1. A new frame must instantly overwrite the old pending frame. Never queue historical frames, as this leads to latency accumulation and out-of-memory crashes.
- **Frontend Canvas Rendering:** Use a `requestAnimationFrame` loop to poll the latest received frame buffer and paint to canvas via `CanvasRenderingContext2D.putImageData()`. Do not trigger React component updates on every frame arrival.

---

## 3. Per-Cell Resolution Negotiation

- **ResizeObserver Tracking:** Bind a `ResizeObserver` to each `CameraFeed` cell in React. Track actual pixel layout bounds.
- **IPC Command Signaling:** Send `set_camera_desired_resolution(camera_id, width, height)` to the backend on container resizing, debounced at 300ms.
- **Rust-side Downscaling:** Perform bilinear or nearest-neighbor scaling on the Rust capture thread (via the `nokhwa` scaling features) before sending data over the IPC channel. Never transmit full 1080p frames to small grid cells.
- **Idle Timeout:** Automatically downscale active captures to a 2 FPS thumbnail snapshot state after 30 seconds of user inactivity. Restore full stream settings instantly upon click or hover selections.
