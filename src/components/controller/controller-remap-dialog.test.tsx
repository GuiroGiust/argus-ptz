// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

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

vi.mock("./controller-byte-mapper", () => ({
  ControllerByteMapper: ({
    onDirtyChange,
  }: {
    onDirtyChange?: (dirty: boolean) => void;
  }) => (
    <div data-testid="byte-mapper">
      <button type="button" onClick={() => onDirtyChange?.(true)}>
        Mark byte map dirty
      </button>
    </div>
  ),
}));

import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { ControllerRemapDialog } from "./controller-remap-dialog";
import { useUiStore } from "../../stores/ui-store";
import { useControllerStore } from "../../stores/controller-store";
import { EVENTS, type ControllerInfo, type VendorProfile } from "../../lib/constants";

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

function defaultInvoke(command: string): Promise<unknown> {
  if (command === "load_vendor_profile") return Promise.resolve(null);
  return Promise.resolve([]);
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
  vi.mocked(invoke).mockImplementation(defaultInvoke);
  vi.mocked(listen).mockReset();
  vi.mocked(listen).mockImplementation(() => Promise.resolve(() => {}));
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

const RECORD_VENDOR: VendorProfile = {
  name: "Test Pad",
  report_id: 1,
  axes: {
    X: {
      offset: 7,
      logical_min: 0,
      logical_max: 1,
      mapping_type: "button",
      inverted: false,
      bit_index: 0,
    },
  },
};

function button1ForAction(action: string): HTMLSelectElement {
  const row = screen.getByDisplayValue(action).closest("tr");
  if (!row) throw new Error(`no row for ${action}`);
  const selects = row.querySelectorAll("select");
  return selects[1] as HTMLSelectElement;
}

function pressedListenCalls(): unknown[][] {
  return vi.mocked(listen).mock.calls.filter((call) => call[0] === EVENTS.CONTROLLER_BUTTON_PRESSED);
}

describe("ControllerRemapDialog record listener", () => {
  it("does not re-subscribe the record listener when the mapping table changes", async () => {
    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);
    fireEvent.click(screen.getByRole("button", { name: "Button Mappings" }));
    fireEvent.click(screen.getAllByRole("button", { name: "Record" })[0]);

    await act(async () => {
      await Promise.resolve();
    });
    expect(pressedListenCalls()).toHaveLength(1);

    fireEvent.change(screen.getByDisplayValue("Select Camera 2"), {
      target: { value: "Focus Near" },
    });
    await act(async () => {
      await Promise.resolve();
    });

    expect(pressedListenCalls()).toHaveLength(1);
  });

  it("drops the record listener when the dialog closes before listen resolves", async () => {
    vi.mocked(invoke).mockImplementation((command: string) => {
      if (command === "load_vendor_profile") return Promise.resolve(RECORD_VENDOR);
      return Promise.resolve([]);
    });

    let resolvePressed: ((fn: () => void) => void) | undefined;
    let pressedHandler: ((evt: { payload: { controller_id: string; button: string } }) => void) | undefined;
    const pressedUnlisten = vi.fn();

    vi.mocked(listen).mockImplementation((event: string, handler: (evt: never) => void) => {
      if (event === EVENTS.CONTROLLER_BUTTON_PRESSED) {
        pressedHandler = handler as NonNullable<typeof pressedHandler>;
        return new Promise<() => void>((resolve) => {
          resolvePressed = resolve;
        });
      }
      return Promise.resolve(() => {});
    });

    useControllerStore.setState({ controllers: [makeController()] });
    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);

    await waitFor(() => {
      expect((screen.getAllByRole("combobox")[0] as HTMLSelectElement).value).toBe(
        "054C:09CC:test",
      );
    });
    fireEvent.click(screen.getByRole("button", { name: "Button Mappings" }));
    await waitFor(() => {
      expect(screen.getAllByRole("option", { name: "X" }).length).toBeGreaterThan(0);
    });

    fireEvent.click(screen.getAllByRole("button", { name: "Record" })[0]);
    expect(pressedListenCalls()).toHaveLength(1);
    expect(resolvePressed).toBeTypeOf("function");

    fireEvent.click(screen.getByRole("button", { name: "Close dialog" }));

    await act(async () => {
      resolvePressed?.(pressedUnlisten);
      await Promise.resolve();
    });

    expect(pressedUnlisten).toHaveBeenCalledTimes(1);
    expect(pressedListenCalls()).toHaveLength(1);

    await act(async () => {
      pressedHandler?.({ payload: { controller_id: "054C:09CC:test", button: "X" } });
    });

    await act(async () => {
      useUiStore.getState().openRemapDialog();
    });
    fireEvent.click(screen.getByRole("button", { name: "Button Mappings" }));
    expect(button1ForAction("Select Camera 1").value).toBe("");
  });

  it("unlistens on close after listen resolved and records a button after reopen", async () => {
    vi.mocked(invoke).mockImplementation((command: string) => {
      if (command === "load_vendor_profile") return Promise.resolve(RECORD_VENDOR);
      return Promise.resolve([]);
    });

    const pressed: Array<{
      handler: (evt: { payload: { controller_id: string; button: string } }) => void;
      resolve: (fn: () => void) => void;
      unlisten: ReturnType<typeof vi.fn<() => void>>;
    }> = [];

    vi.mocked(listen).mockImplementation((event: string, handler: (evt: never) => void) => {
      if (event === EVENTS.CONTROLLER_BUTTON_PRESSED) {
        return new Promise<() => void>((resolve) => {
          const unlisten = vi.fn<() => void>(() => {});
          pressed.push({
            handler: handler as (evt: { payload: { controller_id: string; button: string } }) => void,
            resolve,
            unlisten,
          });
        });
      }
      return Promise.resolve(() => {});
    });

    useControllerStore.setState({ controllers: [makeController()] });
    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);

    await waitFor(() => {
      expect((screen.getAllByRole("combobox")[0] as HTMLSelectElement).value).toBe(
        "054C:09CC:test",
      );
    });
    fireEvent.click(screen.getByRole("button", { name: "Button Mappings" }));
    await waitFor(() => {
      expect(screen.getAllByRole("option", { name: "X" }).length).toBeGreaterThan(0);
    });

    fireEvent.click(screen.getAllByRole("button", { name: "Record" })[0]);
    expect(pressed).toHaveLength(1);

    await act(async () => {
      pressed[0].resolve(pressed[0].unlisten);
      await Promise.resolve();
    });

    fireEvent.click(screen.getByRole("button", { name: "Close dialog" }));
    expect(pressed[0].unlisten).toHaveBeenCalledTimes(1);

    await act(async () => {
      pressed[0].handler({ payload: { controller_id: "054C:09CC:test", button: "X" } });
    });

    await act(async () => {
      useUiStore.getState().openRemapDialog();
    });
    fireEvent.click(screen.getByRole("button", { name: "Button Mappings" }));
    expect(button1ForAction("Select Camera 1").value).toBe("");

    if (!screen.queryByText(/Listening/)) {
      fireEvent.click(screen.getAllByRole("button", { name: "Record" })[0]);
    }

    await waitFor(() => {
      expect(pressed).toHaveLength(2);
    });

    await act(async () => {
      pressed[1].resolve(pressed[1].unlisten);
      await Promise.resolve();
    });

    await act(async () => {
      pressed[1].handler({ payload: { controller_id: "054C:09CC:test", button: "X" } });
    });

    expect(button1ForAction("Select Camera 1").value).toBe("X");
    expect(pressed[0].unlisten).toHaveBeenCalledTimes(1);
    // successful record exits record mode, which disables the listener
    expect(pressed[1].unlisten).toHaveBeenCalledTimes(1);
  });
});

function openByteMapperWithCloseSpy() {
  useUiStore.getState().openRemapDialog();
  const originalClose = useUiStore.getState().closeRemapDialog;
  const closeSpy = vi.fn(() => {
    originalClose();
  });
  useUiStore.setState({ closeRemapDialog: closeSpy });
  render(<ControllerRemapDialog />);
  fireEvent.click(screen.getByRole("button", { name: "Edit Byte Map" }));
  return {
    closeSpy,
    restore() {
      useUiStore.setState({ closeRemapDialog: originalClose });
    },
  };
}

function pressEscape() {
  fireEvent.keyDown(window, { key: "Escape" });
}

describe("ControllerRemapDialog byte map escape", () => {
  it("escape in a dirty byte mapper asks to confirm and stays open on cancel", () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const { closeSpy, restore } = openByteMapperWithCloseSpy();
    try {
      fireEvent.click(screen.getByRole("button", { name: "Mark byte map dirty" }));
      pressEscape();

      expect(confirmSpy).toHaveBeenCalledTimes(1);
      expect(confirmSpy).toHaveBeenCalledWith("Quit without saving");
      expect(closeSpy).not.toHaveBeenCalled();
      expect(screen.getByTestId("byte-mapper")).toBeTruthy();
      expect(screen.getByRole("heading", { name: "Byte Map" })).toBeTruthy();
    } finally {
      confirmSpy.mockRestore();
      restore();
    }
  });

  it("escape in a dirty byte mapper closes after confirm", () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);
    const { closeSpy, restore } = openByteMapperWithCloseSpy();
    try {
      fireEvent.click(screen.getByRole("button", { name: "Mark byte map dirty" }));
      pressEscape();

      expect(confirmSpy).toHaveBeenCalledWith("Quit without saving");
      expect(closeSpy).toHaveBeenCalledTimes(1);
    } finally {
      confirmSpy.mockRestore();
      restore();
    }
  });

  it("escape with a clean byte mapper closes without confirm", () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);
    const { closeSpy, restore } = openByteMapperWithCloseSpy();
    try {
      pressEscape();

      expect(confirmSpy).not.toHaveBeenCalled();
      expect(closeSpy).toHaveBeenCalledTimes(1);
    } finally {
      confirmSpy.mockRestore();
      restore();
    }
  });
});
