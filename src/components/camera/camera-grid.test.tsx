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

  it("sets the active camera Live and the others Thumbnail in list", () => {
    setCameras(
      [camera("cam-a", "Streaming"), camera("cam-b", "Streaming"), camera("cam-c", "Connected")],
      "cam-a",
    );

    render(<CameraGrid mode="list" />);

    expect(captureModes()).toEqual([
      { cameraId: "cam-a", mode: "Live" },
      { cameraId: "cam-b", mode: "Thumbnail" },
      { cameraId: "cam-c", mode: "Thumbnail" },
    ]);
    expect(screen.queryByTestId("feed-cam-b")).toBeNull();
    expect(screen.queryByTestId("feed-cam-c")).toBeNull();
    expect(screen.getByTestId("feed-cam-a")).toBeTruthy();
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

describe("CameraGrid list layout", () => {
  function listCamera(
    id: string,
    status: CameraConnectionStatus,
    videoProtocol = "Uvc",
    controlProtocol: CameraSource["control"]["protocol"] = "ViscaUdp",
  ): CameraSource {
    const source = camera(id, status);
    source.source_name = id;
    source.video = { ...source.video, protocol: videoProtocol };
    source.control = { ...source.control, protocol: controlProtocol };
    return source;
  }

  it("renders one compact row per camera with no video thumbnail", () => {
    const cameras = [
      listCamera("cam-1", "Connected"),
      listCamera("cam-2", "Disconnected"),
      listCamera("cam-3", "Error"),
      listCamera("cam-4", "Streaming", "Ndi", "ObsbotOsc"),
      listCamera("cam-5", "Connecting", "Uvc", "None"),
      listCamera("cam-6", "Connected"),
      listCamera("cam-7", "Disconnected"),
      listCamera("cam-8", "Error"),
    ];
    setCameras(cameras, "cam-1");
    render(<CameraGrid mode="list" />);

    const list = screen.getByTestId("camera-list");
    const rows = cameras.map((cam) => screen.getByTestId(`camera-list-row-${cam.id}`));
    expect(rows).toHaveLength(8);
    for (const row of rows) {
      expect(list.contains(row)).toBe(true);
      expect(row.className).toContain("h-9");
      expect(row.tagName).toBe("BUTTON");
      expect(row.querySelector("video, canvas, img")).toBeNull();
    }
    expect(list.querySelector("video, canvas, img")).toBeNull();
    expect(list.querySelector("[data-testid^='feed-']")).toBeNull();
    expect(list.className).toContain("overflow-y-auto");

    expect(screen.getByTestId("camera-list-row-cam-1").getAttribute("data-status")).toBe("Connected");
    expect(screen.getByTestId("camera-list-row-cam-2").getAttribute("data-status")).toBe("Disconnected");
    expect(screen.getByTestId("camera-list-row-cam-3").getAttribute("data-status")).toBe("Error");
    expect(screen.getByTestId("camera-list-row-cam-1").querySelector("[title='OK']")).toBeTruthy();
    expect(screen.getByTestId("camera-list-row-cam-2").querySelector("[title='Off']")).toBeTruthy();
    expect(screen.getByTestId("camera-list-row-cam-3").querySelector("[title='Err']")).toBeTruthy();

    expect(screen.getByTestId("camera-list-row-cam-1").textContent).toContain("Uvc/ViscaUdp");
    expect(screen.getByTestId("camera-list-row-cam-4").textContent).toContain("Ndi/ObsbotOsc");
    expect(screen.getByTestId("camera-list-row-cam-5").textContent).toContain("Uvc");
    expect(screen.getByTestId("camera-list-row-cam-5").textContent).not.toContain("None");

    expect(screen.getAllByTestId(/^feed-/)).toHaveLength(1);
    expect(screen.getByTestId("feed-cam-1")).toBeTruthy();
  });

  it("selects that camera when a row is clicked", () => {
    setCameras(
      [listCamera("cam-a", "Connected"), listCamera("cam-b", "Disconnected")],
      "cam-a",
    );
    render(<CameraGrid mode="list" />);

    const active = screen.getByTestId("camera-list-row-cam-a");
    const next = screen.getByTestId("camera-list-row-cam-b");
    expect(active.getAttribute("aria-current")).toBe("true");
    expect(next.getAttribute("aria-current")).toBeNull();
    expect(next.tagName).toBe("BUTTON");

    act(() => {
      fireEvent.click(next);
    });

    expect(cameraBag.state.selectActiveCamera).toHaveBeenCalledWith("cam-b");
    expect(cameraBag.state.activeCameraId).toBe("cam-b");
    expect(screen.getByTestId("camera-list-row-cam-b").getAttribute("aria-current")).toBe("true");
    expect(screen.getByTestId("camera-list-row-cam-a").getAttribute("aria-current")).toBeNull();
    expect(screen.getByTestId("feed-cam-b")).toBeTruthy();
    expect(screen.queryByTestId("feed-cam-a")).toBeNull();
  });

  it("renders the Disconnected status dot as a hollow ring, not a faded fill", () => {
    setCameras([listCamera("cam-1", "Connected"), listCamera("cam-2", "Disconnected")], "cam-1");
    render(<CameraGrid mode="list" />);
    const off = screen.getByTestId("camera-list-row-cam-2").querySelector("[title='Off']");
    expect(off).toBeTruthy();
    const cls = off?.className.split(/\s+/) ?? [];
    for (const c of ["bg-transparent", "ring-1", "ring-inset", "ring-content-secondary"]) expect(cls).toContain(c);
    expect(cls.some((c) => c.startsWith("bg-content-secondary"))).toBe(false);
    const ok = screen.getByTestId("camera-list-row-cam-1").querySelector("[title='OK']")?.className.split(/\s+/) ?? [];
    expect(ok).toContain("bg-green-500");
    expect(ok).not.toContain("ring-1");
  });
});

describe("CameraGrid no active camera", () => {
  it("pip shows the empty hero and marks no tile active", () => {
    setCameras([camera("cam-a", "Streaming"), camera("cam-b", "Connected")], null);

    render(<CameraGrid mode="pip" />);

    expect(screen.getByText("Select a camera to control")).toBeTruthy();
    expect(screen.queryByText("Active camera")).toBeNull();
    expect(document.querySelector('[aria-current="true"]')).toBeNull();
    // Sidebar thumbnails still render; the hero does not pretend one is active.
    expect(screen.getByTestId("feed-cam-a")).toBeTruthy();
    expect(screen.getByTestId("feed-cam-b")).toBeTruthy();
  });

  it("list shows the empty hero and marks no row active", () => {
    setCameras([camera("cam-a", "Connected"), camera("cam-b", "Disconnected")], null);

    render(<CameraGrid mode="list" />);

    expect(screen.getByText("Select a camera to control")).toBeTruthy();
    expect(screen.getByTestId("camera-list-row-cam-a").getAttribute("aria-current")).toBeNull();
    expect(screen.getByTestId("camera-list-row-cam-b").getAttribute("aria-current")).toBeNull();
    expect(screen.queryByTestId(/^feed-/)).toBeNull();
  });
});
