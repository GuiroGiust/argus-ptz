// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import type { CameraConnectionStatus, CameraSource } from "../../lib/constants";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>) => undefined),
  listen: vi.fn(async () => () => {}),
}));

const cameraBag = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  const notify = () => {
    listeners.forEach((listener) => listener());
  };
  const state = {
    cameras: [] as CameraSource[],
    loading: false,
    activeCameraId: null as string | null,
    selectActiveCamera: vi.fn(async (id: string) => {
      state.activeCameraId = id;
      notify();
    }),
    fetchCameras: vi.fn(async () => {}),
  };
  return {
    state,
    notify,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));

vi.mock("./camera-feed", () => ({
  CameraFeed: ({
    cameraId,
    onSelect,
  }: {
    cameraId: string;
    onSelect?: (id: string) => void;
  }) => (
    <button type="button" data-testid={`feed-${cameraId}`} onClick={() => onSelect?.(cameraId)}>
      {cameraId}
    </button>
  ),
}));

vi.mock("../../stores/camera-store", async () => {
  const { useSyncExternalStore } = await import("react");
  return {
    useCameraStore: (sel: (state: typeof cameraBag.state) => unknown) =>
      useSyncExternalStore(
        cameraBag.subscribe,
        () => sel(cameraBag.state),
        () => sel(cameraBag.state),
      ),
  };
});

import { CameraGrid } from "./camera-grid";

function camera(id: string, status: CameraConnectionStatus): CameraSource {
  return {
    id,
    source_name: id,
    video: { protocol: "Uvc", source_name: id, url: "" },
    control: {
      protocol: "ViscaUdp",
      ip_address: "127.0.0.1",
      port: 52381,
      serial_port: "",
      default_pan_tilt_speed: 10,
      default_zoom_speed: 5,
    },
    uvc: { device_index: 0, width: 1920, height: 1080, frame_rate: 30 },
    presets: [],
    preset_offset: [0, 0, 0],
    status,
    is_active: false,
  };
}

function captureModes(): Array<{ cameraId: string; mode: string }> {
  return tauri.invoke.mock.calls
    .filter(([cmd]) => cmd === "set_camera_capture_mode")
    .map(([, args]) => args as { cameraId: string; mode: string });
}

function setCameras(cameras: CameraSource[], activeCameraId: string | null) {
  cameraBag.state.cameras = cameras;
  cameraBag.state.activeCameraId = activeCameraId;
  cameraBag.notify();
}

beforeEach(() => {
  tauri.invoke.mockClear();
  tauri.listen.mockClear();
  cameraBag.state.loading = false;
  cameraBag.state.selectActiveCamera.mockClear();
  cameraBag.state.fetchCameras.mockClear();
  setCameras([], null);
});

afterEach(() => {
  cleanup();
});

describe("CameraGrid capture modes", () => {
  it("sets the active camera Live and the others Thumbnail in pip", () => {
    setCameras(
      [camera("cam-a", "Streaming"), camera("cam-b", "Streaming"), camera("cam-c", "Connected")],
      "cam-a",
    );

    render(<CameraGrid mode="pip" />);

    expect(captureModes()).toEqual([
      { cameraId: "cam-a", mode: "Live" },
      { cameraId: "cam-b", mode: "Thumbnail" },
      { cameraId: "cam-c", mode: "Thumbnail" },
    ]);
    expect(tauri.invoke).toHaveBeenCalledTimes(3);
    expect(tauri.listen).not.toHaveBeenCalled();
  });

  it("demotes the previous active camera to Thumbnail when the active camera changes", () => {
    setCameras([camera("cam-a", "Streaming"), camera("cam-b", "Streaming")], "cam-a");
    render(<CameraGrid mode="pip" />);
    tauri.invoke.mockClear();

    act(() => {
      fireEvent.click(screen.getByTestId("feed-cam-b"));
    });

    expect(captureModes()).toEqual([
      { cameraId: "cam-b", mode: "Live" },
      { cameraId: "cam-a", mode: "Thumbnail" },
    ]);
    expect(tauri.listen).not.toHaveBeenCalled();
  });

  it("re-sends a camera's mode when that camera becomes Streaming", () => {
    setCameras([camera("cam-a", "Streaming"), camera("cam-b", "Connected")], "cam-a");
    render(<CameraGrid mode="pip" />);
    tauri.invoke.mockClear();

    act(() => {
      setCameras(
        [camera("cam-a", "Streaming"), camera("cam-b", "Streaming")],
        "cam-a",
      );
    });

    expect(captureModes()).toEqual([
      { cameraId: "cam-a", mode: "Live" },
      { cameraId: "cam-b", mode: "Thumbnail" },
    ]);
    expect(tauri.listen).not.toHaveBeenCalled();
  });

  it("does not invoke when a status change stays non-Streaming", () => {
    setCameras([camera("cam-a", "Streaming"), camera("cam-b", "Connected")], "cam-a");
    render(<CameraGrid mode="pip" />);
    tauri.invoke.mockClear();

    act(() => {
      setCameras([camera("cam-a", "Streaming"), camera("cam-b", "Error")], "cam-a");
    });

    expect(tauri.invoke).not.toHaveBeenCalled();
    expect(captureModes()).toEqual([]);
    expect(tauri.listen).not.toHaveBeenCalled();
  });

  it("sets every camera Live in grid", () => {
    setCameras(
      [camera("cam-a", "Streaming"), camera("cam-b", "Connected"), camera("cam-c", "Disconnected")],
      "cam-a",
    );

    render(<CameraGrid mode="grid" />);

    expect(captureModes()).toEqual([
      { cameraId: "cam-a", mode: "Live" },
      { cameraId: "cam-b", mode: "Live" },
      { cameraId: "cam-c", mode: "Live" },
    ]);
    expect(tauri.invoke).toHaveBeenCalledTimes(3);
    expect(tauri.listen).not.toHaveBeenCalled();
  });
});
