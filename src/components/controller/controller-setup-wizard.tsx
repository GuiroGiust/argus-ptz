import { useState, useMemo, useEffect, useRef } from "react";
import { useControllerStore } from "../../stores/controller-store";
import { HAT_NAMES } from "../../lib/constants";
import type { WizardStep, WizardAxisMapping, WizardDpadMapping, WizardButtonMapping, VendorProfile } from "../../lib/constants";
import { restFromBaseline } from "../../lib/axis-rest";
import { WizardStepIdle } from "./wizard-step-idle";
import { WizardStepAxis } from "./wizard-step-axis";
import { WizardStepDpad } from "./wizard-step-dpad";
import { WizardStepButton } from "./wizard-step-button";
import { WizardStepReview } from "./wizard-step-review";

interface ControllerSetupWizardProps {
  controllerId: string;
  onComplete: (openByteMapper: boolean) => void;
  onBack: () => void;
  existingProfile?: VendorProfile | null;
}

const STEP_LABELS: Record<WizardStep, string> = {
  idle: "1. Idle Calibration",
  axis: "2. Axis Mapping",
  dpad: "3. D-pad Mapping",
  button: "4. Button Mapping",
  review: "5. Review & Save",
};

const STEP_ORDER: WizardStep[] = ["idle", "axis", "dpad", "button", "review"];

export function ControllerSetupWizard({ controllerId, onComplete, onBack, existingProfile }: ControllerSetupWizardProps) {
  const controllers = useControllerStore((s) => s.controllers);
  const selectedController = controllers.find((c) => c.id === controllerId);

  const [currentStep, setCurrentStep] = useState<WizardStep>("idle");
  const [noisyBits, setNoisyBits] = useState<Set<string>>(new Set());
  const [reportLength, setReportLength] = useState(0);
  /** Mean idle HID bytes from calibration — used to compute axis rest. */
  const [idleBaseline, setIdleBaseline] = useState<number[] | null>(null);
  const [mappedAxes, setMappedAxes] = useState<Record<number, WizardAxisMapping>>({});
  const [mappedDpad, setMappedDpad] = useState<WizardDpadMapping | null>(null);
  const [mappedButtons, setMappedButtons] = useState<Record<number, WizardButtonMapping>>({});
  const [axisIndex, setAxisIndex] = useState(0);
  const [buttonIndex, setButtonIndex] = useState(0);
  const prePopulated = useRef(false);

  // Pre-populate from existing profile when re-running wizard
  useEffect(() => {
    if (!existingProfile || !selectedController || prePopulated.current) return;
    prePopulated.current = true;

    const axes: Record<number, WizardAxisMapping> = {};
    const buttons: Record<number, WizardButtonMapping> = {};
    let axisIdx = 0;
    let btnIdx = 0;

    const nonDpadNames = selectedController.axes
      .filter((a) => !HAT_NAMES.includes(a.name as any))
      .map((a) => a.name);
    const nameToIndex = new Map<string, number>();
    nonDpadNames.forEach((name, i) => nameToIndex.set(name, i));

    for (const [name, def] of Object.entries(existingProfile.axes)) {
      if (def.mapping_type === "axis") {
        const withRest: WizardAxisMapping = {
          name,
          offset: def.offset,
          logicalMin: def.logical_min,
          logicalMax: def.logical_max,
          mappingType: "axis",
          inverted: def.inverted,
          bitSize: def.bit_size ?? 8,
          rest: typeof def.rest === "number" ? def.rest : undefined,
        };
        const idx = nameToIndex.get(name);
        if (idx !== undefined) {
          axes[idx] = withRest;
        } else {
          axes[axisIdx] = withRest;
          axisIdx++;
        }
      } else if (def.mapping_type === "button") {
        buttons[btnIdx++] = {
          name,
          offset: def.offset,
          bitIndex: def.bit_index ?? 0,
          mappingType: "button",
          logicalMin: 0,
          logicalMax: 1,
          inverted: def.inverted,
        };
      }
    }

    setMappedAxes(axes);
    setMappedButtons(buttons);
    setAxisIndex(Object.keys(axes).length);
    setButtonIndex(btnIdx);

    if (existingProfile.dpads) {
      for (const [name, dpad] of Object.entries(existingProfile.dpads)) {
        setMappedDpad({
          name,
          offset: dpad.offset,
          bitIndex: dpad.bit_index,
          logicalMin: dpad.logical_min,
          logicalMax: dpad.logical_max,
          inverted: dpad.inverted,
          encoding: dpad.encoding ?? "hat",
          directionBits: dpad.direction_bits,
        });
        break;
      }
    }

    setCurrentStep("review");
  }, [existingProfile, selectedController]);

  const displayName = selectedController?.display_name ?? "Controller";
  const availableAxes = selectedController?.available_axes ?? [];
  const allAxes = selectedController?.axes ?? [];

  const nonDpadAxes = useMemo(() => {
    return availableAxes.filter((name) => !HAT_NAMES.includes(name as any));
  }, [availableAxes]);

  const suggestedBitSize = useMemo(() => {
    const name = nonDpadAxes[axisIndex];
    if (!name) return 8;
    const detail = allAxes.find((a) => a.name === name);
    return detail?.bit_size ?? 8;
  }, [nonDpadAxes, axisIndex, allAxes]);

  const dpadInfo = useMemo(() => {
    const dpadAxes = allAxes.filter((a) => HAT_NAMES.includes(a.name as any));
    if (dpadAxes.length === 0) return null;
    return {
      byteOffset: dpadAxes[0].byte_offset,
      logicalMin: dpadAxes[0].logical_min,
      logicalMax: dpadAxes[0].logical_max,
      bitSize: dpadAxes[0].bit_size,
    };
  }, [allAxes]);

  const mappedOffsets = useMemo(() => {
    const set = new Set<number>();
    for (const ax of Object.values(mappedAxes)) set.add(ax.offset);
    if (mappedDpad) set.add(mappedDpad.offset);
    return set;
  }, [mappedAxes, mappedDpad]);

  const mappedAxesArray = useMemo(() => Object.values(mappedAxes), [mappedAxes]);
  const mappedButtonsArray = useMemo(() => Object.values(mappedButtons), [mappedButtons]);

  const defaultDpadLogicalMin = useMemo(() => {
    for (const ax of selectedController?.axes ?? []) {
      if (ax.hat_direction != null) return ax.logical_min;
    }
    return 0;
  }, [selectedController?.axes]);

  const currentStepIdx = STEP_ORDER.indexOf(currentStep);

  function advanceToNextStep() {
    const currentIdx = STEP_ORDER.indexOf(currentStep);
    if (currentIdx < STEP_ORDER.length - 1) {
      setCurrentStep(STEP_ORDER[currentIdx + 1]);
    }
  }

  function attachRestFromBaseline(mapping: WizardAxisMapping, baseline: number[] | null): WizardAxisMapping {
    if (!baseline || baseline.length === 0) return mapping;
    const rest = restFromBaseline(
      baseline,
      mapping.offset,
      mapping.logicalMin,
      mapping.logicalMax,
      mapping.bitSize,
    );
    if (rest == null) return mapping;
    return { ...mapping, rest };
  }

  function handleIdleComplete(noisy: Set<string>, length: number, baseline: number[]) {
    setNoisyBits(noisy);
    setReportLength(length);
    setIdleBaseline(baseline);
    // Refresh rest on any axes already mapped (e.g. re-run calibration mid-wizard).
    setMappedAxes((prev) => {
      const next: Record<number, WizardAxisMapping> = {};
      for (const [k, ax] of Object.entries(prev)) {
        next[Number(k)] = attachRestFromBaseline(ax, baseline);
      }
      return next;
    });
    advanceToNextStep();
  }

  function handleAxisComplete(mapping: WizardAxisMapping) {
    const withRest = attachRestFromBaseline(mapping, idleBaseline);
    setMappedAxes((prev) => ({ ...prev, [axisIndex]: withRest }));
    const nextIdx = axisIndex + 1;
    if (nextIdx >= nonDpadAxes.length) {
      advanceToNextStep();
    }
    setAxisIndex(nextIdx);
  }

  function handleAxisSkip() {
    const nextIdx = axisIndex + 1;
    if (nextIdx >= nonDpadAxes.length) {
      advanceToNextStep();
    }
    setAxisIndex(nextIdx);
  }

  function handleDpadSkip() {
    advanceToNextStep();
  }

  function handleDpadComplete(dpad: WizardDpadMapping) {
    setMappedDpad(dpad);
    advanceToNextStep();
  }

  function handleButtonComplete(button: WizardButtonMapping | null) {
    if (button) {
      setMappedButtons((prev) => ({ ...prev, [buttonIndex]: button }));
    }
    const nextIdx = buttonIndex + 1;
    if (nextIdx >= (selectedController?.button_count ?? 0)) {
      advanceToNextStep();
    }
    setButtonIndex(nextIdx);
  }

  function handleButtonFinish() {
    advanceToNextStep();
  }

  function handleReviewSaved(openByteMapper: boolean = false) {
    onComplete(openByteMapper);
  }

  function goBack() {
    if (currentStep === "axis") {
      if (axisIndex > 0) {
        setAxisIndex(axisIndex - 1);
      } else {
        setCurrentStep("idle");
      }
      return;
    }

    if (currentStep === "dpad") {
      const lastAxisIdx = nonDpadAxes.length - 1;
      if (lastAxisIdx >= 0) {
        setAxisIndex(lastAxisIdx);
        setCurrentStep("axis");
      } else {
        setCurrentStep("idle");
      }
      return;
    }

    if (currentStep === "button") {
      if (buttonIndex > 0) {
        setButtonIndex(buttonIndex - 1);
        return;
      }
      if (mappedDpad) {
        setCurrentStep("dpad");
      } else if (nonDpadAxes.length > 0) {
        setAxisIndex(nonDpadAxes.length - 1);
        setCurrentStep("axis");
      } else {
        setCurrentStep("idle");
      }
      return;
    }

    if (currentStep === "review") {
      const totalButtons = selectedController?.button_count ?? 0;
      if (totalButtons > 0) {
        setButtonIndex(totalButtons - 1);
        setCurrentStep("button");
      } else if (mappedDpad) {
        setCurrentStep("dpad");
      } else if (nonDpadAxes.length > 0) {
        setAxisIndex(nonDpadAxes.length - 1);
        setCurrentStep("axis");
      } else {
        setCurrentStep("idle");
      }
      return;
    }

    onBack();
  }

  return (
    <div className="flex flex-col min-h-0">
      <div className="flex items-center gap-2 px-4 py-3 border-b border-border shrink-0 overflow-x-auto">
        {STEP_ORDER.map((step, i) => (
          <div key={step} className="flex items-center gap-1 shrink-0">
            <span
              className={[
                "text-xs font-medium",
                i === currentStepIdx
                  ? "text-accent"
                  : i < currentStepIdx
                    ? "text-green-400"
                    : "text-content-secondary/40",
              ].join(" ")}
            >
              {i < currentStepIdx ? "\u2713" : `${i + 1}.`}
            </span>
            <span
              className={[
                "text-xs",
                i === currentStepIdx
                  ? "text-content-primary"
                  : i < currentStepIdx
                    ? "text-content-secondary/60"
                    : "text-content-secondary/30",
              ].join(" ")}
            >
              {STEP_LABELS[step].split(". ")[1]}
            </span>
            {i < STEP_ORDER.length - 1 && (
              <span className="text-content-secondary/20 mx-1">{'\u2192'}</span>
            )}
          </div>
        ))}
      </div>

      <div className="min-h-0 flex flex-col">
        {currentStep === "idle" && (
          <WizardStepIdle
            controllerId={controllerId}
            onComplete={handleIdleComplete}
          />
        )}

        {currentStep === "axis" && axisIndex < nonDpadAxes.length && (
          <WizardStepAxis
            key={`axis-${axisIndex}`}
            controllerId={controllerId}
            noisyBits={noisyBits}
            reportLength={reportLength}
            axisIndex={axisIndex}
            totalAxes={nonDpadAxes.length}
            suggestedName={nonDpadAxes[axisIndex]}
            suggestedBitSize={suggestedBitSize}
            mappedOffsets={mappedOffsets}
            onBack={goBack}
            onComplete={handleAxisComplete}
            onSkip={handleAxisSkip}
            existingMapping={mappedAxes[axisIndex]}
          />
        )}

        {currentStep === "dpad" && (
          <WizardStepDpad
            controllerId={controllerId}
            noisyBits={noisyBits}
            reportLength={reportLength}
            defaultDpadLogicalMin={defaultDpadLogicalMin}
            dpadInfo={dpadInfo}
            onBack={goBack}
            onComplete={handleDpadComplete}
            onSkip={handleDpadSkip}
            existingMapping={mappedDpad ?? undefined}
          />
        )}

        {currentStep === "button" && (
          <WizardStepButton
            key={`button-${buttonIndex}`}
            controllerId={controllerId}
            noisyBits={noisyBits}
            reportLength={reportLength}
            mappedOffsets={mappedOffsets}
            buttonIndex={buttonIndex}
            totalButtons={selectedController?.button_count ?? 0}
            onBack={goBack}
            onComplete={handleButtonComplete}
            onFinish={handleButtonFinish}
            existingMapping={mappedButtons[buttonIndex]}
          />
        )}

        {currentStep === "review" && (
          <WizardStepReview
            controllerId={controllerId}
            displayName={displayName}
            mappedAxes={mappedAxesArray}
            mappedDpad={mappedDpad}
            mappedButtons={mappedButtonsArray}
            onBack={goBack}
            onSaved={handleReviewSaved}
          />
        )}
      </div>
    </div>
  );
}
