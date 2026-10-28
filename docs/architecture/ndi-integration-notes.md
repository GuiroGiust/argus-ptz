# NDI Integration Architecture

**Status:** MVP receive implemented (Windows)  
**Last Updated:** 2026-07-17  
**Reference:** `C:\Users\guilh\source\repos\Argus_PTZ\src\PTZControl.NDI.Interop` (find + recv + PTZ surface)

## Approach (as-built MVP)

**In-process dynamic load** of NDI Runtime DLL (`Processing.NDI.Lib.x64.dll`), not a sidecar yet.

| Factor | Choice |
|--------|--------|
| SDK | NDI Runtime 5/6 (user machine has NDI 6 Runtime) |
| Load | `libloading` at runtime — no link-time SDK required |
| Capture | Dedicated `std::thread` → BGRA → JPEG → ring buffer → existing Channel/CameraFeed |
| Discovery | `list_ndi_sources_cmd` (~1s find wait) |
| PTZ over NDI | **Implemented** — reuses live receiver via `ndi_registry`; control protocol **Ndi** |

### DLL search paths

1. `%ProgramFiles%\NDI\NDI 6 Runtime\v6\Processing.NDI.Lib.x64.dll`  
2. NDI 5 Runtime / SDK Bin\x64  
3. `Processing.NDI.Lib.x64.dll` on PATH  

### Files

| Path | Role |
|------|------|
| `src-tauri/src/video/ndi_ffi.rs` | FFI + find + receiver |
| `src-tauri/src/video/ndi_source.rs` | `VideoSource` + capture loop |
| `commands/video_commands.rs` | `start_video` accepts `Ndi`; `list_ndi_sources_cmd` |
| FE form | Protocol **NDI** + source picker / exact name |
| FE grid | `CameraFeed` for NDI (same as UVC) |

### Camera config

- `video.protocol` = `Ndi`  
- `video.source_name` = exact NDI source name (e.g. `CAMERA (hostname)`)  
- Control remains separate (VISCA / None / etc.)

### NDI PTZ (as-built)

| Piece | Role |
|-------|------|
| `ndi_ffi` PTZ exports | `pan_tilt_speed`, `zoom_speed`, absolute, preset, `is_supported` |
| `ndi_registry` | Active `NdiReceiver` by camera id + source name |
| `NdiControlTransport` | `CameraProtocol::Ndi` — prefers live receiver, else ephemeral connect |
| UI | Control protocol **NDI PTZ**; source name in IP field (same as video source name) |

Joystick / PTZ loop work when control protocol is **Ndi** and the source advertises PTZ.

## Future

| Item | Notes |
|------|--------|
| Sidecar | Original Option A for crash isolation / license isolation if needed |
| RTMP | Still stub |
| Non-Windows | Stub error today |
| Hardware NDI presets | `ptz_store/recall_preset` numbers vs app absolute presets |

## Operator smoke

1. Install **NDI Runtime x64** if missing.  
2. Settings → video protocol **NDI** → select or type source name → Save.  
3. Main Cameras → tile should stream (JPEG via existing pipeline).  
4. Pair with VISCA control on another camera or same unit if dual-homed.  
