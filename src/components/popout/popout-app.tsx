import { useEffect, useState } from "react";
import { CameraFeed } from "../camera/camera-feed";
import { ToastContainer } from "../ui/toast-container";
import { useCameraEvents } from "../../hooks/use-camera-events";
import { useCameraStore } from "../../stores/camera-store";
import { useThemeSync } from "../../styles/theme";
import { useUiStore } from "../../stores/ui-store";

/**
 * Video-only window for the active camera. It does not start input, PTZ, or a
 * control probe: the main window owns those. Closing this window unmounts
 * CameraFeed, which releases only this viewer's lease.
 *
 * The camera list lives in the shared camera store and `useCameraEvents` applies
 * the camera events, the same as the main window (each window has its own JS
 * runtime, so this window runs its own copy of both).
 */
export function PopoutApp() {
  useThemeSync();
  useCameraEvents({ probeControl: false });
  const cameras = useCameraStore((state) => state.cameras);
  const [ready, setReady] = useState(false);

  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key === null || e.key === useUiStore.persist.getOptions().name) {
        void useUiStore.persist.rehydrate();
      }
    };
    window.addEventListener("storage", onStorage);
    return () => {
      window.removeEventListener("storage", onStorage);
    };
  }, []);

  useEffect(() => {
    document.getElementById("boot-splash")?.remove();
    // The store skips hydration; without this the pop-out ignores the saved theme.
    void useUiStore.persist.rehydrate();
    let cancelled = false;
    void useCameraStore
      .getState()
      .loadCamerasKeepingEvents()
      .finally(() => {
        if (!cancelled) setReady(true);
      });
    return () => {
      cancelled = true;
      useCameraStore.getState().cancelCamerasLoad();
    };
  }, []);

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
