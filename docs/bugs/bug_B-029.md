# Bug B-029 — Controller Preset Load ignored app software presets on OBSBOT

**Status:** fixed  
**Priority:** high  
**Component:** `button_action_service` / OBSBOT preset recall  
**Opened:** 2026-07-16  
**Closed:** 2026-07-16  

---

## Description

Controller **Preset Load N** on ObsbotOsc always used hardware `TriggerPreset` (slot N−1) and **never** the app-saved preset coordinates used by the UI PresetGrid “Go” path.

## Expected Behavior

Controller Preset Load N should match UI recall when a software preset exists (absolute pan/tilt/zoom + offset).

## Actual Behavior

Hardware TriggerPreset only; app presets appeared “not working” from the controller.

## Fix

`load_preset_for_active`:  
- If ObsbotOsc **and** no software row → hardware `TriggerPreset` fallback  
- If software preset exists → absolute `recall_preset` with stored focus (do not pack slot into focus)

## Verification

1. Save preset via UI (software coords)  
2. Map controller button to Preset Load N  
3. Press → camera moves to saved pose like Go  
