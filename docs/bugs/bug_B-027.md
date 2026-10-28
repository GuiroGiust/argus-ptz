# Bug B-027 — OBSBOT OSC AI mode / tracking mode actions no effect

**Status:** open  
**Priority:** medium  
**Component:** `obsbot_osc` / Tiny AI  
**Opened:** 2026-07-16  

---

## Description

On Tiny 2 Lite, **AI Mode** (Off / Normal Tracking / Upper Body / Group) and **Tracking Mode** (Headroom / Standard / Motion) do not work. **AI Lock On** and **AI Lock Off** do work.

## Expected Behavior

SetAiMode / SetTrackingMode should change camera AI framing modes.

## Actual Behavior

No effect for mode/tracking setters; lock toggles work.

## Steps to Reproduce

1. Fire AI Mode / Tracking Mode from UI  
2. Compare to AI Lock On/Off  

## Analysis

Possible wrong enum values for this firmware, device index, or Tiny vs General address split. Lock uses `ToggleAILock` and works.  

**Product note:** In-software tracking planned (EPIC-006); lock alone may be enough short-term.  

**Mitigation:** PTZ panel AI group shows only **AI Lock On/Off**.  

**Not fixing now.**
