// @vitest-environment jsdom
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent, cleanup, within, act } from "@testing-library/react";
import { ControllerByteMapper } from "./controller-byte-mapper";
import { useControllerStore } from "../../stores/controller-store";
import type { ControllerInfo, VendorProfile } from "../../lib/constants";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...a: unknown[]) => invokeMock(...a),
  Channel: class {},
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

const CONTROLLER_ID = "054C:09CC:test";

function makeController(hasVendorProfile: boolean): ControllerInfo {
  return {
    id: CONTROLLER_ID,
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
    has_vendor_profile: hasVendorProfile,
    button_byte_offsets: [7, 8, 9],
  };
}

const savedProfile: VendorProfile = {
  name: "ds4",
  report_id: 1,
  axes: {
    left_x: {
      offset: 1,
      logical_min: 0,
      logical_max: 255,
      mapping_type: "axis",
      inverted: false,
    },
    a: {
      offset: 7,
      bit_index: 5,
      logical_min: 0,
      logical_max: 1,
      mapping_type: "button",
      inverted: false,
    },
    b: {
      offset: 7,
      bit_index: 6,
      logical_min: 0,
      logical_max: 1,
      mapping_type: "button",
      inverted: false,
    },
  },
  dpads: {},
};

function setupInvoke(profile: VendorProfile | null) {
  invokeMock.mockImplementation((command: string) => {
    if (command === "load_vendor_profile") return Promise.resolve(profile);
    if (command === "save_vendor_profile") return Promise.resolve(undefined);
    if (command === "list_controllers") {
      return Promise.resolve(useControllerStore.getState().controllers);
    }
    return Promise.resolve(undefined);
  });
}

function getSavedAxes(): string[] {
  const call = invokeMock.mock.calls.find((c) => c[0] === "save_vendor_profile");
  expect(call).toBeDefined();
  const payload = call?.[1] as { vidPid: string; profile: VendorProfile };
  return Object.keys(payload.profile.axes);
}

beforeEach(() => {
  setupInvoke(null);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  useControllerStore.setState({ controllers: [] });
});

describe("ControllerByteMapper placeholder seeding", () => {
  it("empty profile (has_vendor_profile false) shows no btn_0x placeholder rows", async () => {
    useControllerStore.setState({ controllers: [makeController(false)] });

    render(<ControllerByteMapper controllerId={CONTROLLER_ID} onProfileSaved={vi.fn()} />);

    await screen.findByText("left_x");
    expect(document.body.textContent).not.toMatch(/btn_0x/i);
  });

  it("saved a/b profile shows only a and b button rows, no placeholders", async () => {
    useControllerStore.setState({ controllers: [makeController(true)] });
    setupInvoke(savedProfile);

    render(<ControllerByteMapper controllerId={CONTROLLER_ID} onProfileSaved={vi.fn()} />);

    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("load_vendor_profile", { vidPid: "054C:09CC" }),
    );
    await screen.findByText("left_x");

    const table = screen.getByRole("table");
    expect(within(table).getByText("a")).toBeTruthy();
    expect(within(table).getByText("b")).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/btn_0x/i);
  });

  it("re-save writes no placeholder rows", async () => {
    useControllerStore.setState({ controllers: [makeController(true)] });
    setupInvoke(savedProfile);

    render(<ControllerByteMapper controllerId={CONTROLLER_ID} onProfileSaved={vi.fn()} />);

    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("load_vendor_profile", { vidPid: "054C:09CC" }),
    );
    await screen.findByText("left_x");

    fireEvent.click(screen.getByRole("button", { name: /^Save$/ }));

    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("save_vendor_profile", expect.anything()));
    const keys = getSavedAxes();
    expect(keys.sort()).toEqual(["a", "b", "left_x"]);
    expect(keys.some((key) => /^btn_0x/.test(key))).toBe(false);
  });

  it("empty profile save payload has no placeholder rows", async () => {
    useControllerStore.setState({ controllers: [makeController(false)] });

    render(<ControllerByteMapper controllerId={CONTROLLER_ID} onProfileSaved={vi.fn()} />);

    await screen.findByText("left_x");

    fireEvent.click(screen.getByRole("button", { name: /^Save$/ }));

    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("save_vendor_profile", expect.anything()));
    expect(getSavedAxes().sort()).toEqual(["left_x"]);
  });
});

describe("ControllerByteMapper unmount timers", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  async function flush() {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
  }

  it("unmount within 1.2 s of save does not call onProfileSaved", async () => {
    useControllerStore.setState({ controllers: [makeController(false)] });
    const onProfileSaved = vi.fn();
    const { unmount } = render(
      <ControllerByteMapper controllerId={CONTROLLER_ID} onProfileSaved={onProfileSaved} />,
    );

    await flush();
    expect(screen.getByRole("button", { name: /^Save$/ })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /^Save$/ }));
    await flush();
    expect(screen.getByText(/Profile saved/)).toBeTruthy();
    expect(onProfileSaved).not.toHaveBeenCalled();

    unmount();
    act(() => {
      vi.advanceTimersByTime(2000);
    });
    expect(onProfileSaved).toHaveBeenCalledTimes(0);
  });

  it("save then wait calls onProfileSaved once", async () => {
    useControllerStore.setState({ controllers: [makeController(false)] });
    const onProfileSaved = vi.fn();
    render(<ControllerByteMapper controllerId={CONTROLLER_ID} onProfileSaved={onProfileSaved} />);

    await flush();
    fireEvent.click(screen.getByRole("button", { name: /^Save$/ }));
    await flush();
    expect(onProfileSaved).not.toHaveBeenCalled();

    act(() => {
      vi.advanceTimersByTime(2000);
    });
    expect(onProfileSaved).toHaveBeenCalledTimes(1);
  });

  it("unmount during capture rest leaves no pending timers", async () => {
    useControllerStore.setState({ controllers: [makeController(false)] });
    const { unmount } = render(
      <ControllerByteMapper controllerId={CONTROLLER_ID} onProfileSaved={vi.fn()} />,
    );

    await flush();
    fireEvent.click(screen.getByRole("button", { name: /Capture rest/ }));
    expect(vi.getTimerCount()).toBeGreaterThan(0);

    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("a save that resolves after unmount does not call onProfileSaved", async () => {
    useControllerStore.setState({ controllers: [makeController(false)] });
    let releaseSave: (value?: unknown) => void = () => {};
    invokeMock.mockImplementation((command: string) => {
      if (command === "save_vendor_profile") {
        return new Promise((resolve) => {
          releaseSave = resolve;
        });
      }
      if (command === "list_controllers") {
        return Promise.resolve(useControllerStore.getState().controllers);
      }
      return Promise.resolve(undefined);
    });

    const onProfileSaved = vi.fn();
    const { unmount } = render(
      <ControllerByteMapper controllerId={CONTROLLER_ID} onProfileSaved={onProfileSaved} />,
    );

    await flush();
    fireEvent.click(screen.getByRole("button", { name: /^Save$/ }));
    unmount();

    await act(async () => {
      releaseSave();
      await Promise.resolve();
    });
    act(() => {
      vi.advanceTimersByTime(2000);
    });
    expect(onProfileSaved).toHaveBeenCalledTimes(0);
  });
});

describe("ControllerByteMapper list_controllers reply order", () => {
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

  async function saveAndWaitForList() {
    render(<ControllerByteMapper controllerId={CONTROLLER_ID} onProfileSaved={vi.fn()} />);
    await screen.findByText("left_x");
    fireEvent.click(screen.getByRole("button", { name: /^Save$/ }));
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("list_controllers"));
  }

  function storeIds(): string[] {
    return useControllerStore.getState().controllers.map((c) => c.id);
  }

  it("late list_controllers reply after save does not drop a controller added by a list event", async () => {
    useControllerStore.setState({ controllers: [makeController(false)] });
    const release = deferList();
    await saveAndWaitForList();

    act(() => {
      useControllerStore
        .getState()
        .setControllers([makeController(false), { ...makeController(false), id: OTHER_ID }]);
    });
    await act(async () => {
      release()([makeController(false)]);
    });

    await screen.findByText(/Profile saved/);
    const controllers = useControllerStore.getState().controllers;
    expect(storeIds()).toEqual([CONTROLLER_ID, OTHER_ID]);
    expect(controllers[0]?.has_vendor_profile).toBe(true);
  });

  it("list_controllers reply after save applies when no list event arrived", async () => {
    useControllerStore.setState({ controllers: [makeController(false)] });
    const release = deferList();
    await saveAndWaitForList();

    await act(async () => {
      release()([makeController(false), { ...makeController(false), id: OTHER_ID }]);
    });

    await screen.findByText(/Profile saved/);
    const controllers = useControllerStore.getState().controllers;
    expect(storeIds()).toEqual([CONTROLLER_ID, OTHER_ID]);
    expect(controllers[0]?.has_vendor_profile).toBe(true);
    expect(controllers[1]?.has_vendor_profile).toBe(false);
  });
});
