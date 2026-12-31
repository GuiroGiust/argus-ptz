// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { CameraDisconnectButton } from "./camera-disconnect-button";
import type { CameraSource } from "../../lib/constants";
import { resetCameraStoreModuleStateForTests, useCameraStore } from "../../stores/camera-store";

const globals = globalThis as typeof globalThis & {
  IS_REACT_ACT_ENVIRONMENT?: boolean;
};
globals.IS_REACT_ACT_ENVIRONMENT = true;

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

function flush() {
  return act(async () => {});
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

let container: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
let originalDisconnect: (id: string) => Promise<void>;

beforeEach(() => {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  originalDisconnect = useCameraStore.getState().disconnectCamera;
  resetCameraStoreModuleStateForTests();
  useCameraStore.setState({
    cameras: [],
    activeCameraId: null,
    loading: false,
    error: null,
  });
});

afterEach(async () => {
  await act(async () => {
    root.unmount();
  });
  container.remove();
  useCameraStore.setState({
    cameras: [],
    activeCameraId: null,
    loading: false,
    error: null,
    disconnectCamera: originalDisconnect,
  });
});

function renderButton() {
  act(() => {
    root.render(createElement(CameraDisconnectButton));
  });
}

function button(): HTMLButtonElement {
  const el = container.querySelector("button");
  if (!(el instanceof HTMLButtonElement)) throw new Error("button not found");
  return el;
}

describe("CameraDisconnectButton", () => {
  it("disconnect calls disconnectCamera with the active id", async () => {
    const disconnect = vi.fn(async () => {});
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true, status: "Connected" })],
      activeCameraId: "cam-1",
      disconnectCamera: disconnect,
    });

    renderButton();
    await act(async () => {
      button().click();
    });
    await flush();

    expect(disconnect).toHaveBeenCalledTimes(1);
    expect(disconnect).toHaveBeenCalledWith("cam-1");
  });

  it("disabled with no active camera", async () => {
    const disconnect = vi.fn(async () => {});
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", status: "Connected" })],
      activeCameraId: null,
      disconnectCamera: disconnect,
    });

    renderButton();

    expect(button().disabled).toBe(true);
    await act(async () => {
      button().click();
    });
    expect(disconnect).not.toHaveBeenCalled();
  });

  it("disabled when active camera is Disconnected", async () => {
    const disconnect = vi.fn(async () => {});
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true, status: "Disconnected" })],
      activeCameraId: "cam-1",
      disconnectCamera: disconnect,
    });

    renderButton();

    expect(button().disabled).toBe(true);
    await act(async () => {
      button().click();
    });
    expect(disconnect).not.toHaveBeenCalled();
  });

  it("disabled while a disconnect is in flight and ignores a second click", async () => {
    const gate = deferred<void>();
    const disconnect = vi.fn(() => gate.promise);
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true, status: "Connected" })],
      activeCameraId: "cam-1",
      disconnectCamera: disconnect,
    });

    renderButton();
    await act(async () => {
      button().click();
    });

    expect(disconnect).toHaveBeenCalledTimes(1);
    expect(button().disabled).toBe(true);

    await act(async () => {
      button().click();
    });
    expect(disconnect).toHaveBeenCalledTimes(1);

    await act(async () => {
      gate.resolve();
    });
    await flush();

    expect(button().disabled).toBe(false);
  });

  it("no setState after unmount while disconnect is pending", async () => {
    const gate = deferred<void>();
    const disconnect = vi.fn(() => gate.promise);
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    useCameraStore.setState({
      cameras: [camera({ id: "cam-1", is_active: true, status: "Connected" })],
      activeCameraId: "cam-1",
      disconnectCamera: disconnect,
    });

    renderButton();
    await act(async () => {
      button().click();
    });
    expect(disconnect).toHaveBeenCalledTimes(1);

    await act(async () => {
      root.unmount();
    });

    await act(async () => {
      gate.resolve();
    });
    await flush();

    const messages = errorSpy.mock.calls.map((args) => args.join(" "));
    expect(messages.join("\n")).not.toMatch(/not wrapped in act/i);
    expect(messages.join("\n")).not.toMatch(/unmounted/i);
    errorSpy.mockRestore();
  });
});
