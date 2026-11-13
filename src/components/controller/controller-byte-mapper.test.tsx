// @vitest-environment jsdom
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent, cleanup, within } from "@testing-library/react";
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
