import { useState, useRef, useEffect, useCallback } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { HAT_NAMES } from "../../lib/constants";
import { findAxisByRange } from "../../lib/detection-utils";
import type { RawReportPayload, WizardAxisMapping } from "../../lib/constants";

const COMMON_AXIS_NAMES = [
  "left_x", "left_y", "right_x", "right_y",
  "lt", "rt", "dpad_x", "dpad_y",
  "left_stick_x", "left_stick_y",
  "right_stick_x", "right_stick_y",
  "accel_x", "accel_y", "accel_z",
  "gyro_x", "gyro_y", "gyro_z",
  "touch_x", "touch_y",
  "battery", "temperature",
];

const SAMPLE_DURATION_MS = 2000;
const SAMPLE_INTERVAL_MS = 50;

interface WizardStepAxisProps {
  controllerId: string;
  noisyBits: Set<string>;
  reportLength: number;
  axisIndex: number;
  totalAxes: number;
  suggestedName: string;
  suggestedBitSize: number;
  mappedOffsets: Set<number>;
  onBack: () => void;
  onComplete: (mapping: WizardAxisMapping) => void;
  onSkip: () => void;
  existingMapping?: WizardAxisMapping;
}

export function WizardStepAxis({
  controllerId,
  noisyBits: _noisyBits,
  reportLength,
  axisIndex,
  totalAxes,
  suggestedName,
  suggestedBitSize,
  mappedOffsets,
  onBack,
  onComplete,
  onSkip,
  existingMapping,
}: WizardStepAxisProps) {
  const [mode, setMode] = useState<"idle" | "sampling" | "verifying">(
    existingMapping?.offset != null ? "verifying" : "idle",
  );
  const [sampleProgress, setSampleProgress] = useState(0);
  const [candidateOffset, setCandidateOffset] = useState<number | null>(existingMapping?.offset ?? null);
  const [liveValue, setLiveValue] = useState(0);
  const [name, setName] = useState(existingMapping?.name ?? "");
  const [bitSize, setBitSize] = useState(existingMapping?.bitSize ?? suggestedBitSize);
  const [inverted, setInverted] = useState(existingMapping?.inverted ?? false);
  const [statusText, setStatusText] = useState(
    existingMapping?.offset != null
      ? `Previously mapped at byte 0x${existingMapping.offset.toString(16).padStart(2, "0").toUpperCase()} — move to verify.`
      : "Click 'Start Detection' and move the axis.",
  );

  const modeRef = useRef(mode);
  const snapshotsRef = useRef<number[][]>([]);
  const unlistenRef = useRef<UnlistenFn | null>(null);
  const timerRef = useRef<number | null>(null);

  useEffect(() => { modeRef.current = mode; }, [mode]);

  const nameSuggestions = COMMON_AXIS_NAMES.filter((n) => !(HAT_NAMES as readonly string[]).includes(n));

  const handleReport = useCallback((payload: RawReportPayload) => {
    if (modeRef.current === "sampling") {
      snapshotsRef.current.push([...payload.bytes]);
      return;
    }

    if (modeRef.current === "verifying" && candidateOffset !== null) {
      const bytes = payload.bytes;
      const raw = bitSize > 8 && candidateOffset + 1 < bytes.length
        ? (bytes[candidateOffset] ?? 0) | ((bytes[candidateOffset + 1] ?? 0) << 8)
        : (bytes[candidateOffset] ?? 0);
      setLiveValue(raw);
    }
  }, [candidateOffset, bitSize]);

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
  }, [controllerId, handleReport]);

  useEffect(() => {
    return () => {
      if (timerRef.current) { clearInterval(timerRef.current); timerRef.current = null; }
    };
  }, []);

  function startDetection() {
    modeRef.current = "sampling";
    snapshotsRef.current = [];
    setMode("sampling");
    setSampleProgress(0);
    setStatusText("Move the axis through its full range...");

    let elapsed = 0;
    timerRef.current = window.setInterval(() => {
      elapsed += SAMPLE_INTERVAL_MS;
      const pct = Math.min(100, Math.round((elapsed / SAMPLE_DURATION_MS) * 100));
      setSampleProgress(pct);
      if (elapsed >= SAMPLE_DURATION_MS) {
        if (timerRef.current) { clearInterval(timerRef.current); timerRef.current = null; }
        analyzeSamples();
      }
    }, SAMPLE_INTERVAL_MS);
  }

  function analyzeSamples() {
    const snapshots = snapshotsRef.current;
    if (snapshots.length < 3) {
      setStatusText("Not enough samples collected. Try again.");
      setMode("idle");
      return;
    }

    const result = findAxisByRange(snapshots, mappedOffsets, reportLength);
    if (!result) {
      setStatusText("No significant movement detected. Try again.");
      setMode("idle");
      return;
    }

    setCandidateOffset(result.bestOffset);
    setMode("verifying");
    setStatusText(
      `Detected at byte 0x${result.bestOffset.toString(16).padStart(2, "0").toUpperCase()} (${suggestedBitSize}-bit)`,
    );
  }

  function handleConfirm() {
    if (candidateOffset === null) return;
    onComplete({
      name: name.trim() || suggestedName,
      offset: candidateOffset,
      logicalMin: 0,
      logicalMax: bitSize > 8 ? 65535 : 255,
      mappingType: "axis",
      inverted,
      bitSize,
    });
  }

  function handleBackInternal() {
    onBack();
  }

  const usedSuggestions = nameSuggestions.filter((s) => s !== suggestedName);
  const maxVal = bitSize > 8 ? 65535 : 255;
  const displayVal = inverted ? maxVal - liveValue : liveValue;
  const barPct = Math.min(100, (displayVal / maxVal) * 100);

  return (
    <div className="space-y-6">
      <div className="text-center space-y-2">
        <p className="text-sm text-content-primary">
          Axis {axisIndex + 1} of {totalAxes}: <span className="text-accent font-mono font-semibold">{suggestedName}</span>
        </p>
        <p className={[
          "text-xs",
          mode === "sampling" ? "text-accent font-semibold animate-pulse" : "text-content-secondary",
        ].join(" ")}>
          {mode === "idle" && `Move the axis through its full range: ${suggestedName}`}
          {mode === "sampling" && "Move the stick through its full range..."}
          {mode === "verifying" && `Move ${suggestedName} to verify`}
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
            onClick={onSkip}
            className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary/60 border border-border hover:bg-surface-tertiary transition-colors"
          >
            Skip
          </button>
          <button
            type="button"
            onClick={startDetection}
            className="rounded-md px-6 py-2 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
          >
            Start Detection
          </button>
        </div>
      )}

      {mode === "sampling" && (
        <div className="space-y-2">
          <div className="w-full h-2 bg-surface-tertiary rounded-full overflow-hidden">
            <div
              className="h-full bg-accent rounded-full transition-all duration-200"
              style={{ width: `${sampleProgress}%` }}
            />
          </div>
          <p className="text-xs text-content-secondary/60 text-center">{sampleProgress}%</p>
        </div>
      )}

      {mode === "verifying" && (
        <div className="space-y-1">
          <div className="flex justify-between text-xs text-content-secondary/60">
            <span>0</span>
            <span>{maxVal}</span>
          </div>
          <div className="w-full h-6 bg-surface-tertiary rounded-full overflow-hidden">
            <div
              className="h-full bg-accent rounded-full transition-all duration-75"
              style={{ width: `${barPct}%` }}
            />
          </div>
        </div>
      )}

      {statusText && (
        <p className="text-xs text-content-secondary/60 text-center">{statusText}</p>
      )}

      {mode === "verifying" && (
        <>
          <div className="space-y-2">
            <label className="block text-xs text-content-secondary">Axis Name</label>
            <input
              type="text"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder={suggestedName}
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors placeholder:text-content-secondary/50"
            />
            <div className="flex flex-wrap gap-1">
              {usedSuggestions.slice(0, 8).map((s) => (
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

          <div className="flex items-center justify-center gap-4">
            <div className="flex items-center gap-3">
              <span className="text-xs text-content-secondary">Bit size:</span>
              <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
                <input
                  type="radio"
                  name={`axis-bitsize-${axisIndex}`}
                  checked={bitSize === 8}
                  onChange={() => setBitSize(8)}
                  className="accent-accent"
                />
                8-bit
              </label>
              <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
                <input
                  type="radio"
                  name={`axis-bitsize-${axisIndex}`}
                  checked={bitSize === 16}
                  onChange={() => setBitSize(16)}
                  className="accent-accent"
                />
                16-bit
              </label>
            </div>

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
              onClick={onSkip}
              className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary/60 border border-border hover:bg-surface-tertiary transition-colors"
            >
              Skip
            </button>
            <button
              type="button"
              onClick={startDetection}
              className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
            >
              Redetect
            </button>
            <button
              type="button"
              onClick={handleConfirm}
              className="rounded-md px-4 py-2 text-xs font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
            >
              Confirm
            </button>
          </div>
        </>
      )}
    </div>
  );
}
