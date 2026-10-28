# Bug B-025 — OBSBOT OSC exposure commands have no effect

**Status:** open  
**Priority:** medium  
**Component:** `obsbot_osc` / exposure actions  
**Opened:** 2026-07-16  

---

## Description

On Tiny 2 Lite, **Auto Exposure**, **Exposure Up**, and **Exposure Down** produce no visible change.

## Expected Behavior

Exposure compensate / AE toggles should change image brightness.

## Actual Behavior

No change from the camera.

## Steps to Reproduce

1. ObsbotOsc active camera (Tiny 2)  
2. Fire Exposure Up/Down/Auto Exposure from panel or remap  
3. Observe image  

## Environment

- OBSBOT Tiny 2 Lite + OBSBOT Center OSC  
- Addresses used: `SetAutoExposure`, `SetExposureCompensate`  

## Analysis

Builders send OSC; device may ignore range, require different scale (e.g. Tail 2 −30…30 vs our −7…7), or another address path.  

**Mitigation:** Exposure group removed from PTZ panel. Remap still has actions.  

**Not fixing now.**
