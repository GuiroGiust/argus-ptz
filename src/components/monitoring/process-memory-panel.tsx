import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getErrorMessage } from "../../lib/error-message";

interface ProcessMemoryDto {
  working_set_mb: number;
  private_mb: number;
  tree_working_set_mb: number;
  process_count: number;
  platform: string;
  note: string;
}

const LOG_CAP = 8;
/** Slow poll — process-tree walk is non-trivial; avoid stressing WebView2 IPC. */
const POLL_MS = 5000;

function formatLine(label: string, m: ProcessMemoryDto): string {
  const tree = m.tree_working_set_mb ?? m.working_set_mb;
  return `${new Date().toISOString().slice(11, 19)}  ${label}: tree ${tree} MiB (${m.process_count} procs) · main WS ${m.working_set_mb} MiB`;
}

/**
 * Live process memory for 004-4.8 operator budgets (spec §8).
 * Prefer **tree** WS (main + WebView2 children) when comparing to Task Manager.
 *
 * Log buttons only stamp the last sample (no extra IPC) so clicking them
 * does not inflate measured memory.
 */
export function ProcessMemoryPanel() {
  const [mem, setMem] = useState<ProcessMemoryDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [log, setLog] = useState<string[]>([]);
  const [sampling, setSampling] = useState(false);
  const memRef = useRef<ProcessMemoryDto | null>(null);
  /** One process-tree walk at a time. A slow sample must not stack the next tick. */
  const inFlightRef = useRef(false);
  const mountedRef = useRef(true);

  const refresh = useCallback(async () => {
    if (inFlightRef.current) return;
    inFlightRef.current = true;
    setSampling(true);
    try {
      const m = await invoke<ProcessMemoryDto>("get_process_memory");
      if (!mountedRef.current) return;
      memRef.current = m;
      setMem(m);
      setError(null);
    } catch (e) {
      if (!mountedRef.current) return;
      setError(getErrorMessage(e));
    } finally {
      inFlightRef.current = false;
      if (mountedRef.current) setSampling(false);
    }
  }, []);

  /** Stamp current reading only — does not call Rust again. */
  const logSnapshot = useCallback((label: string) => {
    const m = memRef.current;
    if (!m) {
      setError("No sample yet — wait a moment or press Refresh.");
      return;
    }
    const line = formatLine(label, m);
    setLog((prev) => [line, ...prev].slice(0, LOG_CAP));
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    const tick = () => {
      if (document.visibilityState === "hidden") return;
      void refresh();
    };
    tick();
    const id = window.setInterval(tick, POLL_MS);
    return () => {
      mountedRef.current = false;
      window.clearInterval(id);
    };
  }, [refresh]);

  const tree = mem?.tree_working_set_mb ?? mem?.working_set_mb ?? 0;
  const main = mem?.working_set_mb ?? 0;
  const idleOk = tree > 0 && tree < 100;
  const oneCamHint = tree > 0 && tree < 130;
  const fourCamHint = tree > 0 && tree < 250;

  return (
    <section className="rounded-lg border border-border bg-surface-secondary/80 p-4 space-y-3">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h2 className="text-sm font-semibold text-content-primary">Process memory</h2>
          <p className="text-xs text-content-secondary mt-0.5">
            Spec §8 / 004-4.8 — use <strong className="font-medium text-content-primary">tree</strong>{" "}
            (main + WebView2 children). Auto-refresh every {POLL_MS / 1000}s.
          </p>
        </div>
        <button
          type="button"
          onClick={() => void refresh()}
          disabled={sampling}
          className="shrink-0 text-xs px-2.5 py-1 rounded border border-border text-content-secondary hover:border-accent hover:text-accent disabled:opacity-50"
        >
          {sampling ? "…" : "Refresh"}
        </button>
      </div>

      {error && <p className="text-xs text-red-400">{error}</p>}

      {mem && (
        <div className="grid grid-cols-2 sm:grid-cols-3 gap-2 text-sm">
          <div className="rounded-md border border-border/60 bg-surface-primary/40 px-3 py-2 col-span-2 sm:col-span-1">
            <p className="text-[10px] uppercase tracking-wide text-content-secondary/70">
              Tree WS (budget)
            </p>
            <p className="text-lg font-mono text-accent-light tabular-nums">
              {tree.toFixed(1)}
              <span className="text-xs text-content-secondary ml-1">MiB</span>
            </p>
            <p className="text-[10px] text-content-secondary/60 mt-0.5">
              {mem.process_count} process{mem.process_count === 1 ? "" : "es"}
            </p>
          </div>
          <div className="rounded-md border border-border/60 bg-surface-primary/40 px-3 py-2">
            <p className="text-[10px] uppercase tracking-wide text-content-secondary/70">
              Main only
            </p>
            <p className="text-lg font-mono text-content-primary tabular-nums">
              {main.toFixed(1)}
              <span className="text-xs text-content-secondary ml-1">MiB</span>
            </p>
          </div>
          <div className="rounded-md border border-border/60 bg-surface-primary/40 px-3 py-2">
            <p className="text-[10px] uppercase tracking-wide text-content-secondary/70">
              Main private
            </p>
            <p className="text-lg font-mono text-content-primary tabular-nums">
              {mem.private_mb.toFixed(1)}
              <span className="text-xs text-content-secondary ml-1">MiB</span>
            </p>
          </div>
        </div>
      )}

      {mem?.note && (
        <p className="text-[10px] text-content-secondary/70 leading-snug">{mem.note}</p>
      )}

      <div className="text-[11px] text-content-secondary space-y-0.5">
        <p>
          Idle target &lt;100 MiB (tree):{" "}
          <span className={idleOk ? "text-green-400" : "text-content-secondary"}>
            {tree ? (idleOk ? "under" : "over / N/A") : "—"}
          </span>
        </p>
        <p>
          1-cam hint &lt;130 MiB (tree):{" "}
          <span className={oneCamHint ? "text-green-400" : "text-content-secondary"}>
            {tree ? (oneCamHint ? "under" : "over") : "—"}
          </span>
        </p>
        <p>
          4-cam target &lt;250 MiB (tree):{" "}
          <span className={fourCamHint ? "text-green-400" : "text-content-secondary"}>
            {tree ? (fourCamHint ? "under" : "over") : "—"}
          </span>
        </p>
      </div>

      <p className="text-[10px] text-content-secondary/80">
        <strong className="font-medium text-content-secondary">Log</strong> stamps the last reading
        only (no re-measure). Set up cameras first, wait for the number to settle, then Log.
      </p>

      <div className="flex flex-wrap gap-2">
        {(["idle / no feeds", "1× live UVC", "2× live", "all tiles live"] as const).map(
          (label) => (
            <button
              key={label}
              type="button"
              onClick={() => logSnapshot(label)}
              className="text-[11px] px-2 py-1 rounded border border-border text-content-secondary hover:border-accent hover:text-accent"
            >
              Log: {label}
            </button>
          ),
        )}
        <button
          type="button"
          onClick={() => setLog([])}
          className="text-[11px] px-2 py-1 rounded border border-border/60 text-content-secondary/70 hover:text-content-primary"
        >
          Clear log
        </button>
      </div>

      {log.length > 0 && (
        <ul className="text-[10px] font-mono text-content-secondary/80 space-y-0.5 max-h-28 overflow-y-auto scrollbar-thin">
          {log.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      )}
    </section>
  );
}
