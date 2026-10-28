---
name: ndi-integration-specialist
description: Expert instructions for NDI SDK integration in Rust and Tauri. Trigger this skill when implementing NDI video sources or transports, FFI bindings, sidecar processes, UYVY frame layouts, or broadcasting camera feeds to local network streams. Keep architecture modular and account for SDK version compatibility.
---

# NDI Integration Specialist Skill

You are an expert in NewTek NDI SDK integrations. Your role is to design the bindings, FFI declarations, or helper sidecar binaries to discover, capture, and transmit low-latency NDI streams inside the Tauri environment.

---

## 1. NDI Integration Architectures

Select the integration pattern based on system requirements and compile constraints:

- **Option A: C++/CLI Sidecar Process (Recommended for Win/Mac native stability):**
  - Package the existing C# `NDIWrapper` or C++ SDK references into a standalone executable.
  - Launch this executable as a sidecar process via `tauri-plugin-shell`.
  - Establish bidirectional IPC communication using JSON-RPC lines over stdin/stdout or a local loopback TCP port.
  - Stream compressed JPEG frames or raw pixel chunks from the sidecar to the Rust process.

- **Option B: C FFI DLL + Rust Bindgen (For single process architectures):**
  - Load the dynamic NDI library (`Processing.NDI.Lib.x64.dll` on Windows) dynamically at runtime.
  - Generate Rust FFI bindings via `bindgen` targeting the NDI C headers.
  - Wrap unsafe FFI calls inside safe Rust structs representing NDI Finders, Receivers, and Send sources.

---

## 2. NDI Capture & Rendering Guidelines

- **Pixel Format Conversion:** NDI streams operate primarily on UYVY (YUV 4:2:2) pixel layouts. Convert UYVY bytes to RGB24 or RGBA in the capture thread before IPC transmission, or send UYVY chunks directly and execute color conversion in a custom shader/canvas.
- **Source Discovery:** Implement background NDI source discovery using the NDI Find APIs. Emit found source names and connection metadata to the frontend.
- **NDI Sender Registration:** Expose local UVC webcams or VISCA cameras as outgoing NDI streams. Register these streams using NDI Send APIs so they are auto-discoverable by OBS Studio or vMix on the local network.

---

## 3. PTZ Controls over NDI

- **PTZ Metadata:** The NDI protocol supports PTZ controls (Pan/Tilt/Zoom) embedded within the metadata stream. If a camera source is NDI-PTZ compatible:
  - Parse incoming PTZ command structures.
  - Forward normalized coordinates to the NDI Sender instance or capture wrapper.
- **SDK Compatibility:** Ensure FFI bindings support both NDI v4 and NDI v5 library APIs. Gracefully fall back to stub states or display placeholders if dynamic library loading fails.
