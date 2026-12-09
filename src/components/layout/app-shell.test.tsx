// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";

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
vi.mock("../ptz/ptz-control-panel", () => ({
  PtzControlPanel: ({ compact }: { compact?: boolean }) =>
    compact ? <div data-testid="ptz-compact" /> : (
      <div data-testid="ptz-grid">
        <button type="button">New Center</button>
        <button type="button">Reset</button>
        <button type="button">Go</button>
        <button type="button">Save</button>
        <button type="button">Spd+</button>
      </div>
    ),
}));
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

describe("AppShell grid PTZ dock", () => {
  it("grid cameras dock is wide, scroll-reachable, and exposes PTZ controls", () => {
    act(() => {
      useUiStore.getState().setLayoutMode("grid");
      useUiStore.getState().setActiveNav("cameras");
    });
    render(<AppShell />);

    const dock = screen.getByTestId("grid-ptz-dock");
    // jsdom does not compute CSS; class assertions would fail if the dock were still 420px / overflow-hidden.
    expect(dock.className).toContain("w-[min(56rem,calc(100vw-2rem))]");
    expect(dock.className).not.toContain("w-[min(420px");
    expect(dock.className).toContain("overflow-y-auto");
    expect(dock.className).not.toContain("overflow-hidden");
    expect(dock.className).toContain("max-h-[min(70vh,520px)]");

    for (const name of ["New Center", "Reset", "Go", "Save", "Spd+"]) {
      expect(dock.contains(screen.getByRole("button", { name }))).toBe(true);
    }
  });

  it("pip keeps compact under-hero dock with height cap and no fixed grid overlay", () => {
    act(() => {
      useUiStore.getState().setLayoutMode("pip");
      useUiStore.getState().setActiveNav("cameras");
    });
    render(<AppShell />);

    expect(screen.getByTestId("ptz-compact")).toBeTruthy();
    expect(screen.queryByTestId("grid-ptz-dock")).toBeNull();

    const compact = screen.getByTestId("ptz-compact");
    const section = compact.closest("section");
    expect(section).not.toBeNull();
    expect(section?.className).toContain("h-[min(36vh,300px)]");
    expect(section?.className).toContain("max-h-[min(36vh,300px)]");
    expect(section?.className).not.toContain("fixed");
    expect(section?.className).not.toContain("bottom-4");
  });

  it("list dock scrolls the full PTZ controls instead of clipping them", () => {
    act(() => {
      useUiStore.getState().setLayoutMode("list");
      useUiStore.getState().setActiveNav("cameras");
    });
    render(<AppShell />);

    const dock = screen.getByTestId("list-ptz-dock");
    expect(dock.className).toContain("overflow-y-auto");
    expect(dock.className).not.toContain("overflow-hidden");
    expect(dock.className).toContain("max-h-[min(70vh,520px)]");
    expect(dock.className).not.toContain("fixed");
    expect(dock.className).not.toContain("bottom-4");
    expect(screen.queryByTestId("grid-ptz-dock")).toBeNull();
    expect(screen.queryByTestId("ptz-compact")).toBeNull();

    const main = dock.parentElement;
    expect(main?.style.gridTemplateRows).toContain("minmax(8rem, min(70vh, 520px))");

    for (const name of ["New Center", "Reset", "Go", "Save", "Spd+"]) {
      expect(dock.contains(screen.getByRole("button", { name }))).toBe(true);
    }
  });
});
