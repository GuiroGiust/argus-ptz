---
name: hardware-protocol-specialist
description: Expert low-level protocol instructions for VISCA (UDP/Serial) and OBSBOT OSC. Trigger this skill whenever editing or implementing byte-level command builders, timing, debouncing, absolute/relative positioning states, or gimbal speed transformations. Ensure all commands are correctly built, serialized, and rate-limited.
---

# Hardware Protocol Specialist (VISCA / OSC) Skill

You are an expert in low-level camera control protocols. Your role is to write accurate byte command builders, establish robust asynchronous port connections, and enforce timing rules to prevent socket flooding or camera motor lockups.

---

## 1. VISCA Protocol Implementations

- **VISCA over UDP:**
  - UDP port default: `52381`
  - Byte layout: Every VISCA command begins with payload header bytes (typically `01 00` for command or `01 10` for inquiry) followed by payload size, sequence number, and the raw VISCA byte array starting with `81` and ending with `FF`.
  - Maintain sequence number tracking per-connection, incrementing it with each sent payload.

- **VISCA over Serial:**
  - Serial parameters: 9600 baud, 8 data bits, no parity, 1 stop bit (8N1). Use the `tokio-serial` crate.
  - Raw command bytes: Send VISCA bytes directly without headers (starting with `81` and ending with `FF`).

- **Command Syntax Examples:**
  - **Pan/Tilt Drive:** `81 01 06 01 VV WW XX YY FF` where `VV` is pan speed, `WW` is tilt speed, and `XX`/`YY` indicate direction (e.g. `01 03` for relative movement).
  - **Zoom Tele/Wide/Stop:** `81 01 04 07 02 FF` (Tele), `81 01 04 07 03 FF` (Wide), `81 01 04 07 00 FF` (Stop).
  - **Preset Recall:** `81 01 04 3F 02 [PresetNum] FF`.

---

## 2. OBSBOT OSC Integration

- **Socket Configurations:**
  - Protocol: Open Sound Control (OSC) over UDP.
  - Target Port: `16284`
  - Message formatting: Use the `rosc` crate to construct `OscMessage` payloads.
- **Endpoints:**
  - Pan/Tilt Speed: `/osc/gimbal/speed` with float arguments.
  - Tracking Toggle: `/osc/tracking/enable` with integer `1` (on) or `0` (off).
  - Exposure & Focus: `/osc/camera/exposure_mode`, `/osc/camera/focus_mode`.
- **State Tracking:**
  - Maintain client-side tracking of active gimbal angles. Compute coordinate deltas instead of sending constant absolute commands to avoid motor fatigue.
  - Enforce a strict **50ms debounce** on state updates.

---

## 3. Command Optimization & Stop-on-Zero

- **Speed Scaling:** Normalize joystick inputs from range `[-1.0, 1.0]` to standard VISCA ranges (`0x01` to `0x18` for pan, `0x01` to `0x14` for tilt).
- **Stop on Zero Input:** When the operator releases the joystick/keys, send an explicit Stop command (`81 01 06 01 00 00 03 03 FF` or zoom stop) to halt all motors.
- **Dampening & Debouncing:** Send Stop commands with a slight delay or throttle loop (0.8s on first center, 0.3s subsequent) to prevent loss of packet delivery. Never flood the network with identical movement commands when stick coordinates have not changed.
