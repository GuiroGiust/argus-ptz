// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import { PresetGrid } from "./preset-grid";

const tauri = vi.hoisted(() => ({
  recallPreset: vi.fn(),
  deletePreset: vi.fn(),
  savePreset: vi.fn(),
  setPresetOffsetFromCurrent: vi.fn(),
  clearPresetOffset: vi.fn(),
  getErrorMessage: (e: unknown) => String(e),
}));

type TestPreset = {
  id: string;
  number: number;
  name: string;
  pan: number;
  tilt: number;
  zoom: number;
  focus: number;
};

const cameraState = vi.hoisted(() => ({
  activeCameraId: "cam-1" as string | null,
  cameras: [
    {
      id: "cam-1",
      presets: [] as TestPreset[],
      preset_offset: [0.25, 0.04, -1] as [number, number, number],
      control: { protocol: "Uvc" },
    },
  ],
  patchPresetOffset: vi.fn(),
  fetchCameras: vi.fn(),
}));

/** Counts PresetGrid body runs: the component calls useCameraStore once per selector. */
const STORE_READS_PER_BODY = 4;

const probe = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  return {
    reads: 0,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    emit() {
      for (const listener of [...listeners]) listener();
    },
  };
});

vi.mock("../../hooks/use-tauri", () => ({
  useTauri: () => tauri,
}));

vi.mock("../../stores/camera-store", async () => {
  const React = await import("react");
  return {
    useCameraStore: (sel: (state: typeof cameraState) => unknown) => {
      probe.reads += 1;
      return React.useSyncExternalStore(
        probe.subscribe,
        () => sel(cameraState),
        () => sel(cameraState),
      );
    },
  };
});

function restoreCamera() {
  cameraState.activeCameraId = "cam-1";
  cameraState.cameras = [
    {
      id: "cam-1",
      presets: [],
      preset_offset: [0.25, 0.04, -1],
      control: { protocol: "Uvc" },
    },
  ];
  probe.reads = 0;
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  restoreCamera();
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

describe("PresetGrid memo", () => {
  it("runs the grid body once when a parent re-renders ten times with the same props", () => {
    function SamePropsParent({ generation }: { generation: number }) {
      return (
        <>
          <span data-testid="generation">{generation}</span>
          <PresetGrid compact fillHeight />
        </>
      );
    }

    probe.reads = 0;
    const { rerender } = render(<SamePropsParent generation={0} />);
    expect(screen.getByRole("button", { name: "Reset" })).toBeTruthy();
    expect(probe.reads).toBe(STORE_READS_PER_BODY);

    for (let generation = 1; generation <= 10; generation += 1) {
      rerender(<SamePropsParent generation={generation} />);
    }

    expect(screen.getByTestId("generation").textContent).toBe("10");
    expect(probe.reads).toBe(STORE_READS_PER_BODY);
  });

  it("re-renders when compact changes", () => {
    probe.reads = 0;
    const { rerender } = render(<PresetGrid compact fillHeight />);
    expect(screen.getByRole("heading", { name: "Presets" }).className).toContain(
      "text-[11px]",
    );
    expect(probe.reads).toBe(STORE_READS_PER_BODY);

    rerender(<PresetGrid compact={false} fillHeight />);

    expect(screen.getByRole("heading", { name: "Presets" }).className).toContain(
      "text-sm",
    );
    expect(probe.reads).toBe(STORE_READS_PER_BODY * 2);
  });

  it("re-renders when the active camera presets change", () => {
    probe.reads = 0;
    render(<PresetGrid compact fillHeight />);
    expect(screen.getByText("No presets")).toBeTruthy();
    expect(probe.reads).toBe(STORE_READS_PER_BODY);

    act(() => {
      const current = cameraState.cameras[0];
      cameraState.cameras = [
        {
          ...current,
          presets: [
            {
              id: "p1",
              number: 1,
              name: "Wide",
              pan: 0,
              tilt: 0,
              zoom: 0,
              focus: 0,
            },
          ],
        },
      ];
      probe.emit();
    });

    expect(screen.getByText("Wide")).toBeTruthy();
    expect(screen.queryByText("No presets")).toBeNull();
    expect(probe.reads).toBe(STORE_READS_PER_BODY * 2);
  });
});
