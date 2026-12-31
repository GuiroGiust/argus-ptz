// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CameraSource } from "../../lib/constants";

const h = vi.hoisted(() => {
  type Handler = (event: { payload: unknown }) => void;
  const handlers = new Map<string, Set<Handler>>();
  const invoke = vi.fn(async (_cmd: string): Promise<unknown> => []);
  const listen = vi.fn(async (event: string, handler: Handler) => {
    const set = handlers.get(event) ?? new Set<Handler>();
    handlers.set(event, set);
    set.add(handler);
    return () => {
      set.delete(handler);
    };
  });
  return { handlers, invoke, listen };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: h.listen }));
vi.mock("../camera/camera-feed", () => ({
  CameraFeed: (props: { cameraId: string; status: string; lowResPreview?: boolean }) => (
    <div data-testid="camera-feed" data-low={String(props.lowResPreview)} data-status={props.status}>
      {props.cameraId}
    </div>
  ),
}));

import { PopoutApp } from "./popout-app";
import { useUiStore } from "../../stores/ui-store";
import { resetCameraStoreModuleStateForTests, useCameraStore } from "../../stores/camera-store";

function camera(id: string, active: boolean): CameraSource {
  return {
    id,
    source_name: id,
    video: { protocol: "Uvc", source_name: "", url: "" },
    control: {
      protocol: "None",
      ip_address: "",
      port: 0,
      serial_port: "",
      default_pan_tilt_speed: 1,
      default_zoom_speed: 1,
    },
    uvc: { device_index: 0, width: 1280, height: 720, frame_rate: 30 },
    presets: [],
    preset_offset: [0, 0, 0],
    status: "Streaming",
    is_active: active,
  };
}

async function emit(event: string, payload: unknown) {
  const set = h.handlers.get(event);
  await act(async () => {
    set?.forEach((handler) => handler({ payload }));
  });
}

const commands = () => h.invoke.mock.calls.map((call) => call[0]);

beforeEach(() => {
  resetCameraStoreModuleStateForTests();
  useCameraStore.setState({ cameras: [], activeCameraId: null });
  h.handlers.clear();
  h.invoke.mockReset();
  h.listen.mockClear();
  localStorage.clear();
  document.documentElement.dataset.theme = "";
  useUiStore.setState({ theme: "dark" });
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  document.documentElement.dataset.theme = "";
  useUiStore.setState({ theme: "dark" });
});

describe("PopoutApp", () => {
  it("renders the active camera feed and switches on camera-selected", async () => {
    h.invoke.mockResolvedValue([camera("cam-1", true), camera("cam-2", false)]);
    render(<PopoutApp />);

    expect((await screen.findByTestId("camera-feed")).textContent).toBe("cam-1");
    expect(screen.getByTestId("camera-feed").getAttribute("data-low")).toBe("false");

    await emit("camera-selected", "cam-2");

    expect(screen.getByTestId("camera-feed").textContent).toBe("cam-2");
    expect(commands().every((cmd) => cmd === "get_cameras")).toBe(true);
    expect(commands()).not.toContain("notify_frontend_ready");
    expect(commands()).not.toContain("connect_camera");
  });

  it("never calls notify_frontend_ready or connectCamera", async () => {
    h.invoke.mockResolvedValue([camera("cam-1", true)]);
    render(<PopoutApp />);
    expect(await screen.findByTestId("camera-feed")).toBeTruthy();

    await emit("camera-selected", "cam-1");
    await emit("camera-added", camera("cam-3", false));
    await emit("camera-status-changed", { id: "cam-1", status: "Streaming" });
    await emit("video-error", { camera_id: "cam-1", message: "lost" });

    expect(commands()).not.toContain("notify_frontend_ready");
    expect(commands()).not.toContain("connect_camera");
    expect(commands().filter((cmd) => cmd !== "get_cameras")).toEqual([]);
  });

  it("shows No active camera when none is active", async () => {
    h.invoke.mockResolvedValue([camera("cam-1", false)]);
    render(<PopoutApp />);
    expect(await screen.findByText("No active camera")).toBeTruthy();
    expect(screen.queryByTestId("camera-feed")).toBeNull();
  });

  it("does not activate a camera just because an inactive one is added", async () => {
    h.invoke.mockResolvedValue([]);
    render(<PopoutApp />);
    expect(await screen.findByText("No active camera")).toBeTruthy();

    await emit("camera-added", camera("cam-1", false));

    expect(screen.getByText("No active camera")).toBeTruthy();
    expect(screen.queryByTestId("camera-feed")).toBeNull();
  });

  it("clears to No active camera on the deselect event", async () => {
    h.invoke.mockResolvedValue([camera("cam-1", true)]);
    render(<PopoutApp />);
    expect(await screen.findByTestId("camera-feed")).toBeTruthy();

    await emit("camera-deselected", "cam-1");

    expect(screen.queryByTestId("camera-feed")).toBeNull();
    expect(screen.getByText("No active camera")).toBeTruthy();
  });

  it("ignores a stale get_cameras active id when a deselect arrived first", async () => {
    let resolveList: (list: CameraSource[]) => void = () => {};
    h.invoke.mockImplementation(
      () =>
        new Promise<CameraSource[]>((resolve) => {
          resolveList = resolve;
        }),
    );
    render(<PopoutApp />);

    await emit("camera-deselected", "cam-1");
    await act(async () => {
      resolveList([camera("cam-1", true)]);
    });

    expect(await screen.findByText("No active camera")).toBeTruthy();
    expect(screen.queryByTestId("camera-feed")).toBeNull();
  });

  it("applies a camera-selected event that arrives before the get_cameras reply", async () => {
    let resolveList: (list: CameraSource[]) => void = () => {};
    h.invoke.mockImplementation(
      () =>
        new Promise<CameraSource[]>((resolve) => {
          resolveList = resolve;
        }),
    );
    render(<PopoutApp />);

    await emit("camera-selected", "cam-2");
    await act(async () => {
      resolveList([camera("cam-1", true), camera("cam-2", false)]);
    });

    expect((await screen.findByTestId("camera-feed")).textContent).toBe("cam-2");
  });

  function holdFirstLoad() {
    let resolveList: (list: CameraSource[]) => void = () => {};
    h.invoke.mockImplementation(
      () =>
        new Promise<CameraSource[]>((resolve) => {
          resolveList = resolve;
        }),
    );
    return (list: CameraSource[]) => act(async () => resolveList(list));
  }

  it("applies an active camera-updated that arrives before a stale get_cameras reply", async () => {
    const resolve = holdFirstLoad();
    render(<PopoutApp />);

    await emit("camera-updated", camera("cam-2", true));
    await resolve([camera("cam-1", true), camera("cam-2", false)]);

    expect((await screen.findByTestId("camera-feed")).textContent).toBe("cam-2");
  });

  it("applies an active camera-added that arrives before the get_cameras reply", async () => {
    const resolve = holdFirstLoad();
    render(<PopoutApp />);

    await emit("camera-added", camera("cam-3", true));
    await resolve([camera("cam-1", true)]);

    expect((await screen.findByTestId("camera-feed")).textContent).toBe("cam-3");
  });

  it("drops a camera removed while the first load was in flight", async () => {
    const resolve = holdFirstLoad();
    render(<PopoutApp />);

    await emit("camera-removed", "cam-1");
    await resolve([camera("cam-1", true)]);

    expect(await screen.findByText("No active camera")).toBeTruthy();
    expect(screen.queryByTestId("camera-feed")).toBeNull();
  });

  it("keeps a camera added while the first load was in flight even if the reply predates it", async () => {
    const resolve = holdFirstLoad();
    render(<PopoutApp />);

    await emit("camera-added", camera("cam-2", false));
    await resolve([camera("cam-1", false)]);
    await emit("camera-selected", "cam-2");

    expect((await screen.findByTestId("camera-feed")).textContent).toBe("cam-2");
  });

  it("does not warn about state updates after unmount when the reply lands late", async () => {
    const resolve = holdFirstLoad();
    const errors = vi.spyOn(console, "error").mockImplementation(() => {});
    const { unmount } = render(<PopoutApp />);
    await emit("camera-selected", "cam-1");
    unmount();
    await resolve([camera("cam-1", true)]);
    await emit("camera-deselected", "cam-1");

    expect(errors).not.toHaveBeenCalled();
    errors.mockRestore();
  });

  it("keeps the live status when camera-updated echoes a stale one", async () => {
    h.invoke.mockResolvedValue([camera("cam-1", true)]);
    render(<PopoutApp />);
    expect(await screen.findByTestId("camera-feed")).toBeTruthy();

    await emit("camera-status-changed", { id: "cam-1", status: "Error" });
    await emit("camera-updated", { ...camera("cam-1", true), status: "Disconnected" });

    expect(screen.getByTestId("camera-feed").getAttribute("data-status")).toBe("Error");
  });

  it("updates theme live on persist key and null key storage events", async () => {
    localStorage.setItem(
      "argus-ui-store",
      JSON.stringify({ state: { theme: "dark" }, version: 1 }),
    );
    h.invoke.mockResolvedValue([camera("cam-1", true)]);
    render(<PopoutApp />);
    expect(await screen.findByTestId("camera-feed")).toBeTruthy();
    await waitFor(() => {
      expect(document.documentElement.dataset.theme).toBe("dark");
    });

    localStorage.setItem(
      "argus-ui-store",
      JSON.stringify({ state: { theme: "light" }, version: 1 }),
    );
    await act(async () => {
      window.dispatchEvent(new StorageEvent("storage", { key: "argus-ui-store" }));
    });
    await waitFor(() => {
      expect(document.documentElement.dataset.theme).toBe("light");
    });

    localStorage.setItem(
      "argus-ui-store",
      JSON.stringify({ state: { theme: "dark" }, version: 1 }),
    );
    await act(async () => {
      window.dispatchEvent(new StorageEvent("storage", { key: null }));
    });
    await waitFor(() => {
      expect(document.documentElement.dataset.theme).toBe("dark");
    });
  });

  it("ignores unrelated storage key", async () => {
    localStorage.setItem(
      "argus-ui-store",
      JSON.stringify({ state: { theme: "dark" }, version: 1 }),
    );
    h.invoke.mockResolvedValue([camera("cam-1", true)]);
    const rehydrate = vi.spyOn(useUiStore.persist, "rehydrate");
    render(<PopoutApp />);
    expect(await screen.findByTestId("camera-feed")).toBeTruthy();
    await waitFor(() => {
      expect(document.documentElement.dataset.theme).toBe("dark");
    });
    rehydrate.mockClear();

    localStorage.setItem(
      "argus-ui-store",
      JSON.stringify({ state: { theme: "light" }, version: 1 }),
    );
    await act(async () => {
      window.dispatchEvent(new StorageEvent("storage", { key: "some-other-key" }));
    });

    expect(rehydrate).not.toHaveBeenCalled();
    expect(document.documentElement.dataset.theme).toBe("dark");
    rehydrate.mockRestore();
  });

  it("does not rehydrate on storage after unmount", async () => {
    localStorage.setItem(
      "argus-ui-store",
      JSON.stringify({ state: { theme: "dark" }, version: 1 }),
    );
    h.invoke.mockResolvedValue([camera("cam-1", true)]);
    const rehydrate = vi.spyOn(useUiStore.persist, "rehydrate");
    const { unmount } = render(<PopoutApp />);
    expect(await screen.findByTestId("camera-feed")).toBeTruthy();
    rehydrate.mockClear();
    unmount();

    localStorage.setItem(
      "argus-ui-store",
      JSON.stringify({ state: { theme: "light" }, version: 1 }),
    );
    await act(async () => {
      window.dispatchEvent(new StorageEvent("storage", { key: "argus-ui-store" }));
    });

    expect(rehydrate).not.toHaveBeenCalled();
    rehydrate.mockRestore();
  });

  it("falls back to No active camera when the active camera is removed", async () => {
    h.invoke.mockResolvedValue([camera("cam-1", true)]);
    render(<PopoutApp />);
    expect(await screen.findByTestId("camera-feed")).toBeTruthy();

    await emit("camera-removed", "cam-1");

    expect(screen.queryByTestId("camera-feed")).toBeNull();
    expect(screen.getByText("No active camera")).toBeTruthy();
  });

  it("hydrates the saved ui store and stops listening on unmount", async () => {
    const rehydrate = vi.spyOn(useUiStore.persist, "rehydrate");
    h.invoke.mockResolvedValue([camera("cam-1", true)]);
    const { unmount } = render(<PopoutApp />);
    expect(await screen.findByTestId("camera-feed")).toBeTruthy();
    expect(rehydrate).toHaveBeenCalledTimes(1);
    expect([...h.handlers.values()].some((set) => set.size > 0)).toBe(true);

    unmount();

    expect([...h.handlers.values()].every((set) => set.size === 0)).toBe(true);
    rehydrate.mockRestore();
  });
});
