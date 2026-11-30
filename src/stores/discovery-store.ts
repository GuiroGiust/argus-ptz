import { create } from "zustand";
import { immer } from "zustand/middleware/immer";
import { invoke } from "@tauri-apps/api/core";

import type { DiscoveredDevice } from "../lib/constants";
import { getErrorMessage } from "../lib/error-message";

// Belt-and-suspenders fallback timer: if the DISCOVERY_STOPPED event is missed,
// the frontend still clears scanning after timeoutMs + grace.
let stopTimer: ReturnType<typeof setTimeout> | null = null;
// Set only by the fallback timer so a late "not running" rejection is not shown.
let fallbackStop = false;
// Bumped by each start and by cleanup-during-scan. An in-flight start whose
// epoch no longer matches must not arm the fallback timer after unmount.
let scanEpoch = 0;

const DISCOVERY_NOT_RUNNING = "Discovery is not running";

function clearStopTimer() {
  if (stopTimer !== null) {
    clearTimeout(stopTimer);
    stopTimer = null;
  }
}

interface DiscoveryState {
  devices: DiscoveredDevice[];
  scanning: boolean;
  error: string | null;
}

interface DiscoveryActions {
  startScan: (timeoutMs?: number) => Promise<void>;
  stopScan: () => Promise<void>;
  addDevice: (device: DiscoveredDevice) => void;
  removeDevice: (id: string) => void;
  setScanning: (scanning: boolean) => void;
  clearError: () => void;
  cleanup: () => void;
}

type DiscoveryStore = DiscoveryState & DiscoveryActions;

export const useDiscoveryStore = create<DiscoveryStore>()(
  immer((set) => ({
    devices: [],
    scanning: false,
    error: null,

    startScan: async (timeoutMs?: number) => {
      clearStopTimer();
      const epoch = ++scanEpoch;
      set((state) => {
        state.scanning = true;
        state.error = null;
      });
      try {
        await invoke("start_discovery", { timeoutMs: timeoutMs ?? null });
        // Cleanup or a newer start won. Do not arm a timer for a scan the
        // panel already left, and stop if this start landed after that stop.
        if (epoch !== scanEpoch) {
          if (!useDiscoveryStore.getState().scanning) {
            fallbackStop = true;
            await useDiscoveryStore.getState().stopScan();
          }
          return;
        }
        // Fallback timer: if DISCOVERY_STOPPED event is missed, clear scanning anyway
        if (timeoutMs && timeoutMs > 0) {
          stopTimer = setTimeout(() => {
            stopTimer = null;
            fallbackStop = true;
            void useDiscoveryStore.getState().stopScan();
          }, timeoutMs + 1000);
        }
      } catch (err) {
        if (epoch !== scanEpoch) return;
        clearStopTimer();
        set((state) => {
          state.error = getErrorMessage(err);
          state.scanning = false;
        });
      }
    },

    stopScan: async () => {
      const fromFallback = fallbackStop;
      fallbackStop = false;
      clearStopTimer();
      let nextError: string | undefined;
      try {
        await invoke("stop_discovery");
      } catch (err) {
        const message = getErrorMessage(err);
        // The scan thread already exited; the fallback stop is expected to fail.
        if (!(fromFallback && message === DISCOVERY_NOT_RUNNING)) {
          nextError = message;
        }
      }
      set((state) => {
        state.scanning = false;
        if (nextError !== undefined) {
          state.error = nextError;
        }
      });
    },

    addDevice: (device) =>
      set((state) => {
        const exists = state.devices.some((d) => d.id === device.id);
        if (!exists) {
          state.devices.push(device);
        }
      }),

    removeDevice: (id) =>
      set((state) => {
        state.devices = state.devices.filter((d) => d.id !== id);
      }),

    setScanning: (scanning) => {
      if (!scanning) clearStopTimer();
      set((state) => {
        state.scanning = scanning;
      });
    },

    clearError: () =>
      set((state) => {
        state.error = null;
      }),

    cleanup: () => {
      clearStopTimer();
      fallbackStop = false;
      if (!useDiscoveryStore.getState().scanning) return;
      scanEpoch += 1;
      set((state) => {
        state.scanning = false;
      });
      // DISCOVERY_STOPPED has no listener after unmount. Stop here, and
      // ignore "Discovery is not running" when the scan already exited.
      void invoke("stop_discovery").catch((err) => {
        const message = getErrorMessage(err);
        if (message === DISCOVERY_NOT_RUNNING) return;
        set((state) => {
          state.error = message;
        });
      });
    },
  })),
);
