import { useTauriEvent } from "./use-tauri-event";
import { useCameraStore } from "../stores/camera-store";
import { useToastStore } from "../stores/toast-store";
import type { CameraConnectionStatus, CameraSource } from "../lib/constants";
import { EVENTS } from "../lib/constants";

export const CAMERA_PERSIST_FAILED_TOAST =
  "Couldn't save camera settings to disk: ";
export const CAMERA_PERSIST_FAILED_TAIL =
  ". Your changes are kept and Argus will retry.";
export const CAMERA_PERSIST_RECOVERED_TOAST = "Argus saved camera settings to disk.";

function persistFailedToast(message: string | undefined): string {
  const detail = message?.trim() ? message.trim() : "unknown error";
  return `${CAMERA_PERSIST_FAILED_TOAST}${detail}${CAMERA_PERSIST_FAILED_TAIL}`;
}

interface CameraStatusPayload {
  id: string;
  status: CameraConnectionStatus;
}

/**
 * Bridge Rust camera events into the Zustand camera store so UI status stays
 * in sync with connect/disconnect and controller-driven camera selection.
 */
export function useCameraEvents({ probeControl = true }: { probeControl?: boolean } = {}) {
  useTauriEvent<CameraStatusPayload>(EVENTS.CAMERA_STATUS_CHANGED, (payload) => {
    if (!payload?.id || !payload.status) return;
    useCameraStore.getState().updateCameraStatus(payload.id, payload.status);
  });

  // Fatal capture path (US-004-4.4) — keep store red even if CameraGrid unmounted.
  useTauriEvent<{ camera_id: string; message: string }>(EVENTS.VIDEO_ERROR, (payload) => {
    if (!payload?.camera_id) return;
    console.error(`[VideoError] ${payload.camera_id}: ${payload.message ?? ""}`);
    useCameraStore.getState().updateCameraStatus(payload.camera_id, "Error");
  });

  useTauriEvent<string>(EVENTS.CAMERA_SELECTED, (id) => {
    if (!id) return;
    const store = useCameraStore.getState();
    const applied = store.applyActiveCameraId(id);
    // Controller Select/Next: probe control for the new active camera.
    // The pop-out passes probeControl: false; the main window owns the probe.
    if (probeControl && applied) void store.connectCamera(id);
  });

  useTauriEvent<string>(EVENTS.CAMERA_DESELECTED, () => {
    useCameraStore.getState().applyActiveCameraCleared();
  });

  useTauriEvent<CameraSource>(EVENTS.CAMERA_ADDED, (source) => {
    if (!source?.id) return;
    useCameraStore.getState().applyCameraAdded(source);
  });

  useTauriEvent<CameraSource>(EVENTS.CAMERA_UPDATED, (source) => {
    if (!source?.id) return;
    useCameraStore.getState().applyCameraUpdated(source);
  });

  useTauriEvent<string>(EVENTS.CAMERA_REMOVED, (id) => {
    if (!id) return;
    useCameraStore.getState().removeCameraLocal(id);
  });

  // Spec §8.4: the backend kept the edit. Tell the user the disk write failed.
  useTauriEvent<{ message?: string }>(EVENTS.CAMERA_PERSIST_FAILED, (payload) => {
    useToastStore.getState().push(persistFailedToast(payload?.message), "error");
  });

  useTauriEvent<unknown>(EVENTS.CAMERA_PERSIST_RECOVERED, () => {
    useToastStore.getState().push(CAMERA_PERSIST_RECOVERED_TOAST, "info");
  });
}
