import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getErrorMessage } from "../lib/error-message";
import { useHotkeyStore } from "../stores/hotkey-store";
import { useToastStore } from "../stores/toast-store";
import { useUiStore } from "../stores/ui-store";
import {
  applyModifierKeyState,
  chordFromEventWithMods,
  HOLD_AXIS_MAP,
  isAppAction,
  isHoldAction,
  isModifierCode,
  isTextEntryTarget,
  matchActionForChord,
  type AppAction,
  type HoldAction,
} from "../lib/hotkeys";

function runAppAction(action: AppAction): void {
  const ui = useUiStore.getState();
  switch (action) {
    case "Layout Next":
      ui.toggleLayoutMode();
      return;
    case "Layout Grid":
      ui.setLayoutMode("grid");
      return;
    case "Layout Pip":
      ui.setLayoutMode("pip");
      return;
    case "Layout List":
      ui.setLayoutMode("list");
      return;
    case "Go to Cameras":
      ui.setActiveNav("cameras");
      return;
    case "Go to Settings":
      ui.setActiveNav("settings");
      return;
    case "Go to Controller":
      ui.setActiveNav("controller");
      return;
    case "Go to Hotkeys":
      ui.setActiveNav("hotkeys");
      return;
    case "Go to Advanced":
      ui.setActiveNav("advanced");
      return;
    default: {
      const exhaustive: never = action;
      return exhaustive;
    }
  }
}

const HOLD_THROTTLE_MS = 50;

/**
 * App-level hotkey runtime (EPIC-008).
 * Discrete actions → `dispatch_button_action`; continuous PTZ → `set_manual_ptz_axes`.
 *
 * Hold release is keyed by **physical `KeyboardEvent.code`** (the key that started
 * the hold), never by re-looking up bindings on keyup. Re-lookup broke when the
 * same key existed under multiple chords (e.g. `ArrowUp` vs `Shift+ArrowUp`) or
 * when keyup ordering made the wrong action fail the `.has()` check — axes then
 * stayed active until window blur.
 */
export function useHotkeys() {
  const bindings = useHotkeyStore((s) => s.bindings);
  const recordingAction = useHotkeyStore((s) => s.recordingAction);
  const setHoldAxes = useHotkeyStore((s) => s.setHoldAxes);

  const bindingsRef = useRef(bindings);
  const recordingRef = useRef(recordingAction);
  /** Physical modifier latch — source of truth for chord modifiers. */
  const modsRef = useRef({ ctrl: false, alt: false, shift: false });
  /**
   * code → hold action that was started by that physical key.
   * Release only via this map on keyup (do not re-resolve from bindings).
   */
  const heldByCodeRef = useRef(new Map<string, HoldAction>());

  bindingsRef.current = bindings;
  recordingRef.current = recordingAction;

  useEffect(() => {
    let intervalId: ReturnType<typeof setInterval> | null = null;
    /** Bumped on every clear, so a set reply can tell its hold already ended. */
    let holdGen = 0;

    function sendClear() {
      holdGen += 1;
      void invoke("clear_manual_ptz_axes").catch(() => {});
    }

    function activeHoldActions(): HoldAction[] {
      return [...new Set(heldByCodeRef.current.values())];
    }

    function computeAxes() {
      let pan = 0;
      let tilt = 0;
      let zoom = 0;
      for (const action of activeHoldActions()) {
        const m = HOLD_AXIS_MAP[action];
        if (m.pan) pan += m.pan;
        if (m.tilt) tilt += m.tilt;
        if (m.zoom) zoom += m.zoom;
      }
      return {
        pan: Math.max(-1, Math.min(1, pan)),
        tilt: Math.max(-1, Math.min(1, tilt)),
        zoom: Math.max(-1, Math.min(1, zoom)),
      };
    }

    function pushAxes() {
      const axes = computeAxes();
      const active = axes.pan !== 0 || axes.tilt !== 0 || axes.zoom !== 0;
      if (active) {
        setHoldAxes(axes);
        const gen = holdGen;
        void invoke("set_manual_ptz_axes", {
          pan: axes.pan,
          tilt: axes.tilt,
          zoom: axes.zoom,
        }).then(
          () => {
            // The set may have reached the backend after the release's clear:
            // clear again so the camera does not keep moving.
            if (gen !== holdGen && heldByCodeRef.current.size === 0) {
              void invoke("clear_manual_ptz_axes").catch(() => {});
            }
          },
          () => {},
        );
      } else {
        setHoldAxes(null);
        sendClear();
        stopInterval();
      }
    }

    function startInterval() {
      if (intervalId !== null) return;
      pushAxes();
      intervalId = setInterval(pushAxes, HOLD_THROTTLE_MS);
    }

    function stopInterval() {
      if (intervalId !== null) {
        clearInterval(intervalId);
        intervalId = null;
      }
    }

    function releaseAllHolds() {
      if (heldByCodeRef.current.size === 0 && intervalId === null) return;
      heldByCodeRef.current.clear();
      stopInterval();
      setHoldAxes(null);
      sendClear();
    }

    /** Release the hold started by this physical key (if any). */
    function releaseCode(code: string) {
      if (!heldByCodeRef.current.has(code)) return false;
      heldByCodeRef.current.delete(code);
      if (heldByCodeRef.current.size === 0) {
        stopInterval();
        setHoldAxes(null);
        sendClear();
      } else {
        pushAxes();
      }
      return true;
    }

    function clearMods() {
      modsRef.current.ctrl = false;
      modsRef.current.alt = false;
      modsRef.current.shift = false;
    }

    function handleKeyDown(e: KeyboardEvent) {
      // Track modifiers even while recording / focused in inputs.
      if (isModifierCode(e.code)) {
        applyModifierKeyState(modsRef.current, e.code, true);
        return;
      }

      // Auto-repeat: keep hold alive; do not re-dispatch discrete actions.
      if (e.repeat) {
        if (heldByCodeRef.current.has(e.code)) {
          e.preventDefault();
        }
        return;
      }

      if (recordingRef.current) return;
      if (isTextEntryTarget(e.target)) return;

      const chord = chordFromEventWithMods(e, modsRef.current);
      if (!chord) return;

      const action = matchActionForChord(bindingsRef.current, chord);
      if (!action) return;

      e.preventDefault();

      if (isHoldAction(action)) {
        heldByCodeRef.current.set(e.code, action);
        startInterval();
        return;
      }

      // App actions run in the frontend; they never reach Rust, so ptz_input_armed does not gate them.
      if (isAppAction(action)) {
        runAppAction(action);
        return;
      }

      // Discrete failures must be visible. Hold invokes stay silent — they repeat every 50ms.
      void invoke("dispatch_button_action", { action }).catch((err: unknown) => {
        useToastStore.getState().push(getErrorMessage(err), "error");
      });
    }

    function handleKeyUp(e: KeyboardEvent) {
      if (isModifierCode(e.code)) {
        applyModifierKeyState(modsRef.current, e.code, false);
        // Releasing Shift/Ctrl/Alt must not leave a modifier-only chord "armed";
        // holds stay until their own key is released (tracked by code).
        return;
      }

      // Always release by physical code — even if recording started mid-hold.
      if (releaseCode(e.code)) {
        e.preventDefault();
      }
    }

    function handleBlur() {
      clearMods();
      releaseAllHolds();
    }

    function handleVisibility() {
      if (document.visibilityState === "hidden") {
        clearMods();
        releaseAllHolds();
      }
    }

    // Capture phase so we see keyup even if a focused control preventDefaults
    // during bubble (joystick SVG arrow keys, etc.).
    const opts: AddEventListenerOptions = { capture: true };
    window.addEventListener("keydown", handleKeyDown, opts);
    window.addEventListener("keyup", handleKeyUp, opts);
    window.addEventListener("blur", handleBlur);
    document.addEventListener("visibilitychange", handleVisibility);

    return () => {
      window.removeEventListener("keydown", handleKeyDown, opts);
      window.removeEventListener("keyup", handleKeyUp, opts);
      window.removeEventListener("blur", handleBlur);
      document.removeEventListener("visibilitychange", handleVisibility);
      clearMods();
      releaseAllHolds();
    };
  }, [setHoldAxes]);
}
