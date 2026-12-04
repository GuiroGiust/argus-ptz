import { useState, useRef, useEffect, useCallback } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { findChangedBits } from "../../lib/detection-utils";
import type { RawReportPayload, WizardButtonMapping } from "../../lib/constants";

const COMMON_BUTTON_NAMES = [
  "a", "b", "x", "y",
  "lb", "rb", "lt", "rt",
  "back", "start", "guide",
  "left_stick", "right_stick",
  "share", "options", "touchpad", "mute",
  "left_paddle", "right_paddle",
  "profile", "capture",
];

interface WizardStepButtonProps {
  controllerId: string;
  noisyBits: Set<string>;
  reportLength: number;
  mappedOffsets: Set<number>;
  buttonIndex: number;
  totalButtons: number;
  onBack: () => void;
  onComplete: (button: WizardButtonMapping | null) => void;
  onFinish: () => void;
  existingMapping?: WizardButtonMapping;
}

export function WizardStepButton({
  controllerId,
  noisyBits,
  reportLength,
  mappedOffsets,
  buttonIndex,
  totalButtons,
  onBack,
  onComplete,
  onFinish,
  existingMapping,
}: WizardStepButtonProps) {
  const [mode, setMode] = useState<"idle" | "press" | "release" | "confirm" | "timedout">(
    existingMapping != null ? "confirm" : "idle",
  );
  const [detectedOffset, setDetectedOffset] = useState<number>(existingMapping?.offset ?? -1);
  const [detectedBit, setDetectedBit] = useState<number>(existingMapping?.bitIndex ?? -1);
  const [liveBitValue, setLiveBitValue] = useState(0);
  const [name, setName] = useState(existingMapping?.name ?? "");
  const [inverted, setInverted] = useState(existingMapping?.inverted ?? false);

  const prevBytesRef = useRef<number[]>([]);
  const pressValRef = useRef(0);
  const unlistenRef = useRef<UnlistenFn | null>(null);
  const timeoutRef = useRef<number | null>(null);
  const modeRef = useRef(mode);
  const detectedOffsetRef = useRef(detectedOffset);
  const detectedBitRef = useRef(detectedBit);
  const mappedOffsetsRef = useRef(mappedOffsets);
  const noisyBitsRef = useRef(noisyBits);
  const reportLengthRef = useRef(reportLength);

  mappedOffsetsRef.current = mappedOffsets;
  noisyBitsRef.current = noisyBits;
  reportLengthRef.current = reportLength;

  useEffect(() => { modeRef.current = mode; }, [mode]);
  useEffect(() => { detectedOffsetRef.current = detectedOffset; }, [detectedOffset]);
  useEffect(() => { detectedBitRef.current = detectedBit; }, [detectedBit]);

  const clearTimer = useCallback(() => {
    if (timeoutRef.current) { clearTimeout(timeoutRef.current); timeoutRef.current = null; }
  }, []);

  const startReleaseTimer = useCallback(() => {
    clearTimer();
    timeoutRef.current = window.setTimeout(() => {
      timeoutRef.current = null;
      modeRef.current = "timedout";
      setMode("timedout");
    }, 2000);
  }, [clearTimer]);

  const handleReport = useCallback((payload: RawReportPayload) => {
    const bytes = payload.bytes;
    const prev = prevBytesRef.current;
    prevBytesRef.current = bytes;

    if (prev.length !== bytes.length) return;

    const currentMode = modeRef.current;
    const offset = detectedOffsetRef.current;
    const bitIndex = detectedBitRef.current;

    if (currentMode === "idle") {
      const length = reportLengthRef.current;
      const taken = mappedOffsetsRef.current;
      const noisy = noisyBitsRef.current;
      for (let i = 0; i < bytes.length && i < length; i++) {
        if (taken.has(i)) continue;
        const changedBits = findChangedBits(bytes[i], prev[i]);
        if (changedBits.length !== 1) continue;

        const bit = changedBits[0];
        const key = `${i}:${bit}`;
        if (noisy.has(key)) continue;

        const currentVal = (bytes[i] >> bit) & 1;
        const prevVal = (prev[i] >> bit) & 1;

        if (currentVal === prevVal) continue;

        detectedOffsetRef.current = i;
        detectedBitRef.current = bit;
        modeRef.current = "press";
        setDetectedOffset(i);
        setDetectedBit(bit);
        pressValRef.current = currentVal;
        setLiveBitValue(currentVal);
        setMode("press");
        startReleaseTimer();
        setName(`btn_0x${i.toString(16).padStart(2, "0").toUpperCase()}_b${bit}`);
        return;
      }
      return;
    }

    if (currentMode === "press" && offset >= 0 && bitIndex >= 0) {
      const current = (bytes[offset] >> bitIndex) & 1;
      setLiveBitValue(current);

      if (current !== pressValRef.current) {
        clearTimer();
        modeRef.current = "confirm";
        setMode("confirm");
      }
      return;
    }

    if (currentMode === "confirm" && offset >= 0 && bitIndex >= 0) {
      const current = (bytes[offset] >> bitIndex) & 1;
      setLiveBitValue(current);
    }
  }, [clearTimer, startReleaseTimer]);

  useEffect(() => {
    let cancelled = false;
    const setup = async () => {
      const unlisten = await listen<RawReportPayload>("controller-raw-report", (e) => {
        if (!cancelled && e.payload.controller_id === controllerId) {
          handleReport(e.payload);
        }
      });
      if (!cancelled) unlistenRef.current = unlisten;
      else unlisten();
    };
    setup();
    return () => {
      cancelled = true;
      if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
    };
  }, [controllerId]);

  useEffect(() => {
    return () => { clearTimer(); };
  }, [clearTimer]);

  function handleSave() {
    if (detectedOffset < 0 || detectedBit < 0) return;
    onComplete({
      name: name.trim() || `btn_0x${detectedOffset.toString(16).padStart(2, "0").toUpperCase()}_b${detectedBit}`,
      offset: detectedOffset,
      bitIndex: detectedBit,
      mappingType: "button",
      logicalMin: 0,
      logicalMax: 1,
      inverted,
    });
  }

  function handleRetry() {
    clearTimer();
    prevBytesRef.current = [];
    pressValRef.current = 0;
    modeRef.current = "idle";
    detectedOffsetRef.current = -1;
    detectedBitRef.current = -1;
    setMode("idle");
    setDetectedOffset(-1);
    setDetectedBit(-1);
    setLiveBitValue(0);
    setName("");
  }

  function handleSkip() {
    onComplete(null);
  }

  function handleBackInternal() {
    onBack();
  }

  return (
    <div className="space-y-6">
      <div className="text-center space-y-2">
        <p className="text-sm text-content-primary">
          Button {buttonIndex + 1} of {totalButtons}: <span className="text-accent font-mono font-semibold">{name || "unnamed"}</span>
        </p>
        <p className="text-xs text-content-secondary">
          {mode === "idle" && "Press a button on the controller to map it."}
          {mode === "press" && "Release the button to confirm..."}
          {mode === "release" && "Waiting for release..."}
          {mode === "confirm" && "Button detected — release confirmed."}
          {mode === "timedout" && "No release detected. Try again."}
        </p>
      </div>

      {mode === "idle" && (
        <div className="flex justify-center gap-3">
          <button
            type="button"
            onClick={handleBackInternal}
            className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
          >
            Back
          </button>
          <button
            type="button"
            onClick={onFinish}
            className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
          >
            Finish
          </button>
        </div>
      )}

      {mode === "timedout" && (
        <div className="flex justify-center">
          <button
            type="button"
            onClick={handleRetry}
            className="rounded-md px-4 py-2 text-xs font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
          >
            Retry
          </button>
        </div>
      )}

      {(mode === "press" || mode === "confirm") && (
        <>
          <div className="text-center space-y-1">
            <p className="text-xs text-content-primary">
              Byte 0x{detectedOffset.toString(16).padStart(2, "0").toUpperCase()}, bit {detectedBit}
              {mode === "confirm" && " (release confirmed)"}
            </p>
          </div>

          <div className="flex justify-center">
            <span
              className={[
                "inline-block px-4 py-1.5 text-xs font-mono rounded",
                liveBitValue ? "bg-green-500/20 text-green-300" : "bg-surface-tertiary text-content-secondary/50",
              ].join(" ")}
            >
              {inverted ? (!liveBitValue ? "ON" : "OFF") : liveBitValue ? "ON" : "OFF"}
            </span>
          </div>

          {mode === "press" && (
            <div className="flex justify-center">
              <button
                type="button"
                onClick={handleRetry}
                className="rounded-md px-4 py-2 text-xs font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
              >
                Retry
              </button>
            </div>
          )}

          {mode === "confirm" && (
            <>
              <div className="space-y-2">
                <label className="block text-xs text-content-secondary">Button Name</label>
                <input
                  type="text"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder={`btn_0x${detectedOffset.toString(16).padStart(2, "0").toUpperCase()}_b${detectedBit}`}
                  className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors placeholder:text-content-secondary/50"
                />
                <div className="flex flex-wrap gap-1">
                  {COMMON_BUTTON_NAMES.slice(0, 12).map((s) => (
                    <button
                      key={s}
                      type="button"
                      onClick={() => setName(s)}
                      className="px-2 py-0.5 text-[10px] bg-surface-tertiary text-content-secondary hover:bg-accent/20 hover:text-accent rounded transition-colors"
                    >
                      {s}
                    </button>
                  ))}
                </div>
              </div>

              <div className="flex items-center justify-center">
                <button
                  type="button"
                  onClick={() => setInverted(!inverted)}
                  className={[
                    "px-3 py-1 text-xs font-mono rounded border transition-colors",
                    inverted
                      ? "bg-accent/20 text-accent border-accent/40"
                      : "bg-surface-tertiary text-content-secondary/50 border-border",
                  ].join(" ")}
                >
                  {inverted ? "INV" : "INV"}
                </button>
              </div>

              <div className="flex justify-center gap-3">
                <button
                  type="button"
                  onClick={handleBackInternal}
                  className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
                >
                  Back
                </button>
                <button
                  type="button"
                  onClick={handleRetry}
                  className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
                >
                  Redetect
                </button>
                <button
                  type="button"
                  onClick={handleSkip}
                  className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
                >
                  Skip
                </button>
                <button
                  type="button"
                  onClick={handleSave}
                  className="rounded-md px-4 py-2 text-xs font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
                >
                  Save
                </button>
              </div>

              <div className="flex justify-center">
                <button
                  type="button"
                  onClick={onFinish}
                  className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
                >
                  Finish (end early)
                </button>
              </div>
            </>
          )}
        </>
      )}
    </div>
  );
}
