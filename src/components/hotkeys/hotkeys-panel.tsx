import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getErrorMessage } from "../../lib/error-message";
import { useHotkeyStore } from "../../stores/hotkey-store";
import {
  applyModifierKeyState,
  chordFromEventWithMods,
  findChordConflict,
  formatChord,
  isModifierCode,
  HOTKEY_CATEGORIES,
  type HotkeyChord,
} from "../../lib/hotkeys";

export function HotkeysPanel() {
  const bindings = useHotkeyStore((s) => s.bindings);
  const loading = useHotkeyStore((s) => s.loading);
  const recordingAction = useHotkeyStore((s) => s.recordingAction);
  const setRecordingAction = useHotkeyStore((s) => s.setRecordingAction);
  const setBinding = useHotkeyStore((s) => s.setBinding);
  const clearBinding = useHotkeyStore((s) => s.clearBinding);
  const resetDefaults = useHotkeyStore((s) => s.resetDefaults);

  const [filter, setFilter] = useState("");
  const [status, setStatus] = useState<string | null>(null);
  const [pendingConflict, setPendingConflict] = useState<{
    action: string;
    chord: HotkeyChord;
    other: string;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  // One chord or clear per record. `busy` updates on the next render, so a
  // second keydown in the same turn would still see the listener armed.
  const recordShotRef = useRef(false);

  const filterLower = filter.trim().toLowerCase();

  const categories = useMemo(() => {
    return HOTKEY_CATEGORIES.map((cat) => ({
      ...cat,
      actions: cat.actions.filter((a) => {
        if (!filterLower) return true;
        const chord = bindings[a];
        const label = formatChord(chord).toLowerCase();
        return a.toLowerCase().includes(filterLower) || label.includes(filterLower);
      }),
    })).filter((c) => c.actions.length > 0);
  }, [bindings, filterLower]);

  const applyChord = useCallback(
    async (action: string, chord: HotkeyChord, forceReplace: boolean) => {
      const other = findChordConflict(bindings, chord, action);
      if (other && !forceReplace) {
        setPendingConflict({ action, chord, other });
        setStatus(`Used by ${other}`);
        setRecordingAction(null);
        return;
      }
      setBusy(true);
      try {
        const replaced = await setBinding(action, chord);
        setPendingConflict(null);
        setStatus(
          replaced
            ? `${formatChord(chord)} → ${action} (was ${replaced})`
            : `${formatChord(chord)} → ${action}`,
        );
      } catch (e) {
        setStatus(getErrorMessage(e));
      } finally {
        setBusy(false);
        setRecordingAction(null);
      }
    },
    [bindings, setBinding, setRecordingAction],
  );

  // Capture keys while recording (physical modifier latch, same as runtime).
  useEffect(() => {
    if (!recordingAction) {
      recordShotRef.current = false;
      return;
    }

    const mods = { ctrl: false, alt: false, shift: false };

    function onKeyDown(e: KeyboardEvent) {
      e.preventDefault();
      e.stopPropagation();

      if (isModifierCode(e.code)) {
        applyModifierKeyState(mods, e.code, true);
        return;
      }

      // Ignore every key after the first chord or clear until it settles.
      if (recordShotRef.current) return;

      if (e.code === "Escape") {
        setRecordingAction(null);
        setStatus("Record cancelled");
        return;
      }

      // Held Backspace/Delete auto-repeats; a repeat is not another clear.
      if (e.repeat) return;

      if (e.code === "Backspace" || e.code === "Delete") {
        recordShotRef.current = true;
        const action = recordingAction!;
        setBusy(true);
        void clearBinding(action)
          .then(() => {
            setStatus(`Cleared binding for ${action}`);
            setRecordingAction(null);
          })
          .catch((err) => {
            setStatus(getErrorMessage(err));
            setRecordingAction(null);
          })
          .finally(() => setBusy(false));
        return;
      }

      const chord = chordFromEventWithMods(e, mods);
      if (!chord) return; // wait for non-modifier key

      recordShotRef.current = true;
      void applyChord(recordingAction!, chord, false);
    }

    function onKeyUp(e: KeyboardEvent) {
      if (isModifierCode(e.code)) {
        applyModifierKeyState(mods, e.code, false);
      }
    }

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
    };
  }, [recordingAction, applyChord, clearBinding, setRecordingAction]);

  const onReset = async () => {
    if (!window.confirm("Reset all hotkeys to defaults (arrow/PageUp PTZ)?")) return;
    setBusy(true);
    try {
      await resetDefaults();
      setStatus("Defaults restored");
      setPendingConflict(null);
    } catch (e) {
      setStatus(getErrorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex-1 min-h-0 min-w-0 w-full max-w-3xl mx-auto flex flex-col gap-3">
      <div className="shrink-0 flex items-center justify-between gap-3">
        <h1 className="text-lg font-semibold text-content-primary">Hotkeys</h1>
        <button
          type="button"
          disabled={busy}
          onClick={() => void onReset()}
          title="Restore default arrow / PageUp PTZ bindings"
          className="shrink-0 rounded-lg px-3 py-1.5 text-xs font-medium border border-border text-content-secondary hover:border-accent hover:text-accent transition-colors disabled:opacity-50"
        >
          Reset
        </button>
      </div>

      <div className="shrink-0 flex flex-wrap items-center gap-2">
        <input
          type="search"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder="Filter…"
          className="flex-1 min-w-[10rem] rounded-md border border-border bg-surface-secondary px-3 py-2 text-sm text-content-primary placeholder:text-content-secondary/50 focus:outline-none focus:border-accent"
        />
        {recordingAction && (
          <span
            className="text-xs text-accent-light animate-pulse px-1 truncate max-w-[14rem]"
            title="Esc cancel · Backspace clear"
          >
            Listening…
          </span>
        )}
      </div>

      {status && (
        <div className="shrink-0 flex flex-wrap items-center gap-2 rounded-md border border-border/60 bg-surface-secondary/80 px-3 py-1.5 text-xs text-content-secondary">
          <span className="flex-1 min-w-0 truncate" title={status}>
            {status}
          </span>
          {pendingConflict && (
            <button
              type="button"
              disabled={busy}
              className="shrink-0 rounded px-2 py-1 bg-accent text-white text-xs font-medium hover:brightness-110 disabled:opacity-50"
              onClick={() =>
                void applyChord(pendingConflict.action, pendingConflict.chord, true)
              }
            >
              Replace
            </button>
          )}
          <button
            type="button"
            className="shrink-0 text-content-secondary/70 hover:text-content-primary text-xs"
            onClick={() => {
              setStatus(null);
              setPendingConflict(null);
            }}
            title="Dismiss"
          >
            ×
          </button>
        </div>
      )}

      <div className="flex-1 min-h-0 overflow-y-auto scrollbar-thin rounded-lg border border-border bg-surface-secondary/40">
        {loading && (
          <p className="p-4 text-sm text-content-secondary">Loading…</p>
        )}
        {!loading && categories.length === 0 && (
          <p className="p-4 text-sm text-content-secondary">No matches</p>
        )}
        {categories.map((cat) => (
          <section key={cat.label} className="border-b border-border/50 last:border-b-0">
            <h2 className="sticky top-0 z-10 px-3 py-2 text-[11px] uppercase tracking-wide font-medium text-content-secondary/80 bg-surface-secondary/95 backdrop-blur-sm border-b border-border/40">
              {cat.label}
            </h2>
            <ul className="divide-y divide-border/30">
              {cat.actions.map((action) => {
                const chord = bindings[action];
                const isRec = recordingAction === action;
                return (
                  <li
                    key={action}
                    className={`flex items-center gap-2 px-3 py-2 ${
                      isRec ? "bg-accent/10" : "hover:bg-surface-primary/30"
                    }`}
                  >
                    <span className="flex-1 min-w-0 text-sm text-content-primary truncate" title={action}>
                      {action}
                    </span>
                    <span
                      className={`w-[6.5rem] shrink-0 text-center font-mono text-xs px-1.5 py-1 rounded border truncate ${
                        chord
                          ? "border-border bg-surface-primary/50 text-content-primary"
                          : "border-dashed border-border/50 text-content-secondary/50"
                      }`}
                      title={chord ? formatChord(chord) : undefined}
                    >
                      {chord ? formatChord(chord) : "—"}
                    </span>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => {
                        setPendingConflict(null);
                        setStatus(null);
                        setRecordingAction(isRec ? null : action);
                      }}
                      className={`shrink-0 rounded px-2 py-1 text-xs font-medium border transition-colors disabled:opacity-50 ${
                        isRec
                          ? "border-accent bg-accent text-white"
                          : "border-border text-content-secondary hover:border-accent hover:text-accent"
                      }`}
                    >
                      {isRec ? "…" : "Record"}
                    </button>
                    <button
                      type="button"
                      disabled={busy || !chord}
                      onClick={() => {
                        void clearBinding(action)
                          .then(() => setStatus(`Cleared ${action}`))
                          .catch((err) => setStatus(getErrorMessage(err)));
                      }}
                      className="shrink-0 rounded px-2 py-1 text-xs border border-border text-content-secondary hover:border-red-500/60 hover:text-red-400 disabled:opacity-30 transition-colors"
                      title="Clear binding"
                    >
                      ×
                    </button>
                  </li>
                );
              })}
            </ul>
          </section>
        ))}
      </div>
    </div>
  );
}
