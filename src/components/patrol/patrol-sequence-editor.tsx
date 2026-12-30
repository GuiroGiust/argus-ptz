import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { useTauri } from "../../hooks/use-tauri";
import { useTauriEvent } from "../../hooks/use-tauri-event";
import { useCameraStore } from "../../stores/camera-store";
import { EVENTS } from "../../lib/constants";
import { createLatestGuard } from "../../lib/latest-request";

export interface PatrolStepUi {
  preset_number: number;
  dwell_secs: number;
}

interface PatrolProgress {
  camera_id: string;
  preset_number: number;
  step_index: number;
  step_count: number;
  running: boolean;
  message: string;
}

export function PatrolSequenceEditor() {
  const activeCameraId = useCameraStore((s) => s.activeCameraId);
  const activeCamera = useCameraStore((s) =>
    s.cameras.find((c) => c.id === s.activeCameraId),
  );
  const { startPatrol, stopPatrol, isPatrolRunning, getErrorMessage } = useMemo(
    () => useTauri(),
    [],
  );

  const presets = activeCamera?.presets ?? [];
  const [steps, setSteps] = useState<PatrolStepUi[]>([]);
  const [running, setRunning] = useState(false);
  const [starting, setStarting] = useState(false);
  const [progress, setProgress] = useState<PatrolProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const startingRef = useRef(false);
  const mountedRef = useRef(true);
  // Lazy init: one guard per mount, not a discarded guard per render.
  const [runningQueryGuard] = useState(createLatestGuard);
  const prevActiveCameraIdRef = useRef<string | null | undefined>(undefined);

  const hasMissingStep = steps.some(
    (step) => !presets.some((preset) => preset.number === step.preset_number),
  );

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // Clear only when switching from one real camera to a different id. First
  // mount, persist rehydrate (null → id), and StrictMode's second effect
  // must not wipe steps, progress, or error.
  useEffect(() => {
    const previousId = prevActiveCameraIdRef.current;
    prevActiveCameraIdRef.current = activeCameraId;
    if (previousId == null || previousId === activeCameraId) return;
    setSteps((current) => (current.length === 0 ? current : []));
    setProgress(null);
    setError(null);
  }, [activeCameraId]);

  useEffect(() => {
    let cancelled = false;
    const token = runningQueryGuard.begin();
    void isPatrolRunning()
      .then((isRunning) => {
        if (!cancelled && runningQueryGuard.isCurrent(token)) setRunning(isRunning);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
      runningQueryGuard.invalidate();
    };
  }, [isPatrolRunning]);

  useTauriEvent<PatrolProgress>(EVENTS.PATROL_PROGRESS, (p) => {
    runningQueryGuard.invalidate();
    setProgress(p);
    setRunning(p.running);
  });

  const addStep = useCallback(() => {
    const first = presets[0]?.number ?? 1;
    setSteps((s) => [...s, { preset_number: first, dwell_secs: 5 }]);
  }, [presets]);

  const move = useCallback((index: number, dir: -1 | 1) => {
    setSteps((prev) => {
      const next = [...prev];
      const j = index + dir;
      if (j < 0 || j >= next.length) return prev;
      [next[index], next[j]] = [next[j], next[index]];
      return next;
    });
  }, []);

  const remove = useCallback((index: number) => {
    setSteps((prev) => prev.filter((_, i) => i !== index));
  }, []);

  const handleStart = useCallback(async () => {
    if (!activeCameraId || steps.length === 0 || startingRef.current) return;
    if (steps.some((step) => !presets.some((preset) => preset.number === step.preset_number))) {
      return;
    }
    startingRef.current = true;
    setStarting(true);
    setError(null);
    try {
      await startPatrol(
        activeCameraId,
        steps.map((s) => ({
          preset_number: s.preset_number,
          dwell_secs: Math.min(300, Math.max(1, s.dwell_secs)),
        })),
      );
      if (mountedRef.current) {
        runningQueryGuard.invalidate();
        setRunning(true);
      }
    } catch (e) {
      if (mountedRef.current) setError(getErrorMessage(e));
    } finally {
      startingRef.current = false;
      if (mountedRef.current) setStarting(false);
    }
  }, [activeCameraId, steps, presets, startPatrol, getErrorMessage]);

  const handleStop = useCallback(async () => {
    try {
      await stopPatrol();
      if (mountedRef.current) {
        runningQueryGuard.invalidate();
        setRunning(false);
      }
    } catch (e) {
      if (mountedRef.current) setError(getErrorMessage(e));
    }
  }, [stopPatrol, getErrorMessage]);

  return (
    <div className="flex flex-col gap-3 p-4 rounded-lg border border-border bg-surface-secondary/50 w-full">
      <div className="flex items-center justify-between gap-2 min-w-0">
        <h2 className="text-sm font-semibold text-content-primary shrink-0">Patrol</h2>
        <span className="text-[10px] text-content-secondary truncate min-w-0" title={activeCamera?.source_name}>
          {activeCamera ? activeCamera.source_name : "—"}
        </span>
      </div>

      <div className="flex flex-col gap-2 max-h-64 overflow-y-auto scrollbar-thin">
        {steps.length === 0 && (
          <p className="text-xs text-content-secondary/60">No steps</p>
        )}
        {steps.map((step, i) => (
          <div
            key={i}
            className="flex flex-wrap items-center gap-2 rounded-md border border-border bg-surface-primary/40 px-2 py-1.5"
          >
            <span className="text-[10px] font-mono text-content-secondary w-4">{i + 1}</span>
            <select
              value={step.preset_number}
              onChange={(e) => {
                const n = parseInt(e.target.value, 10);
                setSteps((prev) =>
                  prev.map((s, j) => (j === i ? { ...s, preset_number: n } : s)),
                );
              }}
              className="bg-surface-secondary border border-border rounded px-2 py-1 text-xs text-content-primary"
            >
              {!presets.some((preset) => preset.number === step.preset_number) && (
                <option value={step.preset_number}>{step.preset_number}: (missing)</option>
              )}
              {presets.map((p) => (
                <option key={p.number} value={p.number}>
                  {p.number}: {p.name || `Preset ${p.number}`}
                </option>
              ))}
            </select>
            <label className="flex items-center gap-1 text-[10px] text-content-secondary">
              Dwell
              <input
                type="number"
                min={1}
                max={300}
                value={step.dwell_secs}
                onChange={(e) => {
                  const v = parseInt(e.target.value, 10) || 1;
                  setSteps((prev) =>
                    prev.map((s, j) =>
                      j === i ? { ...s, dwell_secs: Math.min(300, Math.max(1, v)) } : s,
                    ),
                  );
                }}
                className="w-14 bg-surface-secondary border border-border rounded px-1 py-0.5 text-xs font-mono"
              />
              s
            </label>
            <button type="button" className="text-xs text-content-secondary px-1" onClick={() => move(i, -1)}>
              ↑
            </button>
            <button type="button" className="text-xs text-content-secondary px-1" onClick={() => move(i, 1)}>
              ↓
            </button>
            <button type="button" className="text-xs text-red-400 px-1" onClick={() => remove(i)}>
              ×
            </button>
          </div>
        ))}
      </div>

      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          onClick={addStep}
          className="text-xs px-3 py-1.5 rounded border border-border bg-surface-secondary text-content-primary"
        >
          + Step
        </button>
        {!running ? (
          <button
            type="button"
            disabled={!activeCameraId || steps.length === 0 || hasMissingStep || starting}
            onClick={() => void handleStart()}
            className="text-xs px-3 py-1.5 rounded bg-accent text-white disabled:opacity-40"
          >
            Start patrol
          </button>
        ) : (
          <button
            type="button"
            onClick={() => void handleStop()}
            className="text-xs px-3 py-1.5 rounded bg-red-600/90 text-white"
          >
            Stop
          </button>
        )}
      </div>

      {hasMissingStep && (
        <p className="text-xs text-content-secondary">A step points at a missing preset.</p>
      )}

      {progress && (
        <p className="text-[11px] text-content-secondary font-mono">
          {progress.running ? "● " : "○ "}
          {progress.message}
          {progress.running && progress.step_count > 0
            ? ` (${progress.step_index + 1}/${progress.step_count})`
            : ""}
        </p>
      )}
      {error && <p className="text-xs text-red-400">{error}</p>}
    </div>
  );
}
