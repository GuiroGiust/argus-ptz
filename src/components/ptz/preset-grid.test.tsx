// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import { PresetGrid } from "./preset-grid";

const ipc = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>) => undefined as unknown),
}));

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

type TestCamera = {
  id: string;
  presets: TestPreset[];
  preset_offset: [number, number, number];
  control: { protocol: string; default_pan_tilt_speed?: number; default_zoom_speed?: number };
  source_name?: string;
  status?: string;
  is_active?: boolean;
};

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

const cameraState = vi.hoisted(() => {
  const state: {
    activeCameraId: string | null;
    selectionEpoch: number;
    cameras: TestCamera[];
    patchPresetOffset: ReturnType<typeof vi.fn>;
    fetchCameras: ReturnType<typeof vi.fn>;
    upsertCamera: ReturnType<typeof vi.fn<(source: TestCamera) => void>>;
  } = {
    activeCameraId: "cam-1",
    selectionEpoch: 0,
    cameras: [
      {
        id: "cam-1",
        presets: [],
        preset_offset: [0.25, 0.04, -1] as [number, number, number],
        control: { protocol: "Uvc" },
      },
    ],
    patchPresetOffset: vi.fn(),
    /** Mirrors camera-store fetchCameras: full list reload plus connect_camera. */
    fetchCameras: vi.fn(async () => {
      await ipc.invoke("get_cameras");
      if (state.activeCameraId) {
        await ipc.invoke("connect_camera", { id: state.activeCameraId });
      }
    }),
    upsertCamera: vi.fn((source: TestCamera) => {
      // Match camera-store: replace the entry but keep the live status.
      state.cameras = state.cameras.map((camera) =>
        camera.id === source.id ? { ...source, status: camera.status ?? source.status } : camera,
      );
      probe.emit();
    }),
  };
  return state;
});

/** Counts PresetGrid body runs: the component calls useCameraStore once per selector. */
const STORE_READS_PER_BODY = 4;

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: Record<string, unknown>) => ipc.invoke(cmd, args),
}));

vi.mock("../../hooks/use-tauri", async () => {
  const { getErrorMessage } = await import("../../lib/error-message");
  return {
    useTauri: () => ({ ...tauri, getErrorMessage }),
  };
});

vi.mock("../../stores/camera-store", async () => {
  const React = await import("react");
  const useCameraStore = Object.assign(
    (sel: (state: typeof cameraState) => unknown) => {
      probe.reads += 1;
      return React.useSyncExternalStore(
        probe.subscribe,
        () => sel(cameraState),
        () => sel(cameraState),
      );
    },
    { getState: () => cameraState },
  );
  const { isStillOn, selectionTokenFor } = await vi.importActual<
    typeof import("../../stores/camera-store")
  >("../../stores/camera-store");
  return { useCameraStore, isStillOn, selectionTokenFor };
});

function restoreCamera() {
  cameraState.activeCameraId = "cam-1";
  cameraState.cameras = [
    {
      id: "cam-1",
      presets: [],
      preset_offset: [0.25, 0.04, -1] as [number, number, number],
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

function preset(partial: Partial<TestPreset> = {}): TestPreset {
  return {
    id: "p1",
    number: 1,
    name: "Wide",
    pan: 0.1,
    tilt: 0.2,
    zoom: 0.3,
    focus: 0.4,
    ...partial,
  };
}

function seedPresets(...presets: TestPreset[]) {
  const current = cameraState.cameras[0];
  cameraState.cameras = [{ ...current, presets }];
}

async function settle() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

function invokeCommands(): unknown[] {
  return ipc.invoke.mock.calls.map((call) => call[0]);
}

describe("PresetGrid save and delete", () => {
  it("saving a preset does not call get_cameras or connect_camera", async () => {
    seedPresets(preset());
    render(<PresetGrid />);

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    fireEvent.click(screen.getByRole("button", { name: /Wide/ }));
    await settle();

    expect(tauri.savePreset).toHaveBeenCalledWith("cam-1", {
      number: 1,
      name: "Wide",
      pan: 0.1,
      tilt: 0.2,
      zoom: 0.3,
      focus: 0.4,
    });
    expect(cameraState.fetchCameras).not.toHaveBeenCalled();
    expect(invokeCommands()).not.toContain("get_cameras");
    expect(invokeCommands()).not.toContain("connect_camera");
  });

  it("deleting a preset removes it from the store without get_cameras", async () => {
    const wide = preset();
    const tight = preset({ id: "p2", number: 2, name: "Tight" });
    seedPresets(wide, tight);
    render(<PresetGrid />);

    fireEvent.click(screen.getAllByTitle("Delete preset")[0]);
    await settle();

    expect(tauri.deletePreset).toHaveBeenCalledWith("cam-1", 1);
    expect(cameraState.cameras[0].presets).toEqual([tight]);
    expect(screen.queryByText("Wide")).toBeNull();
    expect(screen.getByText("Tight")).toBeTruthy();
    expect(cameraState.fetchCameras).not.toHaveBeenCalled();
    expect(invokeCommands()).not.toContain("get_cameras");
    expect(invokeCommands()).not.toContain("connect_camera");
    expect(cameraState.upsertCamera).toHaveBeenCalledWith(
      expect.objectContaining({
        id: "cam-1",
        presets: [tight],
      }),
    );
  });

  it("delete failure keeps the preset and shows the error", async () => {
    const wide = preset();
    seedPresets(wide);
    const err = { code: "Internal", message: "preset delete failed", detail: null };
    tauri.deletePreset.mockRejectedValueOnce(err);
    render(<PresetGrid />);

    fireEvent.click(screen.getByTitle("Delete preset"));
    await settle();

    expect(screen.getByText("Wide")).toBeTruthy();
    expect(cameraState.cameras[0].presets).toEqual([wide]);
    expect(cameraState.upsertCamera).not.toHaveBeenCalled();
    expect(cameraState.fetchCameras).not.toHaveBeenCalled();
    expect(screen.getByText("preset delete failed")).toBeTruthy();
  });

  it("keeps a CAMERA_UPDATED that lands during an in-flight delete", async () => {
    const wide = preset();
    const tight = preset({ id: "p2", number: 2, name: "Tight" });
    seedPresets(wide, tight);
    const current = cameraState.cameras[0];
    cameraState.cameras = [
      {
        ...current,
        source_name: "Old",
        status: "Streaming",
        is_active: true,
        preset_offset: [0.25, 0.04, -1],
        control: { protocol: "Uvc", default_pan_tilt_speed: 0.3, default_zoom_speed: 0.5 },
      },
    ];

    let release!: (value: unknown) => void;
    tauri.deletePreset.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );

    render(<PresetGrid />);
    fireEvent.click(screen.getAllByTitle("Delete preset")[0]);

    act(() => {
      cameraState.upsertCamera({
        ...cameraState.cameras[0],
        source_name: "Renamed",
        status: "Disconnected",
        is_active: false,
        preset_offset: [0.1, 0.2, 0.3],
        control: { protocol: "Uvc", default_pan_tilt_speed: 0.8, default_zoom_speed: 0.9 },
        presets: [wide, tight],
      });
    });

    await act(async () => {
      release(undefined);
      await Promise.resolve();
      await Promise.resolve();
    });

    const saved = cameraState.cameras[0];
    expect(saved.presets).toEqual([tight]);
    expect(saved.source_name).toBe("Renamed");
    expect(saved.control).toEqual({
      protocol: "Uvc",
      default_pan_tilt_speed: 0.8,
      default_zoom_speed: 0.9,
    });
    expect(saved.preset_offset).toEqual([0.1, 0.2, 0.3]);
    expect(saved.is_active).toBe(false);
    expect(saved.status).toBe("Streaming");
    expect(screen.queryByText("Wide")).toBeNull();
    expect(screen.getByText("Tight")).toBeTruthy();
    expect(cameraState.fetchCameras).not.toHaveBeenCalled();
  });
});

describe("PresetGrid add preset name", () => {
  it("failed add keeps the typed preset name", async () => {
    seedPresets(preset());
    tauri.savePreset.mockRejectedValueOnce({
      code: "Internal",
      message: "preset save failed",
      detail: null,
    });
    render(<PresetGrid />);

    const input = screen.getByLabelText<HTMLInputElement>("New preset name");
    fireEvent.change(input, { target: { value: "Door" } });
    fireEvent.click(screen.getByRole("button", { name: "+ Add" }));
    await settle();

    expect(tauri.savePreset).toHaveBeenCalledTimes(1);
    expect(input.value).toBe("Door");
    expect(screen.getByText("preset save failed")).toBeTruthy();
  });

  it("successful add clears the typed preset name", async () => {
    seedPresets(preset());
    tauri.savePreset.mockResolvedValueOnce(undefined);
    render(<PresetGrid />);

    const input = screen.getByLabelText<HTMLInputElement>("New preset name");
    fireEvent.change(input, { target: { value: "Door" } });
    fireEvent.click(screen.getByRole("button", { name: "+ Add" }));
    await settle();

    expect(tauri.savePreset).toHaveBeenCalledWith(
      "cam-1",
      expect.objectContaining({ number: 2, name: "Door" }),
    );
    expect(input.value).toBe("");
  });
});

describe("PresetGrid camera switch", () => {
  function switchTo(id: string | null) {
    if (id && !cameraState.cameras.some((camera) => camera.id === id)) {
      cameraState.cameras = [
        ...cameraState.cameras,
        {
          id,
          presets: [preset({ id: `${id}-p1` })],
          preset_offset: [0, 0, 0],
          control: { protocol: "Uvc" },
        },
      ];
    }
    if (cameraState.activeCameraId !== id) cameraState.selectionEpoch += 1;
    cameraState.activeCameraId = id;
    act(() => {
      probe.emit();
    });
  }

  async function failDelete() {
    tauri.deletePreset.mockRejectedValueOnce({
      code: "Internal",
      message: "preset delete failed",
      detail: null,
    });
    fireEvent.click(screen.getByTitle("Delete preset"));
    await settle();
  }

  it("switching the active camera clears the preset error", async () => {
    seedPresets(preset());
    render(<PresetGrid />);
    await failDelete();
    expect(screen.getByText("preset delete failed")).toBeTruthy();

    switchTo("cam-2");

    expect(screen.queryByText("preset delete failed")).toBeNull();
  });

  it("switching the active camera clears the typed preset name", () => {
    seedPresets(preset());
    render(<PresetGrid />);
    const input = screen.getByLabelText<HTMLInputElement>("New preset name");
    fireEvent.change(input, { target: { value: "Door" } });
    expect(input.value).toBe("Door");

    switchTo("cam-2");

    expect(screen.getByLabelText<HTMLInputElement>("New preset name").value).toBe("");
  });

  it("a failed delete that resolves after a camera switch does not show its error on the new camera", async () => {
    seedPresets(preset());
    let rejectDelete!: (reason: unknown) => void;
    tauri.deletePreset.mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          rejectDelete = reject;
        }),
    );
    render(<PresetGrid />);
    fireEvent.click(screen.getByTitle("Delete preset"));

    switchTo("cam-2");

    await act(async () => {
      rejectDelete({ code: "Internal", message: "preset delete failed", detail: null });
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(tauri.deletePreset).toHaveBeenCalledWith("cam-1", 1);
    expect(screen.queryByText("preset delete failed")).toBeNull();
  });

  it("late successful add on the old camera does not clear the name typed for the new camera", async () => {
    seedPresets(preset());
    let resolveSave!: () => void;
    tauri.savePreset.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveSave = resolve;
        }),
    );
    render(<PresetGrid />);
    fireEvent.change(screen.getByLabelText("New preset name"), { target: { value: "Door" } });
    fireEvent.click(screen.getByRole("button", { name: "+ Add" }));

    switchTo("cam-2");
    const input = screen.getByLabelText<HTMLInputElement>("New preset name");
    fireEvent.change(input, { target: { value: "Gate" } });

    await act(async () => {
      resolveSave();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(tauri.savePreset).toHaveBeenCalledWith(
      "cam-1",
      expect.objectContaining({ name: "Door" }),
    );
    expect(screen.getByLabelText<HTMLInputElement>("New preset name").value).toBe("Gate");
  });

  it("successful add on the same camera still clears the typed name", async () => {
    seedPresets(preset());
    tauri.savePreset.mockResolvedValueOnce(undefined);
    render(<PresetGrid />);
    const input = screen.getByLabelText<HTMLInputElement>("New preset name");
    fireEvent.change(input, { target: { value: "Door" } });
    fireEvent.click(screen.getByRole("button", { name: "+ Add" }));
    await settle();

    expect(screen.getByLabelText<HTMLInputElement>("New preset name").value).toBe("");
  });

  it("a late add from the first visit to a camera does not clear the name typed on the second visit", async () => {
    seedPresets(preset());
    let resolveSave!: () => void;
    tauri.savePreset.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveSave = resolve;
        }),
    );
    render(<PresetGrid />);
    fireEvent.change(screen.getByLabelText("New preset name"), { target: { value: "Door" } });
    fireEvent.click(screen.getByRole("button", { name: "+ Add" }));

    switchTo("cam-2");
    switchTo("cam-1");
    fireEvent.change(screen.getByLabelText("New preset name"), { target: { value: "Gate" } });

    await act(async () => {
      resolveSave();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByLabelText<HTMLInputElement>("New preset name").value).toBe("Gate");
  });

  it("a failed add from the first visit to a camera does not show its error on the second visit", async () => {
    seedPresets(preset());
    let rejectSave!: (reason: unknown) => void;
    tauri.savePreset.mockImplementationOnce(
      () =>
        new Promise<void>((_resolve, reject) => {
          rejectSave = reject;
        }),
    );
    render(<PresetGrid />);
    fireEvent.click(screen.getByRole("button", { name: "+ Add" }));

    switchTo("cam-2");
    switchTo("cam-1");

    await act(async () => {
      rejectSave({ code: "Internal", message: "preset save failed", detail: null });
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.queryByText("preset save failed")).toBeNull();
  });

  /** Store moves to cam-2 without an emit, so the grid still shows cam-1's tiles. */
  function switchStoreWithoutRender() {
    cameraState.cameras = [
      ...cameraState.cameras,
      {
        id: "cam-2",
        presets: [preset({ id: "cam-2-p1", name: "Gate" })],
        preset_offset: [0, 0, 0],
        control: { protocol: "Uvc" },
      },
    ];
    cameraState.selectionEpoch += 1;
    cameraState.activeCameraId = "cam-2";
  }

  it("a delete click after the store switched but before re-render does nothing", async () => {
    seedPresets(preset());
    render(<PresetGrid />);
    switchStoreWithoutRender();

    fireEvent.click(screen.getByTitle("Delete preset"));
    await settle();

    expect(tauri.deletePreset).not.toHaveBeenCalled();
    expect(cameraState.upsertCamera).not.toHaveBeenCalled();
    expect(cameraState.cameras.find((c) => c.id === "cam-2")?.presets).toEqual([
      preset({ id: "cam-2-p1", name: "Gate" }),
    ]);
  });

  it("a recall click after the store switched but before re-render does nothing", async () => {
    seedPresets(preset());
    render(<PresetGrid />);
    switchStoreWithoutRender();

    fireEvent.click(screen.getByTitle("Recall Wide"));
    await settle();

    expect(tauri.recallPreset).not.toHaveBeenCalled();
  });

  it("re-render with the same active camera keeps the typed name", () => {
    seedPresets(preset());
    render(<PresetGrid />);
    const input = screen.getByLabelText<HTMLInputElement>("New preset name");
    fireEvent.change(input, { target: { value: "Door" } });

    act(() => {
      probe.emit();
    });

    expect(screen.getByLabelText<HTMLInputElement>("New preset name").value).toBe("Door");
  });

  it("switching away and back through no selection still clears the error", async () => {
    seedPresets(preset());
    render(<PresetGrid />);
    await failDelete();
    expect(screen.getByText("preset delete failed")).toBeTruthy();

    switchTo(null);
    switchTo("cam-2");

    expect(screen.queryByText("preset delete failed")).toBeNull();
  });
});
