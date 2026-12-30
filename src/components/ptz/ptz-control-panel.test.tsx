// @vitest-environment jsdom
import { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import { EVENTS, type CameraProtocol, type CameraSource } from "../../lib/constants";
import { useCameraStore } from "../../stores/camera-store";
import { useControllerStore } from "../../stores/controller-store";
import { useHotkeyStore } from "../../stores/hotkey-store";
import { useUiStore } from "../../stores/ui-store";
import { PtzControlPanel } from "./ptz-control-panel";

const tauri = vi.hoisted(() => ({
  setManualPtzAxes: vi.fn<(pan: number, tilt: number, zoom: number) => Promise<void>>(),
  clearManualPtzAxes: vi.fn<() => Promise<void>>(),
  setUiPtzSpeedScale: vi.fn<(scale: number) => Promise<void>>(),
  sendPtzStop: vi.fn<() => Promise<void>>(),
  getLastPtzPose: vi.fn<
    (cameraId: string) => Promise<{ pan: number; tilt: number; zoom: number }>
  >(),
  dispatchButtonAction: vi.fn<(action: string) => Promise<void>>(),
}));

const speedEvents = vi.hoisted(() => ({
  event: "" as string,
  handler: null as ((scale: unknown) => void) | null,
}));

vi.mock("../../hooks/use-tauri", async () => {
  const { getErrorMessage } = await import("../../lib/error-message");
  return {
    useTauri: () => ({ ...tauri, getErrorMessage }),
  };
});

vi.mock("../../hooks/use-tauri-event", () => ({
  useTauriEvent: (event: string, handler: (payload: unknown) => void) => {
    speedEvents.event = event;
    speedEvents.handler = handler;
  },
}));

function camera(protocol: CameraProtocol): CameraSource {
  return {
    id: "cam-1",
    source_name: "Stage A",
    video: { protocol: "None", source_name: "", url: "" },
    control: {
      protocol,
      ip_address: "127.0.0.1",
      port: 52381,
      serial_port: "",
      default_pan_tilt_speed: 0.3,
      default_zoom_speed: 0.5,
    },
    uvc: { device_index: 0, width: 1280, height: 720, frame_rate: 30 },
    presets: [],
    preset_offset: [0, 0, 0],
    status: "Connected",
    is_active: true,
  };
}

function seed(protocol: CameraProtocol | null) {
  const cam = protocol ? camera(protocol) : null;
  useCameraStore.setState({
    cameras: cam ? [cam] : [],
    activeCameraId: cam ? cam.id : null,
    loading: false,
    error: null,
  });
  useControllerStore.setState({
    activeControllerId: "pad-1",
    activeProfileId: "desk",
    vendorAxisRests: { lt: -1, rt: -1 },
    speedAxisNames: { panTilt: "lt", zoom: "rt" },
    lastButtons: "A",
    lastCommand: "Home",
  });
  useUiStore.setState({
    ptzSpeedScale: 0.5,
    ptzPanelSplitPct: 38,
  });
  useHotkeyStore.setState({
    holdAxes: null,
    error: null,
    recordingAction: null,
  });
}

function resetTauri() {
  tauri.setManualPtzAxes.mockReset();
  tauri.setManualPtzAxes.mockResolvedValue(undefined);
  tauri.clearManualPtzAxes.mockReset();
  tauri.clearManualPtzAxes.mockResolvedValue(undefined);
  tauri.setUiPtzSpeedScale.mockReset();
  tauri.setUiPtzSpeedScale.mockResolvedValue(undefined);
  tauri.sendPtzStop.mockReset();
  tauri.sendPtzStop.mockResolvedValue(undefined);
  tauri.getLastPtzPose.mockReset();
  tauri.getLastPtzPose.mockResolvedValue({ pan: 1.25, tilt: -0.5, zoom: 0.333 });
  tauri.dispatchButtonAction.mockReset();
  tauri.dispatchButtonAction.mockResolvedValue(undefined);
  speedEvents.event = "";
  speedEvents.handler = null;
}

async function settle(ms = 0) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

function installSvgGeometry(svg: HTMLElement) {
  const width = Number(svg.getAttribute("width"));
  const height = Number(svg.getAttribute("height"));
  svg.setPointerCapture = () => {};
  svg.releasePointerCapture = () => {};
  svg.getBoundingClientRect = () =>
    ({
      x: 0,
      y: 0,
      left: 0,
      top: 0,
      right: width,
      bottom: height,
      width,
      height,
      toJSON() {
        return {};
      },
    }) as DOMRect;
}

/** Match JoystickPreview pointer math for size 160 (center = height / 2, bowl = 60). */
function stickClient(svg: HTMLElement, pan: number, tilt: number) {
  const width = Number(svg.getAttribute("width"));
  const height = Number(svg.getAttribute("height"));
  const center = height / 2;
  const bowlRadius = (height / 160) * 60;
  const cx = width * (center / width);
  const cy = height / 2;
  return {
    clientX: cx + pan * bowlRadius,
    clientY: cy - tilt * bowlRadius,
  };
}

function dragStick(svg: HTMLElement, phase: "down" | "move", pan: number, tilt: number) {
  const point = { pointerId: 1, ...stickClient(svg, pan, tilt) };
  if (phase === "down") fireEvent.pointerDown(svg, point);
  else fireEvent.pointerMove(svg, point);
}

async function renderLive() {
  seed("ViscaUdp");
  render(<PtzControlPanel />);
  await settle(0);
  const svg = screen.getByRole("img");
  installSvgGeometry(svg);
  return svg;
}

function expectNoMoveStopOrAction() {
  expect(tauri.setManualPtzAxes).not.toHaveBeenCalled();
  expect(tauri.sendPtzStop).not.toHaveBeenCalled();
  expect(tauri.dispatchButtonAction).not.toHaveBeenCalled();
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(0);
  resetTauri();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("PtzControlPanel", () => {
  it.each(["None", "Unknown"] as const)(
    "protocol %s does not invoke move, stop, or action",
    async (protocol) => {
      seed(protocol);
      render(<PtzControlPanel />);
      await settle(500);

      expect(
        screen.getByText("This camera has no PTZ control — joystick and presets are hidden."),
      ).toBeTruthy();
      expect(screen.queryByRole("img")).toBeNull();
      expect(screen.queryByRole("button", { name: "AF" })).toBeNull();
      expectNoMoveStopOrAction();
    },
  );

  it("no active camera does not invoke move, stop, or action", async () => {
    seed(null);
    render(<PtzControlPanel />);
    await settle(500);

    expect(screen.getByText("No camera selected")).toBeTruthy();
    expect(screen.getByText("Select a camera to control.")).toBeTruthy();
    expect(screen.queryByRole("img")).toBeNull();
    expect(screen.queryByRole("button", { name: "AF" })).toBeNull();
    expectNoMoveStopOrAction();
  });

  it("sends at most one setManualPtzAxes per 50ms, using the latest axes", async () => {
    const svg = await renderLive();

    dragStick(svg, "down", 0.4, 0.2);
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(tauri.setManualPtzAxes).toHaveBeenLastCalledWith(0.4, 0.2, 0);

    dragStick(svg, "move", 0.2, 0.1);
    await settle(10);
    dragStick(svg, "move", 0.1, -0.3);
    await settle(39);

    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);

    await settle(1);

    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(2);
    expect(tauri.setManualPtzAxes).toHaveBeenLastCalledWith(0.1, -0.3, 0);
    expect(tauri.sendPtzStop).not.toHaveBeenCalled();
  });

  it("cancels a pending axes send on release and sends one stop", async () => {
    const svg = await renderLive();

    dragStick(svg, "down", 0.4, 0.2);
    dragStick(svg, "move", 0.1, -0.3);
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(tauri.setManualPtzAxes).toHaveBeenLastCalledWith(0.4, 0.2, 0);
    await settle(0); // set replied before release: no re-clear

    fireEvent.pointerUp(svg, { pointerId: 1 });

    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(tauri.sendPtzStop).toHaveBeenCalledTimes(1);
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);

    await settle(500);

    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(tauri.sendPtzStop).toHaveBeenCalledTimes(1);
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(tauri.setManualPtzAxes).toHaveBeenLastCalledWith(0.4, 0.2, 0);
  });

  it("a joystick set that settles after release re-clears the manual axes", async () => {
    let resolveSet!: () => void;
    tauri.setManualPtzAxes.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveSet = resolve;
        }),
    );
    const svg = await renderLive();

    dragStick(svg, "down", 0.4, 0.2);
    fireEvent.pointerUp(svg, { pointerId: 1 });
    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(1);

    resolveSet();
    await settle(0);

    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(2);
  });

  it("a set that settles before release clears once", async () => {
    const svg = await renderLive();
    dragStick(svg, "down", 0.4, 0.2);
    await settle(0);
    fireEvent.pointerUp(svg, { pointerId: 1 });
    await settle(0);
    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(1);
  });

  it("a late set from an old drag does not clear a new drag", async () => {
    let resolveSet!: () => void;
    tauri.setManualPtzAxes.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveSet = resolve;
        }),
    );
    const svg = await renderLive();
    dragStick(svg, "down", 0.4, 0.2);
    fireEvent.pointerUp(svg, { pointerId: 1 });
    await settle(100);
    dragStick(svg, "down", -0.3, 0.1);
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(2);

    resolveSet();
    await settle(0);

    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(1);
  });

  it("shows getErrorMessage text when setManualPtzAxes rejects", async () => {
    const svg = await renderLive();
    tauri.setManualPtzAxes.mockRejectedValueOnce({ code: "Internal" });

    dragStick(svg, "down", 0.4, 0.2);
    await settle(0);

    const error = screen.getByTitle("Unknown error");
    expect(error.textContent).toBe("Unknown error");
  });

  it("clamps speed 0 and 2 to 0.05 and 1 before setUiPtzSpeedScale", async () => {
    await renderLive();
    const slider = screen.getByRole("slider") as HTMLInputElement;
    // jsdom enforces range min/max (0.1–1). Widen them so 0 and 2 reach the panel clamp.
    slider.min = "0";
    slider.max = "2";

    const beforeZero = tauri.setUiPtzSpeedScale.mock.calls.length;
    fireEvent.change(slider, { target: { value: "0" } });
    const zeroCalls = tauri.setUiPtzSpeedScale.mock.calls
      .slice(beforeZero)
      .map((call) => call[0]);
    expect(zeroCalls.length).toBeGreaterThan(0);
    expect(zeroCalls.every((scale) => scale === 0.05)).toBe(true);
    expect(useUiStore.getState().ptzSpeedScale).toBe(0.05);

    slider.min = "0";
    slider.max = "2";
    const beforeTwo = tauri.setUiPtzSpeedScale.mock.calls.length;
    fireEvent.change(slider, { target: { value: "2" } });
    const twoCalls = tauri.setUiPtzSpeedScale.mock.calls
      .slice(beforeTwo)
      .map((call) => call[0]);
    expect(twoCalls.length).toBeGreaterThan(0);
    expect(twoCalls.every((scale) => scale === 1)).toBe(true);
    expect(useUiStore.getState().ptzSpeedScale).toBe(1);
  });

  it("ignores a non-numeric or NaN UI_PTZ_SPEED_CHANGED payload", async () => {
    await renderLive();

    expect(speedEvents.event).toBe(EVENTS.UI_PTZ_SPEED_CHANGED);
    expect(speedEvents.handler).toEqual(expect.any(Function));

    act(() => {
      speedEvents.handler?.(0.8);
    });
    expect(useUiStore.getState().ptzSpeedScale).toBe(0.8);

    const callsAfterValid = tauri.setUiPtzSpeedScale.mock.calls.length;
    act(() => {
      speedEvents.handler?.(Number.NaN);
    });
    act(() => {
      speedEvents.handler?.("fast");
    });

    expect(useUiStore.getState().ptzSpeedScale).toBe(0.8);
    expect(tauri.setUiPtzSpeedScale).toHaveBeenCalledTimes(callsAfterValid);
  });

  it("clears manual axes once on unmount and stops the 200ms pose poll", async () => {
    await renderLive();

    expect(tauri.getLastPtzPose).toHaveBeenCalledTimes(1);
    expect(tauri.getLastPtzPose).toHaveBeenCalledWith("cam-1");
    expect(screen.getByText("1.250")).toBeTruthy();
    expect(screen.getByText("-0.500")).toBeTruthy();
    expect(screen.getByText("0.333")).toBeTruthy();
    expect(tauri.clearManualPtzAxes).not.toHaveBeenCalled();

    await settle(199);
    expect(tauri.getLastPtzPose).toHaveBeenCalledTimes(1);

    await settle(1);
    expect(tauri.getLastPtzPose).toHaveBeenCalledTimes(2);

    cleanup();
    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(1);

    await settle(1000);
    expect(tauri.getLastPtzPose).toHaveBeenCalledTimes(2);
    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(1);
  });

  it("clears axes once when a drag loses PTZ and the pointer is released, without stopping", async () => {
    const svg = await renderLive();
    dragStick(svg, "down", 0.4, 0.2);
    dragStick(svg, "move", 0.1, -0.3);
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(tauri.clearManualPtzAxes).not.toHaveBeenCalled();

    await settle(0); // set replied before PTZ was lost: no re-clear
    act(() => {
      useCameraStore.setState({
        cameras: [camera("None")],
        activeCameraId: "cam-1",
      });
    });

    fireEvent.pointerUp(svg, { pointerId: 1 });
    await settle(500);

    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(tauri.sendPtzStop).not.toHaveBeenCalled();
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(
      screen.getByText("This camera has no PTZ control — joystick and presets are hidden."),
    ).toBeTruthy();
  });

  it("clears the override when the camera is removed mid-drag, without a release", async () => {
    const svg = await renderLive();
    dragStick(svg, "down", 0.4, 0.2);
    expect(tauri.clearManualPtzAxes).not.toHaveBeenCalled();
    expect(tauri.sendPtzStop).not.toHaveBeenCalled();

    act(() => {
      useCameraStore.setState({ cameras: [], activeCameraId: null });
    });

    expect(tauri.clearManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(tauri.sendPtzStop).not.toHaveBeenCalled();
    expect(screen.queryByRole("img")).toBeNull();
    expect(screen.getByText("Select a camera to control.")).toBeTruthy();
  });

  it("renders the pose readout once across five identical polls", async () => {
    let commits = 0;
    tauri.getLastPtzPose.mockImplementation(async () => ({
      pan: 1.25,
      tilt: -0.5,
      zoom: 0.333,
    }));
    seed("ViscaUdp");
    render(
      <Profiler
        id="ptz-panel"
        onRender={() => {
          commits += 1;
        }}
      >
        <PtzControlPanel />
      </Profiler>,
    );
    await settle(0);
    expect(screen.getByText("1.250")).toBeTruthy();
    expect(screen.getByText("-0.500")).toBeTruthy();
    expect(screen.getByText("0.333")).toBeTruthy();
    const afterFirstPose = commits;
    expect(tauri.getLastPtzPose).toHaveBeenCalledTimes(1);

    await settle(800);
    expect(tauri.getLastPtzPose).toHaveBeenCalledTimes(5);
    expect(commits).toBe(afterFirstPose);

    tauri.getLastPtzPose.mockImplementation(async () => ({
      pan: 1.25 + 5e-7,
      tilt: -0.5,
      zoom: 0.333,
    }));
    await settle(200);
    expect(tauri.getLastPtzPose).toHaveBeenCalledTimes(6);
    expect(commits).toBe(afterFirstPose);

    tauri.getLastPtzPose.mockImplementation(async () => ({
      pan: 2,
      tilt: -0.5,
      zoom: 0.333,
    }));
    await settle(200);
    expect(screen.getByText("2.000")).toBeTruthy();
    expect(commits).toBe(afterFirstPose + 1);
  });

  it("does not poll pose while hidden and resumes when the document is visible", async () => {
    let visibility: DocumentVisibilityState = "hidden";
    const original = Object.getOwnPropertyDescriptor(document, "visibilityState");
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      get: () => visibility,
    });
    try {
      seed("ViscaUdp");
      render(<PtzControlPanel />);
      await settle(1000);
      expect(tauri.getLastPtzPose).not.toHaveBeenCalled();
      expect(screen.queryByText("1.250")).toBeNull();

      visibility = "visible";
      await settle(200);
      expect(tauri.getLastPtzPose).toHaveBeenCalledTimes(1);
      expect(tauri.getLastPtzPose).toHaveBeenCalledWith("cam-1");
      expect(screen.getByText("1.250")).toBeTruthy();
    } finally {
      if (original) Object.defineProperty(document, "visibilityState", original);
      else Reflect.deleteProperty(document, "visibilityState");
    }
  });

  it("stops a column resize on pointercancel and on unmount", async () => {
    const proto = HTMLElement.prototype;
    const previousCapture = proto.setPointerCapture;
    proto.setPointerCapture = () => {};
    try {
      await renderLive();
      const sep = screen.getByRole("separator", { name: "Resize joystick column" });
      const row = sep.parentElement;
      if (!row) throw new Error("split row missing");
      row.getBoundingClientRect = () =>
        ({
          x: 0,
          y: 0,
          left: 0,
          top: 0,
          right: 1000,
          bottom: 200,
          width: 1000,
          height: 200,
          toJSON() {
            return {};
          },
        }) as DOMRect;

      fireEvent.pointerDown(sep, { pointerId: 1, clientX: 620 });
      fireEvent.pointerMove(window, { clientX: 600 });
      expect(useUiStore.getState().ptzPanelSplitPct).toBe(40);
      fireEvent.pointerUp(window);
      fireEvent.pointerMove(window, { clientX: 100 });
      expect(useUiStore.getState().ptzPanelSplitPct).toBe(40);

      fireEvent.pointerDown(sep, { pointerId: 1, clientX: 620 });
      fireEvent.pointerMove(window, { clientX: 600 });
      expect(useUiStore.getState().ptzPanelSplitPct).toBe(40);
      fireEvent.pointerCancel(window);
      fireEvent.pointerMove(window, { clientX: 100 });
      expect(useUiStore.getState().ptzPanelSplitPct).toBe(40);

      fireEvent.pointerDown(sep, { pointerId: 1, clientX: 500 });
      fireEvent.pointerMove(window, { clientX: 500 });
      expect(useUiStore.getState().ptzPanelSplitPct).toBe(50);

      cleanup();
      fireEvent.pointerMove(window, { clientX: 100 });
      expect(useUiStore.getState().ptzPanelSplitPct).toBe(50);
    } finally {
      proto.setPointerCapture = previousCapture;
    }
  });
});

describe("PtzControlPanel camera switch", () => {
  function switchTo(id: string) {
    act(() => {
      const cameras = useCameraStore.getState().cameras;
      useCameraStore.setState({
        cameras: [...cameras, { ...camera("ViscaUdp"), id, source_name: "Stage B" }],
        activeCameraId: id,
      });
    });
  }

  it("switching the active camera clears the ptz error", async () => {
    const svg = await renderLive();
    tauri.setManualPtzAxes.mockRejectedValueOnce({ code: "Internal" });

    dragStick(svg, "down", 0.4, 0.2);
    await settle(0);
    expect(screen.getByTitle("Unknown error")).toBeTruthy();

    switchTo("cam-2");
    await settle(0);

    expect(screen.queryByTitle("Unknown error")).toBeNull();
  });

  it("a move rejection that lands after a camera switch is not shown on the new camera", async () => {
    const svg = await renderLive();
    let rejectMove!: (reason: unknown) => void;
    tauri.setManualPtzAxes.mockImplementationOnce(
      () =>
        new Promise<void>((_resolve, reject) => {
          rejectMove = reject;
        }),
    );

    dragStick(svg, "down", 0.4, 0.2);
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);

    switchTo("cam-2");
    await settle(0);

    await act(async () => {
      rejectMove({ code: "Internal" });
      await Promise.resolve();
      await Promise.resolve();
    });
    await settle(0);

    expect(screen.queryByTitle("Unknown error")).toBeNull();
  });

  it("a move rejection on the same camera still shows", async () => {
    const svg = await renderLive();
    tauri.setManualPtzAxes.mockRejectedValueOnce({ code: "Internal" });

    dragStick(svg, "down", 0.4, 0.2);
    await settle(0);

    expect(screen.getByTitle("Unknown error").textContent).toBe("Unknown error");
  });

  it("a controller-driven camera switch clears the store error line", async () => {
    await renderLive();
    act(() => useCameraStore.setState({ error: "connect failed" }));
    await settle(0);
    expect(screen.getByTitle("connect failed")).toBeTruthy();

    act(() => {
      const cameras = useCameraStore.getState().cameras;
      useCameraStore.setState({
        cameras: [...cameras, { ...camera("ViscaUdp"), id: "cam-2", source_name: "Stage B" }],
      });
      useCameraStore.getState().applyActiveCameraId("cam-2");
    });
    await settle(0);
    expect(screen.queryByTitle("connect failed")).toBeNull();
  });
});
