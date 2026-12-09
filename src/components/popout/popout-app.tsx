import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { CameraFeed } from "../camera/camera-feed";
import { ToastContainer } from "../ui/toast-container";
import { useTauriEvent } from "../../hooks/use-tauri-event";
import { COMMANDS, EVENTS, type CameraConnectionStatus, type CameraSource } from "../../lib/constants";
import { useThemeSync } from "../../styles/theme";
import { useUiStore } from "../../stores/ui-store";

interface CameraStatusPayload {
  id: string;
  status: CameraConnectionStatus;
}

/** Status is owned by camera-status-changed / video-error; a camera-updated echo keeps the one we have. */
function upsert(list: CameraSource[], source: CameraSource): CameraSource[] {
  const index = list.findIndex((camera) => camera.id === source.id);
  if (index === -1) return [...list, source];
  const next = list.slice();
  next[index] = { ...source, status: list[index].status };
  return next;
}

/**
 * Video-only window for the active camera. It does not start input, PTZ, or a
 * control probe: the main window owns those. Closing this window unmounts
 * CameraFeed, which releases only this viewer's lease.
 */
export function PopoutApp() {
  useThemeSync();
  const [cameras, setCameras] = useState<CameraSource[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [ready, setReady] = useState(false);

  useEffect(() => {
    document.getElementById("boot-splash")?.remove();
    // The store skips hydration; without this the pop-out ignores the saved theme.
    void useUiStore.persist.rehydrate();
    let cancelled = false;
    invoke<CameraSource[]>(COMMANDS.GET_CAMERAS)
      .then((list) => {
        if (cancelled) return;
        setCameras(list);
        setActiveId((current) => current ?? list.find((camera) => camera.is_active)?.id ?? null);
      })
      .catch((err: unknown) => {
        console.error("[popout] get_cameras failed", err);
      })
      .finally(() => {
        if (!cancelled) setReady(true);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useTauriEvent<CameraSource>(EVENTS.CAMERA_ADDED, (source) => {
    if (!source?.id) return;
    setCameras((list) => upsert(list, source));
    if (source.is_active) setActiveId(source.id);
  });

  useTauriEvent<CameraSource>(EVENTS.CAMERA_UPDATED, (source) => {
    if (!source?.id) return;
    setCameras((list) => upsert(list, source));
    if (source.is_active) setActiveId(source.id);
  });

  useTauriEvent<string>(EVENTS.CAMERA_REMOVED, (id) => {
    if (!id) return;
    setCameras((list) => list.filter((camera) => camera.id !== id));
    setActiveId((current) => (current === id ? null : current));
  });

  useTauriEvent<CameraStatusPayload>(EVENTS.CAMERA_STATUS_CHANGED, (payload) => {
    if (!payload?.id || !payload.status) return;
    setCameras((list) =>
      list.map((camera) =>
        camera.id === payload.id ? { ...camera, status: payload.status } : camera,
      ),
    );
  });

  useTauriEvent<{ camera_id: string; message: string }>(EVENTS.VIDEO_ERROR, (payload) => {
    if (!payload?.camera_id) return;
    setCameras((list) =>
      list.map((camera) =>
        camera.id === payload.camera_id ? { ...camera, status: "Error" } : camera,
      ),
    );
  });

  // Follow the active camera. Do not connectCamera: that probe belongs to the main window.
  useTauriEvent<string>(EVENTS.CAMERA_SELECTED, (id) => {
    if (!id) return;
    setActiveId(id);
  });

  const active = cameras.find((camera) => camera.id === activeId) ?? null;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-black text-content-primary">
      <div className="min-h-0 flex-1">
        {active ? (
          <CameraFeed
            key={active.id}
            cameraId={active.id}
            label={active.source_name}
            status={active.status}
            active
            onSelect={() => {}}
            lowResPreview={false}
            fillContainer
          />
        ) : ready ? (
          <div className="flex h-full items-center justify-center text-sm text-content-secondary">
            No active camera
          </div>
        ) : null}
      </div>
      <ToastContainer />
    </div>
  );
}
