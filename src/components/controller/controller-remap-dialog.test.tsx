// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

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

// Role queries over the whole mapping table cost ~1 s per pass. Find a cheap
// candidate, then run the role query only inside its small parent so the
// role, accessible-name and hidden checks still apply.
function controllerSelect(): HTMLSelectElement {
  return screen.getAllByRole("combobox")[0] as HTMLSelectElement;
}

function optionCount(label: string): number {
  const parents = new Set<HTMLElement>();
  for (const option of document.querySelectorAll("option")) {
    if (option.textContent === label && option.parentElement) parents.add(option.parentElement);
  }
  let count = 0;
  for (const parent of parents) {
    count += within(parent).queryAllByRole("option", { name: label }).length;
  }
  return count;
}

function roleButtonNear(candidate: Element | null | undefined, name: string): HTMLElement {
  const parent = candidate?.parentElement;
  if (!parent) throw new Error(`no button candidate for ${name}`);
  return within(parent).getByRole("button", { name });
}

function buttonByText(text: string): HTMLElement {
  return roleButtonNear(screen.getByText(text).closest("button"), text);
}

function recordButton(): HTMLElement {
  return roleButtonNear(screen.getAllByText("Record", { selector: "button" })[0], "Record");
}

function closeDialogButton(): HTMLElement {
  return roleButtonNear(document.querySelector('button[aria-label="Close dialog"]'), "Close dialog");
}

describe("ControllerRemapDialog record listener", () => {
  it("does not re-subscribe the record listener when the mapping table changes", async () => {
    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);
    fireEvent.click(buttonByText("Button Mappings"));
    fireEvent.click(recordButton());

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
      expect(controllerSelect().value).toBe("054C:09CC:test");
    });
    fireEvent.click(buttonByText("Button Mappings"));
    await waitFor(() => {
      expect(optionCount("X")).toBeGreaterThan(0);
    });

    fireEvent.click(recordButton());
    expect(pressedListenCalls()).toHaveLength(1);
    expect(resolvePressed).toBeTypeOf("function");

    fireEvent.click(closeDialogButton());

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
    fireEvent.click(buttonByText("Button Mappings"));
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
      expect(controllerSelect().value).toBe("054C:09CC:test");
    });
    fireEvent.click(buttonByText("Button Mappings"));
    await waitFor(() => {
      expect(optionCount("X")).toBeGreaterThan(0);
    });

    fireEvent.click(recordButton());
    expect(pressed).toHaveLength(1);

    await act(async () => {
      pressed[0].resolve(pressed[0].unlisten);
      await Promise.resolve();
    });

    fireEvent.click(closeDialogButton());
    expect(pressed[0].unlisten).toHaveBeenCalledTimes(1);

    await act(async () => {
      pressed[0].handler({ payload: { controller_id: "054C:09CC:test", button: "X" } });
    });

    await act(async () => {
      useUiStore.getState().openRemapDialog();
    });
    fireEvent.click(buttonByText("Button Mappings"));
    expect(button1ForAction("Select Camera 1").value).toBe("");

    if (!screen.queryByText(/Listening/)) {
      fireEvent.click(recordButton());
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

describe("ControllerRemapDialog accessibility", () => {
  it("exposes an accessible modal dialog", () => {
    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);
    const dialog = screen.getByRole("dialog", { name: "Remap" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
  });

  function renderWithOpener() {
    render(
      <>
        <button type="button">Open remap</button>
        <ControllerRemapDialog />
      </>,
    );
    const opener = screen.getByText("Open remap");
    opener.focus();
    act(() => {
      useUiStore.getState().openRemapDialog();
    });
    return opener;
  }

  function dialogTabbables(dialog: HTMLElement): HTMLElement[] {
    return [
      ...dialog.querySelectorAll<HTMLElement>("a[href], button, input, select, textarea, [tabindex]"),
    ].filter((el) => el.tabIndex >= 0 && !el.hasAttribute("disabled"));
  }

  it("moves focus into the dialog on open", () => {
    const opener = renderWithOpener();
    const dialog = screen.getByRole("dialog", { name: "Remap" });
    expect(document.activeElement).not.toBe(opener);
    expect(dialog.contains(document.activeElement)).toBe(true);
  });

  it("keeps Tab focus inside the dialog", () => {
    renderWithOpener();
    const dialog = screen.getByRole("dialog", { name: "Remap" });
    const items = dialogTabbables(dialog);
    expect(items.length).toBeGreaterThan(1);
    const first = items[0];
    const last = items[items.length - 1];

    last.focus();
    fireEvent.keyDown(last, { key: "Tab" });
    expect(document.activeElement).toBe(first);

    fireEvent.keyDown(first, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(last);
  });

  it("returns focus to the opener on close", () => {
    const opener = renderWithOpener();
    fireEvent.click(screen.getByLabelText("Close dialog", { selector: "button" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(opener);
  });

  it("Tab after the focused control is removed stays inside the panel", () => {
    renderWithOpener();
    const dialog = screen.getByRole("dialog", { name: "Remap" });
    const editByteMap = screen.getByText("Edit Byte Map").closest("button");
    if (!editByteMap) throw new Error("no Edit Byte Map button");
    editByteMap.focus();
    fireEvent.click(editByteMap);
    expect(editByteMap.isConnected).toBe(false);
    expect(dialog.contains(document.activeElement)).toBe(false);

    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Tab" });
    expect(dialog.contains(document.activeElement)).toBe(true);
  });

  it("skips a hidden control when wrapping Tab", () => {
    renderWithOpener();
    const dialog = screen.getByRole("dialog", { name: "Remap" });
    const items = dialogTabbables(dialog);
    const first = items[0];
    const last = items[items.length - 1];
    const hidden = document.createElement("button");
    hidden.type = "button";
    hidden.style.display = "none";
    dialog.appendChild(hidden);

    last.focus();
    fireEvent.keyDown(last, { key: "Tab" });
    expect(document.activeElement).toBe(first);
    hidden.remove();
  });

  it("skips a control inside a disabled fieldset when wrapping Tab", () => {
    renderWithOpener();
    const dialog = screen.getByRole("dialog", { name: "Remap" });
    const items = dialogTabbables(dialog);
    const first = items[0];
    const last = items[items.length - 1];
    const fieldset = document.createElement("fieldset");
    fieldset.disabled = true;
    const inner = document.createElement("button");
    inner.type = "button";
    fieldset.appendChild(inner);
    dialog.appendChild(fieldset);

    last.focus();
    fireEvent.keyDown(last, { key: "Tab" });
    expect(document.activeElement).toBe(first);
    fieldset.remove();
  });
});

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


function makeControllerProfile(name: string): {
  name: string;
  controller_id: string;
  mappings: [];
  pan_curve: "Linear";
  tilt_curve: "Linear";
  zoom_curve: "Linear";
  pan_bezier: { x1: number; y1: number; x2: number; y2: number };
  tilt_bezier: { x1: number; y1: number; x2: number; y2: number };
  zoom_bezier: { x1: number; y1: number; x2: number; y2: number };
  pan_axis: string;
  tilt_axis: string;
  zoom_axis: string;
  pan_tilt_speed_axis: string;
  zoom_speed_axis: string;
  invert_pan: boolean;
  invert_tilt: boolean;
  invert_zoom: boolean;
  pan_dead_zone: number;
  tilt_dead_zone: number;
  zoom_dead_zone: number;
  pan_tilt_speed_dead_zone: number;
  pan_tilt_speed_curve: "Linear";
  pan_tilt_speed_bezier: { x1: number; y1: number; x2: number; y2: number };
  zoom_speed_dead_zone: number;
  zoom_speed_curve: "Linear";
  zoom_speed_bezier: { x1: number; y1: number; x2: number; y2: number };
} {
  return {
    name,
    controller_id: "054C:09CC:test",
    mappings: [],
    pan_curve: "Linear",
    tilt_curve: "Linear",
    zoom_curve: "Linear",
    pan_bezier: { x1: 0, y1: 0, x2: 1, y2: 1 },
    tilt_bezier: { x1: 0, y1: 0, x2: 1, y2: 1 },
    zoom_bezier: { x1: 0, y1: 0, x2: 1, y2: 1 },
    pan_axis: "",
    tilt_axis: "",
    zoom_axis: "",
    pan_tilt_speed_axis: "",
    zoom_speed_axis: "",
    invert_pan: false,
    invert_tilt: false,
    invert_zoom: false,
    pan_dead_zone: 0.15,
    tilt_dead_zone: 0.15,
    zoom_dead_zone: 0.15,
    pan_tilt_speed_dead_zone: 0,
    pan_tilt_speed_curve: "Linear",
    pan_tilt_speed_bezier: { x1: 0, y1: 0, x2: 1, y2: 1 },
    zoom_speed_dead_zone: 0,
    zoom_speed_curve: "Linear",
    zoom_speed_bezier: { x1: 0, y1: 0, x2: 1, y2: 1 },
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function profileNameInput(): HTMLInputElement {
  const el = screen.getByPlaceholderText("My Profile");
  if (!(el instanceof HTMLInputElement)) throw new Error("not input");
  return el;
}

function loadNameFromInvokeArgs(args: unknown): string | null {
  if (typeof args !== "object" || args === null || !("name" in args)) return null;
  const name = (args as { name?: unknown }).name;
  return typeof name === "string" ? name : null;
}

describe("ControllerRemapDialog open hydrate race", () => {
  it("late auto-hydrate does not overwrite a profile name edited after open", async () => {
    const d = deferred<ReturnType<typeof makeControllerProfile>>();
    vi.mocked(invoke).mockImplementation((command: string, args?: unknown) => {
      if (command === "load_controller_profile") {
        const name = loadNameFromInvokeArgs(args);
        if (name === "Broadcast") return d.promise;
      }
      if (command === "load_vendor_profile") return Promise.resolve(null);
      return Promise.resolve([]);
    });
    useControllerStore.setState({
      activeProfileId: "Broadcast",
      controllers: [makeController()],
      profiles: ["Broadcast", "Studio"],
    });

    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);

    fireEvent.change(profileNameInput(), { target: { value: "My Edit" } });
    await act(async () => {
      d.resolve(makeControllerProfile("Broadcast"));
      await d.promise;
    });

    expect(profileNameInput().value).toBe("My Edit");
  });

  it("late auto-hydrate does not undo New", async () => {
    const d = deferred<ReturnType<typeof makeControllerProfile>>();
    vi.mocked(invoke).mockImplementation((command: string, args?: unknown) => {
      if (command === "load_controller_profile") {
        const name = loadNameFromInvokeArgs(args);
        if (name === "Broadcast") return d.promise;
      }
      if (command === "load_vendor_profile") return Promise.resolve(null);
      return Promise.resolve([]);
    });
    useControllerStore.setState({
      activeProfileId: "Broadcast",
      controllers: [makeController()],
      profiles: ["Broadcast", "Studio"],
    });

    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);

    fireEvent.click(screen.getByRole("button", { name: "New" }));
    await act(async () => {
      d.resolve(makeControllerProfile("Broadcast"));
      await d.promise;
    });

    expect(profileNameInput().value).toBe("");
  });

  it("late auto-hydrate does not replace a profile loaded via Load", async () => {
    const auto = deferred<ReturnType<typeof makeControllerProfile>>();
    vi.mocked(invoke).mockImplementation((command: string, args?: unknown) => {
      if (command === "load_controller_profile") {
        const name = loadNameFromInvokeArgs(args);
        if (name === "Broadcast") return auto.promise;
        if (name === "Studio") return Promise.resolve(makeControllerProfile("Studio"));
      }
      if (command === "load_vendor_profile") return Promise.resolve(null);
      return Promise.resolve([]);
    });
    useControllerStore.setState({
      activeProfileId: "Broadcast",
      controllers: [makeController()],
      profiles: ["Broadcast", "Studio"],
    });

    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);

    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Studio" }));
      await Promise.resolve();
    });

    await act(async () => {
      auto.resolve(makeControllerProfile("Broadcast"));
      await auto.promise;
    });

    expect(profileNameInput().value).toBe("Studio");
  });

  it("stale Load does not overwrite an edit made after clicking Load", async () => {
    const studio = deferred<ReturnType<typeof makeControllerProfile>>();
    vi.mocked(invoke).mockImplementation((command: string, args?: unknown) => {
      if (command === "load_controller_profile") {
        const name = loadNameFromInvokeArgs(args);
        if (name === "Studio") return studio.promise;
      }
      if (command === "load_vendor_profile") return Promise.resolve(null);
      return Promise.resolve([]);
    });
    useControllerStore.setState({
      activeProfileId: null,
      controllers: [makeController()],
      profiles: ["Broadcast", "Studio"],
    });

    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);

    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    fireEvent.click(screen.getByRole("button", { name: "Studio" }));
    fireEvent.change(profileNameInput(), { target: { value: "My Edit" } });

    await act(async () => {
      studio.resolve(makeControllerProfile("Studio"));
      await studio.promise;
    });

    expect(profileNameInput().value).toBe("My Edit");
  });

  it("late auto-hydrate after close and reopen does not clobber the reopened form", async () => {
    const first = deferred<ReturnType<typeof makeControllerProfile>>();
    const second = deferred<ReturnType<typeof makeControllerProfile>>();
    let broadcastCalls = 0;
    vi.mocked(invoke).mockImplementation((command: string, args?: unknown) => {
      if (command === "load_controller_profile") {
        const name = loadNameFromInvokeArgs(args);
        if (name === "Broadcast") {
          broadcastCalls += 1;
          return broadcastCalls === 1 ? first.promise : second.promise;
        }
      }
      if (command === "load_vendor_profile") return Promise.resolve(null);
      return Promise.resolve([]);
    });
    useControllerStore.setState({
      activeProfileId: "Broadcast",
      controllers: [makeController()],
      profiles: ["Broadcast", "Studio"],
    });

    useUiStore.getState().openRemapDialog();
    const view = render(<ControllerRemapDialog />);

    act(() => {
      useUiStore.getState().closeRemapDialog();
    });
    view.rerender(<ControllerRemapDialog />);

    act(() => {
      useUiStore.getState().openRemapDialog();
    });
    view.rerender(<ControllerRemapDialog />);

    await act(async () => {
      second.resolve(makeControllerProfile("Broadcast"));
      await second.promise;
    });
    expect(profileNameInput().value).toBe("Broadcast");

    await act(async () => {
      first.resolve(makeControllerProfile("Old"));
      await first.promise;
    });

    expect(profileNameInput().value).toBe("Broadcast");
  });

  it("late auto-hydrate after unmount is ignored cleanly", async () => {
    const d = deferred<ReturnType<typeof makeControllerProfile>>();
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    vi.mocked(invoke).mockImplementation((command: string, args?: unknown) => {
      if (command === "load_controller_profile") {
        const name = loadNameFromInvokeArgs(args);
        if (name === "Broadcast") return d.promise;
      }
      if (command === "load_vendor_profile") return Promise.resolve(null);
      return Promise.resolve([]);
    });
    useControllerStore.setState({
      activeProfileId: "Broadcast",
      controllers: [makeController()],
      profiles: ["Broadcast", "Studio"],
    });

    useUiStore.getState().openRemapDialog();
    const view = render(<ControllerRemapDialog />);
    view.unmount();

    await act(async () => {
      d.resolve(makeControllerProfile("Broadcast"));
      await d.promise;
    });

    const actWarnings = consoleError.mock.calls.filter((call) =>
      call.some((arg) => String(arg).includes("not wrapped in act")),
    );
    expect(actWarnings).toHaveLength(0);
    consoleError.mockRestore();
  });

  it("open with active profile hydrates the form when untouched", async () => {
    const d = deferred<ReturnType<typeof makeControllerProfile>>();
    vi.mocked(invoke).mockImplementation((command: string, args?: unknown) => {
      if (command === "load_controller_profile") {
        const name = loadNameFromInvokeArgs(args);
        if (name === "Broadcast") return d.promise;
      }
      if (command === "load_vendor_profile") return Promise.resolve(null);
      return Promise.resolve([]);
    });
    useControllerStore.setState({
      activeProfileId: "Broadcast",
      controllers: [makeController()],
      profiles: ["Broadcast", "Studio"],
    });

    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);

    await act(async () => {
      d.resolve(makeControllerProfile("Broadcast"));
      await d.promise;
    });

    expect(profileNameInput().value).toBe("Broadcast");
  });
});
