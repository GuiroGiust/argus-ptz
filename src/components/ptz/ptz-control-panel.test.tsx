// @vitest-environment jsdom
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

    fireEvent.pointerUp(svg, { pointerId: 1 });

    expect(tauri.sendPtzStop).toHaveBeenCalledTimes(1);
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);

    await settle(500);

    expect(tauri.sendPtzStop).toHaveBeenCalledTimes(1);
    expect(tauri.setManualPtzAxes).toHaveBeenCalledTimes(1);
    expect(tauri.setManualPtzAxes).toHaveBeenLastCalledWith(0.4, 0.2, 0);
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
});
