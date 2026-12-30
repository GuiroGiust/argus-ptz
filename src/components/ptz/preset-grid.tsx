import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";

import { useTauri } from "../../hooks/use-tauri";
import { isStillOn, selectionTokenFor, useCameraStore } from "../../stores/camera-store";
import type { CameraPreset } from "../../lib/constants";

interface PresetGridProps {
  compact?: boolean;
  /** Stretch to fill parent; list scrolls, add form stays pinned at bottom. */
  fillHeight?: boolean;
}

function parseOffset(next: unknown): [number, number, number] {
  if (Array.isArray(next) && next.length >= 3) {
    return [Number(next[0]) || 0, Number(next[1]) || 0, Number(next[2]) || 0];
  }
  return [0, 0, 0];
}

export const PresetGrid = memo(function PresetGrid({ compact = false, fillHeight = false }: PresetGridProps) {
  const activeCameraId = useCameraStore((s) => s.activeCameraId);
  const activeCamera = useCameraStore((s) =>
    s.cameras.find((c) => c.id === s.activeCameraId),
  );
  const patchPresetOffset = useCameraStore((s) => s.patchPresetOffset);
  const upsertCamera = useCameraStore((s) => s.upsertCamera);
  const {
    recallPreset,
    deletePreset,
    savePreset,
    setPresetOffsetFromCurrent,
    clearPresetOffset,
    getErrorMessage,
  } = useMemo(() => useTauri(), []);

  const [mode, setMode] = useState<"recall" | "save">("recall");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [newName, setNewName] = useState("");
  const prevActiveCameraIdRef = useRef<string | null>(null);

  // Clear only when switching from one real camera to a different one. First
  // mount and a pass through no selection (A -> null -> B) must still clear on B.
  useEffect(() => {
    if (activeCameraId == null) return;
    const previousId = prevActiveCameraIdRef.current;
    prevActiveCameraIdRef.current = activeCameraId;
    if (previousId == null || previousId === activeCameraId) return;
    setError(null);
    setNewName("");
  }, [activeCameraId]);

  const presets = activeCamera?.presets ?? [];
  const offset = activeCamera?.preset_offset ?? [0, 0, 0];
  const canControl =
    !!activeCameraId &&
    !!activeCamera &&
    activeCamera.control.protocol !== "None";

  const sorted = useMemo(
    () => [...presets].sort((a, b) => a.number - b.number),
    [presets],
  );

  const handleRecall = useCallback(
    async (number: number) => {
      const startedOn = selectionTokenFor(useCameraStore.getState(), activeCameraId);
      if (!startedOn) return;
      const cameraId = startedOn.id;
      if (!canControl || busy) return;
      setBusy(true);
      setError(null);
      try {
        await recallPreset(cameraId, number);
      } catch (e) {
        if (!isStillOn(useCameraStore.getState(), startedOn)) return;
        setError(getErrorMessage(e));
      } finally {
        setBusy(false);
      }
    },
    [activeCameraId, canControl, busy, recallPreset, getErrorMessage],
  );

  const handleSaveSlot = useCallback(
    async (number: number, name?: string): Promise<boolean> => {
      const startedOn = selectionTokenFor(useCameraStore.getState(), activeCameraId);
      if (!startedOn) return false;
      const cameraId = startedOn.id;
      const camera = useCameraStore.getState().cameras.find((c) => c.id === cameraId);
      if (!camera || busy) return false;
      setBusy(true);
      setError(null);
      try {
        const existing = camera.presets.find((p) => p.number === number);
        await savePreset(cameraId, {
          number,
          name: name?.trim() || existing?.name || `Preset ${number}`,
          pan: existing?.pan ?? 0,
          tilt: existing?.tilt ?? 0,
          zoom: existing?.zoom ?? 0,
          focus: existing?.focus ?? 0,
        });
        // save_preset emits camera-updated; use-camera-events upserts the camera.
        return true;
      } catch (e) {
        if (isStillOn(useCameraStore.getState(), startedOn)) {
          setError(getErrorMessage(e));
        }
        return false;
      } finally {
        setBusy(false);
      }
    },
    [activeCameraId, busy, savePreset, getErrorMessage],
  );

  const handleTileActivate = useCallback(
    (p: CameraPreset) => {
      if (mode === "recall") {
        void handleRecall(p.number);
      } else {
        void handleSaveSlot(p.number);
      }
    },
    [mode, handleRecall, handleSaveSlot],
  );

  const handleAdd = useCallback(async () => {
    const state = useCameraStore.getState();
    const startedOn = selectionTokenFor(state, activeCameraId);
    if (!startedOn) return;
    const cameraId = startedOn.id;
    const camera = state.cameras.find((c) => c.id === cameraId);
    if (!camera) return;
    const numbers = camera.presets.map((p) => p.number);
    const next = numbers.length === 0 ? 1 : Math.max(...numbers) + 1;
    const saved = await handleSaveSlot(next, newName || `Preset ${next}`);
    // A late add on the old camera must not clear a name typed for the new one.
    if (saved && isStillOn(useCameraStore.getState(), startedOn)) setNewName("");
  }, [activeCameraId, handleSaveSlot, newName]);

  const handleDelete = useCallback(
    async (e: React.MouseEvent, number: number) => {
      e.stopPropagation();
      e.preventDefault();
      const startedOn = selectionTokenFor(useCameraStore.getState(), activeCameraId);
      if (!startedOn) return;
      const cameraId = startedOn.id;
      setBusy(true);
      setError(null);
      try {
        await deletePreset(cameraId, number);
        // delete_preset emits only preset-deleted, so drop the slot locally.
        // Read the camera after the await so a CAMERA_UPDATED that landed
        // in-flight (name, speed, offset, is_active) is not overwritten.
        // upsertCamera itself preserves only status.
        const current = useCameraStore.getState().cameras.find((c) => c.id === cameraId);
        if (!current) return;
        upsertCamera({
          ...current,
          presets: current.presets.filter((p) => p.number !== number),
        });
      } catch (err) {
        if (!isStillOn(useCameraStore.getState(), startedOn)) return;
        setError(getErrorMessage(err));
      } finally {
        setBusy(false);
      }
    },
    [activeCameraId, deletePreset, upsertCamera, getErrorMessage],
  );

  /** Config only — never sends PTZ / transport commands. */
  const handleNewCenter = useCallback(
    async (e: React.MouseEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const startedOn = selectionTokenFor(useCameraStore.getState(), activeCameraId);
      if (!startedOn) return;
      const cameraId = startedOn.id;
      if (busy) return;
      setBusy(true);
      setError(null);
      try {
        const next = await setPresetOffsetFromCurrent(cameraId);
        patchPresetOffset(cameraId, parseOffset(next));
      } catch (err) {
        if (!isStillOn(useCameraStore.getState(), startedOn)) return;
        setError(getErrorMessage(err));
      } finally {
        setBusy(false);
      }
    },
    [activeCameraId, busy, setPresetOffsetFromCurrent, patchPresetOffset, getErrorMessage],
  );

  /** Config only — never sends PTZ / transport commands. */
  const handleClearOffset = useCallback(
    async (e: React.MouseEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const startedOn = selectionTokenFor(useCameraStore.getState(), activeCameraId);
      if (!startedOn) return;
      const cameraId = startedOn.id;
      if (busy) return;
      setBusy(true);
      setError(null);
      try {
        await clearPresetOffset(cameraId);
        patchPresetOffset(cameraId, [0, 0, 0]);
      } catch (err) {
        if (!isStillOn(useCameraStore.getState(), startedOn)) return;
        setError(getErrorMessage(err));
      } finally {
        setBusy(false);
      }
    },
    [activeCameraId, busy, clearPresetOffset, patchPresetOffset, getErrorMessage],
  );

  if (!activeCameraId) {
    return (
      <div className="text-xs text-content-secondary/70 p-1">
        Select a camera to manage presets.
      </div>
    );
  }

  const offsetActive = offset[0] !== 0 || offset[1] !== 0 || offset[2] !== 0;

  /*
   * CSS grid pins header + add form; only the middle row scrolls.
   * fillHeight: 100% of parent. Otherwise a capped middle row for floating panel.
   */
  return (
    <div
      className={`w-full min-w-0 min-h-0 ${compact ? "gap-0.5 p-0.5" : "gap-1 p-1.5"} ${fillHeight
          ? "h-full grid grid-rows-[auto_minmax(0,1fr)_auto]"
          : "flex flex-col"
        }`}
    >
      {/* Header */}
      <div className="shrink-0 flex flex-wrap items-center gap-1 min-w-0">
        <h3
          className={`font-semibold text-content-primary truncate min-w-0 ${compact ? "text-[11px]" : "text-sm"
            }`}
        >
          Presets
        </h3>

        <div className="flex flex-wrap items-center gap-1 min-w-0 flex-1">
          {canControl && (
            <>
              <span
                className="text-[9px] font-mono text-content-secondary/80 tabular-nums"
                title="Offset added on recall only (does not move the camera)"
              >
                Δ{offset[0].toFixed(2)}/{offset[1].toFixed(2)}/{offset[2].toFixed(2)}
              </span>
              <button
                type="button"
                disabled={busy}
                onClick={(e) => void handleNewCenter(e)}
                className="text-[9px] px-1.5 py-0.5 rounded border border-border bg-surface-secondary text-content-primary hover:border-accent disabled:opacity-40 shrink-0"
                title="Store current pose as recall offset only — does not move the camera"
              >
                New Center
              </button>
              <button
                type="button"
                disabled={busy || !offsetActive}
                onClick={(e) => void handleClearOffset(e)}
                className="text-[9px] px-1.5 py-0.5 rounded border border-border text-content-secondary hover:text-content-primary disabled:opacity-40 shrink-0"
                title="Clear recall offset — does not move the camera"
              >
                Reset
              </button>
            </>
          )}
        </div>

        <div className="flex rounded border border-border overflow-hidden text-[9px] shrink-0">
          <button
            type="button"
            className={`px-2 py-0.5 ${mode === "recall"
                ? "bg-accent text-white"
                : "bg-surface-secondary text-content-secondary"
              }`}
            onClick={() => setMode("recall")}
          >
            Go
          </button>
          <button
            type="button"
            className={`px-2 py-0.5 ${mode === "save"
                ? "bg-accent text-white"
                : "bg-surface-secondary text-content-secondary"
              }`}
            onClick={() => setMode("save")}
          >
            Save
          </button>
        </div>
      </div>

      {/* Scrollable list (middle grid row / flex-1) */}
      <div
        className={`min-h-0 overflow-y-auto overflow-x-hidden scrollbar-thin flex flex-col gap-px ${fillHeight ? "" : compact ? "max-h-28" : "max-h-40"
          }`}
      >
        {sorted.length === 0 && (
          <p className="text-[9px] text-content-secondary/60 text-center py-0.5">
            No presets
          </p>
        )}
        {sorted.map((p: CameraPreset) => (
          <button
            key={`${p.number}-${p.id}`}
            type="button"
            disabled={busy || (mode === "recall" && !canControl)}
            onClick={() => handleTileActivate(p)}
            className={`group flex items-center gap-1 w-full text-left rounded px-1 py-0.5 transition-colors
              disabled:opacity-50 disabled:cursor-not-allowed border
              ${mode === "save"
                ? "bg-surface-secondary border-accent hover:bg-surface-tertiary hover:border-border"
                : "bg-surface-secondary/50 border-transparent hover:bg-surface-tertiary hover:border-border"
              }`}
            title={
              mode === "recall"
                ? `Recall ${p.name || `Preset ${p.number}`}`
                : `Save current position to ${p.name || `Preset ${p.number}`}`
            }
          >
            <span className="text-[9px] font-mono text-content-secondary w-3.5 shrink-0 tabular-nums">
              {p.number}
            </span>
            <span className="text-[11px] leading-tight text-content-primary truncate flex-1 min-w-0">
              {p.name || `Preset ${p.number}`}
            </span>
            <span
              role="button"
              tabIndex={0}
              onClick={(e) => void handleDelete(e, p.number)}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  void handleDelete(e as unknown as React.MouseEvent, p.number);
                }
              }}
              className="text-[10px] leading-none px-0.5 text-content-secondary/40 hover:text-red-400 shrink-0"
              title="Delete preset"
            >
              ×
            </span>
          </button>
        ))}
      </div>

      {/* Pinned footer: add row (+ error) — never scrolls away */}
      <div className="shrink-0 flex flex-col gap-0.5 pt-0.5 mt-0.5 border-transparent border-border/60 min-h-[26px]">
        <div className="flex gap-0.5 items-center min-w-0">
          <input
            type="text"
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                void handleAdd();
              }
            }}
            placeholder="Preset Name"
            disabled={busy}
            aria-label="New preset name"
            className="flex-1 min-w-0 bg-surface-secondary border border-border rounded px-1.5 py-0.5 text-[10px] text-content-primary outline-none focus:border-accent placeholder:text-content-secondary/50 disabled:opacity-50"
          />
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleAdd()}
            className="text-[10px] px-2 py-0.5 rounded bg-surface-secondary border border-border text-content-primary hover:border-accent shrink-0 disabled:opacity-50"
            title="Add preset slot"
          >
            + Add
          </button>
        </div>
        {error && (
          <p className="text-[9px] text-red-400 truncate" title={error}>
            {error}
          </p>
        )}
      </div>
    </div>
  );
});
