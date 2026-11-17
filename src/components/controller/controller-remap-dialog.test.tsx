// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn((command: string) => {
    if (command === "load_vendor_profile") return Promise.resolve(null);
    return Promise.resolve([]);
  }),
  Channel: class {},
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

vi.mock("./controller-setup-wizard", () => ({
  ControllerSetupWizard: ({
    onComplete,
  }: {
    onComplete: (openByteMapper: boolean) => void;
  }) => (
    <button type="button" onClick={() => void onComplete(false)}>
      Finish setup without Byte Map
    </button>
  ),
}));

import { ControllerRemapDialog } from "./controller-remap-dialog";
import { useUiStore } from "../../stores/ui-store";
import { useControllerStore } from "../../stores/controller-store";
import type { ControllerInfo } from "../../lib/constants";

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

const AXIS_LABELS = [
  "Pan axis",
  "Tilt axis",
  "Pan/Tilt Speed axis",
  "Zoom axis",
  "Zoom Speed axis",
];

function openConfigSections() {
  if (!screen.queryByRole("combobox", { name: "Pan axis" })) {
    fireEvent.click(screen.getByRole("button", { name: "Pan/Tilt Configuration" }));
  }
  if (!screen.queryByRole("combobox", { name: "Zoom axis" })) {
    fireEvent.click(screen.getByRole("button", { name: "Zoom Configuration" }));
  }
}

function expectAllAxesEmpty() {
  for (const name of AXIS_LABELS) {
    const select = screen.getByRole("combobox", { name }) as HTMLSelectElement;
    expect(select.value).toBe("");
    expect(select.selectedOptions[0]?.textContent).toBe("—");
  }
}

// The axis list is vendor-driven, so it is empty without a vendor profile.
// Inject the target option so fireEvent.change can actually select it, then
// let React's onChange update profile.<axis>.
function chooseAxis(name: string, value: string) {
  const select = screen.getByRole("combobox", { name }) as HTMLSelectElement;
  const option = document.createElement("option");
  option.value = value;
  option.textContent = value;
  select.appendChild(option);
  fireEvent.change(select, { target: { value } });
}

function makeController(): ControllerInfo {
  return {
    id: "054C:09CC:test",
    display_name: "Test Controller",
    controller_type: "gamepad",
    available_axes: ["left_x"],
    button_count: 2,
    axes: [
      {
        name: "left_x",
        usage_page: 1,
        usage: 0x30,
        link_collection: 0,
        report_id: 1,
        logical_min: 0,
        logical_max: 255,
        bit_size: 8,
        byte_offset: 1,
      },
    ],
    has_vendor_profile: false,
    button_byte_offsets: [7, 8, 9],
  };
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

describe("ControllerRemapDialog default axes", () => {
  it("new profile axis selects show —", () => {
    openNewProfile();
    openConfigSections();
    expectAllAxesEmpty();
  });

  it("New clears previously chosen axes back to —", () => {
    openNewProfile();
    fireEvent.click(screen.getByRole("button", { name: "Pan/Tilt Configuration" }));

    chooseAxis("Pan axis", "LEFT_X");
    const panSelect = screen.getByRole("combobox", { name: "Pan axis" }) as HTMLSelectElement;
    expect(panSelect.value).toBe("LEFT_X");

    fireEvent.click(screen.getByRole("button", { name: "New" }));
    openConfigSections();
    expectAllAxesEmpty();
  });

  it("finishing the setup wizard without a byte map resets axes to —", async () => {
    useControllerStore.setState({ controllers: [makeController()] });

    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);

    fireEvent.click(screen.getByRole("button", { name: "Quick Setup" }));
    fireEvent.click(
      screen.getByRole("button", { name: "Finish setup without Byte Map" }),
    );

    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: "Finish setup without Byte Map" }),
      ).toBeNull(),
    );

    openConfigSections();
    expectAllAxesEmpty();
  });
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
    chooseAxis("Tilt axis", "LEFT_Y");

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
    chooseAxis("Tilt axis", "LEFT_Y");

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
    chooseAxis("Tilt axis", "LEFT_Y");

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
    chooseAxis("Tilt axis", "LEFT_Y");

    expect(screen.getByText(/T \+1\.00/)).toBeTruthy();
    expect(screen.getByTitle("Tilt: 1.000")).toBeTruthy();
  });
});
