# Bug B-017 — Wizard Back button skips to very first step instead of previous stage

**Status:** fixed
**Priority:** high
**Component:** `controller-setup-wizard.tsx` (goBack logic)
**Opened:** 2026-07-06

## Description

Pressing Back in the wizard always returns to the very first step (idle calibration), instead of going back one stage. The wizard has stages (idle calibration, axis 1..N, dpad, button 1..M, review). Expected Back behavior:

- From any screen: go directly to the previous stage
  - If the previous stage was completed → its verify/preview screen (with existing mapping loaded)
  - If the previous stage was skipped → its instruction/idle screen
- No internal "back to instructions" step within a stage — use **Redetect** to redo detection instead

## Current Behavior

Sub-components call `onBack` (parent's `goBack`) from both the verifying and idle screens. The parent's `goBack` calls `setCurrentStep(prevStep)` which jumps to the previous coarse step in `STEP_ORDER`, ignoring axis/button index and internal screen state. This sends the user back to the idle calibration screen regardless of which axis/button they were on.

## Expected Behavior

**Example flow:**
1. Calibration instructions → sampling → confirmation
2. Axis 1: instructions → detection → preview/confirm → Confirm
3. Axis 2: instructions → Skip
4. Axis 3: instructions → Back
   → Axis 1 preview/confirmation screen (skips Axis 2 since it was skipped)
5. Back again
   → Calibration confirmation screen
6. In Axis 1 preview/confirm: pressing Back goes directly to calibration (no internal idle step)
   — Redetect button is used to redo detection for the current axis

## Steps to Reproduce

1. Open Wizard on a controller with ≥2 axes.
2. Complete idle calibration.
3. Complete axis 1 detection and confirm.
4. Press Back on axis 2's instruction screen.
5. Observe: returns to idle calibration screen instead of axis 1's preview screen.

## Environment

- OS: Windows 11
- Build: dev

## Root Cause

- `goBack` in `controller-setup-wizard.tsx` only looked at the coarse `STEP_ORDER`, not at axis/button indices.
- `mappedAxes` was a flat array (`WizardAxisMapping[]`) where entries were only pushed on confirm. Skipped axes broke the correspondence between `axisIndex` and `mappedAxes[axisIndex]`, causing stale/incorrect data on back navigation.

## Resolution (2026-07-06, revised 2026-07-07)

### Fix 1 — Sub-component `handleBackInternal` always calls `onBack` (skips internal idle)

Each sub-component's `handleBackInternal()` now unconditionally calls `onBack()` (the parent's `goBack`). There is no internal "go back to instructions" step — pressing Back always navigates to the previous stage. Users who want to redo detection use the **Redetect** button inside the verify screen.

### Fix 2 — Orchestrator `goBack` navigates stage-by-stage with index tracking

The parent `goBack` in `controller-setup-wizard.tsx` tracks axis/button indices and determines the correct previous stage:
- **Axis:** if `axisIndex > 0`, decrement index (component remounts with existing mapping); else go to idle
- **Dpad:** go back to last axis; else idle
- **Button:** if `buttonIndex > 0`, decrement; else dpad → last axis → idle
- **Review:** last button → dpad → last axis → idle

### Fix 3 — `existingMapping` prop + `Record<number, ...>` state

Instead of `restoreData`, each sub-component accepts an `existingMapping?: Wizard*Mapping` prop. The `useState` initializer reads `existingMapping?.offset != null` to decide the starting mode:
```typescript
const [mode, setMode] = useState<"idle" | "sampling" | "verifying">(
  existingMapping?.offset != null ? "verifying" : "idle",
);
```

The orchestrator stores confirmed mappings as `Record<number, WizardAxisMapping>` (keyed by `axisIndex`) and `Record<number, WizardButtonMapping>` (keyed by `buttonIndex`), so `mappedAxes[axisIndex]` always returns the correct mapping for that specific index. Previously a flat `WizardAxisMapping[]` array broke correspondence when axes were skipped.

The component remounts via `key={`axis-${axisIndex}`}` — no mode suffix needed since the existing prop determines the initial state.

### Files Changed
- `src/components/controller/controller-setup-wizard.tsx` — `mappedAxes`/`mappedButtons` changed from arrays to `Record<number, ...>`, removed restoreData state, simplified `goBack`
- `src/components/controller/wizard-step-axis.tsx` — removed `AxisRestoreData`, added `existingMapping` prop, simplified `handleBackInternal`
- `src/components/controller/wizard-step-dpad.tsx` — removed `DpadRestoreData`, added `existingMapping` prop, simplified `handleBackInternal`
- `src/components/controller/wizard-step-button.tsx` — removed `ButtonRestoreData`, added `existingMapping` prop, simplified `handleBackInternal`
