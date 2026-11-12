// @vitest-environment jsdom
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { render, screen, waitFor, cleanup, within } from "@testing-library/react";
import { ControllerSetupWizard } from "./controller-setup-wizard";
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

function makeController(): ControllerInfo {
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
    has_vendor_profile: false,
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

beforeEach(() => {
  invokeMock.mockImplementation((command: string) => {
    if (command === "load_vendor_profile") return Promise.resolve(savedProfile);
    if (command === "save_vendor_profile") return Promise.resolve(undefined);
    if (command === "list_controllers") {
      return Promise.resolve(useControllerStore.getState().controllers);
    }
    return Promise.resolve(undefined);
  });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  useControllerStore.setState({ controllers: [] });
});

describe("ControllerSetupWizard placeholder seeding", () => {
  it("no existing profile shows no btn_0x placeholders", async () => {
    useControllerStore.setState({ controllers: [makeController()] });

    render(
      <ControllerSetupWizard
        controllerId={CONTROLLER_ID}
        onComplete={vi.fn()}
        onBack={vi.fn()}
        existingProfile={null}
      />,
    );

    await screen.findAllByText("Idle Calibration");
    expect(document.body.textContent).not.toMatch(/btn_0x/i);
  });

  it("existing a/b profile review lists only a and b", async () => {
    useControllerStore.setState({ controllers: [makeController()] });

    render(
      <ControllerSetupWizard
        controllerId={CONTROLLER_ID}
        onComplete={vi.fn()}
        onBack={vi.fn()}
        existingProfile={savedProfile}
      />,
    );

    await waitFor(() => expect(screen.getAllByText("Review & Save").length).toBeGreaterThan(0));

    const table = screen.getByRole("table");
    expect(within(table).getByText("a")).toBeTruthy();
    expect(within(table).getByText("b")).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/btn_0x/i);
  });
});
