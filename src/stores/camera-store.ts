import { create } from "zustand";
import { immer } from "zustand/middleware/immer";

import type { CameraConnectionStatus, CameraSource } from "../lib/constants";
import { useTauri } from "../hooks/use-tauri";

interface CameraState {
  cameras: CameraSource[];
  activeCameraId: string | null;
  /** Bumps whenever activeCameraId changes. */
  selectionEpoch: number;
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
  updateCamera: (source: CameraSource) => Promise<boolean>;
  removeCamera: (id: string) => Promise<boolean>;
  selectActiveCamera: (id: string) => Promise<void>;
  /** Rejects on IPC failure; the caller reports it (store.error is not touched). */
  clearActiveCamera: () => Promise<void>;
  /** Apply `camera-deselected` locally (idempotent). */
  applyActiveCameraCleared: () => void;
  connectCamera: (id: string) => Promise<void>;
  disconnectCamera: (id: string) => Promise<void>;
  updateCameraStatus: (id: string, status: CameraConnectionStatus) => void;
  /** Apply active id from backend event (controller Select/Next) without re-invoking select. */
  applyActiveCameraId: (id: string) => boolean;
  upsertCamera: (source: CameraSource) => void;
  applyCameraAdded: (source: CameraSource) => void;
  applyCameraUpdated: (source: CameraSource) => void;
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
/** Removed ids: a late CAMERA_UPDATED must not re-add them until the camera is added again. */
const removedCameraIds = new Set<string>();
let addInFlightCount = 0;
let fetchInFlightCount = 0;
/** Bumped per selectActiveCamera call; only the latest select may report its failure. */
let selectRequestSeq = 0;

/** Test-only: clear leaked in-flight/tombstone/event-tracker module state between tests. */
export function resetCameraStoreModuleStateForTests(): void {
  connectInFlight.clear();
  removedWhileAddInFlight.clear();
  removedCameraIds.clear();
  eventTrackers.clear();
  addInFlightCount = 0;
  fetchInFlightCount = 0;
  // Monotonic counters/tokens stay as-is so a stale promise from an earlier test can never match a reset value.
}

function plainCamera(source: CameraSource): CameraSource {
  return JSON.parse(JSON.stringify(source)) as CameraSource;
}

/** What camera events did while a `loadCamerasKeepingEvents` reply was in flight. */
interface EventsDuringLoad {
  active: { changed: boolean; id: string | null };
  removed: Set<string>;
  upserted: Set<string>;
  statuses: Map<string, CameraConnectionStatus>;
  /** true for a loadCamerasKeepingEvents tracker, false for a fetchCameras tracker. */
  keepingLoad: boolean;
}
const eventTrackers = new Set<EventsDuringLoad>();
let camerasLoadGeneration = 0;

function noteActiveDuringLoad(id: string | null) {
  for (const tracker of eventTrackers) tracker.active = { changed: true, id };
}

function noteRemovedDuringLoad(id: string) {
  for (const tracker of eventTrackers) {
    tracker.removed.add(id);
    if (tracker.active.changed && tracker.active.id === id) {
      tracker.active = { changed: true, id: null };
    }
  }
}

function noteUpsertedDuringLoad(id: string) {
  for (const tracker of eventTrackers) {
    tracker.removed.delete(id);
    tracker.upserted.add(id);
  }
}

function noteStatusDuringLoad(id: string, status: CameraConnectionStatus) {
  for (const tracker of eventTrackers) tracker.statuses.set(id, status);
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
  appendUntracked: boolean,
): CameraSource[] {
  const seen = new Map(current.map((camera) => [camera.id, camera]));
  const merged = snapshot
    .filter((camera) => !early.removed.has(camera.id))
    .map((camera) => {
      const chosen =
        early.upserted.has(camera.id) && seen.has(camera.id)
          ? (seen.get(camera.id) ?? camera)
          : camera;
      const status = early.statuses.get(chosen.id);
      return status === undefined ? chosen : { ...chosen, status };
    });
  const known = new Set(merged.map((camera) => camera.id));
  for (const camera of current) {
    if (known.has(camera.id)) continue;
    if (appendUntracked || (early.upserted.has(camera.id) && !early.removed.has(camera.id))) {
      const status = early.statuses.get(camera.id);
      merged.push(status === undefined ? camera : { ...camera, status });
    }
  }
  let activeId = early.active.changed
    ? early.active.id
    : (merged.find((camera) => camera.is_active)?.id ?? null);
  if (activeId !== null && !merged.some((camera) => camera.id === activeId)) activeId = null;
  return merged.map((camera) => ({ ...camera, is_active: camera.id === activeId }));
}

export const useCameraStore = create<CameraStore>()(
  immer((set, get) => ({
    cameras: [],
    activeCameraId: null,
    selectionEpoch: 0,
    loading: false,
    error: null,

    fetchCameras: async () => {
      set((state) => {
        state.loading = true;
        state.error = null;
      });
      fetchInFlightCount += 1;
      const tracker: EventsDuringLoad = {
        active: { changed: false, id: null },
        removed: new Set(),
        upserted: new Set(),
        statuses: new Map(),
        keepingLoad: false,
      };
      eventTrackers.add(tracker);
      try {
        const snapshot = (await api.getCameras()).map(plainCamera);
        // Close this fetch's window before merging: later events only touch state.
        eventTrackers.delete(tracker);
        const touched =
          tracker.active.changed ||
          tracker.removed.size > 0 ||
          tracker.upserted.size > 0 ||
          tracker.statuses.size > 0;
        let activeId: string | null;
        if (!touched) {
          activeId = snapshot.find((c) => c.is_active)?.id ?? null;
          set((state) => {
            state.cameras = snapshot;
            state.activeCameraId = activeId;
            if (fetchInFlightCount <= 1) {
              state.loading = false;
            }
          });
        } else {
          const merged = mergeSnapshot(get().cameras, snapshot, tracker, false);
          activeId = merged.find((c) => c.is_active)?.id ?? null;
          set((state) => {
            state.cameras = merged;
            state.activeCameraId = activeId;
            if (fetchInFlightCount <= 1) {
              state.loading = false;
            }
          });
        }
        // An import restores cameras through fetchCameras without camera-added events.
        // Use the committed state so ids removed during the fetch stay tombstoned.
        for (const camera of get().cameras) {
          removedCameraIds.delete(camera.id);
        }
        // Probe control for the ACTIVE camera after the merge, so an in-flight
        // select/deselect is respected. Also makes status honest after restart.
        if (activeId) {
          void get().connectCamera(activeId);
        }
      } catch (err) {
        set((state) => {
          state.error = api.getErrorMessage(err);
          if (fetchInFlightCount <= 1) {
            state.loading = false;
          }
        });
      } finally {
        eventTrackers.delete(tracker);
        fetchInFlightCount = Math.max(0, fetchInFlightCount - 1);
      }
    },

    loadCamerasKeepingEvents: async () => {
      const generation = ++camerasLoadGeneration;
      const early: EventsDuringLoad = {
        active: { changed: false, id: null },
        removed: new Set(),
        upserted: new Set(),
        statuses: new Map(),
        keepingLoad: true,
      };
      eventTrackers.add(early);
      try {
        const snapshot = (await api.getCameras()).map(plainCamera);
        if (generation !== camerasLoadGeneration) return;
        // Close the in-flight window before merging: later events only touch state.
        eventTrackers.delete(early);
        set((state) => {
          const merged = mergeSnapshot(state.cameras, snapshot, early, true);
          state.cameras = merged;
          state.activeCameraId = merged.find((c) => c.is_active)?.id ?? null;
        });
      } catch (err) {
        console.error("[camera-store] get_cameras failed", err);
      } finally {
        eventTrackers.delete(early);
      }
    },

    cancelCamerasLoad: () => {
      camerasLoadGeneration += 1;
      for (const tracker of eventTrackers) {
        if (tracker.keepingLoad) eventTrackers.delete(tracker);
      }
    },

    addCamera: async (source) => {
      const wasTombstoned = Boolean(source.id && removedCameraIds.has(source.id));
      if (source.id) {
        removedCameraIds.delete(source.id);
      }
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
          if (fetchInFlightCount === 0) {
            state.loading = false;
          }
        });
        if (get().cameras.some((c) => c.id === plain.id)) {
          removedCameraIds.delete(plain.id);
          noteUpsertedDuringLoad(plain.id);
        }
        return plain;
      } catch (err) {
        console.error("[camera-store] addCamera failed:", err);
        if (source.id && wasTombstoned && !get().cameras.some((c) => c.id === source.id)) {
          removedCameraIds.add(source.id);
        }
        set((state) => {
          state.error = api.getErrorMessage(err);
          if (fetchInFlightCount === 0) {
            state.loading = false;
          }
        });
        return null;
      } finally {
        addInFlightCount = Math.max(0, addInFlightCount - 1);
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
        if (get().cameras.some((c) => c.id === source.id)) {
          noteUpsertedDuringLoad(source.id);
        }
        return true;
      } catch (err) {
        set((state) => {
          state.error = api.getErrorMessage(err);
        });
        return false;
      }
    },

    removeCamera: async (id) => {
      set((state) => {
        state.error = null;
      });
      try {
        await api.removeCamera(id);
        get().removeCameraLocal(id);
        return true;
      } catch (err) {
        set((state) => {
          state.error = api.getErrorMessage(err);
        });
        return false;
      }
    },

    selectActiveCamera: async (id) => {
      const request = ++selectRequestSeq;
      set((state) => {
        state.error = null;
      });
      try {
        await api.selectActiveCamera(id);
        // A newer select was requested meanwhile: this success is stale.
        if (request !== selectRequestSeq) return;
        noteActiveDuringLoad(id);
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
        // Only the latest select reports; it shows even if the selection moved meanwhile.
        if (request !== selectRequestSeq) return;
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
            if (state.activeCameraId === id) {
              state.error = api.getErrorMessage(err);
            }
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
      const startedOn = selectionToken(get());
      try {
        await api.disconnectCamera(id);
        get().updateCameraStatus(id, "Disconnected");
      } catch (err) {
        set((state) => {
          if (isStillOn(state, startedOn)) state.error = api.getErrorMessage(err);
        });
      }
    },

    updateCameraStatus: (id, status) => {
      noteStatusDuringLoad(id, status);
      set((state) => {
        const camera = state.cameras.find((c) => c.id === id);
        if (camera) camera.status = status;
      });
    },

    applyActiveCameraId: (id) => {
      if (removedCameraIds.has(id) && !get().cameras.some((c) => c.id === id)) return false;
      noteActiveDuringLoad(id);
      set((state) => {
        if (state.activeCameraId !== id) {
          state.error = null;
        }
        state.cameras.forEach((c) => {
          c.is_active = c.id === id;
        });
        state.activeCameraId = id;
      });
      return true;
    },

    upsertCamera: (source) => {
      const plain = plainCamera(source);
      removedCameraIds.delete(plain.id);
      noteUpsertedDuringLoad(plain.id);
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

    applyCameraAdded: (source) => {
      if (removedCameraIds.has(source.id) && !get().cameras.some((c) => c.id === source.id)) return;
      get().upsertCamera(source);
    },

    applyCameraUpdated: (source) => {
      if (removedCameraIds.has(source.id) && !get().cameras.some((c) => c.id === source.id)) return;
      get().upsertCamera(source);
    },

    removeCameraLocal: (id) => {
      removedCameraIds.add(id);
      noteRemovedDuringLoad(id);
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

// One place bumps the epoch, so every activeCameraId writer is covered. Same-id writes (echo upserts) do not bump.
useCameraStore.subscribe((state, prev) => {
  if (state.activeCameraId !== prev.activeCameraId && state.selectionEpoch === prev.selectionEpoch) {
    useCameraStore.setState({ selectionEpoch: (state.selectionEpoch ?? 0) + 1 });
  }
});

/** The part of camera state a reply token reads. */
type CameraSelection = Pick<CameraState, "activeCameraId" | "selectionEpoch">;

/** Which camera selection an async action started on; see isStillOn. */
export interface SelectionToken {
  id: string | null;
  epoch: number;
}

export function selectionToken(state: CameraSelection): SelectionToken {
  return { id: state.activeCameraId, epoch: state.selectionEpoch };
}

/** A token for the camera a component rendered; null if the store has moved on or nothing is selected. */
export function selectionTokenFor(
  state: CameraSelection,
  renderedCameraId: string | null,
): (SelectionToken & { id: string }) | null {
  const id = state.activeCameraId;
  if (id === null || renderedCameraId === null || id !== renderedCameraId) return null;
  return { id, epoch: state.selectionEpoch };
}

/** True only if the same selection is current: A -> B -> A is a new selection. */
export function isStillOn(state: CameraSelection, token: SelectionToken): boolean {
  return state.activeCameraId === token.id && state.selectionEpoch === token.epoch;
}
