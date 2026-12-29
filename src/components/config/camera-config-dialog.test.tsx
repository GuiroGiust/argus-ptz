// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import type { CameraSource, DiscoveredDevice } from "../../lib/constants";

const NIL_UUID = "00000000-0000-0000-0000-000000000000";

const tauri = vi.hoisted(() => ({
  addCamera: vi.fn(),
  updateCamera: vi.fn(),
  clearActiveCamera: vi.fn(),
  stopVideoPreview: vi.fn(),
  testControlConnection: vi.fn(),
  getErrorMessage: (error: unknown) => {
    if (error instanceof Error) return error.message;
    if (typeof error === "string") return error;
    return "Unknown error";
  },
}));

const cameraBag = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  const notify = () => {
    listeners.forEach((listener) => listener());
  };
  const state = {
    cameras: [] as CameraSource[],
    error: null as string | null,
    activeCameraId: null as string | null,
    fetchCameras: vi.fn(async () => {}),
    addCamera: vi.fn(async (source: CameraSource): Promise<CameraSource | null> => {
      try {
        const created = (await tauri.addCamera(source)) as CameraSource;
        state.cameras = [...state.cameras, created];
        state.error = null;
        notify();
        return created;
      } catch (err) {
        state.error = tauri.getErrorMessage(err);
        notify();
        return null;
      }
    }),
    updateCamera: vi.fn(async (source: CameraSource): Promise<boolean> => {
      state.error = null;
      notify();
      try {
        await tauri.updateCamera(source);
        state.cameras = state.cameras.map((camera) =>
          camera.id === source.id ? source : camera,
        );
        notify();
        return true;
      } catch (err) {
        state.error = tauri.getErrorMessage(err);
        notify();
        return false;
      }
    }),
    removeCamera: vi.fn(async (id: string): Promise<boolean> => {
      state.cameras = state.cameras.filter((camera) => camera.id !== id);
      notify();
      return true;
    }),
    clearActiveCamera: vi.fn(async () => {
      await tauri.clearActiveCamera();
      state.activeCameraId = null;
      state.cameras = state.cameras.map((camera) => ({ ...camera, is_active: false }));
      state.error = null;
      notify();
    }),
    clearError: vi.fn(() => {
      if (state.error !== null) {
        state.error = null;
        notify();
      }
    }),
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

const discoveryState = vi.hoisted(() => ({
  devices: [] as DiscoveredDevice[],
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => []),
  Channel: class Channel {},
}));

vi.mock("../../hooks/use-tauri", () => ({
  useTauri: () => tauri,
}));

vi.mock("../../hooks/use-discovery-events", () => ({
  useDiscoveryEvents: () => {},
}));

vi.mock("../../stores/camera-store", async () => {
  const { useSyncExternalStore } = await import("react");
  const useCameraStore = Object.assign(
    (sel: (state: typeof cameraBag.state) => unknown) =>
      useSyncExternalStore(
        cameraBag.subscribe,
        () => sel(cameraBag.state),
        () => sel(cameraBag.state),
      ),
    { getState: () => cameraBag.state },
  );
  return { useCameraStore };
});

vi.mock("../../stores/discovery-store", () => ({
  useDiscoveryStore: (sel: (state: typeof discoveryState) => unknown) =>
    sel(discoveryState),
}));

// Discovery owns a scan lifecycle and calls store.getState().cleanup() on unmount.
vi.mock("./discovery-panel", () => ({
  DiscoveryPanel: ({ onSelectDevice }: { onSelectDevice: (id: string) => void }) => (
    <button
      type="button"
      data-testid="discovery-panel"
      onClick={() => onSelectDevice("dev-1")}
    />
  ),
}));

// The real form disables Test Video for non-UVC, so the dialog's isUvcProtocol
// refusal never runs. This stand-in still shows the video fields the dialog fills.
vi.mock("./video-connection-form", () => ({
  VideoConnectionForm: ({
    value,
    onChange,
    onTestConnection,
    testResult,
    uvc,
  }: {
    value: { protocol: string; source_name: string; url: string };
    onChange: (value: { protocol: string; source_name: string; url: string }) => void;
    onTestConnection?: () => void;
    testResult?: string | null;
    uvc?: { device_name?: string };
  }) => (
    <div>
      <h3>Video Connection</h3>
      <select
        aria-label="Video protocol"
        value={value.protocol}
        onChange={(e) => onChange({ ...value, protocol: e.target.value })}
      >
        <option value="Uvc">UVC</option>
        <option value="Ndi">NDI</option>
        <option value="usb">usb</option>
        <option value="webcam">webcam</option>
        <option value="Rtmp">RTMP</option>
      </select>
      <input
        aria-label="Video source"
        placeholder="Friendly label in the grid"
        value={value.source_name}
        onChange={(e) => onChange({ ...value, source_name: e.target.value })}
      />
      {uvc?.device_name ? <span>Bound to name: {uvc.device_name}</span> : null}
      <button type="button" onClick={onTestConnection}>
        Test Video
      </button>
      {testResult ? <p>{testResult}</p> : null}
    </div>
  ),
}));

// The live preview opens a Tauri channel and also stops itself, which would
// hide the panel's own stopVideoPreview calls.
vi.mock("./video-test-preview", () => ({
  VideoTestPreview: ({ active }: { active: boolean }) =>
    active ? <div data-testid="video-preview" /> : null,
}));

// The real panel hides itself when no device is selected, which masks the
// parent's isUvcProtocol gate. Invoke probing is not what these tests cover.
vi.mock("../uvc/uvc-image-panel", () => ({
  UvcImagePanel: () => <section>UVC image</section>,
}));

import { CameraConfigPanel } from "./camera-config-dialog";
import { useToastStore } from "../../stores/toast-store";

function makeCamera(
  overrides: Partial<Omit<CameraSource, "video" | "control" | "uvc">> & {
    video?: Partial<CameraSource["video"]>;
    control?: Partial<CameraSource["control"]>;
    uvc?: Partial<CameraSource["uvc"]>;
  } = {},
): CameraSource {
  const base: CameraSource = {
    id: "11111111-1111-1111-1111-111111111111",
    source_name: "Stage Left",
    video: {
      protocol: "Ndi",
      source_name: "STAGE-LEFT (hall)",
      url: "STAGE-LEFT (hall)",
    },
    control: {
      protocol: "ViscaUdp",
      ip_address: "192.168.1.50",
      port: 52381,
      serial_port: "",
      default_pan_tilt_speed: 0.3,
      default_zoom_speed: 0.5,
      uvc_device_name: "",
      uvc_device_index: 0,
    },
    uvc: {
      device_index: 0,
      device_name: "",
      width: 1920,
      height: 1080,
      frame_rate: 30,
    },
    presets: [],
    preset_offset: [0, 0, 0],
    status: "Connected",
    is_active: false,
  };
  return {
    ...base,
    ...overrides,
    video: { ...base.video, ...overrides.video },
    control: { ...base.control, ...overrides.control },
    uvc: { ...base.uvc, ...overrides.uvc },
  };
}

function SettingsRoute({ open }: { open: boolean }) {
  return open ? <CameraConfigPanel /> : <div>Settings closed</div>;
}

function cameraSelect(): HTMLSelectElement {
  const select = screen.getAllByRole("combobox").find((el) =>
    [...(el as HTMLSelectElement).options].some(
      (option) => option.textContent === "— New / None —",
    ),
  );
  if (!(select instanceof HTMLSelectElement)) {
    throw new Error("camera select not found");
  }
  return select;
}

function videoProtocolSelect(): HTMLSelectElement {
  const heading = screen.getByRole("heading", { name: "Video Connection" });
  const select = heading.parentElement?.querySelector("select");
  if (!(select instanceof HTMLSelectElement)) {
    throw new Error("video protocol select not found");
  }
  return select;
}

function controlProtocolSelect(): HTMLSelectElement {
  const select = screen.getAllByRole("combobox").find((el) =>
    [...(el as HTMLSelectElement).options].some((option) => option.value === "ViscaUdp"),
  );
  if (!(select instanceof HTMLSelectElement)) {
    throw new Error("control protocol select not found");
  }
  return select;
}

async function flush() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

async function renderPanel() {
  const view = render(<CameraConfigPanel />);
  await flush();
  return view;
}

beforeEach(() => {
  cameraBag.state.cameras = [];
  cameraBag.state.error = null;
  cameraBag.state.activeCameraId = null;
  discoveryState.devices = [];
  for (const toast of [...useToastStore.getState().toasts]) {
    useToastStore.getState().dismiss(toast.id);
  }
  tauri.clearActiveCamera.mockResolvedValue(undefined);
  tauri.addCamera.mockImplementation(async (source: CameraSource) => ({
    ...source,
    id: "99999999-9999-9999-9999-999999999999",
  }));
  tauri.updateCamera.mockResolvedValue(undefined);
  tauri.stopVideoPreview.mockResolvedValue(undefined);
  tauri.testControlConnection.mockResolvedValue("OK");
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("CameraConfigPanel", () => {
  it("opens the settings panel and closes it", async () => {
    const view = render(<SettingsRoute open />);
    await flush();

    expect(screen.getByRole("heading", { name: "Settings" })).toBeTruthy();
    expect(cameraSelect()).toBeTruthy();
    expect(screen.getByTestId("discovery-panel")).toBeTruthy();

    view.rerender(<SettingsRoute open={false} />);

    expect(screen.queryByRole("heading", { name: "Settings" })).toBeNull();
    expect(screen.getByText("Settings closed")).toBeTruthy();
  });

  it("closing the panel stops the video preview", async () => {
    const view = render(<SettingsRoute open />);
    await flush();

    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    expect(screen.getByTestId("video-preview")).toBeTruthy();
    expect(tauri.stopVideoPreview).not.toHaveBeenCalled();

    view.rerender(<SettingsRoute open={false} />);

    expect(tauri.stopVideoPreview).toHaveBeenCalledTimes(1);
  });

  it("selecting a camera populates the name, video, and control fields", async () => {
    const cam = makeCamera();
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });

    expect(cameraSelect().value).toBe(cam.id);
    expect(
      (screen.getByRole("option", { name: "Stage Left (ViscaUdp)" }) as HTMLOptionElement)
        .selected,
    ).toBe(true);
    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe(
      "Stage Left",
    );
    expect((screen.getByRole("textbox", { name: "Video source" }) as HTMLInputElement).value).toBe(
      "STAGE-LEFT (hall)",
    );
    expect(
      (screen.getByPlaceholderText("192.168.1.100") as HTMLInputElement).value,
    ).toBe("192.168.1.50");
    expect((screen.getByRole("spinbutton") as HTMLInputElement).value).toBe("52381");
    expect(screen.getByText("Connected")).toBeTruthy();
  });

  it("disables save without a selected camera and when the source name is empty", async () => {
    const cam = makeCamera();
    cameraBag.state.cameras = [cam];
    await renderPanel();

    expect(screen.getByRole("button", { name: "Delete" })).toHaveProperty("disabled", true);
    expect(screen.queryByRole("button", { name: "Add Camera" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Save Changes" })).toBeNull();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    expect(screen.getByRole("button", { name: "Save Changes" })).toHaveProperty(
      "disabled",
      false,
    );
    expect(screen.getByRole("button", { name: "Delete" })).toHaveProperty("disabled", false);

    fireEvent.change(cameraSelect(), { target: { value: "" } });
    expect(screen.queryByRole("button", { name: "Save Changes" })).toBeNull();
    expect(screen.getByRole("button", { name: "Delete" })).toHaveProperty("disabled", true);

    fireEvent.click(screen.getByRole("button", { name: "+ New" }));
    const add = screen.getByRole("button", { name: "Add Camera" });
    expect(add).toHaveProperty("disabled", true);
    expect(screen.getByRole("button", { name: "Delete" })).toHaveProperty("disabled", true);

    fireEvent.change(screen.getByPlaceholderText("My Camera"), {
      target: { value: "   " },
    });
    expect(add).toHaveProperty("disabled", true);

    fireEvent.change(screen.getByPlaceholderText("My Camera"), {
      target: { value: "Booth Cam" },
    });
    expect(add).toHaveProperty("disabled", false);
  });

  it("save calls the api with the edited source", async () => {
    const cam = makeCamera();
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.click(screen.getByRole("button", { name: "+ New" }));
    fireEvent.change(screen.getByPlaceholderText("My Camera"), {
      target: { value: "  Booth Cam  " },
    });
    fireEvent.change(screen.getByPlaceholderText("Friendly label in the grid"), {
      target: { value: "Logi C920" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Add Camera" }));
    await flush();

    expect(tauri.addCamera).toHaveBeenCalledTimes(1);
    const created = tauri.addCamera.mock.calls[0][0] as CameraSource;
    expect(created.id).toBe(NIL_UUID);
    expect(created.source_name).toBe("Booth Cam");
    expect(created.video).toMatchObject({ protocol: "Uvc", source_name: "Logi C920" });
    expect(screen.getByRole("button", { name: "Save Changes" })).toBeTruthy();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.change(screen.getByPlaceholderText("My Camera"), {
      target: { value: "Stage Left 2" },
    });
    fireEvent.change(screen.getByPlaceholderText("192.168.1.100"), {
      target: { value: "10.0.0.8" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save Changes" }));
    await flush();

    expect(tauri.updateCamera).toHaveBeenCalledTimes(1);
    const saved = tauri.updateCamera.mock.calls[0][0] as CameraSource;
    expect(saved.id).toBe(cam.id);
    expect(saved.source_name).toBe("Stage Left 2");
    expect(saved.video).toMatchObject({
      protocol: "Ndi",
      source_name: "STAGE-LEFT (hall)",
    });
    expect(saved.control).toMatchObject({
      protocol: "ViscaUdp",
      ip_address: "10.0.0.8",
      port: 52381,
    });
  });

  it("shows the error when save is rejected", async () => {
    const cam = makeCamera();
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.change(screen.getByPlaceholderText("My Camera"), {
      target: { value: "Renamed" },
    });
    tauri.updateCamera.mockRejectedValueOnce(new Error("camera name taken"));
    fireEvent.click(screen.getByRole("button", { name: "Save Changes" }));

    expect(await screen.findByText("camera name taken")).toBeTruthy();
    expect(screen.getByPlaceholderText("My Camera")).toHaveProperty("value", "Renamed");
  });

  it("picking a discovered device clears the store error", async () => {
    discoveryState.devices = [
      { id: "dev-1", name: "Cam X", protocol: "ViscaUdp", address: "10.0.0.5", port: 52381 },
    ];
    await renderPanel();

    fireEvent.click(screen.getByRole("button", { name: "+ New" }));
    act(() => {
      cameraBag.state.error = "save failed";
      cameraBag.notify();
    });
    expect(screen.getByText("save failed")).toBeTruthy();

    fireEvent.click(screen.getByTestId("discovery-panel"));

    expect(screen.queryByText("save failed")).toBeNull();
    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe("Cam X");
  });

  it("selecting another camera still clears the store error", async () => {
    const cam = makeCamera();
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.click(screen.getByRole("button", { name: "+ New" }));
    act(() => {
      cameraBag.state.error = "save failed";
      cameraBag.notify();
    });
    expect(screen.getByText("save failed")).toBeTruthy();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });

    expect(screen.queryByText("save failed")).toBeNull();
  });

  it("shows the error when the control connection test is rejected", async () => {
    const cam = makeCamera();
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    tauri.testControlConnection.mockRejectedValueOnce(new Error("timeout"));
    fireEvent.click(screen.getByRole("button", { name: "Test Connection" }));

    expect(await screen.findByText("Failed: timeout")).toBeTruthy();
  });

  it("stopping an active test stops the video preview", async () => {
    vi.useFakeTimers();
    await renderPanel();

    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    expect(screen.getByText("Opening preview…")).toBeTruthy();
    expect(screen.getByTestId("video-preview")).toBeTruthy();
    expect(tauri.stopVideoPreview).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    expect(screen.getByText("Preview stopped")).toBeTruthy();
    expect(screen.queryByTestId("video-preview")).toBeNull();
    expect(tauri.stopVideoPreview).toHaveBeenCalledTimes(1);

    await act(async () => {
      vi.advanceTimersByTime(1500);
    });
    expect(screen.queryByText("Preview stopped")).toBeNull();
  });

  it("shows UVC image controls for UVC protocols and not for others", async () => {
    const uvcCam = makeCamera({
      id: "uvc-cam",
      source_name: "Webcam",
      video: { protocol: "webcam", source_name: "Logi", url: "" },
      control: { protocol: "None" },
      uvc: { device_index: 1, device_name: "Logi" },
      status: "Disconnected",
    });
    const ndiCam = makeCamera({
      id: "ndi-cam",
      source_name: "Hall",
    });
    cameraBag.state.cameras = [uvcCam, ndiCam];
    await renderPanel();

    expect(screen.queryByText("UVC image")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "+ New" }));
    expect(screen.getByText("UVC image")).toBeTruthy();

    fireEvent.change(videoProtocolSelect(), { target: { value: "Ndi" } });
    expect(screen.queryByText("UVC image")).toBeNull();

    fireEvent.change(cameraSelect(), { target: { value: uvcCam.id } });
    expect(screen.getByText("UVC image")).toBeTruthy();
    expect(videoProtocolSelect().value).toBe("webcam");
    expect(screen.getByText("Bound to name: Logi")).toBeTruthy();

    fireEvent.change(cameraSelect(), { target: { value: ndiCam.id } });
    expect(screen.queryByText("UVC image")).toBeNull();
    expect(videoProtocolSelect().value).toBe("Ndi");
  });

  it("Test Video starts a UVC preview and rejects a non-UVC protocol", async () => {
    vi.useFakeTimers();
    const uvcCam = makeCamera({
      id: "uvc-cam",
      source_name: "Webcam",
      video: { protocol: "usb", source_name: "Logi", url: "" },
      control: { protocol: "None" },
      uvc: { device_index: 1, device_name: "Logi" },
    });
    const ndiCam = makeCamera({ id: "ndi-cam", source_name: "Hall" });
    cameraBag.state.cameras = [uvcCam, ndiCam];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: ndiCam.id } });
    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    expect(screen.getByText("Test Video only supports UVC")).toBeTruthy();
    expect(screen.queryByTestId("video-preview")).toBeNull();
    expect(tauri.stopVideoPreview).not.toHaveBeenCalled();

    await act(async () => {
      vi.advanceTimersByTime(2500);
    });
    expect(screen.queryByText("Test Video only supports UVC")).toBeNull();

    fireEvent.change(cameraSelect(), { target: { value: uvcCam.id } });
    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    expect(screen.getByText("Opening preview…")).toBeTruthy();
    expect(screen.getByTestId("video-preview")).toBeTruthy();
    expect(screen.queryByText("Test Video only supports UVC")).toBeNull();
  });

  it("double click Add Camera calls add_camera once", async () => {
    let resolveAdd: () => void = () => {};
    tauri.addCamera.mockImplementation(
      (source: CameraSource) =>
        new Promise<CameraSource>((resolve) => {
          resolveAdd = () =>
            resolve({
              ...source,
              id: "99999999-9999-9999-9999-999999999999",
            });
        }),
    );

    await renderPanel();
    fireEvent.click(screen.getByRole("button", { name: "+ New" }));
    fireEvent.change(screen.getByPlaceholderText("My Camera"), {
      target: { value: "Booth Cam" },
    });

    const add = screen.getByRole("button", { name: "Add Camera" });
    expect(add).toHaveProperty("disabled", false);
    fireEvent.click(add);
    expect(tauri.addCamera).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Add Camera" })).toHaveProperty(
      "disabled",
      true,
    );

    fireEvent.click(screen.getByRole("button", { name: "Add Camera" }));
    expect(tauri.addCamera).toHaveBeenCalledTimes(1);

    await act(async () => {
      resolveAdd();
    });
    await flush();

    expect(tauri.addCamera).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: "Add Camera" })).toBeNull();
    expect(screen.getByRole("button", { name: "Save Changes" })).toHaveProperty(
      "disabled",
      false,
    );
  });

  it("selecting another camera stops an active preview", async () => {
    const camA = makeCamera({
      id: "cam-a",
      source_name: "Cam A",
      video: { protocol: "Uvc", source_name: "Cam A", url: "" },
      control: { protocol: "None" },
    });
    const camB = makeCamera({
      id: "cam-b",
      source_name: "Cam B",
    });
    cameraBag.state.cameras = [camA, camB];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: camA.id } });
    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    expect(screen.getByTestId("video-preview")).toBeTruthy();
    expect(tauri.stopVideoPreview).not.toHaveBeenCalled();

    fireEvent.change(cameraSelect(), { target: { value: camB.id } });
    expect(tauri.stopVideoPreview).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("video-preview")).toBeNull();
  });

  it("delete stops an active preview", async () => {
    const cam = makeCamera({
      id: "cam-a",
      source_name: "Cam A",
      video: { protocol: "Uvc", source_name: "Cam A", url: "" },
      control: { protocol: "None" },
    });
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    expect(screen.getByTestId("video-preview")).toBeTruthy();
    expect(tauri.stopVideoPreview).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(tauri.stopVideoPreview).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("video-preview")).toBeNull();
  });

  it("failed delete keeps the camera selected and its edits", async () => {
    const cam = makeCamera({ id: "cam-a", source_name: "Cam A" });
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.change(screen.getByPlaceholderText("My Camera"), {
      target: { value: "Unsaved name" },
    });
    cameraBag.state.removeCamera.mockImplementationOnce(async () => {
      cameraBag.state.error = "camera is busy";
      return false;
    });

    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await flush();

    expect(cameraBag.state.removeCamera).toHaveBeenCalledWith(cam.id);
    expect(cameraSelect().value).toBe(cam.id);
    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe(
      "Unsaved name",
    );
    expect(screen.queryByRole("button", { name: "Add Camera" })).toBeNull();
  });

  it("successful delete resets to a new blank form", async () => {
    const cam = makeCamera({ id: "cam-a", source_name: "Cam A" });
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await flush();

    expect(cameraBag.state.removeCamera).toHaveBeenCalledWith(cam.id);
    expect(cameraSelect().value).toBe("");
    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe("");
    expect(screen.getByRole("button", { name: "Add Camera" })).toBeTruthy();
  });

  it("a second control test result is not cleared by the first test timer", async () => {
    vi.useFakeTimers();
    const cam = makeCamera();
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    tauri.testControlConnection.mockResolvedValueOnce("Result A");
    fireEvent.click(screen.getByRole("button", { name: "Test Connection" }));
    await flush();
    expect(screen.getByText("Result A")).toBeTruthy();

    await act(async () => {
      vi.advanceTimersByTime(3000);
    });

    tauri.testControlConnection.mockResolvedValueOnce("Result B");
    fireEvent.click(screen.getByRole("button", { name: "Test Connection" }));
    await flush();
    expect(screen.getByText("Result B")).toBeTruthy();

    await act(async () => {
      vi.advanceTimersByTime(2500);
    });
    expect(screen.getByText("Result B")).toBeTruthy();
    expect(screen.queryByText("Result A")).toBeNull();
  });

  it("control test result is dropped after switching camera", async () => {
    const camA = makeCamera({ id: "cam-a", source_name: "Cam A" });
    const camB = makeCamera({
      id: "cam-b",
      source_name: "Cam B",
      control: { ip_address: "10.0.0.2", port: 1259 },
    });
    cameraBag.state.cameras = [camA, camB];
    await renderPanel();

    let resolveTest: (value: string) => void = () => {};
    tauri.testControlConnection.mockImplementation(
      () =>
        new Promise<string>((resolve) => {
          resolveTest = resolve;
        }),
    );

    fireEvent.change(cameraSelect(), { target: { value: camA.id } });
    fireEvent.click(screen.getByRole("button", { name: "Test Connection" }));
    expect(screen.getByText("Testing...")).toBeTruthy();

    fireEvent.change(cameraSelect(), { target: { value: camB.id } });
    expect(screen.queryByText("Testing...")).toBeNull();

    await act(async () => {
      resolveTest("OK late");
    });
    await flush();

    expect(screen.queryByText("OK late")).toBeNull();
    expect(screen.queryByText("Testing...")).toBeNull();
  });

  it("invalid port draft on A does not carry to B with identical control", async () => {
    const camA = makeCamera({ id: "cam-a", source_name: "Cam A" });
    const camB = makeCamera({ id: "cam-b", source_name: "Cam B" });
    cameraBag.state.cameras = [camA, camB];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: camA.id } });
    fireEvent.change(screen.getByRole("spinbutton", { name: "Port" }), {
      target: { value: "70000" },
    });
    expect(screen.getByText("Port must be 1-65535")).toBeTruthy();

    fireEvent.change(cameraSelect(), { target: { value: camB.id } });

    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe("Cam B");
    expect(screen.getByRole("spinbutton", { name: "Port" })).toHaveProperty("value", "52381");
    expect(screen.queryByText("Port must be 1-65535")).toBeNull();
    expect(camA.control.port).toBe(52381);
    expect(camB.control.port).toBe(52381);
  });

  it("New camera after an invalid draft shows an empty/default port and no error", async () => {
    const cam = makeCamera({ id: "cam-a", source_name: "Cam A" });
    cameraBag.state.cameras = [cam];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.change(screen.getByRole("spinbutton", { name: "Port" }), {
      target: { value: "70000" },
    });
    expect(screen.getByText("Port must be 1-65535")).toBeTruthy();
    expect(cam.control.port).toBe(52381);

    fireEvent.click(screen.getByRole("button", { name: "+ New" }));
    expect(screen.queryByText("Port must be 1-65535")).toBeNull();
    expect(screen.queryByRole("spinbutton", { name: "Port" })).toBeNull();

    fireEvent.change(controlProtocolSelect(), { target: { value: "ViscaUdp" } });
    expect(screen.getByRole("spinbutton", { name: "Port" })).toHaveProperty("value", "52381");
    expect(screen.queryByText("Port must be 1-65535")).toBeNull();
  });

  it("a save failure that lands after selecting another camera is not shown on the new camera", async () => {
    const camA = makeCamera({ id: "cam-a", source_name: "Cam A" });
    const camB = makeCamera({ id: "cam-b", source_name: "Cam B" });
    cameraBag.state.cameras = [camA, camB];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: camA.id } });
    let rejectSave: (err: Error) => void = () => {};
    tauri.updateCamera.mockImplementationOnce(
      () =>
        new Promise<void>((_resolve, reject) => {
          rejectSave = reject;
        }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save Changes" }));
    fireEvent.change(cameraSelect(), { target: { value: camB.id } });

    await act(async () => {
      rejectSave(new Error("save failed late"));
    });
    await flush();

    expect(screen.queryByText("save failed late")).toBeNull();
    expect(cameraSelect().value).toBe(camB.id);
    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe("Cam B");
  });

  it("a successful add that lands after selecting another camera does not replace that selection", async () => {
    const camB = makeCamera({ id: "cam-b", source_name: "Cam B" });
    cameraBag.state.cameras = [camB];
    await renderPanel();

    fireEvent.click(screen.getByRole("button", { name: "+ New" }));
    fireEvent.change(screen.getByPlaceholderText("My Camera"), {
      target: { value: "Late Add" },
    });
    let resolveAdd: (value: CameraSource) => void = () => {};
    tauri.addCamera.mockImplementationOnce(
      () =>
        new Promise<CameraSource>((resolve) => {
          resolveAdd = resolve;
        }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Add Camera" }));
    fireEvent.change(cameraSelect(), { target: { value: camB.id } });

    await act(async () => {
      resolveAdd(makeCamera({ id: "created-late", source_name: "Late Add" }));
    });
    await flush();

    expect(cameraSelect().value).toBe(camB.id);
    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe("Cam B");
  });

  it("a successful delete that lands after selecting another camera does not reset that selection", async () => {
    const camA = makeCamera({ id: "cam-a", source_name: "Cam A" });
    const camB = makeCamera({ id: "cam-b", source_name: "Cam B" });
    cameraBag.state.cameras = [camA, camB];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: camA.id } });
    let resolveDelete: () => void = () => {};
    cameraBag.state.removeCamera.mockImplementationOnce(
      (id: string) =>
        new Promise<boolean>((resolve) => {
          resolveDelete = () => {
            cameraBag.state.cameras = cameraBag.state.cameras.filter((c) => c.id !== id);
            cameraBag.notify();
            resolve(true);
          };
        }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    fireEvent.change(cameraSelect(), { target: { value: camB.id } });

    await act(async () => {
      resolveDelete();
    });
    await flush();

    expect(cameraSelect().value).toBe(camB.id);
    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe("Cam B");
    expect(screen.queryByRole("button", { name: "Add Camera" })).toBeNull();
  });

  it("a failed delete that lands after selecting another camera is not shown on the new camera", async () => {
    const camA = makeCamera({ id: "cam-a", source_name: "Cam A" });
    const camB = makeCamera({ id: "cam-b", source_name: "Cam B" });
    cameraBag.state.cameras = [camA, camB];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: camA.id } });
    let settleDelete: () => void = () => {};
    cameraBag.state.removeCamera.mockImplementationOnce(
      () =>
        new Promise<boolean>((resolve) => {
          settleDelete = () => {
            cameraBag.state.error = "delete failed late";
            cameraBag.notify();
            resolve(false);
          };
        }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    fireEvent.change(cameraSelect(), { target: { value: camB.id } });

    await act(async () => {
      settleDelete();
    });
    await flush();

    expect(screen.queryByText("delete failed late")).toBeNull();
    expect(cameraSelect().value).toBe(camB.id);
    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe("Cam B");
  });

  it("a late successful update does not clear an unrelated store error", async () => {
    const camA = makeCamera({ id: "cam-a", source_name: "Cam A" });
    const camB = makeCamera({ id: "cam-b", source_name: "Cam B" });
    cameraBag.state.cameras = [camA, camB];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: camA.id } });
    let resolveSave: () => void = () => {};
    tauri.updateCamera.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveSave = resolve;
        }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save Changes" }));
    fireEvent.change(cameraSelect(), { target: { value: camB.id } });

    await act(async () => {
      cameraBag.state.error = "connect failed";
      cameraBag.notify();
      resolveSave();
    });
    await flush();

    expect(screen.getByText("connect failed")).toBeTruthy();
    expect(cameraSelect().value).toBe(camB.id);
  });

  it("a late failed update still clears its own error", async () => {
    const camA = makeCamera({ id: "cam-a", source_name: "Cam A" });
    const camB = makeCamera({ id: "cam-b", source_name: "Cam B" });
    cameraBag.state.cameras = [camA, camB];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: camA.id } });
    let rejectSave: (err: Error) => void = () => {};
    tauri.updateCamera.mockImplementationOnce(
      () =>
        new Promise<void>((_resolve, reject) => {
          rejectSave = reject;
        }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save Changes" }));
    fireEvent.change(cameraSelect(), { target: { value: camB.id } });

    await act(async () => {
      rejectSave(new Error("save failed late"));
    });
    await flush();

    expect(screen.queryByText("save failed late")).toBeNull();
    expect(cameraSelect().value).toBe(camB.id);
  });

  it("a save failure on the same camera still shows", async () => {
    const camA = makeCamera({ id: "cam-a", source_name: "Cam A" });
    cameraBag.state.cameras = [camA];
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: camA.id } });
    fireEvent.change(screen.getByPlaceholderText("My Camera"), {
      target: { value: "Edited Name" },
    });
    let rejectSave: (err: Error) => void = () => {};
    tauri.updateCamera.mockImplementationOnce(
      () =>
        new Promise<void>((_resolve, reject) => {
          rejectSave = reject;
        }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save Changes" }));

    await act(async () => {
      rejectSave(new Error("save failed"));
    });
    await flush();

    expect(screen.getByText("save failed")).toBeTruthy();
    expect((screen.getByPlaceholderText("My Camera") as HTMLInputElement).value).toBe(
      "Edited Name",
    );
  });
});

describe("Test Video deactivates the active camera", () => {
  function activeUvcCamera() {
    return makeCamera({
      id: "cam-active",
      source_name: "Cam Active",
      video: { protocol: "Uvc", source_name: "Cam Active", url: "" },
      control: { protocol: "None" },
      is_active: true,
    });
  }

  it("clears the active camera when starting a preview on it", async () => {
    const cam = activeUvcCamera();
    cameraBag.state.cameras = [cam];
    cameraBag.state.activeCameraId = cam.id;
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    await flush();

    expect(tauri.clearActiveCamera).toHaveBeenCalledTimes(1);
    expect(cameraBag.state.activeCameraId).toBeNull();
    expect(screen.getByTestId("video-preview")).toBeTruthy();
  });

  it("does not clear when starting a preview on a non-active camera", async () => {
    const cam = activeUvcCamera();
    cameraBag.state.cameras = [cam];
    cameraBag.state.activeCameraId = "some-other-camera";
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    await flush();

    expect(tauri.clearActiveCamera).not.toHaveBeenCalled();
    expect(screen.getByTestId("video-preview")).toBeTruthy();
  });

  it("does not clear again when stopping the preview", async () => {
    const cam = activeUvcCamera();
    cameraBag.state.cameras = [cam];
    cameraBag.state.activeCameraId = cam.id;
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    await flush();
    expect(tauri.clearActiveCamera).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    await flush();

    expect(tauri.clearActiveCamera).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("video-preview")).toBeNull();
  });

  it("pushes an error toast when clearing fails and still starts the preview", async () => {
    const cam = activeUvcCamera();
    cameraBag.state.cameras = [cam];
    cameraBag.state.activeCameraId = cam.id;
    tauri.clearActiveCamera.mockRejectedValueOnce(new Error("ipc down"));
    await renderPanel();

    fireEvent.change(cameraSelect(), { target: { value: cam.id } });
    fireEvent.click(screen.getByRole("button", { name: "Test Video" }));
    await flush();

    expect(screen.getByTestId("video-preview")).toBeTruthy();
    expect(
      useToastStore.getState().toasts.some(
        (toast) => toast.kind === "error" && toast.message.includes("ipc down"),
      ),
    ).toBe(true);
  });
});
