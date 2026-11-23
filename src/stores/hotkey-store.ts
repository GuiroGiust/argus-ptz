import { create } from "zustand";
import { immer } from "zustand/middleware/immer";
import { invoke } from "@tauri-apps/api/core";
import { getErrorMessage } from "../lib/error-message";
import type { HotkeyChord } from "../lib/hotkeys";
import { canonicalizeChord, defaultHotkeyBindings } from "../lib/hotkeys";

interface SetHotkeyResult {
  bindings: Record<string, HotkeyChord>;
  replaced_action: string | null;
}

/** Coerce bools / drop invalid chords so plain vs Shift+ siblings match reliably. */
function normalizeBindings(
  raw: Record<string, HotkeyChord> | null | undefined,
): Record<string, HotkeyChord> {
  const out: Record<string, HotkeyChord> = {};
  if (!raw) return out;
  for (const [action, chord] of Object.entries(raw)) {
    const c = canonicalizeChord(chord);
    if (c) out[action] = c;
  }
  return out;
}

interface HotkeyState {
  /** action → chord (only bound actions). */
  bindings: Record<string, HotkeyChord>;
  loaded: boolean;
  loading: boolean;
  error: string | null;
  /** Action currently capturing a key (null = not recording). */
  recordingAction: string | null;
  /** Live hold axes from keyboard (for joystick visual); null when idle. */
  holdAxes: { pan: number; tilt: number; zoom: number } | null;
}

interface HotkeyActions {
  loadBindings: () => Promise<void>;
  setBinding: (action: string, chord: HotkeyChord) => Promise<string | null>;
  clearBinding: (action: string) => Promise<void>;
  resetDefaults: () => Promise<void>;
  setRecordingAction: (action: string | null) => void;
  setHoldAxes: (axes: { pan: number; tilt: number; zoom: number } | null) => void;
}

type HotkeyStore = HotkeyState & HotkeyActions;

export const useHotkeyStore = create<HotkeyStore>()(
  immer((set) => ({
    bindings: defaultHotkeyBindings(),
    loaded: false,
    loading: false,
    error: null,
    recordingAction: null,
    holdAxes: null,

    setRecordingAction: (action) =>
      set((state) => {
        state.recordingAction = action;
      }),

    setHoldAxes: (axes) =>
      set((state) => {
        state.holdAxes = axes;
      }),

    loadBindings: async () => {
      set((state) => {
        state.loading = true;
        state.error = null;
      });
      try {
        const bindings = await invoke<Record<string, HotkeyChord>>("get_hotkey_bindings");
        set((state) => {
          state.bindings = normalizeBindings(bindings);
          state.loaded = true;
          state.loading = false;
        });
      } catch (e) {
        set((state) => {
          state.bindings = defaultHotkeyBindings();
          state.loaded = true;
          state.loading = false;
          state.error = getErrorMessage(e);
        });
      }
    },

    setBinding: async (action, chord) => {
      const result = await invoke<SetHotkeyResult>("set_hotkey_binding", {
        action,
        chord,
      });
      set((state) => {
        state.bindings = normalizeBindings(result.bindings);
        state.recordingAction = null;
      });
      return result.replaced_action ?? null;
    },

    clearBinding: async (action) => {
      const bindings = await invoke<Record<string, HotkeyChord>>("clear_hotkey_binding", {
        action,
      });
      set((state) => {
        state.bindings = normalizeBindings(bindings);
        if (state.recordingAction === action) state.recordingAction = null;
      });
    },

    resetDefaults: async () => {
      const bindings = await invoke<Record<string, HotkeyChord>>("reset_hotkey_defaults");
      set((state) => {
        state.bindings = normalizeBindings(bindings);
        state.recordingAction = null;
      });
    },
  })),
);
