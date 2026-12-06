import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { TitleBar } from "./components/layout/menu-bar";
import { AppShell } from "./components/layout/app-shell";
import { ToastContainer } from "./components/ui/toast-container";
import { useThemeSync } from "./styles/theme";
import { useControllerPoll } from "./hooks/use-controller-poll";
import { useCameraEvents } from "./hooks/use-camera-events";
import { useHotkeys } from "./hooks/use-hotkeys";
import { useUiStore } from "./stores/ui-store";
import { useCameraStore } from "./stores/camera-store";
import { useHotkeyStore } from "./stores/hotkey-store";

function App() {
  useThemeSync();
  useControllerPoll();
  useCameraEvents();
  useHotkeys();

  useEffect(() => {
    // Rehydrate after first paint so localStorage does not block shell render.
    void useUiStore.persist.rehydrate();
    document.getElementById("boot-splash")?.remove();

    // Load saved cameras immediately so the main Cameras grid can stream without
    // visiting Settings first.
    void useCameraStore.getState().fetchCameras();
    void useHotkeyStore.getState().loadBindings();

    // Tell Rust the WebView has painted — starts HID only after UI is interactive.
    const t0 = performance.now();
    invoke<number>("notify_frontend_ready")
      .then((startupMs) => {
        console.info(
          `[startup] frontend ready: process=${startupMs}ms react_paint=${Math.round(performance.now() - t0)}ms`,
        );
      })
      .catch((err) => console.warn("[startup] notify_frontend_ready failed", err));
  }, []);

  return (
    <div className="h-screen w-screen flex flex-col bg-surface-primary text-content-primary overflow-hidden">
      <TitleBar />
      <AppShell />
      <ToastContainer />
    </div>
  );
}

export default App;
