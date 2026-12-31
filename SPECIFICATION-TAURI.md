# Argus PTZ — Tauri 2 + React Specification

**Version:** 1.1
**Date:** June 2026
**Last Updated:** 2026-06-19
**Status:** Living Document — Update whenever architecture or requirements change.
**Stack:** Tauri 2 (Rust) + React 19 (TypeScript + Tailwind CSS)

---

## 1. Project Overview

A cross-platform desktop application for independent control of multiple PTZ cameras via gaming controllers, keyboard, or mouse. Built on Tauri 2 with a Rust backend (async tokio runtime) and a React 19 frontend using Zustand + Immer for state management. Supports VISCA (UDP/Serial), OBSBOT OSC, and NDI protocols with modular transport extensibility and live video streaming via webcam (nokhwa) and NDI.

| Property | Value |
|---|---|
| Shell | Tauri 2 (Rust + WebView) |
| Backend | Rust (tokio, serde, gilrs, hidapi, nokhwa, rosc) |
| Frontend | React 19 / TypeScript / Tailwind CSS 3+ |
| State | Zustand + Immer (frontend), `Arc<RwLock<T>>` (Rust) |
| Persistence | JSON via serde in Tauri app data dir |
| Input | Windows: hidapi (raw HID), non-Windows: gilrs; keyboard hotkeys (EPIC-008) |
| Target | LAN, low-latency (<100ms PTZ commands) |

## How to Use This Document

- This is the **single source of truth** for all implementation decisions.
- All Epics, User Stories, and Tasks in `ROADMAP.md` and `docs/epics/` must align with this spec.
- When in doubt, refer back here before implementing.

---

## 2. Architecture Principles

- **Rust services as source of truth.** Camera management, PTZ control, input polling, discovery, and curve evaluation all live in Rust. Frontend invokes via `#[tauri::command]` IPC and receives events.
- **Trait-based transports.** `trait CameraTransport` defines async PTZ methods. Protocol implementations (VISCA UDP/Serial, OBSBOT OSC) satisfy this trait. A `TransportRegistry` maps `CameraProtocol` → factory fn.
- **Command-driven IPC.** All mutations flow React → Rust via `invoke()` calls. State queries (e.g. `get_cameras`) are also commands.
- **Event-driven notifications.** Rust emits Tauri events for axis changes, button presses, device discovery, camera status, and video frames. React subscribes via `useTauriEvent` hooks and feeds Zustand stores.
- **Polling loops in Rust.** Gamepad polling (Windows: ~100Hz via hidapi raw HID thread; non-Windows: ~50Hz via gilrs tokio interval) and PTZ command dispatch (~20Hz via tokio interval) run as async tasks. No polling in the frontend — just event listeners.
- **Frontend separation.** React components (View) + Zustand stores + custom hooks (ViewModel) + Rust state (Model/Services). No DI framework — hooks import stores directly.
- **Sensitivity curves in Rust.** Linear, Exponential, Bezier math implemented in `CurveEngine`, exposed as a Tauri command for live preview in the Bezier editor.

---

## 3. Core Data Models (Rust-first)

All models derive `Serialize`, `Deserialize`, `Debug`, `Clone`. Frontend mirrors these as TypeScript interfaces.

```rust
// --- Enums ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CameraProtocol {
    ViscaUdp,
    ViscaSerial,
    ObsbotOsc,
    Uvc,
    Ndi,
    Rtmp,
    /// Video-only / no PTZ (laptop webcam, fixed cameras). No transport registered.
    None,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CameraConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
    Streaming,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CurveType {
    Linear,
    Exponential,
    Bezier,
}

// --- Core Structs ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraSource {
    pub id: Uuid,
    pub source_name: String,
    pub video: VideoConnectionSettings,
    pub control: ControlConnectionSettings,
    pub uvc: UvcSettings,
    pub presets: Vec<CameraPreset>,
    pub preset_offset: (f64, f64, f64),  // pan, tilt, zoom
    pub status: CameraConnectionStatus,
    pub is_active: bool,
    // Transport is created lazily via TransportRegistry::create() and cached.
    // Not serialized. See TransportRegistry for protocol dispatching.
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraPreset {
    pub id: Uuid,
    pub number: u32,
    pub name: String,
    pub pan: f64,
    pub tilt: f64,
    pub zoom: f64,
    pub focus: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoConnectionSettings {
    pub protocol: String,   // "NDI", "RTMP"
    pub source_name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlConnectionSettings {
    pub protocol: CameraProtocol,
    pub ip_address: String,
    pub port: u16,
    pub serial_port: String,
    pub default_pan_tilt_speed: f32,  // default 0.3
    pub default_zoom_speed: f32,       // default 0.5
    /// When protocol is Uvc: preferred USB friendly name (often mirrored from UvcSettings).
    #[serde(default)]
    pub uvc_device_name: String,
    /// When protocol is Uvc: fallback enumeration index.
    #[serde(default)]
    pub uvc_device_index: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UvcSettings {
    /// Hint only — USB enumeration order can change across reboots/replugs.
    pub device_index: u32,
    /// Preferred stable identity: nokhwa `human_name` (matched case-insensitively).
    #[serde(default)]
    pub device_name: String,
    pub width: u32,   // default 1920
    pub height: u32,  // default 1080
    pub frame_rate: u32, // default 30
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControllerProfile {
    pub name: String,
    pub controller_id: String,
    pub mappings: Vec<ButtonMapping>,
    pub pan_curve: CurveType,
    pub zoom_curve: CurveType,
    pub pan_bezier: BezierParams,
    pub tilt_bezier: BezierParams,
    pub zoom_bezier: BezierParams,
    pub pan_axis: String,
    pub tilt_axis: String,
    pub zoom_axis: String,
    pub pan_tilt_speed_axis: String,
    pub zoom_speed_axis: String,
    pub invert_pan: bool,
    pub invert_tilt: bool,
    pub invert_zoom: bool,
    pub pan_dead_zone: f64,   // [0, 0.5]
    pub tilt_dead_zone: f64,
    pub zoom_dead_zone: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ButtonMapping {
    pub action: String,
    pub primary_button: String,
    pub secondary_button: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BezierParams {
    pub x1: f64, pub y1: f64,
    pub x2: f64, pub y2: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoystickValues {
    pub pan: f64,        // [-1, 1]
    pub tilt: f64,       // [-1, 1]
    pub pan_speed: f64,  // [0, 1]
    pub zoom: f64,       // [-1, 1]
    pub zoom_speed: f64, // [0, 1]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredDevice {
    pub id: String,
    pub name: String,
    pub protocol: CameraProtocol,
    pub address: String,
    pub port: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControllerInfo {
    pub display_name: String,
    pub id: String,
    pub controller_type: String,
    pub available_axes: Vec<String>,   // runtime-discovered from HID descriptor
    pub button_count: u16,             // runtime-discovered from HID button caps
    pub has_vendor_profile: bool,      // whether a saved vendor byte map exists for this VID:PID
}

// ── Layer 1: HID Vendor Profile (byte-offset mapping) ──

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorAxisDef {
    pub offset: usize,
    pub logical_min: i32,
    pub logical_max: i32,
    #[serde(default = "default_mapping_type")]
    pub mapping_type: String,    // "axis", "button", or "dpad"
    #[serde(default)]
    pub inverted: bool,
    #[serde(default)]
    pub bit_index: Option<u8>,   // single bit for "button" (dpad uses VendorDpadDef.bit_index)
    /// Normalized idle rest in [-1, 1] from Quick Setup idle calibration or Byte Mapper "Capture rest".
    /// Used so Pan/Tilt Speed and Zoom Speed measure distance-from-rest (0%…100% press).
    /// Omitted until calibrated; runtime falls back to name heuristic (lt/rt → -1, sticks → 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorDpadDef {
    pub offset: usize,
    pub bit_index: u8,
    pub logical_min: i32,
    pub logical_max: i32,
    #[serde(default)]
    pub inverted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorProfile {
    pub name: String,
    pub report_id: u8,
    pub axes: HashMap<String, VendorAxisDef>,
    #[serde(default)]
    pub dpads: HashMap<String, VendorDpadDef>,
}

// ── Layer 1: Raw report event payload ──

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawReportPayload {
    pub controller_id: String,
    pub report_id: u8,
    pub bytes: Vec<u8>,
    pub deltas: Vec<ByteDelta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ByteDelta {
    pub offset: usize,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoSourceConfig {
    pub protocol: String,   // "UVC", "NDI", "RTMP"
    pub source_name: String,
    pub url: String,
}
```

---

## 4. PTZ Control Protocols

### 4.1 CameraTransport Trait

```rust
#[async_trait]
pub trait CameraTransport: Send + Sync {
    async fn send_async(&self, command: Vec<u8>, delay_ms: u64) -> Result<()>;
    async fn send_pan_tilt_relative(&self, pan: f64, tilt: f64, speed: f64) -> Result<()>;
    async fn send_zoom_relative(&self, zoom: f64, speed: f64) -> Result<()>;
    async fn send_pan_tilt_absolute(&self, pan: f64, tilt: f64, speed: f64) -> Result<()>;
    async fn send_zoom_absolute(&self, zoom: f64, speed: f64) -> Result<()>;
    async fn recall_preset(&self, pan: f64, tilt: f64, zoom: f64, focus: f64) -> Result<()>;
    async fn send_command(&self, command: Vec<u8>) -> Result<()>;
}
```

### 4.2 TransportRegistry

```rust
pub type TransportFactory = Arc<dyn Fn(ControlConnectionSettings) -> Box<dyn CameraTransport> + Send + Sync>;

pub struct TransportRegistry {
    factories: HashMap<CameraProtocol, TransportFactory>,
}

impl TransportRegistry {
    pub fn register(&mut self, protocol: CameraProtocol, factory: TransportFactory);
    pub fn create(&self, settings: &ControlConnectionSettings) -> Result<Box<dyn CameraTransport>>;
}
```

### 4.3 Implemented Protocols

| Protocol | Transport | Status | Details |
|---|---|---|---|
| VISCA UDP | `ViscaUdpTransport` | DONE | `tokio::net::UdpSocket`, byte-level commands, speed scaling, preset recall |
| VISCA Serial | `ViscaSerialTransport` | DONE | `tokio-serial` (9600 8N1), relative PTZ, absolute, presets |
| OBSBOT OSC | `ObsbotOscTransport` | DONE | `rosc` + UDP port 16284, gimbal PTZ, 50ms debounce; extra OSC builders unit-tested |
| None (no control) | — | DONE | No factory; `connect_camera` → Connected without socket; PTZ loop skips |
| **USB/UVC Control** | `UvcControlTransport` | **DONE** (Windows) | DirectShow `IAMCameraControl` pan/tilt/zoom; non-Windows stub. Story **US-003-6**. Design: [docs/architecture/uvc-control-transport.md](./docs/architecture/uvc-control-transport.md) |
| NDI Control | `NdiControlTransport` | implemented (ndi_control.rs), hw-unverified | Windows NDI PTZ via active video receiver or short-lived receiver; registered for `CameraProtocol::Ndi` (separate from UVC control) |

### 4.4 Protocol Feature Matrix

- **VISCA UDP:** Full relative/absolute pan/tilt/zoom, speed scaling, stop-on-zero, broadcast discovery (port 52381)
- **VISCA Serial:** Simplified zoom (tele/wide/stop, no speed control), COM port enumeration
- **OBSBOT OSC:** UDP **16284**, addresses under `/OBSBOT/WebCam/General/*` and `/OBSBOT/WebCam/Tiny/*` (aligned with legacy Argus_PTZ C#). Relative PTZ via stepped `SetGimMotorDegree`; zoom `SetZoom` 0–100; connect `Connected` + `WakeSleep`. Discrete Controller Remap / PTZ panel actions map through `dispatch_button_action` / `ButtonActionService` → `ObsbotOscTransport::apply_controller_action`: Auto Focus, Exposure, **White Balance One Shot**, **Kelvin WB** (`White Balance 3200K`…`6500K` → `SetColorTemperature` 2800–6500), **AI Mode** / **Tracking Mode** / **AI Lock**, Reset, Preset Load → `TriggerPreset`. Enum table: [obsbot-osc-advanced-surface.md](./docs/architecture/obsbot-osc-advanced-surface.md). **Do not** use `GetGimbalPosInfo` for product pose (too slow / noisy); software-tracked pose only.
- **None:** Video-only profiles; control Test Connection disabled; no PTZ dispatch
- **UVC Control:** USB devices with UVC CT pan/tilt/zoom via DirectShow `IAMCameraControl` (Windows). Control protocol `CameraProtocol::Uvc` (distinct from video string `"Uvc"`). Device identity from `UvcSettings` / `control.uvc_device_*`. Relative PTZ maps to absolute CT steps; open-per-command via `spawn_blocking`. Dual-open with live nokhwa capture may fail — Test Connection stops preview first; busy errors are surface-clear.

### 4.5 UVC Control Transport (as-built)

- **Epic / story:** EPIC-003 **US-003-6** (implemented 2026-07-16)
- **Code:** `src-tauri/src/transports/uvc_control.rs`; registered in `lib.rs` for `CameraProtocol::Uvc`
- **Probe:** `test_control_connection(settings, uvc?)` / `probe_control_connection_with_uvc`
- **Architecture:** [docs/architecture/uvc-control-transport.md](./docs/architecture/uvc-control-transport.md)
- **Not the same as** UVC **video** (`UvcVideoSource` / EPIC-004)
- **Operator flow:** Video UVC + control **Uvc** for USB PTZ heads; video UVC + control **None** for fixed webcams (discovery default unchanged)
- **Follow-up:** Shared session with video pipeline (design S2) if dual-open blocks live PTZ on target hardware

---

## 5. Video Streaming Strategy

### 5.1 Preferred Transport (Priority Order)

1. **WebView2 SharedBuffer AFPk (Windows, L3a) with Channel fallback.** Packed AFPk (`FramePacket::to_binary_wire`, magic `AFPk`) is the live frame. On Windows, when WebView2 Runtime is **111+** (SDK **1.0.1661.34+**), the session pump posts on the UI thread via `WebviewWindow::with_webview` to the subscriber's owner window (`main` or `popout`): `environment()` QI `ICoreWebView2Environment12::CreateSharedBuffer`, copy the AFPk bytes, `controller().CoreWebView2()` QI `ICoreWebView2_17::PostSharedBufferToScript(READ_ONLY, {"cam","seq"})`, then host `Close()`. wry has no SharedBuffer API; this is the controller QI path. The page listens for `chrome.webview` `sharedbufferreceived`, `getBuffer()` feeds the existing `parseBinaryFrame` / ImageBitmap path (one JPEG decode in flight), and **`releaseBuffer` runs after that decode settles**. One-shot post-then-Close per frame (script holds at most the in-flight decode; dropped frames release immediately). QI failure, a missing owner window, non-Windows, or `ARGUS_SHARED_BUFFER=0|off|false|no|channel` keeps **`Channel<Vec<u8>>` raw AFPk**. ImageBitmap still decodes its own copy — this removes the IPC byte copy only.
2. **WebCodecs API + shared memory** — progressive upgrade, not this slice. Rust would feed raw frames via named pipe/shared memory. React would decode with `VideoDecoder`.
3. **getUserMedia** — single-camera preview only. Browser's native API. Useful for testing without Rust video pipeline.
4. The binary Channel wire format (`video/frame.rs` `to_binary_wire`, `src/lib/frame-packet.ts`) is as-built and remains the SharedBuffer fallback; the base64 DTO was removed 2026-11-22.

### 5.2 Frame Handling Rules

- Exactly **one pending frame** per camera (ring buffer of size 1). New frame overwrites old. The Windows shared-buffer path is one-shot (create, post, host `Close()`), not a second queued ring; the script releases any frame it does not decode.
- Frontend `requestAnimationFrame` loop reads latest frame data, draws to `<canvas>` via `CanvasRenderingContext2D.putImageData()`. No per-frame React re-renders.
- **Active camera:** full configured resolution (max 1920×1080).
- **Grid cameras:** resolution proportional to cell size, clamped to [320×180, 960×540]. Rust downscales before IPC send.
- **Decode-scale budget (B-034):** The capture thread JPEG-decodes and scales only when the frame is a true small-cell downscale: capture exceeds 125% of the request **and** the request is at most 640×480 (grid, thumbnail, default-window hero). Larger live targets — maximized hero steps 960×540 and 1280×720 included — stay MJPEG passthrough even when capture is still above 125% of the request. The browser scales that JPEG. Growing the hero cell must not turn a full-size capture into a larger RGBA buffer on the shared capture/tokio budget.
- **Tracking frames (US-006-1):** when tracking is enabled, the live pump copies the newest JPEG into a single pending slot. Decode and inference run on the tracking thread, not on the video or PTZ path. One detector session is shared across cameras.
- **Thumbnails:** fixed 320×180, 2 FPS max.
- **Idle timeout:** 30s inactivity → thumbnail-only JPEG snapshot until reselected.
- **Per-cell resolution negotiation:** `ResizeObserver` → `set_camera_desired_resolution` Tauri command.
- **Windows UVC, multiple cameras (as-built, B-035):** Two UVC previews can stream together. A 1080p60 hardware decode plus a second camera can fail with `MF_E_HW_MFT_FAILED_START_STREAMING` (`0xC00D3704`); the same pair at 1080p30 works (GD-NITRO5). When another capture is already open above 30 fps, Argus caps UVC opens at 30 fps, asks that capture to reopen at 30, and retries. If that still fails, one `video-error` is emitted instead of repeated frame-error logs.

### 5.3 VideoSource Trait

```rust
pub trait VideoSource: Send + Sync {
    fn start(&mut self) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn configure(&mut self, config: VideoSourceConfig) -> Result<()>;
}
```

### 5.4 NDI Strategy

- **Option A (recommended):** C++/CLI sidecar process. Package existing NDIWrapper as standalone exe, launch via `tauri-plugin-shell`, JSON-RPC over stdin/stdout.
- **Option B:** C FFI DLL + Rust `bindgen`. Thin C wrapper over NDI C SDK. No process boundary.
- Frontend: NDI video receive and **NDI PTZ control** are selectable; control is implemented (`ndi_control.rs`), hw-unverified (Windows only). RTMP remains "Coming Soon".

### 5.5 RTMP

- `RtmpVideoSource` is a stub (`video/rtmp_stub.rs`): `start()` returns `AppError::VideoError("RTMP video sources are not yet implemented — coming soon")` (rtmp_stub.rs:17). No FFmpeg loader module exists; RTMP remains disabled in the connection form.

---

## 6. Controller & Input System

### 6.1 Two-Layer Architecture

The controller pipeline has two independent layers:

```
HID report bytes          Named axes                  Camera commands
    │                          │                            │
    ▼                          ▼                            ▼
┌──────────────┐    ┌────────────────────┐    ┌───────────────────────┐
│  Layer 1     │    │  Layer 2           │    │  PTZ Controller       │
│  HID Byte    │───→│  Controller        │───→│  (ptz_controller.rs)  │
│  Mapping     │    │  Profile           │    │                       │
│              │    │                    │    │  Applies curves,      │
│  Raw bytes   │    │  pan_axis/         │    │  dead zones, invert,  │
│  → named     │    │  tilt_axis/zoom    │    │  dispatches to        │
│  axes        │    │  _axis selectors   │    │  transport            │
└──────────────┘    └────────────────────┘    └───────────────────────┘
      ↑                        ↑
 VendorProfile          ControllerProfile
 (saved per VID:PID)    (saved per user per camera)
```

**Layer 1 — HID Byte Mapping** (new in v1.1):
- Maps raw byte offsets in the HID input report to named axes/buttons/dpads.
- Handles controllers with vendor-specific report formats (e.g., PS4 DS4 report 0x11) where standard `HidP_GetUsageValue` fails.
- Configured via the `ControllerByteMapper` UI — a wizard that shows live raw bytes, highlights changing bytes, and lets the user name each offset.
- Supports three mapping types:
  - **axis** — a full byte mapped as an analog axis (e.g., `left_x` at offset 2).
  - **button** — a single bit mapped as a boolean button (e.g., `cross_btn` at offset 5 bit 0).
  - **dpad** — a 4-bit nibble mapped as a directional pad; stored as a single entry in `VendorProfile.dpads` (keyed by name, with `VendorDpadDef` specifying `offset` and `bit_index`). The backend expands this to 4 named values (`{name}_up`, `{name}_right`, `{name}_down`, `{name}_left`) when building `VendorOverride` entries.
- The Byte Mapper UI shows a live D-pad arrow visualization (↑→↓←) in the popover when editing a bit that belongs to a dpad nibble.
- The overview table displays dpad entries with inline direction arrows that glow green as the user presses the D-pad on the controller.
- Output: a `VendorProfile` JSON file saved to `app_data_dir/controller-profiles/{VID}_{PID}.json`.
- If no vendor profile exists for the controller's VID:PID, the Layer 2 remap dialog is **blocked** — the user must create one first.

**Layer 2 — Controller Profile** (existing, unchanged):
- Maps named axes (`left_x`, `left_y`, `right_x`, `right_y`, `lt`, `rt`, `z_axis`, `dpad_up`, `dpad_right`, `dpad_down`, `dpad_left`) to camera controls (pan, tilt, zoom).
- Configurable via the existing `ControllerRemapDialog`: axis selectors, invert, dead zones, sensitivity curves, bezier editor.
- Output: a `ControllerProfile` JSON file saved to `app_data_dir/profiles/`.

### 6.2 Gamepad Input — Dual Backend

**Why two backends?** Windows.Gaming.Input (WGI), which `gilrs` wraps on Windows, was found to enumerate controllers but return zeros for all axis values on the target Windows 11 system (see Bug B-003). The controllers worked correctly via DirectInput and raw HID, but WGI's abstraction layer could not translate HID state into axis values. This forced a Windows-specific path reading HID reports directly, bypassing WGI entirely. On non-Windows platforms `gilrs` works correctly and remains unchanged.

| Platform | Backend | Library | Poll Rate | Discovery |
|----------|---------|---------|-----------|-----------|
| Windows | `HidPoller` | hidapi + WIN32 `HidP_*` | ~100Hz (`thread::sleep(10ms)`) | HID report descriptor at runtime |
| non-Windows | `GilrsPoller` | gilrs | ~50Hz (tokio interval) | gilrs enumeration |

**Windows HID path (`src-tauri/src/services/input_service_windows.rs`):**

- Enumerates all HID devices with usage page 1 / usage 5 (Generic Desktop Gamepad).
- Opens each matching device via `CreateFileW`, reads its HID report descriptor via `HidD_GetPreparsedData` + `HidP_GetValueCaps`.
- **Axis discovery:** Scans Generic Desktop value caps (usage page 0x01) for known axis usages (0x30=left_x, 0x31=left_y, 0x32=lt, 0x33=right_x, 0x34=right_y, 0x35=rt) and hat switch (0x39). Each axis's logical min/max and bit size are read from the descriptor for proper normalization.
- **Button discovery:** Counts buttons via `HidP_GetButtonCaps` (usage page 0x09, `ReportCount` sum). Falls back to value caps if button caps yield nothing.
- **Vendor profile fallback (Layer 1):** When `HidP_GetUsageValue` fails for a given axis (e.g., PS4 vendor report 0x11 has no value descriptors), the poll loop falls back to raw byte extraction using the `VendorProfile` loaded for that VID:PID. Three extraction modes exist:
  - `mapping_type: "axis"` — reads the full byte value and normalizes via logical min/max.
  - `mapping_type: "button"` — extracts a single bit at `bit_index`, returns 1.0 or 0.0.
  - `mapping_type: "dpad"` — extracts a 4-bit nibble at `bit_index`, decodes the standard HID hat encoding (0=N, 1=NE, ..., 7=NW, 8+=idle), and returns 1.0/0.0 per direction matched against the axis name (`HAT_DIRECTIONS` lookup).
  If no profile exists, the axis reads 0.0 — the `ControllerInfo.has_vendor_profile` flag signals the frontend to prompt the user to use `ControllerByteMapper`.
- **Synthetic z_axis:** When both lt (0x32) and rt (0x35) are present, `z_axis = (rt - lt).clamp(-1, 1)` is computed in the poll loop and exposed as a single combined trigger axis in `ui_axes`. If only one trigger exists, lt/rt are exposed separately.
- **Hat switch decoding (usage 0x39):** When a hat switch value cap is detected (4-bit directional pad), it is decoded into 4 discrete boolean axes (`dpad_up`, `dpad_right`, `dpad_down`, `dpad_left`) based on the standard HID hat encoding. Diagonals activate two axes simultaneously (e.g., NE → up + right). Values: 1.0 active, 0.0 idle. Appear as additional named axes in `ui_axes`. If `HidP_GetUsageValue` fails for the hat switch (e.g., vendor report formats without value descriptors), the vendor profile fallback attempts a single `VendorDpadDef` entry in `dpads` at the byte offset, which the poll loop expands to 4 named directions.
- **Raw report event:** Every poll cycle emits `controller-raw-report` (throttled ~20Hz) containing the raw bytes and delta information for the `ControllerByteMapper` UI.
- Hotplug is handled via an outer re-enumeration loop (retries every 3s when poll list is empty).
- Read errors remove the controller from the poll list and emit a disconnect event.

**Non-Windows path (`src-tauri/src/services/input_service.rs`):**

- `gilrs` instance polled at ~50Hz via tokio interval.
- Axis normalization to [-1, 1], edge detection for buttons.
- Enumerate connected gamepads → `ControllerInfo`.
- Emit Tauri events: `controller-axis-changed`, `controller-button-pressed`.

**Common — Axis Update:**

- `AxisUpdate` payload sent to frontend:
  ```rust
  pub struct AxisUpdate {
      pub controller_id: String,
      pub pan: f64, pub tilt: f64, pub zoom: f64,
      pub left_x: f64, pub left_y: f64,
      pub right_x: f64, pub right_y: f64,
      pub z_axis: f64,   // computed (rt - lt), always sent
  }
  ```
- Pan/tilt/zoom derive from the active profile's axis mapping (e.g. `pan_axis: "left_x"`, `tilt_axis: "left_y"`, `zoom_axis: "z_axis"`).
- Y-axis inversion is handled by the Layer 2 profile's `invert_tilt` setting — no hardcoded inversion in Layer 1.

**Common — Raw Report Event:**

- `RawReportPayload` payload sent to frontend for `ControllerByteMapper`:
  ```rust
  pub struct RawReportPayload {
      pub controller_id: String,
      pub report_id: u8,
      pub bytes: Vec<u8>,
      pub deltas: Vec<ByteDelta>,
  }
  ```
- Emitted at ~20Hz per controller.
- `deltas` indicates which byte offsets changed in recent polls (helping the user identify active axes/buttons).

### 6.3 CameraPtzController

- Rust async task (tokio interval ~50ms): reads latest `JoystickValues` from shared state (consider `tokio::sync::watch` for lower contention).
- Applies dead zone + invert + curve transform, dispatches to **active** camera transport.
- Sends stop on zero input. Debounce: 0.8s first, 0.3s subsequent.
- **Auto-starts** when the frontend signals ready (`notify_frontend_ready`), same lifecycle window as the input service. Stops on window close.
- Protocol `None`: loop skips (no transport). Does **not** require `Connected` status to send — active camera + valid control settings are enough.

### 6.3.1 Three input channels → one active camera

| Channel | Continuous motion path |
|---------|------------------------|
| App UI (on-screen joystick / zoom) | `send_ptz_one_shot` / `send_ptz_stop` |
| Keybinds (arrows, zoom keys) | same one-shot commands |
| Controller axes | `PtzController` loop (~20 Hz) |

Discrete controller buttons use `ButtonActionService` (camera select wired; presets/focus may be partial).

### 6.3.2 Control connection

- `connect_camera(id)` probes control settings with a safe stop/zero command (shared with `test_control_connection`), then sets `Connected` / `Error` (or keeps `Streaming` if video was live). Protocol `None` → `Connected` without a socket.
- Probe is ephemeral (transport dropped after test). Selecting a camera from the UI (or controller Select/Next) should trigger connect for status UX.

### 6.4 Sensitivity Curves

```rust
pub fn apply_curve(input: f64, curve: CurveType, bezier: BezierParams) -> f64 {
    match curve {
        CurveType::Linear => input,
        CurveType::Exponential => input.signum() * input.abs().powf(1.5),
        CurveType::Bezier => evaluate_bezier(input, &bezier),
    }
}
```

- Curves applied per-axis (pan, tilt, zoom) independently.
- `evaluate_curve` Tauri command for Bezier editor live preview.

### 6.5 Button Mapping Actions (22 defaults)

- **Camera selection:** Select 1–8, Next, Previous
- **Presets:** Load 1–8, Save 1–8
- **Camera control:** Focus Near/Far, Auto Focus, Exposure Up/Down
- Button combinations supported (primary + secondary). Record/learn mode.

### 6.6 Keyboard Hotkeys (EPIC-008)

- Dedicated **Hotkeys** nav view: categorize commands (continuous PTZ holds + `DEFAULT_ACTIONS`), record/clear chords (`Ctrl`/`Alt`/`Shift` + key), conflict replace.
- Persist `{app_data}/HotkeyBindings.json`. Defaults: arrows pan/tilt, PageUp/PageDown zoom.
- Runtime: FE `useHotkeys` (window capture phase) matches `KeyboardEvent.code` chords → `dispatch_button_action` or hold `set_manual_ptz_axes`. MVP = focused window only.
- Modifiers: physical Shift/Ctrl/Alt latch so plain key and `Shift+key` bindings coexist.
- Hold release: by physical key `code` on keyup (not binding re-lookup); clear on blur/visibility hidden.
- Axis signs: **+tilt = up** (aligned with mouse joystick). Joystick SVG does not handle arrow keys.
- Gate: same `ptz_input_armed` as controller; ignore when focus is in text inputs.
- As-built: `docs/architecture/hotkeys-runtime.md`.

---

## 7. User Interface Requirements

### 7.1 Window & Layout

- 1280×720 default, borderless (`decorations: false`), custom draggable title bar. Header uses `data-tauri-drag-region="deep"` so the label and SVG icon drag; window controls use `data-tauri-drag-region="false"`. Capability `core:window:allow-start-dragging` is required (`core:window:default` does not include it). Double-click maximize is Tauri's drag script (`internal_toggle_maximize`).
- Responsive via Tailwind breakpoints: `sm` (1280×720 compact) → `2xl` (3440×1440 ultrawide with right panel).
- Layout modes: grid, pip, list. Persisted in UiStore. A persisted `single` value migrates to `pip`.
- **Grid:** CSS Grid camera area, `repeat(auto-fill, minmax(360px, 1fr))`.
- **Pip:** large active camera, with thumbnail tiles of the others.
- **List:** large active camera (same hero as pip) plus a compact scrolling list of camera rows (about 32–40px). Each row shows the name, a status dot (Connected / Disconnected / Error), and the protocol/type. No video thumbnails. Activate a row (click, Enter, or Space) to make that camera active.
- **Pop-out:** the Cameras title bar opens the active camera in a second window (label `popout`, `index.html?view=popout`, 960×540, native title bar). The pop-out follows the active camera, so it stays Live when the grid is in pip or list. Closing the main window closes the pop-out. Closing the pop-out releases only that feed's video lease and does not stop input, PTZ, patrol, or reconnect. One capture per camera: the session pump fans each frame out to every subscriber.

### 7.2 Theme System

- **Default:** Dark theme (black background, orange accent `#e27500` / `#fcb962`).
- Light theme toggle.
- CSS custom properties on `document.documentElement.dataset.theme`. Persisted to localStorage.
- Smooth transitions: `transition: background-color 0.3s, color 0.3s`.

### 7.3 Core Components

| Component | Purpose |
|---|---|
| `AppShell` | Root layout: sidebar, topbar, content area. Mounts bridge hooks. |
| `MenuBar` | Auto-connect, Controller Remap, Camera Config, Theme toggle |
| `CameraFeed` | Canvas-based video display + status overlay + streaming indicator |
| `HeroOverlay` | Static DOM overlay on hero camera: SVG grid lines (Thirds/Phi/Triangle) + margin safe-area bands (Action Safe / Title Safe) |
| `ContextMenu` | Generic right-click menu: fixed position, viewport clamped, grouped items with checkmarks, theme-aware |
| `CameraThumbnailStrip` | Horizontal scrolling camera selector |
| `JoystickPreview` | SVG joystick with mouse drag override, sensitivity bar |
| `PresetGrid` | Scrollable preset buttons with Save/Load toggle |
| `CameraConfigDialog` | 3-column: Discover, Video Connection, Control Connection |
| `ControllerRemapDialog` | Layer 2: axis config, curve/Bezier editor, joystick preview. Gated behind `has_vendor_profile` — must create HID byte map first. |
| `ControllerByteMapper` | Layer 1: raw HID byte grid with live delta highlighting, inline byte offset naming, save vendor profile |
| `BezierCurveEditor` | Interactive SVG with draggable control points, live preview |
| `ToastContainer` | Top-right notification stack, auto-dismiss |

### 7.4 Dialogs

- **CameraConfigDialog:** Discover panel, protocol selectors (including control **None**), IP/Port/Serial fields, live UVC preview, Test/Stop video, add/remove/save cameras. Real control **Test Connection** via `test_control_connection` (ephemeral probe). Import/export cameras: backend commands exist; **config UI wiring optional** (not required for EPIC-003).
- **ControllerRemapDialog:** Controller selector, record mode, button mapping grid, axis selectors, invert/dead zone/curve config, Bezier editor, profile save/load. If the selected controller has no vendor HID profile (`has_vendor_profile == false`), the dialog shows the `ControllerByteMapper` instead.
- **ControllerByteMapper:** Sub-dialog or section within `ControllerRemapDialog`. Live raw byte hex grid, byte delta highlighting (pulsing cells on change), inline naming popover per byte offset, overview table of named mappings with live value bars, save vendor profile.
- **720p fit:** Remap, byte map, and the setup wizard stay inside the restored window. The shell is centered. Its height is at most the viewport and its width is at most the viewport minus a 0.5rem margin on each side. The body scrolls; save, next, and confirm actions render outside that scroller and stay on screen. The raw-byte grid and the overview table scroll inside their own panels. The byte naming popover flips above or beside its anchor, then clamps so the box stays inside the viewport. If the popover is taller than the viewport it scrolls internally. Type size and control sizes stay on the theme scale.

### 7.5 JoystickPreview Behavior

- SVG with outer circle, crosshairs, stick dot (`<circle>`), sensitivity bar.
- Mouse drag override: `onPointerDown/Move/Up` normalizes pointer to [-1, 1], calls `onJoystickChange`.
- Live visualization of current axis values. Color change on drag.

### 7.6 Hero Camera Overlay (Context Menu)

- Right-click on the hero/active camera feed (PiP or list hero) opens a context menu.
- Two independent overlay groups, each radio-style (one active at a time):
  - **Grid Overlay:** None, Rule of Thirds (33/67%), Phi Grid (38.2/61.8%), Triangle & Diagonal (corner-to-midpoint lines).
  - **Margin Overlay:** None, 5%, 10%, 15% — shows Action Safe (full %) and Title Safe (half %) boundaries with dashed borders and darkened outer bands.
- **Rendering:** Static DOM overlay (`HeroOverlay`), not canvas-drawn. SVG for grid lines, CSS divs for margins. Zero per-frame CPU cost.
- **Positioning:** Overlay container uses `object-contain` to match the canvas's letterboxing, keeping grid lines aligned with the video frame.
- **State:** `heroGridOverlay` and `heroMarginOverlay` in `UiStore`, persisted to localStorage.
- **ContextMenu:** Generic reusable component at `z-150`, themed via CSS vars, viewport edge clamped, dismisses on click-outside or Escape.

---

## 8. Non-Functional Requirements

### 8.1 Memory Budget

| Component | Target |
|---|---|
| Tauri + WebView baseline (idle) | < 100 MB |
| + 1 camera UVC (640×480) | + ~30 MB |
| + 4 cameras UVC | Stay under 250 MB total |
| Per grid camera (960×540 max) | + ~8 MB each |
| Frame buffer per camera | 1 pending frame max |
| Thumbnail strip | ~15 KB per camera (JPEG 320×180) |
| Tracking runtime + model | Loaded only while tracking is enabled; unloaded on disable. §8.1 250 MB / 4 cameras is unchanged and must be re-measured with tracking on (needs-laptop). |

### 8.2 Latency Budget

| Metric | Target |
|---|---|
| App cold start | < 2s |
| Camera connect (VISCA UDP) | < 500ms |
| First video frame | < 1s |
| PTZ command round-trip | < 100ms (ideal: 50ms) |
| Controller event to frontend | < 16ms (1 frame @ 60 FPS) |

### 8.3 Frame Discipline

- All frame handling rules are defined in §5.2 (Frame Handling Rules). The rules there are the canonical specification.
- Key additions beyond §5.2: JPEG quality defaults (70% thumbnails, 90% active camera, configurable).

### 8.4 Reliability

- Auto-reconnect: tokio interval at 5s for cameras in Error/Disconnected status.
- Resilient polling: controller disconnect → emit event, clear axes, continue loop. Transport failure → log, reset, mark Error.
- Config writes: failures logged, retry on next save. Never lose in-memory state. A failed camera save keeps the in-memory change, marks the manager dirty, and emits `camera-persist-failed` `{message}`. The next successful save clears dirty and emits `camera-persist-recovered` once.
- Error boundary in React for render-time crashes.
- Per-method discovery failures don't cancel others.

### 8.5 Error Types

```rust
#[derive(Error, Debug)]
pub enum AppError {
    #[error("Camera not found: {0}")]
    CameraNotFound(String),
    #[error("Camera ({0}) is not connected")]
    CameraNotConnected(String),
    #[error("No active camera selected")]
    NoActiveCamera,
    #[error("Transport error for camera '{camera}': {message}")]
    TransportError { camera: String, message: String },
    #[error("Protocol not supported: {0:?}")]
    ProtocolNotSupported(CameraProtocol),
    #[error("{0}")]
    SerialError(String),
    #[error("{0}")]
    UdpError(String),
    #[error("{0}")]
    VideoError(String),
    #[error("Controller not connected: {0}")]
    ControllerNotConnected(String),
    #[error("Profile parse error: {0}")]
    ProfileParseError(String),
    #[error("Internal error: {0}")]
    Internal(String),
}

/// `code` is the variant name only (`"SerialError"`, `"Internal"`). Payloads stay in `message`.
fn app_error_code(err: &AppError) -> &'static str {
    match err {
        AppError::CameraNotFound(_) => "CameraNotFound",
        AppError::CameraNotConnected(_) => "CameraNotConnected",
        AppError::NoActiveCamera => "NoActiveCamera",
        AppError::TransportError { .. } => "TransportError",
        AppError::ProtocolNotSupported(_) => "ProtocolNotSupported",
        AppError::SerialError(_) => "SerialError",
        AppError::UdpError(_) => "UdpError",
        AppError::VideoError(_) => "VideoError",
        AppError::ControllerNotConnected(_) => "ControllerNotConnected",
        AppError::ProfileParseError(_) => "ProfileParseError",
        AppError::Internal(_) => "Internal",
    }
}

impl From<AppError> for AppErrorDto {
    fn from(err: AppError) -> Self {
        AppErrorDto {
            code: app_error_code(&err).to_string(),
            message: err.to_string(),
            detail: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AppErrorDto {
    pub code: String,
    pub message: String,
    pub detail: Option<String>,
}
```

All Tauri commands return `Result<T, AppErrorDto>`. `From<AppError> for AppErrorDto` is the only conversion across IPC (`?` or `.map_err(AppErrorDto::from)`). `detail` is `None`.

---

## 9. Agile & Implementation Notes

### 9.1 Reference Documents

- **Implementation Roadmap:** See [ROADMAP.md](./ROADMAP.md) for the detailed 6-phase build plan (Foundation → Controller Integration → Discovery & Protocols → Video & NDI → Advanced Features → AI Tracking).
- **Epics:** See `docs/epics/` for phased epic breakdowns with task-level granularity.
- **Original C# Spec:** The legacy `old_specification_csharp_wpf_mvvm.html` contains the full domain model analysis from which this specification was derived.

### 9.2 Development Workflow

1. Begin with Phase 1 of ROADMAP.md (Foundation). Scaffold Tauri 2 + React, implement data models, VISCA UDP transport, camera CRUD, keyboard PTZ, and responsive shell.
2. Each phase delivers a working increment. Frontend Rust → IPC → React vertical slices per feature.
3. **Self-annealing:** errors discovered during testing should be fixed immediately and the relevant directive/doc updated.
4. **Benchmark at each phase:** idle RAM, PTZ latency, frame throughput. Document results in the ROADMAP's benchmarking checklist.

### 9.3 Logging & Telemetry

- **Rust:** `tracing` crate with a subscriber initialized in `main.rs`. Use `tracing-subscriber` with a layered approach:
  - File appender (rolling, `~/.argus/logs/`) for persistent diagnostics.
  - Console output during development (optional, gated by feature flag).
  - Structured JSON logging for machine parsing.
- **Key spans:** per-camera transport operations, PTZ command dispatch, video frame capture, discovery scans.
- **Frontend:** `console.log` bridge for Tauri events (dev-only). Errors from Rust commands surface via toast notifications.
- **Sensitive data:** never log raw credentials, IP addresses in production-level detail, or serial port bytes.

### 9.4 Testing Strategy

| Layer | Approach | Tools |
|---|---|---|
| **Rust transports** | Unit tests for `visca_commands.rs` byte builders, OBSBOT OSC message construction. Mock network via `tokio::test` with fake UDP sockets. | `cargo test`, `tokio::test`, mock libraries |
| **Rust services** | Unit tests for `CurveEngine` (all 3 curve types at boundary values), `ControllerProfile` parsing, `CameraManager` CRUD logic. | `cargo test`, tempfile for JSON I/O |
| **IPC layer** | Integration tests that spin up a Tauri app instance, invoke commands, and assert responses. | `tauri::test` harness, `serial_test` for stateful tests |
| **React components** | Component-level tests (render + interaction) for `JoystickPreview`, `BezierCurveEditor`, `CameraFeed`, dialogs. | Vitest + React Testing Library |
| **Zustand stores** | Pure function tests on store actions and selectors. Mock `invoke` calls. | Vitest |
| **E2E (Phase 4+)** | Full stack: launch Tauri app, connect a test camera (simulated), verify PTZ command emission, video rendering. | Playwright (Tauri has experimental driver support via WebDriver), or custom harness |
| **Benchmark tests** | Verify latency budgets (see §8.2), memory budgets (§8.1), frame throughput. Run in CI as warnings. | `criterion` (Rust benches), `perf` / ETW traces |

**Key rule:** Every Rust transport must have a test for each command builder at minimum. Curve engine tests must cover all three curve types with edge cases (input -1, 0, 0.5, 1).

### 9.5 Key Rust Dependencies

| Crate | Purpose | Replaces |
|---|---|---|
| `tauri 2.x` | Desktop shell | WPF / .NET |
| `tokio` | Async runtime (UDP, serial, timers) | DispatcherTimer |
| `serde` / `serde_json` | JSON serialization | System.Text.Json |
| `gilrs` | Gamepad input | SharpDX + SDL2 + XInput |
| `nokhwa` | Webcam capture | OpenCvSharp4 |
| `rosc` | OSC messages | CoreOSC |
| `tokio-serial` | Async serial | System.IO.Ports |
| `uuid` | Identifiers | Guid |
| `tracing` | Structured logging | Microsoft.Extensions.Logging |
| `thiserror` | Error types | Exception classes |

### 9.6 Frontend Dependencies

| Package | Purpose |
|---|---|
| `react 19.x`, `react-dom` | UI |
| `zustand 5.x` + `immer` | State management |
| `react-router-dom` | Routing |
| `@tauri-apps/api` | Tauri IPC |
| `tailwindcss` | Styling |
| `recharts` (Phase 5+) | Latency charting |

### 9.7 Tauri AppState

```rust
pub struct AppState {
    pub camera_manager: Arc<RwLock<CameraManager>>,
    pub ptz_controller: Arc<RwLock<PtzController>>,
    pub input_service: Arc<RwLock<InputService>>,
    pub discovery_service: Arc<RwLock<DiscoveryService>>,
    pub transport_registry: Arc<RwLock<TransportRegistry>>,
    pub active_profiles: Arc<RwLock<HashMap<String, ControllerProfile>>>,
    pub configured_controller_names: Arc<RwLock<HashSet<String>>>,
    pub joystick_values: Arc<RwLock<JoystickValues>>,
    pub manual_ptz_override: Arc<RwLock<Option<ManualPtzOverride>>>,
    pub ui_ptz_speed_scale: Arc<RwLock<f64>>,
    pub last_ptz_pose: Arc<RwLock<HashMap<Uuid, PtzPose>>>,
    pub latency_monitor: Arc<RwLock<bool>>,
    pub latency_monitor_svc: Arc<RwLock<LatencyMonitor>>,
    pub patrol_service: Arc<RwLock<PatrolService>>,
    pub obs_service: Arc<ObsService>,
    pub video_manager: Arc<RwLock<VideoManager>>,
    pub ptz_input_armed: Arc<AtomicBool>,
    pub reconnect_gate: Arc<ReconnectGate>,
}
```

### 9.8 IPC Command & Event Catalog

**Commands (React → Rust):** `notify_frontend_ready`, `get_startup_ms`, `get_cameras`, `get_camera`, `add_camera`, `update_camera`, `remove_camera`, `select_active_camera`, `get_active_camera`, `connect_camera`, `disconnect_camera`, `test_control_connection`, `save_preset`, `delete_preset`, `apply_preset_offset`, `set_preset_offset_from_current`, `clear_preset_offset`, `save_preset_v2`, `get_last_ptz_pose`, `set_ui_ptz_speed_scale`, `get_ui_ptz_speed_scale`, `set_ptz_input_armed`, `set_manual_ptz_axes`, `clear_manual_ptz_axes`, `send_ptz_one_shot`, `send_ptz_stop`, `dispatch_button_action`, `recall_preset`, `send_raw_command`, `export_cameras`, `import_cameras`, `start_ptz_control`, `stop_ptz_control`, `start_patrol`, `stop_patrol`, `is_patrol_running`, `toggle_latency_monitor`, `is_latency_monitor_running`, `get_process_memory`, `get_uvc_image_caps`, `set_uvc_image_prop`, `get_obs_settings`, `set_obs_settings`, `test_obs_connection`, `obs_set_scene_for_camera`, `get_hotkey_bindings`, `set_hotkey_binding`, `clear_hotkey_binding`, `reset_hotkey_defaults`, `list_controllers`, `save_controller_profile`, `load_controller_profile`, `has_vendor_profile`, `load_vendor_profile`, `save_vendor_profile`, `list_common_axis_names`, `list_controller_profiles`, `open_profiles_folder`, `set_active_profile`, `clear_active_profile`, `evaluate_curve`, `start_discovery`, `stop_discovery`, `list_serial_ports`, `start_video`, `stop_video`, `start_video_preview`, `stop_video_preview`, `list_webcam_devices`, `list_ndi_sources_cmd`, `get_webcam_resolutions`, `set_camera_desired_resolution`, `set_camera_capture_mode`, `set_tracking_enabled`.

- `dispatch_button_action(action: String)` — runs a **Controller Remap** action name (exact `DEFAULT_ACTIONS` string). Shared by HID remap and PTZ panel buttons. For `ObsbotOsc`, maps focus/exposure/WB/reset/presets to WebCam OSC.
- `set_tracking_enabled(enabled: bool, descriptor_id: Option<String>) → Option<String>` — loads the tracking descriptor (`default`, `fallback`, or `{id}.json`) and the ONNX runtime/model when `enabled` is true; unloads on false. Enable returns the chosen provider/backend name (`cpu`, `directml`, `cuda`, or `sidecar`). Missing model file returns an error and tracking stays off. Any OrtDetector load failure falls back to the Python sidecar. Does not move PTZ (US-006-2).

**Events (Rust → React, 21 in `events.rs`):** `controller-list-changed`, `controller-disconnected`*, `controller-axis-changed`, `controller-button-pressed`*, `controller-buttons-changed`*, `controller-raw-report`*, `active-profile-changed`, `camera-status-changed`, `camera-added`, `camera-removed`, `camera-updated`, `camera-selected`, `camera-persist-failed`, `camera-persist-recovered`, `video-error`, `latency-sample`, `device-discovered`, `device-removed`, `discovery-stopped`, `patrol-progress`, `ui-ptz-speed-changed`.

\* Platform-gated in `events.rs`: `controller-disconnected` is non-Windows; `controller-button-pressed`, `controller-buttons-changed`, and `controller-raw-report` are Windows-only.

**New commands detail:**
- `has_vendor_profile(vid: u16, pid: u16) → bool` — checks if a vendor profile file exists for the given VID:PID in `app_data_dir/controller-profiles/`.
- `load_vendor_profile(vid: u16, pid: u16) → Option<VendorProfile>` — returns the saved vendor profile if one exists.
- `save_vendor_profile(vid: u16, pid: u16, profile: VendorProfile) → Result<()>` — writes the profile to `app_data_dir/controller-profiles/{VID}_{PID}.json`.
- `list_common_axis_names() → Vec<String>` — returns the standard list of HID axis/button names for the wizard's suggestion dropdown.

**New events detail:**
- `controller-raw-report` — emitted at ~20Hz per controller. Contains `RawReportPayload` with raw bytes and byte delta info. Used by `ControllerByteMapper` to render the live hex grid.
- `camera-persist-failed` — `{message}` when `CameraSources.json` could not be written. The in-memory change stands. The UI shows an error toast and keeps the new camera state.
- `camera-persist-recovered` — emitted once when a later save succeeds after `camera-persist-failed`. No payload.
