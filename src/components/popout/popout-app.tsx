import { useEffect, useRef, useState } from "react";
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

/** Backend `is_active` is the single source of truth; only one camera may be active. */
function withActive(list: CameraSource[], activeId: string | null): CameraSource[] {
  return list.map((camera) => ({ ...camera, is_active: camera.id === activeId }));
}

/** What happened to the camera list while the first get_cameras reply was still in flight. */
interface EarlyEvents {
  active: { changed: boolean; id: string | null };
  removed: Set<string>;
}

/**
 * Overlay the events seen during the first load on the (possibly stale) snapshot:
 * cameras the events know about win, removed ones are dropped, and an
 * active-changing event decides the active camera over the snapshot's flag.
 */
function mergeSnapshot(
  current: CameraSource[],
  snapshot: CameraSource[],
  early: EarlyEvents,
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
  return withActive(merged, activeId);
}

/**
 * Video-only window for the active camera. It does not start input, PTZ, or a
 * control probe: the main window owns those. Closing this window unmounts
 * CameraFeed, which releases only this viewer's lease.
 */
export function PopoutApp() {
  useThemeSync();
  const [cameras, setCameras] = useState<CameraSource[]>([]);
  const [ready, setReady] = useState(false);
  const early = useRef<EarlyEvents>({ active: { changed: false, id: null }, removed: new Set() });
  const readyRef = useRef(false);

  useEffect(() => {
    document.getElementById("boot-splash")?.remove();
    // The store skips hydration; without this the pop-out ignores the saved theme.
    void useUiStore.persist.rehydrate();
    let cancelled = false;
    invoke<CameraSource[]>(COMMANDS.GET_CAMERAS)
      .then((list) => {
        if (cancelled) return;
        // Close the in-flight window first: events handled after this point only
        // touch state, and the merge reads `early` once when React runs it.
        readyRef.current = true;
        setCameras((current) => mergeSnapshot(current, list, early.current));
      })
      .catch((err: unknown) => {
        if (!cancelled) readyRef.current = true;
        console.error("[popout] get_cameras failed", err);
      })
      .finally(() => {
        if (!cancelled) setReady(true);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  function noteActive(id: string | null) {
    if (!readyRef.current) early.current.active = { changed: true, id };
  }

  function applyActive(id: string | null) {
    noteActive(id);
    setCameras((list) => withActive(list, id));
  }

  function applySource(source: CameraSource) {
    if (!readyRef.current) early.current.removed.delete(source.id);
    if (source.is_active) noteActive(source.id);
    setCameras((list) => {
      const next = upsert(list, source);
      return source.is_active ? withActive(next, source.id) : next;
    });
  }

  useTauriEvent<CameraSource>(EVENTS.CAMERA_ADDED, (source) => {
    if (source?.id) applySource(source);
  });

  useTauriEvent<CameraSource>(EVENTS.CAMERA_UPDATED, (source) => {
    if (source?.id) applySource(source);
  });

  useTauriEvent<string>(EVENTS.CAMERA_REMOVED, (id) => {
    if (!id) return;
    if (!readyRef.current) {
      early.current.removed.add(id);
      if (early.current.active.id === id) early.current.active = { changed: true, id: null };
    }
    setCameras((list) => list.filter((camera) => camera.id !== id));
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
    applyActive(id);
  });

  useTauriEvent<string>(EVENTS.CAMERA_DESELECTED, () => {
    applyActive(null);
  });

  const active = cameras.find((camera) => camera.is_active) ?? null;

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
