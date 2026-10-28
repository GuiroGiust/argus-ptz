# Bug B-024 — OBSBOT OSC Focus Near moves focus far

**Status:** open  
**Priority:** medium  
**Component:** `obsbot_osc` / discrete focus actions  
**Opened:** 2026-07-16  

---

## Description

On OBSBOT Tiny 2 Lite, the **Focus Near** action focuses the wrong direction (behaves like Far). **Auto Focus** and **Focus Far** work.

## Expected Behavior

Focus Near should move focus closer / near range.

## Actual Behavior

Focus Near appears to focus far.

## Steps to Reproduce

1. Active camera: ObsbotOsc + Tiny 2 Lite  
2. PTZ panel or remap: **Focus Near**  
3. Observe focus direction vs **Focus Far**

## Environment

- OS: Windows  
- Camera: OBSBOT Tiny 2 Lite  
- Control: OSC 127.0.0.1:16284  

## Analysis

`Focus Near` and `Focus Far` both map to `SetAutoFocus(false)` only — there is no continuous/near OSC path in the General protocol we use. Near/Far are effectively the same “AF off” signal; any perceived direction is device-side, not a true near step.  

**Mitigation (2026-07-16):** Hide **Focus Near** from PTZ panel (`CAMERA_CONTROL_ACTION_GROUPS`). Remap still lists it in `DEFAULT_ACTIONS`.  

**Not fixing now** — needs correct OBSBOT focus-step OSC (if any) or remove Near/Far as fakes.
