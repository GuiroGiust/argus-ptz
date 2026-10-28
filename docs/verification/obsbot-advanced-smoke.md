# OBSBOT Advanced Controls Smoke (US-003-7)

**Created:** 2026-07-16  
**Updated:** 2026-07-16  
**Status:** Executed (UDP send path)

## Preconditions (this run)

| Item | Value |
|------|--------|
| Camera | OBSBOT Tiny 2 Lite StreamCamera (USB) |
| Control | ObsbotOsc → **127.0.0.1:16284** (matches `CameraSources.json`) |
| OSC host | `OBSBOT_Main.exe` (OBSBOT Center) listening on UDP 16284 |
| Tool | `cargo run --example hw_smoke --release` |

## Checklist

| Action | Expected | Result |
|--------|----------|--------|
| UDP peer 127.0.0.1:16284 | Connected | **PASS** |
| Connected | Session open | **PASS** (send OK) |
| WakeSleep wake | Wake | **PASS** (send OK) |
| SetGimMotorDegree probe | Gimbal cmd | **PASS** (send OK) |
| White Balance One Shot | Auto WB | **PASS** (send OK) |
| White Balance 5600K | Kelvin | **PASS** (send OK) |
| White Balance 3200K | Kelvin | **PASS** (send OK) |
| AI Mode Off | mode 0 | **PASS** (send OK) |
| AI Mode Normal Tracking | mode 1 | **PASS** (send OK) |
| Tracking Mode Standard | mode 1 | **PASS** (send OK) |
| AI Lock On / Off | lock | **PASS** (send OK) |
| AI Mode Off cleanup | mode 0 | **PASS** (send OK) |
| Remap bind + press | Same as panel | **SKIP** (UI not driven) |
| Visual AI/WB confirm | Operator eye | **SKIP** (agent cannot verify image) |

## Notes

- OSC is fire-and-forget; **PASS** means UDP send succeeded without OS error, not a camera ACK.  
- Live gimbal position inquiry was **not** tested (rejected product path).  
- Product path in app uses the same OSC addresses via `apply_controller_action`.  
- Config on disk already points Tiny 2 Lite control at `127.0.0.1:16284` with video UVC name matching StreamCamera.
