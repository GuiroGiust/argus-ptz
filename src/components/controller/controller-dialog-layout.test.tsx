// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { ControllerRemapDialog } from "./controller-remap-dialog";
import { ControllerByteMapper } from "./controller-byte-mapper";
import { WizardStepIdle } from "./wizard-step-idle";
import { WizardStepReview } from "./wizard-step-review";
import { useUiStore } from "../../stores/ui-store";
import { useControllerStore } from "../../stores/controller-store";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn((command: string) => {
    if (command === "load_vendor_profile") return Promise.resolve(null);
    if (command === "list_controller_profiles") return Promise.resolve([]);
    if (command === "list_controllers") return Promise.resolve([]);
    return Promise.resolve(null);
  }),
  Channel: class {},
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

function expectActionOutsideScroll(actionName: string) {
  const body = document.querySelector("[data-dialog-body]");
  const footer = document.querySelector("[data-dialog-footer]");
  const action = screen.getByRole("button", { name: actionName });
  expect(body).toBeTruthy();
  expect(body?.className).toMatch(/overflow-y-auto|overflow-auto/);
  expect(footer).toBeTruthy();
  expect(body?.contains(action)).toBe(false);
  expect(footer?.contains(action)).toBe(true);
}

afterEach(() => {
  cleanup();
  useUiStore.getState().closeRemapDialog();
  useControllerStore.setState({ controllers: [], profiles: [], activeProfileId: null });
});

describe("controller dialog scroll and footer", () => {
  it("keeps remap save outside the scrolling body", () => {
    useUiStore.getState().openRemapDialog();
    render(<ControllerRemapDialog />);
    expectActionOutsideScroll("Save");
  });

  it("keeps byte-map save outside the overview scroller", async () => {
    useControllerStore.setState({
      controllers: [
        {
          id: "054C:09CC:test",
          display_name: "Pad",
          controller_type: "gamepad",
          available_axes: [],
          button_count: 0,
          axes: [],
          has_vendor_profile: false,
          button_byte_offsets: [],
        },
      ],
    });
    render(<ControllerByteMapper controllerId="054C:09CC:test" onProfileSaved={() => {}} />);
    await screen.findByRole("button", { name: "Save" });
    expectActionOutsideScroll("Save");
  });

  it("keeps idle calibration actions outside the scrolling body", () => {
    render(<WizardStepIdle controllerId="c1" onComplete={() => {}} />);
    expectActionOutsideScroll("Start Calibration");
  });

  it("keeps review save outside the scrolling body", () => {
    render(
      <WizardStepReview
        controllerId="054C:09CC:test"
        displayName="Pad"
        mappedAxes={[]}
        mappedDpad={null}
        mappedButtons={[]}
        onBack={() => {}}
        onSaved={() => {}}
      />,
    );
    expectActionOutsideScroll("Save & Close");
  });
});
