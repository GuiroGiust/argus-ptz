import { useTauriEvent } from "./use-tauri-event";
import { useCameraStore } from "../stores/camera-store";
import type { CameraConnectionStatus, CameraSource } from "../lib/constants";
import { EVENTS } from "../lib/constants";

interface CameraStatusPayload {
  id: string;
  status: CameraConnectionStatus;
}

/**
 * Bridge Rust camera events into the Zustand camera store so UI status stays
 * in sync with connect/disconnect and controller-driven camera selection.
 */
export function useCameraEvents() {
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
    store.applyActiveCameraId(id);
    // Controller Select/Next: probe control for the new active camera.
    void store.connectCamera(id);
  });

  useTauriEvent<CameraSource>(EVENTS.CAMERA_ADDED, (source) => {
    if (!source?.id) return;
    useCameraStore.getState().upsertCamera(source);
  });

  useTauriEvent<CameraSource>(EVENTS.CAMERA_UPDATED, (source) => {
    if (!source?.id) return;
    useCameraStore.getState().upsertCamera(source);
  });

  useTauriEvent<string>(EVENTS.CAMERA_REMOVED, (id) => {
    if (!id) return;
    useCameraStore.getState().removeCameraLocal(id);
  });
}
