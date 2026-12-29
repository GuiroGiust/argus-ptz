import { create } from "zustand";
import { immer } from "zustand/middleware/immer";
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { getErrorMessage } from "../lib/error-message";
import type { HotkeyChord } from "../lib/hotkeys";
import { canonicalizeChord, defaultHotkeyBindings } from "../lib/hotkeys";
import { createLatestGuard } from "../lib/latest-request";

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

/** Stale get_hotkey_bindings replies/errors must not overwrite newer loads or mutations. */
const loadGuard = createLatestGuard();

/** A hung hotkey mutation rejects after this, so it releases its turn. */
export const HOTKEY_MUTATION_TIMEOUT_MS = 10_000;

/**
 * Mutation invoke with a timeout. Loads call tauriInvoke directly. A timeout
 * does not cancel the backend call, so when a timed-out call settles late,
 * reload the bindings to show what the backend actually saved.
 */
function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      reject(new Error(`${command} timed out after ${HOTKEY_MUTATION_TIMEOUT_MS} ms`));
    }, HOTKEY_MUTATION_TIMEOUT_MS);
    const settle = () => {
      clearTimeout(timer);
      if (timedOut) void useHotkeyStore.getState().loadBindings();
    };
    const call = args === undefined ? tauriInvoke<T>(command) : tauriInvoke<T>(command, args);
    call.then(
      (value) => {
        settle();
        resolve(value);
      },
      (error: unknown) => {
        settle();
        reject(error);
      },
    );
  });
}

/**
 * Mutations run one at a time so replies land in call order and the backend
 * never gets overlapping read-modify-write calls. Await a turn, then call the
 * returned release in `finally` so a failure does not block the next mutation.
 */
let mutationTail: Promise<void> = Promise.resolve();

async function takeMutationTurn(): Promise<() => void> {
  const previous = mutationTail;
  let release!: () => void;
  mutationTail = new Promise<void>((resolve) => {
    release = resolve;
  });
  await previous;
  return release;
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
      const token = loadGuard.begin();
      set((state) => {
        state.loading = true;
        state.error = null;
      });
      try {
        const bindings = await tauriInvoke<Record<string, HotkeyChord>>("get_hotkey_bindings");
        if (!loadGuard.isCurrent(token)) return;
        set((state) => {
          state.bindings = normalizeBindings(bindings);
          state.loaded = true;
          state.loading = false;
        });
      } catch (e) {
        if (!loadGuard.isCurrent(token)) return;
        set((state) => {
          state.bindings = defaultHotkeyBindings();
          state.loaded = true;
          state.loading = false;
          state.error = getErrorMessage(e);
        });
      }
    },

    setBinding: async (action, chord) => {
      const release = await takeMutationTurn();
      try {
        const result = await invoke<SetHotkeyResult>("set_hotkey_binding", {
          action,
          chord,
        });
        loadGuard.invalidate();
        set((state) => {
          state.bindings = normalizeBindings(result.bindings);
          state.recordingAction = null;
          state.loaded = true;
          state.loading = false;
        });
        return result.replaced_action ?? null;
      } finally {
        release();
      }
    },

    clearBinding: async (action) => {
      const release = await takeMutationTurn();
      try {
        const bindings = await invoke<Record<string, HotkeyChord>>("clear_hotkey_binding", {
          action,
        });
        loadGuard.invalidate();
        set((state) => {
          state.bindings = normalizeBindings(bindings);
          if (state.recordingAction === action) state.recordingAction = null;
          state.loaded = true;
          state.loading = false;
        });
      } finally {
        release();
      }
    },

    resetDefaults: async () => {
      const release = await takeMutationTurn();
      try {
        const bindings = await invoke<Record<string, HotkeyChord>>("reset_hotkey_defaults");
        loadGuard.invalidate();
        set((state) => {
          state.bindings = normalizeBindings(bindings);
          state.recordingAction = null;
          state.loaded = true;
          state.loading = false;
        });
      } finally {
        release();
      }
    },
  })),
);
