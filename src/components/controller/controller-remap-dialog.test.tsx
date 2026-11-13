// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue([]),
  Channel: class {},
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

import { ControllerRemapDialog } from "./controller-remap-dialog";
import { useUiStore } from "../../stores/ui-store";
import { useControllerStore } from "../../stores/controller-store";

function zeroAxisValues() {
  return {
    pan: 0,
    tilt: 0,
    pan_speed: 0,
    zoom: 0,
    zoom_speed: 0,
    left_x: 0,
    left_y: 0,
    right_x: 0,
    right_y: 0,
    z_axis: 0,
    named_axes: {},
  };
}

function openNewProfile() {
  useUiStore.getState().openRemapDialog();
  render(<ControllerRemapDialog />);
  fireEvent.click(screen.getByRole("button", { name: "New" }));
}

afterEach(() => {
  cleanup();
  useUiStore.getState().closeRemapDialog();
  useControllerStore.setState({
    controllers: [],
    activeProfileId: null,
    axisValues: zeroAxisValues(),
    profiles: [],
  });
  vi.clearAllMocks();
});

describe("ControllerRemapDialog tilt defaults and preview", () => {
  it("new profile invertTilt is false", () => {
    openNewProfile();
    fireEvent.click(screen.getByRole("button", { name: "Pan/Tilt Configuration" }));

    const [, tiltInvert] = screen.getAllByRole("checkbox");
    expect(tiltInvert).toHaveProperty("checked", false);
  });

  it("tilt preview with axisValues.tilt = +1 shows up when invertTilt is false and down when true", () => {
    useControllerStore.setState({
      axisValues: {
        ...zeroAxisValues(),
        tilt: 1,
        left_y: -1,
        named_axes: { LEFT_Y: -1, left_y: -1 },
      },
    });

    openNewProfile();
    fireEvent.click(screen.getByRole("button", { name: "Pan/Tilt Configuration" }));

    const [, tiltInvert] = screen.getAllByRole("checkbox");
    if ("checked" in tiltInvert && tiltInvert.checked === true) {
      fireEvent.click(tiltInvert);
    }
    expect(tiltInvert).toHaveProperty("checked", false);

    expect(screen.getByRole("img", { name: /tilt 1\.00/ })).toBeTruthy();
    expect(screen.getByText(/T \+1\.00/)).toBeTruthy();
    expect(screen.getByTitle("Tilt: 1.000")).toBeTruthy();

    fireEvent.click(tiltInvert);
    expect(tiltInvert).toHaveProperty("checked", true);

    expect(screen.getByRole("img", { name: /tilt -1\.00/ })).toBeTruthy();
    expect(screen.getByText(/T -1\.00/)).toBeTruthy();
    expect(screen.getByTitle("Tilt: -1.000")).toBeTruthy();
  });

  it("tiltAxis LEFT_Y with no active profile: raw HID stick up moves preview up; invertTilt flips it", () => {
    useControllerStore.setState({
      axisValues: {
        ...zeroAxisValues(),
        tilt: 0,
        left_y: -1,
        named_axes: { left_y: -1 },
      },
    });

    openNewProfile();
    fireEvent.click(screen.getByRole("button", { name: "Pan/Tilt Configuration" }));

    const [, tiltInvert] = screen.getAllByRole("checkbox");
    expect(tiltInvert).toHaveProperty("checked", false);

    expect(screen.getByRole("img", { name: /tilt 1\.00/ })).toBeTruthy();
    expect(screen.getByText(/T \+1\.00/)).toBeTruthy();
    expect(screen.getByTitle("Tilt: 1.000")).toBeTruthy();

    fireEvent.click(tiltInvert);
    expect(tiltInvert).toHaveProperty("checked", true);

    expect(screen.getByRole("img", { name: /tilt -1\.00/ })).toBeTruthy();
    expect(screen.getByText(/T -1\.00/)).toBeTruthy();
    expect(screen.getByTitle("Tilt: -1.000")).toBeTruthy();
  });

  it("raw HID stick down shows down", () => {
    useControllerStore.setState({
      axisValues: {
        ...zeroAxisValues(),
        tilt: 0,
        left_y: 1,
        named_axes: { left_y: 1 },
      },
    });

    openNewProfile();
    fireEvent.click(screen.getByRole("button", { name: "Pan/Tilt Configuration" }));

    expect(screen.getByText(/T -1\.00/)).toBeTruthy();
    expect(screen.getByTitle("Tilt: -1.000")).toBeTruthy();
  });

  it("gilrs path (no named axes): left_y already up=+ passes through", () => {
    useControllerStore.setState({
      axisValues: {
        ...zeroAxisValues(),
        tilt: 0,
        left_y: 1,
        named_axes: {},
      },
    });

    openNewProfile();
    fireEvent.click(screen.getByRole("button", { name: "Pan/Tilt Configuration" }));

    expect(screen.getByText(/T \+1\.00/)).toBeTruthy();
    expect(screen.getByTitle("Tilt: 1.000")).toBeTruthy();
  });
});
