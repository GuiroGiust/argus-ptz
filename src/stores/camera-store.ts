import { create } from "zustand";
import { immer } from "zustand/middleware/immer";

import type { CameraConnectionStatus, CameraSource } from "../lib/constants";
import { useTauri } from "../hooks/use-tauri";

interface CameraState {
  cameras: CameraSource[];
  activeCameraId: string | null;
  loading: boolean;
  error: string | null;
}

interface CameraActions {
  fetchCameras: () => Promise<void>;
  /**
   * First load for a view that must not probe control (the pop-out). Unlike
   * `fetchCameras`, camera events that land while get_cameras is in flight win
   * over the (possibly stale) reply. Never rejects.
   */
  loadCamerasKeepingEvents: () => Promise<void>;
  /** Drop the reply of an in-flight `loadCamerasKeepingEvents` (its caller unmounted). */
  cancelCamerasLoad: () => void;
  addCamera: (source: CameraSource) => Promise<CameraSource | null>;
  updateCamera: (source: CameraSource) => Promise<void>;
  removeCamera: (id: string) => Promise<void>;
  selectActiveCamera: (id: string) => Promise<void>;
  /** Rejects on IPC failure; the caller reports it (store.error is not touched). */
  clearActiveCamera: () => Promise<void>;
  /** Apply `camera-deselected` locally (idempotent). */
  applyActiveCameraCleared: () => void;
  connectCamera: (id: string) => Promise<void>;
  disconnectCamera: (id: string) => Promise<void>;
  updateCameraStatus: (id: string, status: CameraConnectionStatus) => void;
  setActiveCameraId: (id: string | null) => void;
  /** Apply active id from backend event (controller Select/Next) without re-invoking select. */
  applyActiveCameraId: (id: string) => void;
  upsertCamera: (source: CameraSource) => void;
  removeCameraLocal: (id: string) => void;
  /** Local-only offset patch (after set/clear offset commands — no full update_camera). */
  patchPresetOffset: (id: string, offset: [number, number, number]) => void;
  clearError: () => void;
}

type CameraStore = CameraState & CameraActions;

const api = useTauri();

/** One in-flight `connect_camera` per id. A second caller awaits it instead of invoking again. */
const connectInFlight = new Map<string, Promise<void>>();

/** Ids dropped while an add_camera invoke is in flight; the reply must not push them back. */
const removedWhileAddInFlight = new Set<string>();
let addInFlightCount = 0;

function plainCamera(source: CameraSource): CameraSource {
  return JSON.parse(JSON.stringify(source)) as CameraSource;
}

/** What camera events did while a `loadCamerasKeepingEvents` reply was in flight. */
interface EventsDuringLoad {
  active: { changed: boolean; id: string | null };
  removed: Set<string>;
}
let eventsDuringLoad: EventsDuringLoad | null = null;
let camerasLoadGeneration = 0;

function noteActiveDuringLoad(id: string | null) {
  if (eventsDuringLoad) eventsDuringLoad.active = { changed: true, id };
}

/**
 * Overlay the events seen during the load on the (possibly stale) snapshot:
 * cameras the events know about win, removed ones are dropped, and an
 * active-changing event decides the active camera over the snapshot's flag.
 */
function mergeSnapshot(
  current: CameraSource[],
  snapshot: CameraSource[],
  early: EventsDuringLoad,
): CameraSource[] {
  const seen = new Map(current.map((camera) => [camera.id, camera]));
  const merged = snapshot
    .filter((camera) => !early.removed.has(camera.id))
    .map((camera) => seen.get(camera.id) ?? camera);
  const known = new Set(merged.map((camera) => camera.id));
  for (const camera of current) if (!known.has(camera.id)) merged.push(camera);
  const activeId = early.active.changed
    ? early.active.id
    : (merged.find((camera) => camera.is_active)?.id ?? null);
  return merged.map((camera) => ({ ...camera, is_active: camera.id === activeId }));
}

export const useCameraStore = create<CameraStore>()(
  immer((set, get) => ({
    cameras: [],
    activeCameraId: null,
    loading: false,
    error: null,

    fetchCameras: async () => {
      set((state) => {
        state.loading = true;
        state.error = null;
      });
      try {
        const cameras = (await api.getCameras()).map(plainCamera);
        const activeId = cameras.find((c) => c.is_active)?.id ?? null;
        set((state) => {
          state.cameras = cameras;
          state.activeCameraId = activeId;
          state.loading = false;
        });
        // Probe control for restored active camera so status is honest after restart.
        if (activeId) {
          void get().connectCamera(activeId);
        }
      } catch (err) {
        set((state) => {
          state.error = api.getErrorMessage(err);
          state.loading = false;
        });
      }
    },

    loadCamerasKeepingEvents: async () => {
      const generation = ++camerasLoadGeneration;
      const early: EventsDuringLoad = { active: { changed: false, id: null }, removed: new Set() };
      eventsDuringLoad = early;
      try {
        const snapshot = (await api.getCameras()).map(plainCamera);
        if (generation !== camerasLoadGeneration) return;
        // Close the in-flight window before merging: later events only touch state.
        eventsDuringLoad = null;
        set((state) => {
          const merged = mergeSnapshot(state.cameras, snapshot, early);
          state.cameras = merged;
          state.activeCameraId = merged.find((c) => c.is_active)?.id ?? null;
        });
      } catch (err) {
        if (generation === camerasLoadGeneration) eventsDuringLoad = null;
        console.error("[camera-store] get_cameras failed", err);
      }
    },

    cancelCamerasLoad: () => {
      camerasLoadGeneration += 1;
      eventsDuringLoad = null;
    },

    addCamera: async (source) => {
      set((state) => {
        state.loading = true;
        state.error = null;
      });
      addInFlightCount += 1;
      try {
        const created = await api.addCamera(source);
        const plain = plainCamera(created);
        set((state) => {
          // camera-added can upsert this id before the reply. Same merge as upsertCamera.
          // After await, merge against fresh state and only touch this id + loading.
          const idx = state.cameras.findIndex((c) => c.id === plain.id);
          if (idx === -1) {
            if (!removedWhileAddInFlight.has(plain.id)) {
              state.cameras.push(plain);
            }
          } else {
            const merged = plainCamera(plain);
            merged.status = state.cameras[idx].status;
            state.cameras[idx] = merged;
          }
          state.loading = false;
        });
        return plain;
      } catch (err) {
        console.error("[camera-store] addCamera failed:", err);
        set((state) => {
          state.error = api.getErrorMessage(err);
          state.loading = false;
        });
        return null;
      } finally {
        addInFlightCount -= 1;
        if (addInFlightCount === 0) {
          removedWhileAddInFlight.clear();
        }
      }
    },

    updateCamera: async (source) => {
      set((state) => {
        state.error = null;
      });
      // Dialog snapshot is stale for live fields. Send the store's copies so
      // update_camera's CAMERA_UPDATED echo is not a disconnected/inactive rewind.
      const existing = get().cameras.find((c) => c.id === source.id);
      const payload = plainCamera(source);
      if (existing) {
        payload.status = existing.status;
        payload.is_active = existing.is_active;
        payload.presets = plainCamera(existing).presets;
        payload.preset_offset = [...existing.preset_offset];
      }
      try {
        await api.updateCamera(payload);
        set((state) => {
          const current = state.cameras.find((c) => c.id === source.id);
          if (!current) return;
          const edited = plainCamera(source);
          current.source_name = edited.source_name;
          current.video = edited.video;
          current.control = edited.control;
          current.uvc = edited.uvc;
        });
      } catch (err) {
        set((state) => {
          state.error = api.getErrorMessage(err);
        });
      }
    },

    removeCamera: async (id) => {
      set((state) => {
        state.error = null;
      });
      try {
        await api.removeCamera(id);
        get().removeCameraLocal(id);
      } catch (err) {
        set((state) => {
          state.error = api.getErrorMessage(err);
        });
      }
    },

    selectActiveCamera: async (id) => {
      set((state) => {
        state.error = null;
      });
      try {
        await api.selectActiveCamera(id);
        set((state) => {
          state.cameras.forEach((c) => {
            c.is_active = c.id === id;
          });
          state.activeCameraId = id;
        });
        // Control probe: `useCameraEvents` also reacts to `camera-selected`.
        // Call here as well so status updates even if the event listener is late.
        void get().connectCamera(id);
      } catch (err) {
        set((state) => {
          state.error = api.getErrorMessage(err);
        });
      }
    },

    clearActiveCamera: async () => {
      await api.clearActiveCamera();
      get().applyActiveCameraCleared();
    },

    applyActiveCameraCleared: () => {
      noteActiveDuringLoad(null);
      set((state) => {
        state.cameras.forEach((c) => {
          c.is_active = false;
        });
        state.activeCameraId = null;
      });
    },

    connectCamera: (id) => {
      const inflight = connectInFlight.get(id);
      if (inflight) return inflight;

      let settle!: () => void;
      const tracked = new Promise<void>((resolve) => {
        settle = resolve;
      });
      connectInFlight.set(id, tracked);

      void (async () => {
        // Avoid flapping to Connecting when already up — backend skips the probe
        // for Connected/Streaming and used to leave FE stuck on Connecting
        // (common when re-selecting the active camera or double-calling connect).
        const prev = get().cameras.find((c) => c.id === id)?.status;
        const alreadyOk = prev === "Connected" || prev === "Streaming";
        if (!alreadyOk) {
          get().updateCameraStatus(id, "Connecting");
        }
        try {
          await api.connectCamera(id);
          // If still Connecting after success, status event was missed or backend
          // short-circuited — restore previous OK status or assume Connected.
          const cur = get().cameras.find((c) => c.id === id)?.status;
          if (cur === "Connecting") {
            if (alreadyOk && prev) {
              get().updateCameraStatus(id, prev);
            } else {
              get().updateCameraStatus(id, "Connected");
            }
          }
        } catch (err) {
          set((state) => {
            state.error = api.getErrorMessage(err);
          });
          // Backend already set Error + emitted; keep local Error if event was missed.
          if (get().cameras.find((c) => c.id === id)?.status === "Connecting") {
            get().updateCameraStatus(id, "Error");
          }
        } finally {
          if (connectInFlight.get(id) === tracked) {
            connectInFlight.delete(id);
          }
          settle();
        }
      })();

      return tracked;
    },

    disconnectCamera: async (id) => {
      try {
        await api.disconnectCamera(id);
        get().updateCameraStatus(id, "Disconnected");
      } catch (err) {
        set((state) => {
          state.error = api.getErrorMessage(err);
        });
      }
    },

    updateCameraStatus: (id, status) => {
      set((state) => {
        const camera = state.cameras.find((c) => c.id === id);
        if (camera) camera.status = status;
      });
    },

    setActiveCameraId: (id) => {
      set((state) => {
        state.activeCameraId = id;
      });
    },

    applyActiveCameraId: (id) => {
      noteActiveDuringLoad(id);
      set((state) => {
        state.cameras.forEach((c) => {
          c.is_active = c.id === id;
        });
        state.activeCameraId = id;
      });
    },

    upsertCamera: (source) => {
      const plain = plainCamera(source);
      if (eventsDuringLoad) eventsDuringLoad.removed.delete(plain.id);
      // An echo that says active decides the active camera (only one may be active).
      if (plain.is_active) get().applyActiveCameraId(plain.id);
      set((state) => {
        const idx = state.cameras.findIndex((c) => c.id === plain.id);
        if (idx === -1) {
          state.cameras.push(plain);
        } else {
          // updateCameraStatus is the status writer; a camera-updated upsert merges config and keeps the store status.
          plain.status = state.cameras[idx].status;
          state.cameras[idx] = plain;
        }
      });
    },

    removeCameraLocal: (id) => {
      if (eventsDuringLoad) {
        eventsDuringLoad.removed.add(id);
        if (eventsDuringLoad.active.id === id) noteActiveDuringLoad(null);
      }
      if (addInFlightCount > 0) {
        removedWhileAddInFlight.add(id);
      }
      set((state) => {
        state.cameras = state.cameras.filter((c) => c.id !== id);
        if (state.activeCameraId === id) {
          state.activeCameraId = null;
        }
      });
    },

    patchPresetOffset: (id, offset) => {
      set((state) => {
        const cam = state.cameras.find((c) => c.id === id);
        if (cam) {
          cam.preset_offset = offset;
        }
      });
    },

    clearError: () => {
      set((state) => {
        state.error = null;
      });
    },
  })),
);
