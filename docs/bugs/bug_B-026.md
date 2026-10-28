# Bug B-026 — OBSBOT OSC Kelvin / color temperature presets no effect

**Status:** open  
**Priority:** medium  
**Component:** `obsbot_osc` / white balance  
**Opened:** 2026-07-16  

---

## Description

**White Balance 3200K / 4300K / 5600K / 6500K** do not change Tiny 2 image. (One-shot AWB may still work for operators.)

## Expected Behavior

`SetColorTemperature` with Kelvin 2800–6500 adjusts white balance.

## Actual Behavior

No visible temperature change.

## Steps to Reproduce

1. Fire Kelvin WB actions on Tiny 2 via OSC path  
2. Compare to Center app temperature control  

## Analysis

OSC may need manual WB mode before Kelvin, different units, or Tiny-specific path.  

**Mitigation:** Only **White Balance One Shot** remains on PTZ panel. Kelvin still in `DEFAULT_ACTIONS` for remap.  

**Not fixing now.**
