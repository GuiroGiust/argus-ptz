// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined),
  eventHandlers: new Map<string, (payload: unknown) => void>(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));

vi.mock("../hooks/use-tauri-event", () => ({
  useTauriEvent: (event: string, handler: (payload: unknown) => void) => {
    h.eventHandlers.set(event, handler);
  },
}));

import { EVENTS, type CameraPreset, type CameraSource } from "../lib/constants";
import { useCameraEvents } from "../hooks/use-camera-events";
import {
  isStillOn,
  resetCameraStoreModuleStateForTests,
  selectionToken,
  selectionTokenFor,
  useCameraStore,
} from "./camera-store";

const dto = { code: "Internal", message: "camera unavailable", detail: null };

/** `fetch` / `select` start `connectCamera` without awaiting it. One turn finishes that probe. */
async function settleSpawnedConnect(): Promise<void> {
  await Promise.resolve();
}

function preset(number: number): CameraPreset {
  return {
    id: `p${number}`,
    number,
    name: `P${number}`,
    pan: number / 10,
    tilt: 0,
    zoom: 0,
    focus: 0,
  };
}

/** Dialog edits from `snapshot`, live connection fields from `live`. */
function withLiveFields(snapshot: CameraSource, live: CameraSource): CameraSource {
  return {
    ...snapshot,
    status: live.status,
    is_active: live.is_active,
    presets: live.presets,
    preset_offset: live.preset_offset,
  };
}

function dialogSaveScene() {
  const live = camera({
    id: "cam-1",
    source_name: "Old",
    status: "Streaming",
    is_active: true,
    presets: [preset(1), preset(2), preset(3)],
    preset_offset: [0.2, -0.4, 0.6],
    control: {
      protocol: "ViscaUdp",
      ip_address: "10.0.0.8",
      port: 1259,
      serial_port: "",
      default_pan_tilt_speed: 10,
      default_zoom_speed: 5,
    },
    video: { protocol: "None", source_name: "old-src", url: "" },
  });
  const snapshot = camera({
    id: "cam-1",
    source_name: "Renamed",
    status: "Disconnected",
    is_active: false,
    presets: [preset(1), preset(2)],
    preset_offset: [0, 0, 0],
    control: {
      protocol: "ViscaSerial",
      ip_address: "10.0.0.9",
      port: 52381,
      serial_port: "COM4",
      default_pan_tilt_speed: 12,
      default_zoom_speed: 6,
    },
    video: { protocol: "Ndi", source_name: "ndi-src", url: "ndi://cam" },
    uvc: { device_index: 2, device_name: "Cam Link", width: 1920, height: 1080, frame_rate: 60 },
  });
  return { live, snapshot, expected: withLiveFields(snapshot, live) };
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
  h.eventHandlers.clear();
  vi.spyOn(console, "error").mockImplementation(() => {});
  resetCameraStoreModuleStateForTests();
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

  it("camera-added event before the add_camera reply leaves one camera", async () => {
    const draft = camera({ id: "draft", source_name: "Draft" });
    const created = camera({ id: "cam-9", source_name: "Studio" });
    let resolveAdd!: (value: CameraSource) => void;
    const gate = new Promise<CameraSource>((resolve) => {
      resolveAdd = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "add_camera") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().addCamera(draft);
    await Promise.resolve();
    useCameraStore.getState().upsertCamera(created);
    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-9"]);

    resolveAdd(created);
    const result = await pending;

    expect(h.invoke).toHaveBeenCalledWith("add_camera", { source: draft });
    expect(result).toEqual(created);
    const state = useCameraStore.getState();
    expect(state.cameras).toHaveLength(1);
    expect(state.cameras.map((item) => item.id)).toEqual(["cam-9"]);
    expect(new Set(state.cameras.map((item) => item.id)).size).toBe(1);
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("reply before the camera-added event leaves one camera", async () => {
    const draft = camera({ id: "draft", source_name: "Draft" });
    const created = camera({ id: "cam-9", source_name: "Studio" });
    h.invoke.mockResolvedValue(created);

    const result = await useCameraStore.getState().addCamera(draft);
    useCameraStore.getState().upsertCamera(created);

    expect(h.invoke).toHaveBeenCalledWith("add_camera", { source: draft });
    expect(result).toEqual(created);
    const state = useCameraStore.getState();
    expect(state.cameras).toHaveLength(1);
    expect(state.cameras.map((item) => item.id)).toEqual(["cam-9"]);
    expect(state.cameras[0]).toEqual(created);
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("addCamera keeps the store status on the existing entry", async () => {
    const draft = camera({ id: "draft", source_name: "Draft" });
    const fromEvent = camera({ id: "cam-9", source_name: "Studio", status: "Connected" });
    const fromReply = camera({ id: "cam-9", source_name: "Studio", status: "Disconnected" });
    let resolveAdd!: (value: CameraSource) => void;
    const gate = new Promise<CameraSource>((resolve) => {
      resolveAdd = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "add_camera") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().addCamera(draft);
    await Promise.resolve();
    useCameraStore.getState().upsertCamera(fromEvent);
    resolveAdd(fromReply);
    const result = await pending;

    expect(h.invoke).toHaveBeenCalledWith("add_camera", { source: draft });
    expect(result).toEqual(fromReply);
    const state = useCameraStore.getState();
    expect(state.cameras).toHaveLength(1);
    expect(state.cameras.map((item) => item.id)).toEqual(["cam-9"]);
    expect(state.cameras[0]?.status).toBe("Connected");
    expect(state.cameras[0]?.source_name).toBe("Studio");
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("addCamera does not resurrect a camera removed while the add is pending", async () => {
    const draft = camera({ id: "draft", source_name: "Draft" });
    const created = camera({ id: "cam-9", source_name: "Studio" });
    let resolveAdd!: (value: CameraSource) => void;
    const addGate = new Promise<CameraSource>((resolve) => {
      resolveAdd = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "add_camera") return addGate;
      if (cmd === "remove_camera") return Promise.resolve();
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().addCamera(draft);
    await Promise.resolve();
    useCameraStore.getState().upsertCamera(created);
    await useCameraStore.getState().removeCamera("cam-9");
    expect(useCameraStore.getState().cameras).toEqual([]);

    resolveAdd(created);
    const result = await pending;

    expect(result).toEqual(created);
    const state = useCameraStore.getState();
    expect(state.cameras).toEqual([]);
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("addCamera clears loading after a stray fetch settles following a module reset", async () => {
    let resolveFetch!: (value: CameraSource[]) => void;
    const fetchGate = new Promise<CameraSource[]>((resolve) => {
      resolveFetch = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return fetchGate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const stray = useCameraStore.getState().fetchCameras();
    resetCameraStoreModuleStateForTests();
    resolveFetch([]);
    await stray;

    const created = camera({ id: "cam-9", source_name: "Studio" });
    h.invoke.mockResolvedValue(created);
    const result = await useCameraStore.getState().addCamera(created);

    expect(result).toEqual(created);
    expect(useCameraStore.getState().cameras).toEqual([created]);
    expect(useCameraStore.getState().loading).toBe(false);
  });

  it("addCamera respects removal after a stray add settles following a module reset", async () => {
    const old = camera({ id: "old" });
    let resolveOld!: (value: CameraSource) => void;
    const oldGate = new Promise<CameraSource>((resolve) => {
      resolveOld = resolve;
    });
    let resolveFresh!: (value: CameraSource) => void;
    const freshGate = new Promise<CameraSource>((resolve) => {
      resolveFresh = resolve;
    });
    h.invoke.mockImplementationOnce(() => oldGate);

    const stray = useCameraStore.getState().addCamera(old);
    resetCameraStoreModuleStateForTests();
    resolveOld(old);
    await stray;
    useCameraStore.setState({ cameras: [] });

    const created = camera({ id: "cam-9", source_name: "Studio" });
    h.invoke.mockImplementationOnce(() => freshGate);
    const fresh = useCameraStore.getState().addCamera(created);
    useCameraStore.getState().upsertCamera(created);
    useCameraStore.getState().removeCameraLocal("cam-9");
    expect(useCameraStore.getState().cameras).toEqual([]);

    resolveFresh(created);
    await fresh;

    expect(useCameraStore.getState().cameras).toEqual([]);
    expect(useCameraStore.getState().loading).toBe(false);
  });

  it("fetchCameras resolving during addCamera leaves one copy and keeps the added camera", async () => {
    const existing = camera({ id: "cam-1", source_name: "Lobby" });
    const draft = camera({ id: "draft", source_name: "Draft" });
    const created = camera({ id: "cam-9", source_name: "Studio" });
    let resolveAdd!: (value: CameraSource) => void;
    let resolveFetch!: (value: CameraSource[]) => void;
    const addGate = new Promise<CameraSource>((resolve) => {
      resolveAdd = resolve;
    });
    const fetchGate = new Promise<CameraSource[]>((resolve) => {
      resolveFetch = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "add_camera") return addGate;
      if (cmd === "get_cameras") return fetchGate;
      if (cmd === "connect_camera") return Promise.resolve();
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pendingAdd = useCameraStore.getState().addCamera(draft);
    const pendingFetch = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    resolveFetch([existing]);
    await pendingFetch;
    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-1"]);

    resolveAdd(created);
    const result = await pendingAdd;

    expect(result).toEqual(created);
    const state = useCameraStore.getState();
    expect(state.cameras.map((item) => item.id)).toEqual(["cam-1", "cam-9"]);
    expect(new Set(state.cameras.map((item) => item.id)).size).toBe(2);
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("fetchCameras resolving after addCamera leaves one copy and keeps the added camera", async () => {
    const existing = camera({ id: "cam-1", source_name: "Lobby" });
    const draft = camera({ id: "draft", source_name: "Draft" });
    const created = camera({ id: "cam-9", source_name: "Studio" });
    let resolveAdd!: (value: CameraSource) => void;
    let resolveFetch!: (value: CameraSource[]) => void;
    const addGate = new Promise<CameraSource>((resolve) => {
      resolveAdd = resolve;
    });
    const fetchGate = new Promise<CameraSource[]>((resolve) => {
      resolveFetch = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "add_camera") return addGate;
      if (cmd === "get_cameras") return fetchGate;
      if (cmd === "connect_camera") return Promise.resolve();
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pendingAdd = useCameraStore.getState().addCamera(draft);
    const pendingFetch = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    resolveAdd(created);
    await pendingAdd;
    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-9"]);

    resolveFetch([existing, created]);
    await pendingFetch;

    const state = useCameraStore.getState();
    expect(state.cameras.map((item) => item.id)).toEqual(["cam-1", "cam-9"]);
    expect(new Set(state.cameras.map((item) => item.id)).size).toBe(2);
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("updateCamera applies name and control edits and keeps live status, presets, and offset", async () => {
    const { live, snapshot, expected } = dialogSaveScene();
    const other = camera({ id: "cam-2", source_name: "Other", status: "Connected" });
    useCameraStore.setState({ cameras: [live, other], activeCameraId: "cam-1" });
    h.invoke.mockResolvedValue(undefined);

    await useCameraStore.getState().updateCamera(snapshot);

    expect(h.invoke).toHaveBeenCalledWith("update_camera", { source: expected });
    const saved = useCameraStore.getState().cameras[0];
    expect(saved).toEqual(expected);
    expect(saved?.presets.map((item) => item.number)).toEqual([1, 2, 3]);
    expect(saved?.status).toBe("Streaming");
    expect(saved?.is_active).toBe(true);
    expect(saved?.preset_offset).toEqual([0.2, -0.4, 0.6]);
    expect(saved?.source_name).toBe("Renamed");
    expect(saved?.control).toEqual(snapshot.control);
    snapshot.source_name = "Changed after save";
    snapshot.control.ip_address = "9.9.9.9";
    expect(useCameraStore.getState().cameras[0]?.source_name).toBe("Renamed");
    expect(useCameraStore.getState().cameras[0]?.control.ip_address).toBe("10.0.0.9");
    expect(useCameraStore.getState().cameras[1]).toEqual(other);
    expect(useCameraStore.getState().error).toBeNull();
    expect(useCameraStore.getState().activeCameraId).toBe("cam-1");
  });

  it("CAMERA_UPDATED upsert before or after the response leaves the same camera", async () => {
    const finish = async (when: "before" | "after") => {
      const { live, snapshot, expected } = dialogSaveScene();
      useCameraStore.setState({ cameras: [live], activeCameraId: live.id, error: "stale" });
      // apply_dialog_update keeps stored presets and offset; the rest is the payload.
      const emitted: CameraSource = {
        ...expected,
        presets: live.presets.map((item) => ({ ...item })),
        preset_offset: [...live.preset_offset],
      };
      if (when === "before") {
        h.invoke.mockImplementation(async (cmd: string) => {
          if (cmd !== "update_camera") throw new Error(`unexpected invoke ${cmd}`);
          useCameraStore.getState().upsertCamera(emitted);
          return undefined;
        });
        await useCameraStore.getState().updateCamera(snapshot);
      } else {
        h.invoke.mockResolvedValue(undefined);
        await useCameraStore.getState().updateCamera(snapshot);
        useCameraStore.getState().upsertCamera(emitted);
      }
      expect(h.invoke).toHaveBeenCalledWith("update_camera", { source: expected });
      return JSON.parse(JSON.stringify(useCameraStore.getState().cameras[0])) as CameraSource;
    };

    const before = await finish("before");
    const after = await finish("after");
    const { snapshot, expected } = dialogSaveScene();

    expect(before).toEqual(after);
    expect(before).toEqual(expected);
    expect(before.presets.map((item) => item.number)).toEqual([1, 2, 3]);
    expect(before.status).toBe("Streaming");
    expect(before.is_active).toBe(true);
    expect(before.preset_offset).toEqual(expected.preset_offset);
    expect(before.source_name).toBe("Renamed");
    expect(before.control).toEqual(snapshot.control);
    expect(useCameraStore.getState().error).toBeNull();
  });

  it("keeps Streaming when a late CAMERA_UPDATED still carries Disconnected", () => {
    const control = {
      protocol: "ViscaSerial" as const,
      ip_address: "10.0.0.9",
      port: 52381,
      serial_port: "COM4",
      default_pan_tilt_speed: 12,
      default_zoom_speed: 6,
    };
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", source_name: "Old", status: "Connected" })],
    });

    useCameraStore.getState().updateCameraStatus("cam-1", "Streaming");
    useCameraStore.getState().upsertCamera(
      camera({ id: "cam-1", source_name: "Renamed", status: "Disconnected", control }),
    );

    const saved = useCameraStore.getState().cameras[0];
    expect(saved?.status).toBe("Streaming");
    expect(saved?.source_name).toBe("Renamed");
    expect(saved?.control).toEqual(control);
  });

  it("a disconnect status event still sets Disconnected", () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", source_name: "Studio", status: "Streaming" })],
    });

    useCameraStore.getState().updateCameraStatus("cam-1", "Disconnected");

    expect(useCameraStore.getState().cameras[0]?.status).toBe("Disconnected");
    expect(useCameraStore.getState().cameras[0]?.source_name).toBe("Studio");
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

  it("updateCamera resolves true on success and false on failure", async () => {
    const { live, snapshot } = dialogSaveScene();
    useCameraStore.setState({ cameras: [live], activeCameraId: "cam-1" });
    h.invoke.mockResolvedValue(undefined);

    const ok = await useCameraStore.getState().updateCamera(snapshot);
    expect(ok).toBe(true);

    h.invoke.mockRejectedValue(dto);
    const next = camera({ id: "cam-1", source_name: "Renamed again" });
    const failed = await useCameraStore.getState().updateCamera(next);
    expect(failed).toBe(false);
    expect(useCameraStore.getState().error).toBe(dto.message);
  });

  it("removeCamera returns false and keeps the camera when remove_camera rejects", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1" })],
      activeCameraId: "cam-1",
    });
    h.invoke.mockRejectedValue(dto);

    const removed = await useCameraStore.getState().removeCamera("cam-1");

    expect(removed).toBe(false);
    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-1"]);
    expect(useCameraStore.getState().error).toBe(dto.message);
  });

  it("removeCamera returns true on success", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true }), camera({ id: "cam-2" })],
      activeCameraId: "cam-1",
    });
    h.invoke.mockResolvedValue(undefined);

    const removed = await useCameraStore.getState().removeCamera("cam-1");

    expect(removed).toBe(true);
    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-2"]);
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

  it("clearActiveCamera success clears the active camera", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true })],
      activeCameraId: "cam-1",
    });
    h.invoke.mockResolvedValue(undefined);

    await useCameraStore.getState().clearActiveCamera();

    expect(h.invoke).toHaveBeenCalledWith("clear_active_camera");
    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBeNull();
    expect(state.cameras[0]?.is_active).toBe(false);
  });

  it("clearActiveCamera rejection rethrows, keeps the active camera and leaves store.error empty", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true })],
      activeCameraId: "cam-1",
    });
    h.invoke.mockRejectedValue(dto);

    await expect(useCameraStore.getState().clearActiveCamera()).rejects.toBe(dto);

    expect(h.invoke).toHaveBeenCalledWith("clear_active_camera");
    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBe("cam-1");
    expect(state.cameras[0]?.is_active).toBe(true);
    expect(state.error).toBeNull();
  });

  it("connectCamera rejection stores the dto message and sets Error", async () => {
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", status: "Disconnected" })], activeCameraId: "cam-1" });
    h.invoke.mockRejectedValue(dto);

    await useCameraStore.getState().connectCamera("cam-1");

    expect(h.invoke).toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
    const state = useCameraStore.getState();
    expect(state.cameras[0]?.status).toBe("Error");
    expect(state.error).toBe(dto.message);
    expect(state.error).not.toBe("[object Object]");
  });

  it("applyActiveCameraId to a different camera clears the store error", () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1" }), camera({ id: "cam-2" })],
      activeCameraId: "cam-1",
      error: "boom",
    });

    useCameraStore.getState().applyActiveCameraId("cam-2");

    expect(useCameraStore.getState().error).toBeNull();
    expect(useCameraStore.getState().activeCameraId).toBe("cam-2");
  });

  it("applyActiveCameraId with the same id keeps the store error", () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1" })],
      activeCameraId: "cam-1",
      error: "boom",
    });

    useCameraStore.getState().applyActiveCameraId("cam-1");

    expect(useCameraStore.getState().error).toBe("boom");
  });

  it("a connect failure for a camera that is no longer active does not set the store error", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", status: "Disconnected" }), camera({ id: "cam-2" })],
      activeCameraId: "cam-1",
    });
    let rejectConnect!: (reason: unknown) => void;
    const gate = new Promise<void>((_resolve, reject) => {
      rejectConnect = reject;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "connect_camera") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().connectCamera("cam-1");
    useCameraStore.getState().applyActiveCameraId("cam-2");
    rejectConnect(dto);
    await pending;

    expect(useCameraStore.getState().error).toBeNull();
    expect(useCameraStore.getState().cameras[0]?.status).toBe("Error");
  });

  it("a connect failure for the active camera still sets the store error", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", status: "Disconnected" })],
      activeCameraId: "cam-1",
    });
    h.invoke.mockRejectedValue(dto);

    await useCameraStore.getState().connectCamera("cam-1");

    expect(useCameraStore.getState().error).toBe(dto.message);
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
    useCameraStore.setState({ cameras: [camera({ id: "cam-1", status: "Disconnected" })], activeCameraId: "cam-1" });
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

  it("fetchCameras keeps a status event that arrived while get_cameras was in flight", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", status: "Disconnected" })],
      activeCameraId: null,
    });
    let resolveList!: (value: CameraSource[]) => void;
    const gate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    useCameraStore.getState().updateCameraStatus("cam-1", "Streaming");
    resolveList([camera({ id: "cam-1", status: "Disconnected" })]);
    await pending;

    expect(useCameraStore.getState().cameras[0]?.status).toBe("Streaming");
  });

  it("overlapping fetchCameras replies do not rewind a status event between them", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", status: "Disconnected" })],
      activeCameraId: null,
    });
    const resolvers: Array<(value: CameraSource[]) => void> = [];
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") {
        return new Promise<CameraSource[]>((resolve) => {
          resolvers.push(resolve);
        });
      }
      if (cmd === "connect_camera") return Promise.resolve();
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const first = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    useCameraStore.getState().updateCameraStatus("cam-1", "Streaming");
    const second = useCameraStore.getState().fetchCameras();
    await Promise.resolve();

    resolvers[1]?.([camera({ id: "cam-1", status: "Streaming" })]);
    await second;
    resolvers[0]?.([camera({ id: "cam-1", status: "Disconnected" })]);
    await first;

    expect(useCameraStore.getState().cameras[0]?.status).toBe("Streaming");
    expect(h.invoke).not.toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
  });

  it("fetchCameras keeps an active-camera event that arrived in flight", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true }), camera({ id: "cam-2" })],
      activeCameraId: "cam-1",
    });
    let resolveList!: (value: CameraSource[]) => void;
    const gate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return gate;
      if (cmd === "connect_camera") return Promise.resolve();
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    useCameraStore.getState().applyActiveCameraId("cam-2");
    resolveList([camera({ id: "cam-1", is_active: true }), camera({ id: "cam-2" })]);
    await pending;
    await settleSpawnedConnect();

    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBe("cam-2");
    expect(state.cameras.map((item) => ({ id: item.id, is_active: item.is_active }))).toEqual([
      { id: "cam-1", is_active: false },
      { id: "cam-2", is_active: true },
    ]);
    expect(h.invoke).toHaveBeenCalledWith("connect_camera", { id: "cam-2" });
    expect(h.invoke).not.toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
  });

  it("fetchCameras respects a deselect event that arrived in flight", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true }), camera({ id: "cam-2" })],
      activeCameraId: "cam-1",
    });
    let resolveList!: (value: CameraSource[]) => void;
    const gate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return gate;
      if (cmd === "connect_camera") return Promise.resolve();
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    useCameraStore.getState().applyActiveCameraCleared();
    resolveList([camera({ id: "cam-1", is_active: true }), camera({ id: "cam-2" })]);
    await pending;
    await settleSpawnedConnect();

    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBeNull();
    expect(state.cameras.every((item) => !item.is_active)).toBe(true);
    expect(h.invoke).not.toHaveBeenCalledWith("connect_camera", expect.anything());
  });

  it("fetchCameras drops a camera removed while in flight", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1" }), camera({ id: "cam-2" })],
      activeCameraId: null,
    });
    let resolveList!: (value: CameraSource[]) => void;
    const gate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    useCameraStore.getState().removeCameraLocal("cam-2");
    useCameraStore.getState().updateCameraStatus("cam-2", "Error");
    resolveList([camera({ id: "cam-1" }), camera({ id: "cam-2" })]);
    await pending;

    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-1"]);
  });

  it("fetchCameras with no events in flight applies the snapshot as before", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-old" })],
      activeCameraId: null,
    });
    let resolveList!: (value: CameraSource[]) => void;
    const gate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    resolveList([camera({ id: "cam-1" })]);
    await pending;

    const state = useCameraStore.getState();
    expect(state.cameras.map((item) => item.id)).toEqual(["cam-1"]);
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("fetchCameras applies a status event for a camera that was not in the store yet", async () => {
    useCameraStore.setState({ cameras: [], activeCameraId: null });
    let resolveList!: (value: CameraSource[]) => void;
    const gate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    useCameraStore.getState().updateCameraStatus("cam-1", "Streaming");
    resolveList([camera({ id: "cam-1", status: "Disconnected" })]);
    await pending;

    expect(useCameraStore.getState().cameras[0]?.status).toBe("Streaming");
  });

  it("fetchCameras keeps a camera added by an event while in flight", async () => {
    useCameraStore.setState({ cameras: [], activeCameraId: null });
    let resolveList!: (value: CameraSource[]) => void;
    const gate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    useCameraStore.getState().upsertCamera(camera({ id: "cam-2" }));
    resolveList([camera({ id: "cam-1" })]);
    await pending;

    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-1", "cam-2"]);
  });

  it("a cancelled loadCamerasKeepingEvents does not disturb an in-flight fetchCameras", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", status: "Disconnected" })],
      activeCameraId: null,
    });
    const resolvers: Array<(value: CameraSource[]) => void> = [];
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") {
        return new Promise<CameraSource[]>((resolve) => {
          resolvers.push(resolve);
        });
      }
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const fetching = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    const loading = useCameraStore.getState().loadCamerasKeepingEvents();
    await Promise.resolve();
    useCameraStore.getState().cancelCamerasLoad();
    useCameraStore.getState().updateCameraStatus("cam-1", "Streaming");

    resolvers[0]?.([camera({ id: "cam-1", status: "Disconnected" })]);
    await fetching;
    resolvers[1]?.([camera({ id: "cam-1", status: "Disconnected" })]);
    await loading;

    expect(useCameraStore.getState().cameras[0]?.status).toBe("Streaming");
  });

  it("fetchCameras keeps a status event that arrived before an upsert while the store was empty", async () => {
    useCameraStore.setState({ cameras: [], activeCameraId: null });
    let resolveList!: (value: CameraSource[]) => void;
    const gate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    useCameraStore.getState().updateCameraStatus("cam-1", "Streaming");
    useCameraStore.getState().upsertCamera(camera({ id: "cam-1", status: "Disconnected", is_active: false }));
    resolveList([camera({ id: "cam-1", status: "Disconnected" })]);
    await pending;

    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-1"]);
    expect(useCameraStore.getState().cameras[0]?.status).toBe("Streaming");
  });

  it("fetchCameras keeps a camera added by addCamera before its echo while in flight", async () => {
    useCameraStore.setState({ cameras: [], activeCameraId: null });
    let resolveList!: (value: CameraSource[]) => void;
    const listGate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    let resolveAdd!: (value: CameraSource) => void;
    const addGate = new Promise<CameraSource>((resolve) => {
      resolveAdd = resolve;
    });
    const created = camera({ id: "cam-9", source_name: "Studio" });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return listGate;
      if (cmd === "add_camera") return addGate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pendingFetch = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    const pendingAdd = useCameraStore.getState().addCamera(camera({ id: "draft", source_name: "Draft" }));
    await Promise.resolve();
    resolveAdd(created);
    await pendingAdd;
    resolveList([camera({ id: "cam-1" })]);
    await pendingFetch;

    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-1", "cam-9"]);
  });

  it("fetchCameras keeps an edit from updateCamera before its echo while in flight", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", source_name: "Old" })],
      activeCameraId: null,
    });
    let resolveList!: (value: CameraSource[]) => void;
    const listGate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    let resolveUpdate!: (value: unknown) => void;
    const updateGate = new Promise<unknown>((resolve) => {
      resolveUpdate = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return listGate;
      if (cmd === "update_camera") return updateGate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pendingFetch = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    const pendingUpdate = useCameraStore.getState().updateCamera(camera({ id: "cam-1", source_name: "Renamed" }));
    await Promise.resolve();
    resolveUpdate(undefined);
    await pendingUpdate;
    resolveList([camera({ id: "cam-1", source_name: "Old" })]);
    await pendingFetch;

    expect(useCameraStore.getState().cameras[0]?.source_name).toBe("Renamed");
  });

  it("loading stays true until the last overlapping fetchCameras settles", async () => {
    useCameraStore.setState({ cameras: [], activeCameraId: null });
    const resolvers: Array<(value: CameraSource[]) => void> = [];
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") {
        return new Promise<CameraSource[]>((resolve) => {
          resolvers.push(resolve);
        });
      }
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const fetch1 = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    const fetch2 = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    resolvers[0]?.([]);
    await fetch1;
    expect(useCameraStore.getState().loading).toBe(true);
    resolvers[1]?.([]);
    await fetch2;
    expect(useCameraStore.getState().loading).toBe(false);
  });

  it("loading stays true when an earlier overlapping fetchCameras fails while another is in flight", async () => {
    useCameraStore.setState({ cameras: [], activeCameraId: null });
    let rejectFirst!: (reason?: unknown) => void;
    let resolveSecond!: (value: CameraSource[]) => void;
    let call = 0;
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") {
        call += 1;
        if (call === 1) {
          return new Promise<CameraSource[]>((_resolve, reject) => {
            rejectFirst = reject;
          });
        }
        return new Promise<CameraSource[]>((resolve) => {
          resolveSecond = resolve;
        });
      }
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const fetch1 = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    const fetch2 = useCameraStore.getState().fetchCameras();
    await Promise.resolve();
    rejectFirst(new Error("boom"));
    await fetch1;
    expect(useCameraStore.getState().loading).toBe(true);
    resolveSecond([]);
    await fetch2;
    expect(useCameraStore.getState().loading).toBe(false);
  });
});

describe("camera selection epoch", () => {
  it("a token from the first visit to A is not still on after A -> B -> A", () => {
    useCameraStore.getState().applyActiveCameraId("cam-a");
    const token = selectionToken(useCameraStore.getState());
    expect(isStillOn(useCameraStore.getState(), token)).toBe(true);

    useCameraStore.getState().applyActiveCameraId("cam-b");
    useCameraStore.getState().applyActiveCameraId("cam-a");

    expect(useCameraStore.getState().activeCameraId).toBe("cam-a");
    expect(isStillOn(useCameraStore.getState(), token)).toBe(false);
  });

  it("bumps on every activeCameraId change, including clear", () => {
    const start = useCameraStore.getState().selectionEpoch;
    useCameraStore.getState().applyActiveCameraId("cam-a");
    useCameraStore.getState().applyActiveCameraCleared();
    useCameraStore.setState({ activeCameraId: "cam-b" });
    expect(useCameraStore.getState().selectionEpoch).toBe(start + 3);
  });

  it("a same-id echo keeps the token valid", () => {
    useCameraStore.getState().upsertCamera(camera({ id: "cam-a", is_active: true }));
    const token = selectionToken(useCameraStore.getState());

    useCameraStore.getState().upsertCamera(camera({ id: "cam-a", is_active: true }));

    expect(isStillOn(useCameraStore.getState(), token)).toBe(true);
  });

  it("selectionTokenFor is null unless the rendered camera is the active one", () => {
    useCameraStore.getState().applyActiveCameraId("cam-a");
    const state = useCameraStore.getState();
    expect(selectionTokenFor(state, "cam-b")).toBeNull();
    expect(selectionTokenFor(state, null)).toBeNull();
    expect(selectionTokenFor(state, "cam-a")).toEqual(selectionToken(state));
    useCameraStore.getState().applyActiveCameraCleared();
    expect(selectionTokenFor(useCameraStore.getState(), null)).toBeNull();
  });
});

describe("late failures after a camera switch", () => {
  function pendingFailure(command: string) {
    let reject!: (reason: unknown) => void;
    h.invoke.mockImplementation((cmd: string) =>
      cmd === command
        ? new Promise((_resolve, rej) => {
            reject = rej;
          })
        : Promise.resolve(undefined),
    );
    return (message: string) => reject({ code: "Internal", message, detail: null });
  }

  it("a late disconnect failure of the old camera does not show on the newly selected camera", async () => {
    useCameraStore.getState().applyActiveCameraId("cam-1");
    const fail = pendingFailure("disconnect_camera");

    const done = useCameraStore.getState().disconnectCamera("cam-1");
    useCameraStore.getState().applyActiveCameraId("cam-2");
    fail("disconnect failed");
    await done;

    expect(useCameraStore.getState().error).toBeNull();
  });

  it("the latest select's failure shows even if the selection moved meanwhile", async () => {
    useCameraStore.getState().applyActiveCameraId("cam-1");
    const fail = pendingFailure("select_active_camera");

    const done = useCameraStore.getState().selectActiveCamera("cam-2");
    useCameraStore.getState().applyActiveCameraId("cam-3");
    fail("select failed");
    await done;

    expect(useCameraStore.getState().error).toBe("select failed");
  });

  it("a disconnect failure on the same selection still shows", async () => {
    useCameraStore.getState().applyActiveCameraId("cam-1");
    const fail = pendingFailure("disconnect_camera");

    const done = useCameraStore.getState().disconnectCamera("cam-1");
    fail("disconnect failed");
    await done;

    expect(useCameraStore.getState().error).toBe("disconnect failed");
  });

  it("an older select failure does not show while a newer select is in flight", async () => {
    useCameraStore.getState().applyActiveCameraId("cam-1");
    const rejects = new Map<string, (reason: unknown) => void>();
    h.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
      cmd === "select_active_camera"
        ? new Promise((_resolve, reject) => {
            rejects.set(String(args?.id), reject);
          })
        : Promise.resolve(undefined),
    );

    const toB = useCameraStore.getState().selectActiveCamera("cam-2");
    void useCameraStore.getState().selectActiveCamera("cam-3");
    rejects.get("cam-2")?.({ code: "Internal", message: "select B failed", detail: null });
    await toB;

    expect(useCameraStore.getState().error).toBeNull();
  });

  it("an older select success after a newer select succeeded does nothing", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1" }), camera({ id: "cam-2" }), camera({ id: "cam-3" })],
    });
    useCameraStore.getState().applyActiveCameraId("cam-1");
    const resolves = new Map<string, (value: unknown) => void>();
    h.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
      cmd === "select_active_camera"
        ? new Promise((resolve) => {
            resolves.set(String(args?.id), resolve);
          })
        : Promise.resolve(undefined),
    );

    const toB = useCameraStore.getState().selectActiveCamera("cam-2");
    const toC = useCameraStore.getState().selectActiveCamera("cam-3");
    resolves.get("cam-3")?.(undefined);
    await toC;
    resolves.get("cam-2")?.(undefined);
    await toB;

    expect(useCameraStore.getState().activeCameraId).toBe("cam-3");
    expect(h.invoke).not.toHaveBeenCalledWith("connect_camera", { id: "cam-2" });
    expect(h.invoke).toHaveBeenCalledWith("connect_camera", { id: "cam-3" });
  });

  it("the latest select failure shows after an overlapping select moved the selection", async () => {
    useCameraStore.getState().applyActiveCameraId("cam-1");
    const replies = new Map<string, { resolve: (v: unknown) => void; reject: (e: unknown) => void }>();
    h.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
      cmd === "select_active_camera"
        ? new Promise((resolve, reject) => {
            replies.set(String(args?.id), { resolve, reject });
          })
        : Promise.resolve(undefined),
    );

    const toB = useCameraStore.getState().selectActiveCamera("cam-2");
    const toC = useCameraStore.getState().selectActiveCamera("cam-3");
    replies.get("cam-2")?.resolve(undefined);
    await toB;
    // Backend camera-selected event for B.
    useCameraStore.getState().applyActiveCameraId("cam-2");
    replies.get("cam-3")?.reject({ code: "Internal", message: "select C failed", detail: null });
    await toC;

    expect(useCameraStore.getState().activeCameraId).toBe("cam-2");
    expect(useCameraStore.getState().error).toBe("select C failed");
  });
});

describe("CAMERA_UPDATED event handler", () => {
  beforeEach(() => {
    useCameraEvents();
  });

  function emit(event: string, payload: unknown): void {
    const handler = h.eventHandlers.get(event);
    if (!handler) throw new Error(`no handler registered for ${event}`);
    handler(payload);
  }

  it("ignores a late CAMERA_UPDATED after removeCameraLocal and keeps activeCameraId unchanged", () => {
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", source_name: "First", is_active: true }));
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-2", source_name: "Other" }));

    useCameraStore.getState().removeCameraLocal("cam-1");
    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-2"]);
    expect(useCameraStore.getState().activeCameraId).toBeNull();

    emit(
      EVENTS.CAMERA_UPDATED,
      camera({ id: "cam-1", source_name: "Late", is_active: true, status: "Connected" }),
    );

    let state = useCameraStore.getState();
    expect(state.cameras.map((item) => item.id)).toEqual(["cam-2"]);
    expect(state.activeCameraId).toBeNull();
    expect(state.cameras[0]?.is_active).toBe(false);

    useCameraStore.getState().applyActiveCameraId("cam-2");
    emit(
      EVENTS.CAMERA_UPDATED,
      camera({ id: "cam-1", source_name: "Late again", is_active: true, status: "Connected" }),
    );

    state = useCameraStore.getState();
    expect(state.cameras.map((item) => item.id)).toEqual(["cam-2"]);
    expect(state.activeCameraId).toBe("cam-2");
    expect(state.cameras[0]?.is_active).toBe(true);
  });

  it("a late CAMERA_UPDATED does not clear removed-during-load tracking", async () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1" }), camera({ id: "cam-2" })],
    });
    let resolveList!: (value: CameraSource[]) => void;
    const gate = new Promise<CameraSource[]>((resolve) => {
      resolveList = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().loadCamerasKeepingEvents();
    await Promise.resolve();
    useCameraStore.getState().removeCameraLocal("cam-1");
    emit(EVENTS.CAMERA_UPDATED, camera({ id: "cam-1", source_name: "Late" }));

    resolveList([camera({ id: "cam-1" }), camera({ id: "cam-2" })]);
    await pending;

    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-2"]);
  });

  it("applies CAMERA_UPDATED to an existing camera with upsert semantics and keeps live status", () => {
    const live = camera({
      id: "cam-1",
      source_name: "Old",
      status: "Streaming",
      is_active: true,
      presets: [preset(1), preset(2)],
      preset_offset: [0.2, -0.4, 0.6],
    });
    const other = camera({ id: "cam-2", source_name: "Other", status: "Connected" });
    useCameraStore.getState().upsertCamera(live);
    useCameraStore.getState().upsertCamera(other);

    const control = {
      protocol: "ViscaSerial" as const,
      ip_address: "10.0.0.9",
      port: 52381,
      serial_port: "COM4",
      default_pan_tilt_speed: 12,
      default_zoom_speed: 6,
    };
    emit(
      EVENTS.CAMERA_UPDATED,
      camera({
        id: "cam-1",
        source_name: "Renamed",
        status: "Disconnected",
        is_active: true,
        control,
        presets: [preset(3)],
        preset_offset: [0, 0, 0],
      }),
    );

    const state = useCameraStore.getState();
    expect(state.cameras).toHaveLength(2);
    expect(state.cameras[0]).toEqual({
      ...live,
      source_name: "Renamed",
      status: "Streaming",
      control,
      presets: [preset(3)],
      preset_offset: [0, 0, 0],
    });
    expect(state.cameras[1]).toEqual(other);
    expect(state.activeCameraId).toBe("cam-1");
    expect(h.invoke).not.toHaveBeenCalledWith("update_camera", expect.anything());
  });

  it("ignores a late CAMERA_ADDED echo after remove and keeps camera absent", () => {
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", source_name: "First" }));
    useCameraStore.getState().removeCameraLocal("cam-1");
    expect(useCameraStore.getState().cameras).toEqual([]);

    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", source_name: "Late event" }));
    expect(useCameraStore.getState().cameras).toEqual([]);

    useCameraStore.getState().applyCameraAdded(camera({ id: "cam-1", source_name: "Late echo" }));
    expect(useCameraStore.getState().cameras).toEqual([]);
  });

  it("re-adds a removed camera via user addCamera and applies subsequent CAMERA_UPDATED", async () => {
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", source_name: "First" }));
    useCameraStore.getState().removeCameraLocal("cam-1");
    expect(useCameraStore.getState().cameras).toEqual([]);

    const readded = camera({ id: "cam-1", source_name: "Second", status: "Connected" });
    h.invoke.mockResolvedValue(readded);
    const result = await useCameraStore.getState().addCamera(camera({ id: "cam-1", source_name: "Draft" }));

    expect(h.invoke).toHaveBeenCalledWith("add_camera", { source: camera({ id: "cam-1", source_name: "Draft" }) });
    expect(result).toEqual(readded);
    expect(useCameraStore.getState().cameras.map((item) => item.source_name)).toEqual(["Second"]);

    emit(EVENTS.CAMERA_UPDATED, camera({ id: "cam-1", source_name: "Third", status: "Disconnected" }));

    const state = useCameraStore.getState();
    expect(state.cameras).toHaveLength(1);
    expect(state.cameras[0]?.source_name).toBe("Third");
    expect(state.cameras[0]?.status).toBe("Connected");
  });

  it("keeps a user re-add present when a late CAMERA_ADDED echo arrives before the add reply", async () => {
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", source_name: "First" }));
    useCameraStore.getState().removeCameraLocal("cam-1");
    expect(useCameraStore.getState().cameras).toEqual([]);

    const created = camera({ id: "cam-1", source_name: "Readded" });
    let resolveAdd!: (value: CameraSource) => void;
    const gate = new Promise<CameraSource>((resolve) => {
      resolveAdd = resolve;
    });
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "add_camera") return gate;
      return Promise.reject(new Error(`unexpected invoke ${cmd}`));
    });

    const pending = useCameraStore.getState().addCamera(camera({ id: "cam-1", source_name: "Draft" }));
    await Promise.resolve();
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", source_name: "Late echo" }));
    expect(useCameraStore.getState().cameras.map((item) => item.id)).toEqual(["cam-1"]);

    resolveAdd(created);
    const result = await pending;

    expect(result).toEqual(created);
    const state = useCameraStore.getState();
    expect(state.cameras).toHaveLength(1);
    expect(state.cameras[0]).toMatchObject({ id: "cam-1", source_name: "Readded" });
  });

  it("inserts a new CAMERA_ADDED id", () => {
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-new", source_name: "New cam" }));

    expect(useCameraStore.getState().cameras.map((item) => [item.id, item.source_name])).toEqual([
      ["cam-new", "New cam"],
    ]);
  });

  it("inserts a CAMERA_UPDATED for an unknown camera before any load", () => {
    expect(useCameraStore.getState().cameras).toEqual([]);

    emit(EVENTS.CAMERA_UPDATED, camera({ id: "cam-before-load", source_name: "Early" }));

    expect(useCameraStore.getState().cameras).toEqual([
      camera({ id: "cam-before-load", source_name: "Early" }),
    ]);
  });

  it("applies CAMERA_UPDATED to a removed camera restored by fetchCameras", async () => {
    const id = "cam-imported";
    emit(EVENTS.CAMERA_ADDED, camera({ id, source_name: "Original" }));
    useCameraStore.getState().removeCameraLocal(id);
    expect(useCameraStore.getState().cameras).toEqual([]);

    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_cameras") return Promise.resolve([camera({ id, source_name: "Imported" })]);
      return Promise.reject(new Error("unexpected invoke " + cmd));
    });
    await useCameraStore.getState().fetchCameras();
    expect(useCameraStore.getState().cameras.map((item) => item.source_name)).toEqual(["Imported"]);

    emit(EVENTS.CAMERA_UPDATED, camera({ id, source_name: "Updated" }));

    expect(useCameraStore.getState().cameras.map((item) => [item.id, item.source_name])).toEqual([
      [id, "Updated"],
    ]);
  });

  it("ignores a late CAMERA_SELECTED for a removed camera and keeps the active camera unchanged", async () => {
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", is_active: true }));
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-2" }));
    useCameraStore.getState().removeCameraLocal("cam-1");
    useCameraStore.getState().applyActiveCameraId("cam-2");
    h.invoke.mockResolvedValue(undefined);

    emit(EVENTS.CAMERA_SELECTED, "cam-1");
    await settleSpawnedConnect();

    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBe("cam-2");
    expect(state.cameras.find((item) => item.id === "cam-2")?.is_active).toBe(true);
    expect(state.cameras.some((item) => item.id === "cam-1")).toBe(false);
  });

  it("does not probe control for a late CAMERA_SELECTED of a removed (tombstoned, absent) id", async () => {
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", is_active: true }));
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-2" }));
    useCameraStore.getState().removeCameraLocal("cam-1");
    useCameraStore.getState().applyActiveCameraId("cam-2");
    h.invoke.mockResolvedValue(undefined);

    emit(EVENTS.CAMERA_SELECTED, "cam-1");
    await settleSpawnedConnect();

    expect(h.invoke).not.toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
  });

  it("probes control for a CAMERA_SELECTED of a present id", async () => {
    useCameraStore.getState().upsertCamera(camera({ id: "cam-1" }));
    h.invoke.mockResolvedValue(undefined);

    emit(EVENTS.CAMERA_SELECTED, "cam-1");
    await settleSpawnedConnect();

    expect(h.invoke).toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
  });

  it("applies selection but does not probe control when probeControl is false", async () => {
    h.eventHandlers.clear();
    useCameraEvents({ probeControl: false });
    useCameraStore.getState().upsertCamera(camera({ id: "cam-1" }));
    h.invoke.mockResolvedValue(undefined);

    emit(EVENTS.CAMERA_SELECTED, "cam-1");
    await settleSpawnedConnect();

    expect(useCameraStore.getState().activeCameraId).toBe("cam-1");
    expect(h.invoke).not.toHaveBeenCalledWith("connect_camera", { id: "cam-1" });
  });

  it("probes control for a CAMERA_SELECTED of an unknown, non-tombstoned id before load", async () => {
    useCameraStore.setState({ cameras: [], activeCameraId: null });
    h.invoke.mockResolvedValue(undefined);

    emit(EVENTS.CAMERA_SELECTED, "cam-preload");
    await settleSpawnedConnect();

    expect(useCameraStore.getState().activeCameraId).toBe("cam-preload");
    expect(h.invoke).toHaveBeenCalledWith("connect_camera", { id: "cam-preload" });
  });

  it("applies a normal select of a present camera and updates is_active", () => {
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true }), camera({ id: "cam-2" })],
      activeCameraId: "cam-1",
    });

    useCameraStore.getState().applyActiveCameraId("cam-2");

    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBe("cam-2");
    expect(state.cameras.find((item) => item.id === "cam-1")?.is_active).toBe(false);
    expect(state.cameras.find((item) => item.id === "cam-2")?.is_active).toBe(true);
  });

  it("applies select of an unknown, non-tombstoned id before camera load", () => {
    useCameraStore.setState({ cameras: [], activeCameraId: null });

    useCameraStore.getState().applyActiveCameraId("cam-preload");

    const state = useCameraStore.getState();
    expect(state.activeCameraId).toBe("cam-preload");
    expect(state.cameras).toEqual([]);
  });

  it("keeps a failed re-add tombstoned so a later CAMERA_ADDED echo is ignored", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const draft = camera({ id: "cam-1", source_name: "Draft" });
    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", source_name: "First" }));
    useCameraStore.getState().removeCameraLocal("cam-1");
    h.invoke.mockRejectedValue(dto);

    const result = await useCameraStore.getState().addCamera(draft);

    expect(result).toBeNull();
    expect(useCameraStore.getState().cameras).toEqual([]);

    emit(EVENTS.CAMERA_ADDED, camera({ id: "cam-1", source_name: "Late echo" }));

    expect(useCameraStore.getState().cameras).toEqual([]);
    errorSpy.mockRestore();
  });
});
