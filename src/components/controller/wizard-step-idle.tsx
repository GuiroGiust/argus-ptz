import { useState, useRef, useEffect, useCallback } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { RawReportPayload } from "../../lib/constants";
import { meanByteBaseline } from "../../lib/axis-rest";

interface WizardStepIdleProps {
  controllerId: string;
  /** noisyBits, reportLength, mean idle baseline per byte (for axis rest). */
  onComplete: (noisyBits: Set<string>, reportLength: number, idleBaseline: number[]) => void;
}

export function WizardStepIdle({ controllerId, onComplete }: WizardStepIdleProps) {
  const [calibrating, setCalibrating] = useState(false);
  const [progress, setProgress] = useState(0);
  const [noisyCount, setNoisyCount] = useState<number | null>(null);
  const [done, setDone] = useState(false);

  const snapshotsRef = useRef<number[][]>([]);
  const noisyBitsRef = useRef<Set<string>>(new Set());
  const idleBaselineRef = useRef<number[]>([]);
  const reportLengthRef = useRef(0);
  const unlistenRef = useRef<UnlistenFn | null>(null);
  const timerRef = useRef<number | null>(null);

  const handleReport = useCallback((payload: RawReportPayload) => {
    snapshotsRef.current.push([...payload.bytes]);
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
  }, [controllerId, handleReport]);

  useEffect(() => {
    return () => {
      if (timerRef.current) { clearInterval(timerRef.current); timerRef.current = null; }
    };
  }, []);

  function startCalibration() {
    snapshotsRef.current = [];
    setCalibrating(true);
    setProgress(0);

    const duration = 4000;
    const interval = 50;
    let elapsed = 0;

    timerRef.current = window.setInterval(() => {
      elapsed += interval;
      const pct = Math.min(100, Math.round((elapsed / duration) * 100));
      setProgress(pct);
      if (elapsed >= duration) {
        if (timerRef.current) clearInterval(timerRef.current);
        computeNoisyBits();
      }
    }, interval);
  }

  function computeNoisyBits() {
    setCalibrating(false);
    const snapshots = snapshotsRef.current;
    if (snapshots.length < 2) {
      noisyBitsRef.current = new Set();
      idleBaselineRef.current = snapshots[0] ? [...snapshots[0]] : [];
      reportLengthRef.current = idleBaselineRef.current.length;
      setNoisyCount(0);
      setDone(true);
      return;
    }

    const reportLen = snapshots[0].length;
    reportLengthRef.current = reportLen;
    const noisy = new Set<string>();

    for (let byteOffset = 0; byteOffset < reportLen; byteOffset++) {
      for (let bitIndex = 0; bitIndex < 8; bitIndex++) {
        let everChanged = false;
        for (let s = 1; s < snapshots.length; s++) {
          const prev = (snapshots[s - 1][byteOffset] >> bitIndex) & 1;
          const curr = (snapshots[s][byteOffset] >> bitIndex) & 1;
          if (prev !== curr) { everChanged = true; break; }
        }
        if (everChanged) noisy.add(`${byteOffset}:${bitIndex}`);
      }
    }

    noisyBitsRef.current = noisy;
    idleBaselineRef.current = meanByteBaseline(snapshots);
    setNoisyCount(noisy.size);
    setDone(true);
  }

  return (
    <div className="space-y-6">
      <div className="text-center space-y-2">
        <p className="text-sm text-content-primary">Idle Calibration</p>
        <p className="text-xs text-content-secondary">
          Leave the controller idle on a flat surface (sticks centered, triggers released), then click
          &quot;Start Calibration&quot;. Idle samples also set axis rest for speed bars.
        </p>
      </div>

      {!done && (
        <div className="flex justify-center">
          <button
            type="button"
            onClick={startCalibration}
            disabled={calibrating}
            className="rounded-md px-6 py-2 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all disabled:opacity-40 disabled:cursor-not-allowed"
          >
            {calibrating ? "Calibrating..." : "Start Calibration"}
          </button>
        </div>
      )}

      {calibrating && (
        <div className="space-y-2">
          <div className="w-full h-2 bg-surface-tertiary rounded-full overflow-hidden">
            <div
              className="h-full bg-accent rounded-full transition-all duration-200"
              style={{ width: `${progress}%` }}
            />
          </div>
          <p className="text-xs text-content-secondary/60 text-center">{progress}%</p>
        </div>
      )}

      {noisyCount !== null && (
        <div className="text-center space-y-1">
          <p className="text-sm text-content-primary">
            {noisyCount > 0
              ? `Found ${noisyCount} noisy bit${noisyCount !== 1 ? "s" : ""}`
              : "No noisy bits detected"}
          </p>
          <p className="text-xs text-content-secondary/60">
            These will be excluded from axis and button detection.
          </p>
        </div>
      )}

      {done && (
        <div className="flex justify-center gap-3">
          <button
            type="button"
            onClick={() => {
              setNoisyCount(null);
              setDone(false);
              startCalibration();
            }}
            className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
          >
            Recalibrate
          </button>
          <button
            type="button"
            onClick={() =>
              onComplete(noisyBitsRef.current, reportLengthRef.current, idleBaselineRef.current)
            }
            className="rounded-md px-4 py-2 text-xs font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
          >
            Next
          </button>
        </div>
      )}
    </div>
  );
}
