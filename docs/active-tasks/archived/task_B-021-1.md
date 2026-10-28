# Task B-021-1 — Fix Discovered Device → Config Form Mapping

**Bug:** B-021  
**Status:** Planned  
**Priority:** High  
**Effort:** S  
**Skill:** React + Zustand UI Engineer  
**Dependencies:** None  
**Created:** 2026-07-12  
**Updated:** 2026-07-12

## Description

Fix `applyDiscoveredDevice` so discovery results fill the correct form sections:

| Discovered `protocol` | Populate |
|----------------------|----------|
| `Uvc` | `video.protocol`, `video.source_name`, `uvc.device_index` from `address`; keep sensible control defaults |
| `ViscaUdp` / `ObsbotOsc` | `control.*` (protocol, IP, port); do **not** overwrite video as control protocol |
| `ViscaSerial` | `control.protocol`, `control.serial_port` |

Also fix video protocol **option values** to SSOT `"Uvc"` / `"Ndi"` / `"Rtmp"` (same as B-022-2 / 004-4.1).

## Checklist

- [x] Rewrite `applyDiscoveredDevice` with protocol branch (UVC vs control transports)
- [x] Parse UVC device index from `device.address` (integer); fallback 0 + validation
- [x] Set `source_name` / `video.source_name` from `device.name`
- [x] Never assign `CameraProtocol::Uvc` to `control.protocol`
- [x] Fix `video-connection-form` option values to `Uvc`/`Ndi`/`Rtmp`
- [x] Manual: Scan → click webcam → video form shows UVC + device index; control stays ViscaUdp (or prior)
- [x] Manual: Scan → click VISCA device → control IP/port filled; video remains Uvc default
- [x] `tsc --noEmit`

## Files

| Action | Path |
|--------|------|
| MODIFY | `src/components/config/camera-config-dialog.tsx` |
| MODIFY | `src/components/config/video-connection-form.tsx` |
| OPTIONAL | `src/lib/video-protocol.ts` (shared `normalizeVideoProtocol` if useful) |

## Acceptance

1. Selecting a discovered webcam configures UVC device index and video protocol `Uvc` for save.
2. Selecting a network VISCA device fills control IP/port without corrupting video protocol.
3. Control protocol dropdown never stuck on invalid `"Uvc"` value.
4. No regression: New Camera empty form still works.

## Effort

S
