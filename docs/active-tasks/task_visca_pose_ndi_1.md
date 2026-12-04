# Task — VISCA live pose + NDI video MVP

**Status:** Done (pending operator HW smoke)  
**Priority:** High (day-to-day VISCA+UVC + NDI camera)  
**Created:** 2026-07-17  

## Scope

1. **VISCA live pose inquiry** on preset save (UDP + Serial) so Save captures real head position.  
2. **NDI video receive MVP** — list sources, receive frames into grid (view only; PTZ later).  

## Checklist

- [x] VISCA inquiry builders + parsers + unit tests  
- [x] `CameraTransport::query_pose` on ViscaUdp / ViscaSerial  
- [x] `save_preset` queries live pose for VISCA before persist  
- [x] NDI dynamic load of Runtime DLL + find/recv  
- [x] `NdiVideoSource` → ring buffer JPEG  
- [x] `start_video` accepts Ndi; FE form + grid enable NDI  
- [x] Docs / last-session-notes  

**Status:** Done (pending operator HW smoke)
