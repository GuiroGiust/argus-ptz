import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { useTauri } from "../../hooks/use-tauri";
import { useTauriEvent } from "../../hooks/use-tauri-event";
import { useCameraStore } from "../../stores/camera-store";
import { EVENTS } from "../../lib/constants";
import { createLatestGuard } from "../../lib/latest-request";

interface LatencySample {
  camera_id: string;
  rtt_ms: number | null;
  min_ms: number;
  max_ms: number;
  avg_ms: number;
  ok: boolean;
  message: string;
}

const HISTORY_MAX = 60;
const THRESH_OK = 50;
const THRESH_WARN = 100;

export function LatencyDashboard() {
  const activeCamera = useCameraStore((s) =>
    s.cameras.find((c) => c.id === s.activeCameraId),
  );
  const { toggleLatencyMonitor, isLatencyMonitorRunning, getErrorMessage } = useMemo(
    () => useTauri(),
    [],
  );

  const [enabled, setEnabled] = useState(false);
  const [history, setHistory] = useState<number[]>([]);
  const historyCameraIdRef = useRef<string | null>(null);
  const [stats, setStats] = useState({ min: 0, max: 0, avg: 0, last: null as number | null });
  const [message, setMessage] = useState("Idle");
  const [error, setError] = useState<string | null>(null);
  const runningQueryGuardRef = useRef(createLatestGuard());

  useEffect(() => {
    let cancelled = false;
    const guard = runningQueryGuardRef.current;
    const token = guard.begin();
    void isLatencyMonitorRunning()
      .then((running) => {
        if (!cancelled && guard.isCurrent(token)) setEnabled(running);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
      guard.invalidate();
    };
  }, [isLatencyMonitorRunning]);

  useTauriEvent<LatencySample>(EVENTS.LATENCY_SAMPLE, (s) => {
    const activeId = useCameraStore.getState().activeCameraId;
    if (activeId == null || s.camera_id !== activeId) return;

    const previousId = historyCameraIdRef.current;
    const cameraChanged = previousId !== null && previousId !== s.camera_id;
    historyCameraIdRef.current = s.camera_id;

    setMessage(s.message);
    setStats({
      min: s.min_ms,
      max: s.max_ms,
      avg: s.avg_ms,
      last: s.rtt_ms,
    });
    if (s.rtt_ms != null && s.ok) {
      setHistory((h) => {
        const base = cameraChanged ? [] : h;
        const next = [...base, s.rtt_ms as number];
        return next.length > HISTORY_MAX ? next.slice(-HISTORY_MAX) : next;
      });
    } else if (cameraChanged) {
      setHistory([]);
    }
  });

  const toggle = useCallback(async () => {
    setError(null);
    try {
      const next = await toggleLatencyMonitor(!enabled);
      runningQueryGuardRef.current.invalidate();
      setEnabled(next);
      if (!next) {
        historyCameraIdRef.current = null;
        setHistory([]);
        setMessage("Stopped");
      }
    } catch (e) {
      setError(getErrorMessage(e));
    }
  }, [enabled, toggleLatencyMonitor, getErrorMessage]);

  const width = 320;
  const height = 100;
  const maxY = Math.max(120, ...history, THRESH_WARN);
  const points = history
    .map((v, i) => {
      const x = history.length <= 1 ? 0 : (i / (history.length - 1)) * (width - 8) + 4;
      const y = height - 4 - (v / maxY) * (height - 12);
      return `${x},${y}`;
    })
    .join(" ");

  const lastColor =
    stats.last == null
      ? "text-content-secondary"
      : stats.last <= THRESH_OK
        ? "text-green-400"
        : stats.last <= THRESH_WARN
          ? "text-yellow-400"
          : "text-red-400";

  return (
    <div className="flex flex-col gap-3 p-4 rounded-lg border border-border bg-surface-secondary/50 w-full">
      <div className="flex items-center justify-between gap-2 min-w-0">
        <div className="min-w-0">
          <h2 className="text-sm font-semibold text-content-primary">Latency</h2>
          <p className="text-[10px] text-content-secondary/70 truncate" title={activeCamera?.source_name}>
            {activeCamera?.source_name ?? "—"} · {THRESH_OK}/{THRESH_WARN} ms
          </p>
        </div>
        <button
          type="button"
          onClick={() => void toggle()}
          className={`shrink-0 text-xs px-3 py-1.5 rounded ${
            enabled ? "bg-red-600/90 text-white" : "bg-accent text-white"
          }`}
        >
          {enabled ? "Stop" : "Start"}
        </button>
      </div>

      <div className="grid grid-cols-4 gap-2 text-center">
        <Stat label="Last" value={stats.last != null ? `${stats.last.toFixed(1)}` : "—"} className={lastColor} />
        <Stat label="Min" value={stats.min ? stats.min.toFixed(1) : "—"} />
        <Stat label="Max" value={stats.max ? stats.max.toFixed(1) : "—"} />
        <Stat label="Avg" value={stats.avg ? stats.avg.toFixed(1) : "—"} />
      </div>

      <svg
        viewBox={`0 0 ${width} ${height}`}
        className="w-full h-28 rounded bg-surface-primary border border-border"
        preserveAspectRatio="none"
      >
        {/* Threshold lines */}
        <line
          x1={0}
          x2={width}
          y1={height - 4 - (THRESH_OK / maxY) * (height - 12)}
          y2={height - 4 - (THRESH_OK / maxY) * (height - 12)}
          stroke="#22c55e"
          strokeOpacity={0.4}
          strokeDasharray="4 3"
        />
        <line
          x1={0}
          x2={width}
          y1={height - 4 - (THRESH_WARN / maxY) * (height - 12)}
          y2={height - 4 - (THRESH_WARN / maxY) * (height - 12)}
          stroke="#eab308"
          strokeOpacity={0.5}
          strokeDasharray="4 3"
        />
        {history.length >= 1 && (
          <polyline fill="none" stroke="#e27500" strokeWidth={2} points={points} />
        )}
      </svg>

      <p className="text-[11px] font-mono text-content-secondary">{message}</p>
      {error && <p className="text-xs text-red-400">{error}</p>}
    </div>
  );
}

function Stat({
  label,
  value,
  className = "text-content-primary",
}: {
  label: string;
  value: string;
  className?: string;
}) {
  return (
    <div className="rounded border border-border bg-surface-primary/50 py-1.5">
      <div className="text-[10px] text-content-secondary">{label}</div>
      <div className={`text-sm font-mono tabular-nums ${className}`}>{value}</div>
    </div>
  );
}
