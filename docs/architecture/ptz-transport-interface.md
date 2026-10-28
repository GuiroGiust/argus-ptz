# PTZ Transport Interface — Multi-Protocol Sustainability

**Updated:** 2026-07-16  
**Status:** Guidance after OBSBOT OSC + pose tracking work

## Goal

Keep a single app control path (UI, keys, controller, presets, patrol) while adding protocols without rewriting the product layer.

## Current layering (good)

```text
UI / keys / controller / presets / patrol
        │
        ▼
  Normalized commands (pan/tilt/zoom in [-1,1] or [0,1] zoom)
        │
        ▼
  CameraTransport trait  ←  protocol boundary
        │
   ┌────┴────┬────────────┬──────────┐
   ▼         ▼            ▼          ▼
 ViscaUdp  ViscaSerial  ObsbotOsc   Uvc…
```

**Sustainable rule:** product code talks only to `CameraTransport` + `ControlConnectionSettings` + optional **software pose** (`seed_pose` / `current_pose` / `AppState.last_ptz_pose`). Protocol-specific OSC/VISCA bytes stay inside `transports/*`.

## What works well

| Piece | Why it scales |
|-------|----------------|
| `CameraTransport` trait | New protocol = new impl + registry factory |
| `TransportRegistry` | Runtime protocol → factory |
| Relative + absolute + recall_preset | Common vocabulary for UI/presets |
| `last_ptz_pose` + seed/current pose | Preset capture without every protocol supporting position inquiry |
| One-shot + cached loop both seed pose | Ephemeral sockets still continuous for OBSBOT |

## OBSBOT-specific realities (do not leak upward)

- Relative motion is **emulated** by stepping absolute gimbal degrees (`SetGimMotorDegree`).
- Pose is **software-tracked** in the transport mutex; not always a live hardware query.
- Defaults (yaw ±140°, pitch ±90°, zoom 0–100, port 16284) belong in `obsbot_osc.rs` only.
- Mapping: `pan = yaw/140`, `tilt = pitch/90`, `zoom = z/100` in [0,1] for storage.

UI/presets store **normalized** pan/tilt/zoom. Never store OBSBOT degrees in `CameraPreset`.

## Gaps / risks for the next protocol

1. **Ephemeral transports** — one-shot creates a new socket each call. Fine for VISCA UDP; fragile for stateful protocols unless you **seed pose** (done) or hold a long-lived session.
2. **No shared session manager** — serial ports and some USB control need “one owner” of the device. Prefer a future `TransportSession` map `camera_id → Arc<dyn CameraTransport>` if serial/USB thrash appears.
3. **`query_pose()`** — optional hardware inquiry (default `Ok(None)`). **VISCA UDP/Serial** implement pan/tilt + zoom position inquiry for preset save. OBSBOT remains software-tracked.
4. **Preset model is absolute coords** — VISCA cameras that only support camera-side preset slots (0–5) may want `recall_hardware_preset(n)` later; keep as optional extension, don’t force OBSBOT onto that path.
5. **Protocol capabilities** — not all cameras support absolute recall, zoom speed, or focus. A small `TransportCapabilities` bitset (absolute_ptz, software_pose, hardware_presets) avoids UI offering dead actions.

## Recommended pattern when adding protocol X

1. Implement `CameraTransport` in `transports/x.rs` (bytes/packets stay private).
2. Register factory in `lib.rs`.
3. Map absolute/relative into **normalized** units documented in the module header.
4. If the protocol is stateful or relative-on-absolute:
   - implement `seed_pose` / `current_pose`
   - rely on `AppState.last_ptz_pose` for presets
5. Add unit tests for builders + mapping (like OBSBOT/VISCA command tests).
6. Do **not** special-case `ObsbotOsc` in React or `ptz_controller` beyond protocol enum for port defaults.

## Verdict

The **interface is sustainable** for more PTZ protocols if we keep:

- normalized product coordinates  
- trait + registry as the only backend seam  
- optional pose tracking for stateful transports  
- protocol details quarantined in transport modules  

Evolve toward optional capabilities + optional long-lived sessions when the next non-UDP protocol forces it—not before.
