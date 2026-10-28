import { create } from "zustand";
import { immer } from "zustand/middleware/immer";
import { invoke } from "@tauri-apps/api/core";

import type { DiscoveredDevice } from "../lib/constants";

// Belt-and-suspenders fallback timer: if the DISCOVERY_STOPPED event is missed,
// the frontend still clears scanning after timeoutMs + grace.
let stopTimer: ReturnType<typeof setTimeout> | null = null;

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
      set((state) => {
        state.scanning = true;
        state.error = null;
      });
      try {
        await invoke("start_discovery", { timeoutMs: timeoutMs ?? null });
        // Fallback timer: if DISCOVERY_STOPPED event is missed, clear scanning anyway
        if (timeoutMs && timeoutMs > 0) {
          stopTimer = setTimeout(() => {
            stopTimer = null;
            void useDiscoveryStore.getState().stopScan();
          }, timeoutMs + 1000);
        }
      } catch (err) {
        clearStopTimer();
        const message =
          err && typeof err === "object" && "message" in err
            ? (err as { message: string }).message
            : String(err);
        set((state) => {
          state.error = message;
          state.scanning = false;
        });
      }
    },

    stopScan: async () => {
      clearStopTimer();
      try {
        await invoke("stop_discovery");
        set((state) => {
          state.scanning = false;
        });
      } catch (err) {
        const message =
          err && typeof err === "object" && "message" in err
            ? (err as { message: string }).message
            : String(err);
        set((state) => {
          state.error = message;
        });
      }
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
    },
  })),
);
