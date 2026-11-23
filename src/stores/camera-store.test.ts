// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));

import type { CameraSource } from "../lib/constants";
import { useCameraStore } from "./camera-store";

const dto = { code: "Internal", message: "camera unavailable", detail: null };

/** `fetch` / `select` start `connectCamera` without awaiting it. One turn finishes that probe. */
async function settleSpawnedConnect(): Promise<void> {
  await Promise.resolve();
}

function camera(partial: Partial<CameraSource> & Pick<CameraSource, "id">): CameraSource {
  return {
    id: partial.id,
    source_name: partial.source_name ?? partial.id,
    video: partial.video ?? { protocol: "None", source_name: "", url: "" },
    control: partial.control ?? {
      protocol: "ViscaUdp",
      ip_address: "127.0.0.1",
      port: 52381,
      serial_port: "",
      default_pan_tilt_speed: 10,
      default_zoom_speed: 5,
    },
    uvc: partial.uvc ?? { device_index: 0, width: 1280, height: 720, frame_rate: 30 },
    presets: partial.presets ?? [],
    preset_offset: partial.preset_offset ?? [0, 0, 0],
    status: partial.status ?? "Disconnected",
    is_active: partial.is_active ?? false,
  };
}

beforeEach(() => {
  h.invoke.mockReset();
  vi.spyOn(console, "error").mockImplementation(() => {});
  useCameraStore.setState({
    cameras: [],
    activeCameraId: null,
    loading: false,
    error: null,
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("camera store", () => {
  it("fetchCameras stores the list and connects the active camera", async () => {
    const active = camera({ id: "cam-1", is_active: true, status: "Disconnected" });
    const idle = camera({ id: "cam-2" });
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_cameras") return [active, idle];
      if (cmd === "connect_camera") return undefined;
      throw new Error(`unexpected invoke ${cmd}`);
    });

    await useCameraStore.getState().fetchCameras();
    await settleSpawnedConnect();

    expect(h.invoke.mock.calls.map((call) => call[0])).toEqual(["get_cameras", "connect_camera"]);
    expect(h.invoke).toHaveBeenCalledWith("get_cameras");
    expect(h.invoke).toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
    const state = useCameraStore.getState();
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
    expect(state.activeCameraId).toBe("cam-1");
    expect(state.cameras.map((item) => ({ id: item.id, status: item.status, is_active: item.is_active }))).toEqual([
      { id: "cam-1", status: "Connected", is_active: true },
      { id: "cam-2", status: "Disconnected", is_active: false },
    ]);
  });

  it("fetchCameras rejection stores the dto message", async () => {
    h.invoke.mockRejectedValue(dto);

    await useCameraStore.getState().fetchCameras();

    expect(h.invoke).toHaveBeenCalledWith("get_cameras");
    const state = useCameraStore.getState();
    expect(state.error).toBe(dto.message);
    expect(state.error).not.toBe("[object Object]");
    expect(state.loading).toBe(false);
    expect(state.cameras).toEqual([]);
  });

  it("addCamera invokes add_camera and appends the created camera", async () => {
    const draft = camera({ id: "draft", source_name: "Draft" });
    const created = camera({ id: "cam-9", source_name: "Studio" });
    h.invoke.mockResolvedValue(created);

    const result = await useCameraStore.getState().addCamera(draft);

    expect(h.invoke).toHaveBeenCalledWith("add_camera", { source: draft });
    expect(result).toEqual(created);
    const state = useCameraStore.getState();
    expect(state.cameras).toEqual([created]);
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("addCamera rejection stores the dto message and returns null", async () => {
    const draft = camera({ id: "draft" });
    h.invoke.mockRejectedValue(dto);

    const result = await useCameraStore.getState().addCamera(draft);

    expect(h.invoke).toHaveBeenCalledWith("add_camera", { source: draft });
    expect(result).toBeNull();
    const state = useCameraStore.getState();
    expect(state.error).toBe(dto.message);
    expect(state.error).not.toBe("[object Object]");
    expect(state.loading).toBe(false);
    expect(state.cameras).toEqual([]);
  });

  it("updateCamera writes the source into the matching slot", async () => {
    const next = camera({ id: "cam-1", source_name: "Renamed" });
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", source_name: "Old" })] });
    h.invoke.mockResolvedValue(undefined);

    await useCameraStore.getState().updateCamera(next);

    expect(h.invoke).toHaveBeenCalledWith("update_camera", { source: next });
    expect(useCameraStore.getState().cameras[0]?.source_name).toBe("Renamed");
    expect(useCameraStore.getState().error).toBeNull();
  });

  it("updateCamera rejection stores the dto message and keeps the previous camera", async () => {
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", source_name: "Old" })] });
    h.invoke.mockRejectedValue(dto);
    const next = camera({ id: "cam-1", source_name: "Renamed" });

    await useCameraStore.getState().updateCamera(next);

    expect(h.invoke).toHaveBeenCalledWith("update_camera", { source: next });
    expect(useCameraStore.getState().cameras[0]?.source_name).toBe("Old");
    expect(useCameraStore.getState().error).toBe(dto.message);
    expect(useCameraStore.getState().error).not.toBe("[object Object]");
  });

  it("removeCamera drops the camera and clears it as active", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true }), camera({ id: "cam-2" })],
      activeCameraId: "cam-1",
    });
    h.invoke.mockResolvedValue(undefined);

    await useCameraStore.getState().removeCamera("cam-1");

    expect(h.invoke).toHaveBeenCalledWith("remove_camera", { id: "cam-1" });
    const state = useCameraStore.getState();
    expect(state.cameras.map((item) => item.id)).toEqual(["cam-2"]);
    expect(state.activeCameraId).toBeNull();
    expect(state.error).toBeNull();
  });

  it("removeCamera rejection stores the dto message and keeps the camera", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1" })],
      activeCameraId: "cam-1",
    });
    h.invoke.mockRejectedValue(dto);

    await useCameraStore.getState().removeCamera("cam-1");

    expect(h.invoke).toHaveBeenCalledWith("remove_camera", { id: "cam-1" });
    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-1"]);
    expect(useCameraStore.getState().activeCameraId).toBe("cam-1");
    expect(useCameraStore.getState().error).toBe(dto.message);
    expect(useCameraStore.getState().error).not.toBe("[object Object]");
  });

  it("selectActiveCamera marks the camera active and connects it", async () => {
    useCameraStore.setState({
      cameras: [
        camera({ id: "cam-1", is_active: true, status: "Connected" }),
        camera({ id: "cam-2", status: "Disconnected" }),
      ],
      activeCameraId: "cam-1",
    });
    h.invoke.mockResolvedValue(undefined);

    await useCameraStore.getState().selectActiveCamera("cam-2");
    await settleSpawnedConnect();

    expect(h.invoke.mock.calls).toEqual([
      ["select_active_camera", { id: "cam-2" }],
      ["connect_camera", { id: "cam-2" }],
    ]);
    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBe("cam-2");
    expect(state.error).toBeNull();
    expect(state.cameras.map((item) => ({ id: item.id, is_active: item.is_active, status: item.status }))).toEqual([
      { id: "cam-1", is_active: false, status: "Connected" },
      { id: "cam-2", is_active: true, status: "Connected" },
    ]);
  });

  it("selectActiveCamera rejection stores the dto message and leaves the active camera", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true })],
      activeCameraId: "cam-1",
    });
    h.invoke.mockRejectedValue(dto);

    await useCameraStore.getState().selectActiveCamera("cam-2");

    expect(h.invoke).toHaveBeenCalledWith("select_active_camera", { id: "cam-2" });
    expect(h.invoke).not.toHaveBeenCalledWith("connect_camera", { id: "cam-2" });
    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBe("cam-1");
    expect(state.cameras[0]?.is_active).toBe(true);
    expect(state.error).toBe(dto.message);
    expect(state.error).not.toBe("[object Object]");
  });

  it("connectCamera rejection stores the dto message and sets Error", async () => {
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", status: "Disconnected" })] });
    h.invoke.mockRejectedValue(dto);

    await useCameraStore.getState().connectCamera("cam-1");

    expect(h.invoke).toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
    const state = useCameraStore.getState();
    expect(state.cameras[0]?.status).toBe("Error");
    expect(state.error).toBe(dto.message);
    expect(state.error).not.toBe("[object Object]");
  });

  it("disconnectCamera sets Disconnected", async () => {
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", status: "Streaming" })] });
    h.invoke.mockResolvedValue(undefined);

    await useCameraStore.getState().disconnectCamera("cam-1");

    expect(h.invoke).toHaveBeenCalledWith("disconnect_camera", { id: "cam-1" });
    expect(useCameraStore.getState().cameras[0]?.status).toBe("Disconnected");
    expect(useCameraStore.getState().error).toBeNull();
  });

  it("disconnectCamera rejection stores the dto message and keeps the status", async () => {
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", status: "Connected" })] });
    h.invoke.mockRejectedValue(dto);

    await useCameraStore.getState().disconnectCamera("cam-1");

    expect(h.invoke).toHaveBeenCalledWith("disconnect_camera", { id: "cam-1" });
    expect(useCameraStore.getState().cameras[0]?.status).toBe("Connected");
    expect(useCameraStore.getState().error).toBe(dto.message);
    expect(useCameraStore.getState().error).not.toBe("[object Object]");
  });

  it("dedupes concurrent connectCamera calls to one invoke", async () => {
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", status: "Disconnected" })] });
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "connect_camera") return gate.then(() => undefined);
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const first = useCameraStore.getState().connectCamera("cam-1");
    const second = useCameraStore.getState().connectCamera("cam-1");
    expect(h.invoke.mock.calls.filter((call) => call[0] === "connect_camera")).toHaveLength(1);

    release();
    await expect(Promise.all([first, second])).resolves.toEqual([undefined, undefined]);

    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
    const state = useCameraStore.getState();
    expect(state.cameras[0]?.status).toBe("Connected");
    expect(state.error).toBeNull();
  });

  it("selectActiveCamera plus the camera-selected handler invokes connect once", async () => {
    useCameraStore.setState({
      cameras: [
        camera({ id: "cam-1", is_active: true, status: "Connected" }),
        camera({ id: "cam-2", status: "Disconnected" }),
      ],
      activeCameraId: "cam-1",
    });
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let handlerConnect: Promise<void> | undefined;
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "select_active_camera") {
        // Rust emits camera-selected while select_active_camera is still in flight.
        const store = useCameraStore.getState();
        store.applyActiveCameraId("cam-2");
        handlerConnect = store.connectCamera("cam-2");
        return Promise.resolve();
      }
      if (cmd === "connect_camera") return gate.then(() => undefined);
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const selected = useCameraStore.getState().selectActiveCamera("cam-2");
    await Promise.resolve();
    expect(handlerConnect).toBeDefined();
    expect(h.invoke.mock.calls.filter((call) => call[0] === "connect_camera")).toEqual([
      ["connect_camera", { id: "cam-2" }],
    ]);

    release();
    await selected;
    await handlerConnect;

    expect(h.invoke.mock.calls.filter((call) => call[0] === "connect_camera")).toHaveLength(1);
    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBe("cam-2");
    expect(state.cameras.find((item) => item.id === "cam-2")?.status).toBe("Connected");
    expect(state.error).toBeNull();
  });

  it("invokes connect_camera again after the in-flight connect settles", async () => {
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", status: "Disconnected" })] });
    h.invoke.mockResolvedValue(undefined);

    await useCameraStore.getState().connectCamera("cam-1");
    expect(h.invoke).toHaveBeenCalledTimes(1);

    useCameraStore.getState().updateCameraStatus("cam-1", "Disconnected");
    await useCameraStore.getState().connectCamera("cam-1");

    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(h.invoke.mock.calls).toEqual([
      ["connect_camera", { id: "cam-1" }],
      ["connect_camera", { id: "cam-1" }],
    ]);
    expect(useCameraStore.getState().cameras[0]?.status).toBe("Connected");
    expect(useCameraStore.getState().error).toBeNull();
  });

  it("shares a rejected connect so both callers see Error once and the entry clears", async () => {
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", status: "Disconnected" })] });
    let rejectConnect!: (reason: unknown) => void;
    const gate = new Promise<void>((_resolve, reject) => {
      rejectConnect = reject;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "connect_camera") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const statuses: string[] = [];
    const unsubscribe = useCameraStore.subscribe((state) => {
      const status = state.cameras[0]?.status;
      if (status && statuses[statuses.length - 1] !== status) statuses.push(status);
    });

    const first = useCameraStore.getState().connectCamera("cam-1");
    const second = useCameraStore.getState().connectCamera("cam-1");
    expect(h.invoke.mock.calls.filter((call) => call[0] === "connect_camera")).toHaveLength(1);

    rejectConnect(dto);
    const seen: string[] = [];
    await expect(
      Promise.all([
        first.then(() => {
          seen.push(useCameraStore.getState().cameras[0]?.status ?? "");
        }),
        second.then(() => {
          seen.push(useCameraStore.getState().cameras[0]?.status ?? "");
        }),
      ]),
    ).resolves.toEqual([undefined, undefined]);
    unsubscribe();

    expect(seen).toEqual(["Error", "Error"]);
    expect(statuses.filter((status) => status === "Error")).toEqual(["Error"]);
    expect(useCameraStore.getState().error).toBe(dto.message);
    expect(useCameraStore.getState().error).not.toBe("[object Object]");

    h.invoke.mockClear();
    h.invoke.mockRejectedValue(dto);
    await useCameraStore.getState().connectCamera("cam-1");

    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
    expect(useCameraStore.getState().cameras[0]?.status).toBe("Error");
    expect(useCameraStore.getState().error).toBe(dto.message);
  });
});
