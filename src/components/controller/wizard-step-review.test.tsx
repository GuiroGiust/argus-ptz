// @vitest-environment jsdom
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { render, screen, fireEvent, cleanup, waitFor, act } from "@testing-library/react";
import { WizardStepReview } from "./wizard-step-review";
import { useControllerStore } from "../../stores/controller-store";
import type {
  ControllerInfo,
  VendorProfile,
  WizardAxisMapping,
  WizardButtonMapping,
  WizardDpadMapping,
} from "../../lib/constants";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

const CONTROLLER_ID = "054C:09CC:test";

function axis(
  name: string,
  offset: number,
  overrides: Partial<WizardAxisMapping> = {},
): WizardAxisMapping {
  return {
    name,
    offset,
    logicalMin: 0,
    logicalMax: 255,
    mappingType: "axis",
    inverted: false,
    bitSize: 8,
    ...overrides,
  };
}

function button(
  name: string,
  offset: number,
  bitIndex: number,
  overrides: Partial<WizardButtonMapping> = {},
): WizardButtonMapping {
  return {
    name,
    offset,
    bitIndex,
    mappingType: "button",
    logicalMin: 0,
    logicalMax: 1,
    inverted: false,
    ...overrides,
  };
}

function dpad(name: string): WizardDpadMapping {
  return {
    name,
    offset: 5,
    bitIndex: 0,
    logicalMin: 0,
    logicalMax: 7,
    inverted: false,
    encoding: "hat",
  };
}

function makeController(id: string, hasVendorProfile: boolean): ControllerInfo {
  return {
    id,
    display_name: "Test Controller",
    controller_type: "gamepad",
    available_axes: ["lt"],
    button_count: 2,
    axes: [],
    has_vendor_profile: hasVendorProfile,
    button_byte_offsets: [7],
  };
}

function renderReview(options: {
  mappedAxes?: WizardAxisMapping[];
  mappedButtons?: WizardButtonMapping[];
  mappedDpad?: WizardDpadMapping | null;
  onSaved?: (openByteMapper: boolean) => void;
}) {
  return render(
    <WizardStepReview
      controllerId={CONTROLLER_ID}
      displayName="Test Pad"
      mappedAxes={options.mappedAxes ?? []}
      mappedDpad={options.mappedDpad ?? null}
      mappedButtons={options.mappedButtons ?? []}
      onBack={vi.fn()}
      onSaved={options.onSaved ?? vi.fn()}
    />,
  );
}

function buttonDisabled(name: string): boolean {
  return (screen.getByRole("button", { name }) as HTMLButtonElement).disabled;
}

function savedProfile(): VendorProfile {
  const call = invokeMock.mock.calls.find((entry) => entry[0] === "save_vendor_profile");
  expect(call).toBeDefined();
  return (call?.[1] as { profile: VendorProfile }).profile;
}

beforeEach(() => {
  invokeMock.mockImplementation((command: string) => {
    if (command === "save_vendor_profile") return Promise.resolve(undefined);
    if (command === "list_controllers") return Promise.resolve([]);
    return Promise.resolve(undefined);
  });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  useControllerStore.setState({ controllers: [] });
});

describe("WizardStepReview name collisions", () => {
  it("axis and button with the same name: Save disabled and the conflict is listed", () => {
    renderReview({
      mappedAxes: [axis("lt", 2)],
      mappedButtons: [button(" lt ", 7, 0), button("a", 7, 1), button("a", 8, 2)],
    });

    expect(screen.getByText("lt: axis + button")).toBeTruthy();
    expect(screen.getByText("a: button + button")).toBeTruthy();
    expect(buttonDisabled("Save & Close")).toBe(true);
    expect(buttonDisabled("Edit in Byte Mapper")).toBe(true);
    expect(buttonDisabled("Back")).toBe(false);
    expect(document.querySelectorAll("tr[data-name-conflict='true']")).toHaveLength(4);
    expect(screen.getByText("4 total mappings")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Save & Close" }));
    fireEvent.click(screen.getByRole("button", { name: "Edit in Byte Mapper" }));
    expect(invokeMock).not.toHaveBeenCalled();
  });

  it("two buttons with the same name: Save disabled", () => {
    renderReview({
      mappedAxes: [axis("lx", 1)],
      mappedButtons: [button("a", 7, 0), button("a", 7, 1)],
    });

    expect(screen.getByText("a: button + button")).toBeTruthy();
    expect(buttonDisabled("Save & Close")).toBe(true);
    expect(buttonDisabled("Edit in Byte Mapper")).toBe(true);
    expect(screen.getAllByText("a")).toHaveLength(2);
    expect(document.querySelectorAll("tr[data-name-conflict='true']")).toHaveLength(2);

    fireEvent.click(screen.getByRole("button", { name: "Save & Close" }));
    fireEvent.click(screen.getByRole("button", { name: "Edit in Byte Mapper" }));
    expect(invokeMock).not.toHaveBeenCalled();
  });

  it("unique names save every mapping", async () => {
    const onSaved = vi.fn();
    renderReview({
      mappedAxes: [axis("lt", 2), axis("rx", 3)],
      mappedButtons: [button("a", 7, 0), button("LT", 8, 1)],
      mappedDpad: dpad("lt"),
      onSaved,
    });

    expect(screen.queryByText(/axis \+|button \+/)).toBeNull();
    expect(buttonDisabled("Save & Close")).toBe(false);
    expect(buttonDisabled("Edit in Byte Mapper")).toBe(false);
    expect(document.querySelectorAll("tr[data-name-conflict='true']")).toHaveLength(0);

    fireEvent.click(screen.getByRole("button", { name: "Save & Close" }));

    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("save_vendor_profile", expect.anything()));
    const profile = savedProfile();
    expect(Object.keys(profile.axes)).toHaveLength(2 + 2);
    expect(profile.axes.lt.mapping_type).toBe("axis");
    expect(profile.axes.rx.mapping_type).toBe("axis");
    expect(profile.axes.a.mapping_type).toBe("button");
    expect(profile.axes.LT.mapping_type).toBe("button");
    expect(profile.dpads?.lt.offset).toBe(5);
    expect(profile.axes.lt.offset).toBe(2);
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith(false));
  });

  it("save then list_controllers still patches has_vendor_profile", async () => {
    const listed = [
      makeController(CONTROLLER_ID, false),
      makeController("1234:5678:other", false),
    ];
    invokeMock.mockImplementation((command: string) => {
      if (command === "save_vendor_profile") return Promise.resolve(undefined);
      if (command === "list_controllers") return Promise.resolve(listed);
      return Promise.resolve(undefined);
    });

    const onSaved = vi.fn();
    renderReview({
      mappedAxes: [axis("lt", 2)],
      mappedButtons: [button("a", 7, 0)],
      onSaved,
    });

    fireEvent.click(screen.getByRole("button", { name: "Save & Close" }));

    await waitFor(() => {
      const controllers = useControllerStore.getState().controllers;
      expect(controllers).toHaveLength(2);
      expect(controllers[0]?.has_vendor_profile).toBe(true);
      expect(controllers[1]?.has_vendor_profile).toBe(false);
    });
    expect(listed[0]?.has_vendor_profile).toBe(false);
    expect(invokeMock.mock.calls.map((call) => call[0])).toEqual([
      "save_vendor_profile",
      "list_controllers",
    ]);
    expect(onSaved).toHaveBeenCalledWith(false);
  });

  it("saves trimmed names with the same key used for collision checks", async () => {
    renderReview({
      mappedAxes: [axis(" lt", 2)],
      mappedButtons: [button("a  ", 7, 0)],
    });

    expect(buttonDisabled("Save & Close")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Save & Close" }));

    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("save_vendor_profile", expect.anything()));
    const profile = savedProfile();
    expect(Object.keys(profile.axes).sort()).toEqual(["a", "lt"]);
    expect(profile.axes.lt.mapping_type).toBe("axis");
    expect(profile.axes.a.mapping_type).toBe("button");
    expect(profile.axes[" lt"]).toBeUndefined();
    expect(profile.axes["a  "]).toBeUndefined();
  });

  it("unmount during save does not set state on the late reply", async () => {
    let releaseSave: () => void = () => {};
    invokeMock.mockImplementation((command: string) => {
      if (command === "save_vendor_profile") {
        return new Promise<void>((resolve) => {
          releaseSave = resolve;
        });
      }
      if (command === "list_controllers") {
        return Promise.resolve([makeController(CONTROLLER_ID, false)]);
      }
      return Promise.resolve(undefined);
    });

    const onSaved = vi.fn();
    const { unmount } = renderReview({
      mappedAxes: [axis("lt", 2)],
      mappedButtons: [button("a", 7, 0)],
      onSaved,
    });

    fireEvent.click(screen.getByRole("button", { name: "Save & Close" }));
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("save_vendor_profile", expect.anything()),
    );

    unmount();
    await act(async () => {
      releaseSave();
    });

    expect(onSaved).not.toHaveBeenCalled();

    renderReview({
      mappedAxes: [axis("lt", 2)],
      mappedButtons: [button("a", 7, 0)],
    });
    expect(buttonDisabled("Save & Close")).toBe(false);
  });
});

describe("WizardStepReview list_controllers reply order", () => {
  const OTHER_ID = "1234:5678:other";

  function deferList(): () => (reply: ControllerInfo[]) => void {
    let release: (reply: ControllerInfo[]) => void = () => {};
    invokeMock.mockImplementation((command: string) => {
      if (command === "save_vendor_profile") return Promise.resolve(undefined);
      if (command === "list_controllers") {
        return new Promise<ControllerInfo[]>((resolve) => {
          release = resolve;
        });
      }
      return Promise.resolve(undefined);
    });
    return () => release;
  }

  async function saveAndWaitForList(onSaved: (openByteMapper: boolean) => void) {
    renderReview({
      mappedAxes: [axis("lt", 2)],
      mappedButtons: [button("a", 7, 0)],
      onSaved,
    });
    fireEvent.click(screen.getByRole("button", { name: "Save & Close" }));
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("list_controllers"));
  }

  function storeIds(): string[] {
    return useControllerStore.getState().controllers.map((c) => c.id);
  }

  it("late list_controllers reply after save does not drop a controller added by a list event", async () => {
    useControllerStore.setState({ controllers: [makeController(CONTROLLER_ID, false)] });
    const release = deferList();
    const onSaved = vi.fn();
    await saveAndWaitForList(onSaved);

    act(() => {
      useControllerStore
        .getState()
        .setControllers([makeController(CONTROLLER_ID, false), makeController(OTHER_ID, false)]);
    });
    await act(async () => {
      release()([makeController(CONTROLLER_ID, false)]);
    });

    await waitFor(() => expect(onSaved).toHaveBeenCalledWith(false));
    expect(storeIds()).toEqual([CONTROLLER_ID, OTHER_ID]);
  });

  it("list_controllers reply after save applies when no list event arrived", async () => {
    useControllerStore.setState({ controllers: [makeController(CONTROLLER_ID, false)] });
    const release = deferList();
    const onSaved = vi.fn();
    await saveAndWaitForList(onSaved);

    await act(async () => {
      release()([makeController(CONTROLLER_ID, false), makeController(OTHER_ID, false)]);
    });

    await waitFor(() => expect(onSaved).toHaveBeenCalledWith(false));
    const controllers = useControllerStore.getState().controllers;
    expect(storeIds()).toEqual([CONTROLLER_ID, OTHER_ID]);
    expect(controllers[0]?.has_vendor_profile).toBe(true);
    expect(controllers[1]?.has_vendor_profile).toBe(false);
  });

  it("stale reply still marks this controller has_vendor_profile", async () => {
    useControllerStore.setState({ controllers: [makeController(CONTROLLER_ID, false)] });
    const release = deferList();
    const onSaved = vi.fn();
    await saveAndWaitForList(onSaved);

    act(() => {
      useControllerStore.getState().setControllers([makeController(CONTROLLER_ID, false)]);
    });
    await act(async () => {
      release()([]);
    });

    await waitFor(() => expect(onSaved).toHaveBeenCalledWith(false));
    const controllers = useControllerStore.getState().controllers;
    expect(storeIds()).toEqual([CONTROLLER_ID]);
    expect(controllers[0]?.has_vendor_profile).toBe(true);
  });
});
