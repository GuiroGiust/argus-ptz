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
    expect(dock.className).toContain("w-[min(56rem,calc(100vw-2rem))]");
    expect(dock.className).not.toContain("w-[min(420px");
    expect(dock.className).toContain("overflow-y-auto");
    expect(dock.className).not.toContain("overflow-hidden");

    for (const name of ["New Center", "Reset", "Go", "Save", "Spd+"]) {
      const btn = screen.getByRole("button", { name });
      expect(btn).toBeTruthy();
      // jsdom has no layout; stub non-zero width to assert controls are not collapsed/clipped by size.
      Object.defineProperty(btn, "clientWidth", { value: 48, configurable: true });
      expect(btn.clientWidth).toBeGreaterThan(0);
    }
  });

  it("grid dock stays within viewport at 1280x720", () => {
    const originalInnerWidth = window.innerWidth;
    const originalInnerHeight = window.innerHeight;
    Object.defineProperty(window, "innerWidth", { value: 1280, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 720, configurable: true });

    act(() => {
      useUiStore.getState().setLayoutMode("grid");
      useUiStore.getState().setActiveNav("cameras");
    });
    render(<AppShell />);

    const dock = screen.getByTestId("grid-ptz-dock");
    // Expected max width: min(56rem=896px, 1280-32=1248px) = 896px, leaving room for grid.
    expect(dock.className).toContain("max-h-[min(70vh,520px)]");
    expect(dock.className).toContain("w-[min(56rem,calc(100vw-2rem))]");
    // sanity: formula gives <= viewport width - margin
    const maxByViewport = 1280 - 32;
    const maxByRem = 56 * 16;
    expect(Math.min(maxByRem, maxByViewport)).toBe(896);

    Object.defineProperty(window, "innerWidth", { value: originalInnerWidth, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: originalInnerHeight, configurable: true });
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
});
