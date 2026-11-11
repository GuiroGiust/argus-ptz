// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import { PresetGrid } from "./preset-grid";

const tauri = vi.hoisted(() => ({
  recallPreset: vi.fn(),
  deletePreset: vi.fn(),
  savePreset: vi.fn(),
  setPresetOffsetFromCurrent: vi.fn(),
  clearPresetOffset: vi.fn(),
  getErrorMessage: (e: unknown) => String(e),
}));

const cameraState = vi.hoisted(() => ({
  activeCameraId: "cam-1",
  cameras: [
    {
      id: "cam-1",
      presets: [],
      preset_offset: [0.25, 0.04, -1],
      control: { protocol: "Uvc" },
    },
  ],
  patchPresetOffset: vi.fn(),
  fetchCameras: vi.fn(),
}));

vi.mock("../../hooks/use-tauri", () => ({
  useTauri: () => tauri,
}));

vi.mock("../../stores/camera-store", () => ({
  useCameraStore: (sel: (state: typeof cameraState) => unknown) =>
    sel(cameraState),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("PresetGrid header", () => {
  it("Reset and Go/Save toggle are separate elements reachable by role and name", () => {
    render(<PresetGrid compact />);

    const reset = screen.getByRole("button", { name: "Reset" });
    const go = screen.getByRole("button", { name: "Go" });
    const save = screen.getByRole("button", { name: "Save" });

    expect(reset).not.toBe(go);
    expect(reset).not.toBe(save);
    expect(go).not.toBe(save);
  });

  it("clicking Reset calls the reset handler, not the toggle", () => {
    render(<PresetGrid compact />);

    const reset = screen.getByRole("button", { name: "Reset" });
    fireEvent.click(reset);

    expect(tauri.clearPresetOffset).toHaveBeenCalledWith("cam-1");

    const go = screen.getByRole("button", { name: "Go" });
    const save = screen.getByRole("button", { name: "Save" });
    expect(go.className).toContain("bg-accent");
    expect(save.className).not.toContain("bg-accent");
  });

  it("clicking the Go/Save toggle does not call the reset handler", () => {
    render(<PresetGrid compact />);

    const save = screen.getByRole("button", { name: "Save" });
    fireEvent.click(save);

    expect(tauri.clearPresetOffset).not.toHaveBeenCalled();

    const go = screen.getByRole("button", { name: "Go" });
    expect(save.className).toContain("bg-accent");
    expect(go.className).not.toContain("bg-accent");

    fireEvent.click(go);
    expect(tauri.clearPresetOffset).not.toHaveBeenCalled();
  });
});
