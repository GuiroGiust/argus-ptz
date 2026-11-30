// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render } from "@testing-library/react";

import { useUiStore } from "../../stores/ui-store";

const setPtzInputArmed = vi.hoisted(() =>
  vi.fn<(armed: boolean) => Promise<void>>(async () => {}),
);

// Real useTauri() returns a new closure on every call. A stable mock would
// hide the extra set_ptz_input_armed invoke on a same-nav re-render.
vi.mock("../../hooks/use-tauri", () => ({
  useTauri: () => ({
    setPtzInputArmed: (armed: boolean) => setPtzInputArmed(armed),
  }),
}));

vi.mock("../camera/camera-grid", () => ({ CameraGrid: () => null }));
vi.mock("../ptz/ptz-control-panel", () => ({ PtzControlPanel: () => null }));
vi.mock("../controller/controller-remap-dialog", () => ({
  ControllerRemapDialog: () => null,
}));
vi.mock("../config/camera-config-dialog", () => ({ CameraConfigPanel: () => null }));
vi.mock("../advanced/advanced-features-panel", () => ({
  AdvancedFeaturesPanel: () => null,
}));
vi.mock("../hotkeys/hotkeys-panel", () => ({ HotkeysPanel: () => null }));

import { AppShell } from "./app-shell";

beforeEach(() => {
  setPtzInputArmed.mockClear();
  useUiStore.setState({
    activeNav: "cameras",
    remapDialogOpen: false,
    sidebarOpen: false,
    layoutMode: "pip",
  });
});

afterEach(() => {
  cleanup();
});

describe("AppShell setPtzInputArmed", () => {
  it("arms once for a nav, again only when nav or remap changes", () => {
    const view = render(<AppShell />);

    expect(setPtzInputArmed).toHaveBeenCalledTimes(1);
    expect(setPtzInputArmed).toHaveBeenLastCalledWith(true);

    view.rerender(<AppShell />);
    act(() => {
      useUiStore.getState().setSidebarOpen(true);
    });
    expect(setPtzInputArmed).toHaveBeenCalledTimes(1);

    act(() => {
      useUiStore.getState().setActiveNav("settings");
    });
    expect(setPtzInputArmed).toHaveBeenCalledTimes(2);
    expect(setPtzInputArmed).toHaveBeenLastCalledWith(false);

    act(() => {
      useUiStore.getState().setActiveNav("cameras");
    });
    act(() => {
      useUiStore.getState().openRemapDialog();
    });
    expect(setPtzInputArmed).toHaveBeenLastCalledWith(false);
  });
});
