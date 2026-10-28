import { useState, useRef, useEffect, useCallback } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { findDpadByNibbleVariation } from "../../lib/detection-utils";
import type { RawReportPayload, WizardDpadMapping } from "../../lib/constants";
import { DpadArrows } from "./dpad-arrows";

interface DpadInfo {
  byteOffset: number;
  logicalMin: number;
  logicalMax: number;
  bitSize: number;
}

interface WizardStepDpadProps {
  controllerId: string;
  noisyBits: Set<string>;
  reportLength: number;
  defaultDpadLogicalMin: number;
  dpadInfo: DpadInfo | null;
  onBack: () => void;
  onComplete: (dpad: WizardDpadMapping) => void;
  onSkip: () => void;
  existingMapping?: WizardDpadMapping;
}

const SAMPLE_DURATION_MS = 1500;
const SAMPLE_INTERVAL_MS = 50;

export function WizardStepDpad({
  controllerId,
  noisyBits,
  reportLength,
  defaultDpadLogicalMin,
  dpadInfo,
  onBack,
  onComplete,
  onSkip,
  existingMapping,
}: WizardStepDpadProps) {
  const defaultLo = dpadInfo?.logicalMin ?? defaultDpadLogicalMin;

  const [mode, setMode] = useState<"idle" | "sampling" | "verifying">(
    existingMapping != null ? "verifying" : "idle",
  );
  const [sampleProgress, setSampleProgress] = useState(0);
  const [encoding, setEncoding] = useState<"hat" | "bitfield">(existingMapping?.encoding ?? "hat");
  const [detectedOffset, setDetectedOffset] = useState<number>(existingMapping?.offset ?? -1);
  const [detectedBitIndex, setDetectedBitIndex] = useState<number>(existingMapping?.bitIndex ?? 0);
  const [liveNibble, setLiveNibble] = useState(-1);
  const [offset, setOffset] = useState(existingMapping?.logicalMin ?? defaultLo);
  const [name, setName] = useState(existingMapping?.name ?? "dpad");
  const [statusText, setStatusText] = useState(
    existingMapping != null
      ? `Previously mapped at byte 0x${existingMapping.offset.toString(16).padStart(2, "0").toUpperCase()} — move to verify.`
      : "",
  );

  const modeRef = useRef(mode);
  const snapshotsRef = useRef<number[][]>([]);
  const unlistenRef = useRef<UnlistenFn | null>(null);
  const timerRef = useRef<number | null>(null);
  const detectedOffsetRef = useRef(detectedOffset);
  const detectedBitIndexRef = useRef(detectedBitIndex);

  useEffect(() => { modeRef.current = mode; }, [mode]);
  useEffect(() => { detectedOffsetRef.current = detectedOffset; }, [detectedOffset]);
  useEffect(() => { detectedBitIndexRef.current = detectedBitIndex; }, [detectedBitIndex]);

  const handleReport = useCallback((payload: RawReportPayload) => {
    if (modeRef.current === "sampling") {
      snapshotsRef.current.push([...payload.bytes]);
      return;
    }

    if (modeRef.current === "verifying") {
      const off = detectedOffsetRef.current;
      const bit = detectedBitIndexRef.current;
      if (off >= 0 && off < payload.bytes.length) {
        const nibble = (payload.bytes[off] >> bit) & 0x0F;
        setLiveNibble(nibble);
      }
    }
  }, []);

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
    return () => {
      if (timerRef.current) { clearInterval(timerRef.current); timerRef.current = null; }
    };
  }, []);

  function startDetection() {
    modeRef.current = "sampling";
    detectedOffsetRef.current = -1;
    detectedBitIndexRef.current = 0;
    snapshotsRef.current = [];
    setMode("sampling");
    setSampleProgress(0);
    setStatusText("Press all D-pad directions during detection...");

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

    const result = findDpadByNibbleVariation(snapshots, reportLength, noisyBits);
    if (!result) {
      setStatusText("No D-pad variation detected. Try pressing all directions during sampling.");
      setMode("idle");
      return;
    }

    detectedOffsetRef.current = result.byteOffset;
    detectedBitIndexRef.current = result.nibbleBit;
    setDetectedOffset(result.byteOffset);
    setDetectedBitIndex(result.nibbleBit);
    setMode("verifying");
    setStatusText(
      `Detected at byte 0x${result.byteOffset.toString(16).padStart(2, "0").toUpperCase()}, ` +
      `bits ${result.nibbleBit}–${result.nibbleBit + 3} (${result.directionCount} distinct values)`,
    );
  }

  function handleConfirm() {
    onComplete({
      name: name.trim() || "dpad",
      offset: detectedOffset,
      bitIndex: detectedBitIndex,
      logicalMin: offset,
      logicalMax: offset + 7,
      inverted: false,
      encoding,
    });
  }

  function handleBackInternal() {
    onBack();
  }

  return (
    <div className="space-y-6">
      <div className="text-center space-y-2">
        <p className="text-sm text-content-primary">
          D-pad: <span className="text-accent font-mono font-semibold">{name || "dpad"}</span>
        </p>
        <p className="text-xs text-content-secondary">
          {mode === "idle" && `Click "Start Detection", then press all D-pad directions (\u2191 \u2192 \u2193 \u2190) during sampling.`}
          {mode === "sampling" && "Press all D-pad directions now..."}
          {mode === "verifying" && "D-pad detected — move the d-pad to verify below."}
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
          <p className="text-xs text-content-secondary/60 text-center animate-pulse text-accent font-semibold">
            Press all D-pad directions...
          </p>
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
        <>
          <div className="text-center space-y-1">
            <p className="text-xs text-content-primary">
              Byte 0x{detectedOffset.toString(16).padStart(2, "0").toUpperCase()}, bits {detectedBitIndex}–{detectedBitIndex + 3}
            </p>
          </div>

          <div className="flex items-center justify-center gap-3">
            <span className="text-xs text-content-secondary">Encoding:</span>
            <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
              <input
                type="radio"
                name="dpad-encoding"
                checked={encoding === "hat"}
                onChange={() => setEncoding("hat")}
                className="accent-accent"
              />
              Hat
            </label>
            <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
              <input
                type="radio"
                name="dpad-encoding"
                checked={encoding === "bitfield"}
                onChange={() => setEncoding("bitfield")}
                className="accent-accent"
              />
              Bitfield
            </label>
          </div>

          {encoding === "hat" && (
            <DpadArrows nibble={liveNibble} logicalMin={offset} logicalMax={offset + 7} />
          )}

          {encoding === "bitfield" && (
            <p className="text-xs text-content-secondary/60 text-center">Bitfield encoding selected. Ensure individual direction bits are defined in the Byte Mapper.</p>
          )}

          <div className="space-y-2">
            <label className="block text-xs text-content-secondary">D-pad Name</label>
            <input
              type="text"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="dpad"
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors placeholder:text-content-secondary/50"
            />
          </div>

          <div className="flex items-center justify-center gap-2">
            <label className="text-xs text-content-secondary">Offset:</label>
            <input
              type="number"
              value={offset}
              onChange={(e) => setOffset(Number(e.target.value) || 0)}
              className="w-16 bg-surface-secondary border border-border rounded-md px-2 py-1 text-xs text-content-primary font-mono outline-none focus:border-accent transition-colors"
            />
            <span className="text-[10px] text-content-secondary/50">logical_min (default: {defaultLo})</span>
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

      {statusText && (
        <p className="text-xs text-content-secondary/60 text-center">{statusText}</p>
      )}
    </div>
  );
}
