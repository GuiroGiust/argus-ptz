// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import { getErrorMessage } from "../../lib/error-message";
import { EVENTS } from "../../lib/constants";
import { PatrolSequenceEditor } from "./patrol-sequence-editor";

type PatrolProgress = {
  camera_id: string;
  preset_number: number;
  step_index: number;
  step_count: number;
  running: boolean;
  message: string;
};

const tauri = vi.hoisted(() => ({
  startPatrol: vi.fn(() => Promise.resolve()),
  stopPatrol: vi.fn(() => Promise.resolve()),
  isPatrolRunning: vi.fn(() => Promise.resolve(false)),
}));

const patrolEvents = vi.hoisted(() => ({
  event: "",
  handler: null as ((payload: PatrolProgress) => void) | null,
}));

const cameraState = vi.hoisted(() => ({
  activeCameraId: "cam-1" as string | null,
  cameras: [
    {
      id: "cam-1",
      source_name: "Stage",
      presets: [
        { number: 4, name: "Wide" },
        { number: 9, name: "" },
      ],
    },
  ] as Array<{
    id: string;
    source_name: string;
    presets: { number: number; name: string }[];
  }>,
}));

vi.mock("../../hooks/use-tauri", async () => {
  const { getErrorMessage: mapError } = await import("../../lib/error-message");
  return {
    useTauri: () => ({ ...tauri, getErrorMessage: mapError }),
  };
});

vi.mock("../../hooks/use-tauri-event", () => ({
  useTauriEvent: (event: string, handler: (payload: PatrolProgress) => void) => {
    patrolEvents.event = event;
    patrolEvents.handler = handler;
  },
}));

vi.mock("../../stores/camera-store", () => ({
  useCameraStore: (sel: (state: typeof cameraState) => unknown) => sel(cameraState),
}));

function resetCamera() {
  cameraState.activeCameraId = "cam-1";
  cameraState.cameras = [
    {
      id: "cam-1",
      source_name: "Stage",
      presets: [
        { number: 4, name: "Wide" },
        { number: 9, name: "" },
      ],
    },
  ];
}

function selects(): HTMLSelectElement[] {
  return screen.getAllByRole("combobox");
}

function dwells(): HTMLInputElement[] {
  return screen.getAllByRole("spinbutton");
}

function addStep() {
  fireEvent.click(screen.getByRole("button", { name: "+ Step" }));
}

function startButton(): HTMLButtonElement {
  return screen.getByRole("button", { name: "Start patrol" }) as HTMLButtonElement;
}

async function renderEditor() {
  const view = render(<PatrolSequenceEditor />);
  await act(async () => {
    await Promise.resolve();
  });
  return view;
}

beforeEach(() => {
  resetCamera();
  patrolEvents.event = "";
  patrolEvents.handler = null;
  tauri.startPatrol.mockReset();
  tauri.startPatrol.mockResolvedValue(undefined);
  tauri.stopPatrol.mockReset();
  tauri.stopPatrol.mockResolvedValue(undefined);
  tauri.isPatrolRunning.mockReset();
  tauri.isPatrolRunning.mockResolvedValue(false);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("PatrolSequenceEditor", () => {
  it("adds a step on the first preset with dwell 5", async () => {
    await renderEditor();
    addStep();

    expect(selects()).toHaveLength(1);
    expect(selects()[0].value).toBe("4");
    expect(dwells()[0].value).toBe("5");
  });

  it("adds preset 1 with dwell 5 when the camera has no presets", async () => {
    cameraState.cameras = [{ id: "cam-1", source_name: "Stage", presets: [] }];
    await renderEditor();
    addStep();

    expect(selects()[0].value).toBe("1");
    expect(dwells()[0].value).toBe("5");
  });

  it("clamps a dwell of 0 to 1 and 999 to 300", async () => {
    await renderEditor();
    addStep();

    fireEvent.change(dwells()[0], { target: { value: "0" } });
    expect(dwells()[0].value).toBe("1");

    fireEvent.change(dwells()[0], { target: { value: "999" } });
    expect(dwells()[0].value).toBe("300");
  });

  it("ignores up on the first step and down on the last step", async () => {
    await renderEditor();
    addStep();
    addStep();
    fireEvent.change(selects()[1], { target: { value: "9" } });

    fireEvent.click(screen.getAllByRole("button", { name: "↑" })[0]);
    expect(selects().map((s) => s.value)).toEqual(["4", "9"]);

    fireEvent.click(screen.getAllByRole("button", { name: "↓" })[1]);
    expect(selects().map((s) => s.value)).toEqual(["4", "9"]);
  });

  it("removes the chosen step", async () => {
    await renderEditor();
    addStep();
    addStep();
    fireEvent.change(selects()[1], { target: { value: "9" } });

    fireEvent.click(screen.getAllByRole("button", { name: "×" })[0]);

    expect(selects()).toHaveLength(1);
    expect(selects()[0].value).toBe("9");
    expect(screen.queryByText("No steps")).toBeNull();
  });

  it("disables Start without a camera or without steps", async () => {
    cameraState.activeCameraId = null;
    await renderEditor();
    addStep();

    expect(startButton().disabled).toBe(true);
    fireEvent.click(startButton());
    expect(tauri.startPatrol).not.toHaveBeenCalled();

    cleanup();
    resetCamera();
    await renderEditor();

    expect(startButton().disabled).toBe(true);
    fireEvent.click(startButton());
    expect(tauri.startPatrol).not.toHaveBeenCalled();

    addStep();
    expect(startButton().disabled).toBe(false);
  });

  it("starts with the camera id and clamped steps, then shows Stop", async () => {
    await renderEditor();
    addStep();
    fireEvent.change(dwells()[0], { target: { value: "999" } });
    addStep();
    fireEvent.change(dwells()[1], { target: { value: "0" } });
    fireEvent.change(selects()[1], { target: { value: "9" } });

    fireEvent.click(startButton());

    expect(await screen.findByRole("button", { name: "Stop" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start patrol" })).toBeNull();
    expect(tauri.startPatrol).toHaveBeenCalledWith("cam-1", [
      { preset_number: 4, dwell_secs: 300 },
      { preset_number: 9, dwell_secs: 1 },
    ]);
  });

  it("shows getErrorMessage text when start is rejected", async () => {
    const failure = { code: "Patrol", message: "servo busy", detail: null };
    tauri.startPatrol.mockRejectedValueOnce(failure);
    await renderEditor();
    addStep();

    fireEvent.click(startButton());

    expect(await screen.findByText(getErrorMessage(failure))).toBeTruthy();
    expect(startButton()).toBeTruthy();
    expect(startButton().disabled).toBe(false);
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("returns to Start when a progress event reports running false", async () => {
    await renderEditor();
    addStep();
    fireEvent.click(startButton());
    expect(await screen.findByRole("button", { name: "Stop" })).toBeTruthy();

    expect(patrolEvents.event).toBe(EVENTS.PATROL_PROGRESS);
    const emit = patrolEvents.handler;
    expect(emit).not.toBeNull();
    await act(async () => {
      emit?.({
        camera_id: "cam-1",
        preset_number: 0,
        step_index: 0,
        step_count: 1,
        running: false,
        message: "Patrol stopped",
      });
    });

    expect(startButton()).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
    expect(screen.getByText("○ Patrol stopped")).toBeTruthy();
  });

  it("switching active camera clears the steps", async () => {
    cameraState.cameras = [
      {
        id: "cam-1",
        source_name: "Stage",
        presets: [
          { number: 4, name: "Wide" },
          { number: 9, name: "" },
        ],
      },
      {
        id: "cam-2",
        source_name: "House",
        presets: [
          { number: 2, name: "X" },
          { number: 3, name: "Y" },
        ],
      },
    ];
    const { rerender } = await renderEditor();
    addStep();
    fireEvent.change(selects()[0], { target: { value: "9" } });

    const failure = { code: "Patrol", message: "servo busy", detail: null };
    tauri.startPatrol.mockRejectedValueOnce(failure);
    fireEvent.click(startButton());
    expect(await screen.findByText(getErrorMessage(failure))).toBeTruthy();

    const emit = patrolEvents.handler;
    expect(emit).not.toBeNull();
    await act(async () => {
      emit?.({
        camera_id: "cam-1",
        preset_number: 9,
        step_index: 0,
        step_count: 1,
        running: false,
        message: "At preset",
      });
    });
    expect(screen.getByText("○ At preset")).toBeTruthy();

    cameraState.activeCameraId = "cam-2";
    rerender(<PatrolSequenceEditor />);

    expect(screen.getByText("No steps")).toBeTruthy();
    expect(screen.queryByRole("combobox")).toBeNull();
    expect(screen.queryByText(getErrorMessage(failure))).toBeNull();
    expect(screen.queryByText("○ At preset")).toBeNull();
    expect(screen.getByText("House")).toBeTruthy();
  });

  it('a step whose preset was deleted shows "(missing)" and Start is disabled', async () => {
    const { rerender } = await renderEditor();
    addStep();
    fireEvent.change(selects()[0], { target: { value: "9" } });
    expect(startButton().disabled).toBe(false);

    cameraState.cameras = [
      {
        id: "cam-1",
        source_name: "Stage",
        presets: [{ number: 4, name: "Wide" }],
      },
    ];
    rerender(<PatrolSequenceEditor />);

    const select = selects()[0];
    expect(select.value).toBe("9");
    expect(select.selectedOptions[0].textContent).toBe("9: (missing)");
    expect(startButton().disabled).toBe(true);
    expect(screen.getByText("A step points at a missing preset.")).toBeTruthy();
    fireEvent.click(startButton());
    expect(tauri.startPatrol).not.toHaveBeenCalled();

    fireEvent.change(select, { target: { value: "4" } });
    expect(selects()[0].value).toBe("4");
    expect(startButton().disabled).toBe(false);
    expect(screen.queryByText("A step points at a missing preset.")).toBeNull();
  });

  it("a step added with no presets keeps showing 1 after presets load", async () => {
    cameraState.cameras = [{ id: "cam-1", source_name: "Stage", presets: [] }];
    const { rerender } = await renderEditor();
    addStep();

    expect(selects()[0].value).toBe("1");
    expect(selects()[0].selectedOptions[0].textContent).toBe("1: (missing)");

    cameraState.cameras = [
      {
        id: "cam-1",
        source_name: "Stage",
        presets: [
          { number: 2, name: "X" },
          { number: 3, name: "Y" },
        ],
      },
    ];
    rerender(<PatrolSequenceEditor />);

    expect(selects()).toHaveLength(1);
    expect(selects()[0].value).toBe("1");
    expect(selects()[0].selectedOptions[0].textContent).toBe("1: (missing)");
    expect(screen.getByText("A step points at a missing preset.")).toBeTruthy();
    expect(startButton().disabled).toBe(true);
    fireEvent.click(startButton());
    expect(tauri.startPatrol).not.toHaveBeenCalled();
  });

  it("double-click Start invokes start_patrol once", async () => {
    let release: () => void = () => {};
    tauri.startPatrol.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          release = resolve;
        }),
    );
    await renderEditor();
    addStep();

    fireEvent.click(startButton());
    expect(startButton().disabled).toBe(true);
    fireEvent.click(startButton());

    expect(tauri.startPatrol).toHaveBeenCalledTimes(1);
    expect(tauri.startPatrol).toHaveBeenCalledWith("cam-1", [{ preset_number: 4, dwell_secs: 5 }]);

    await act(async () => {
      release();
    });

    expect(await screen.findByRole("button", { name: "Stop" })).toBeTruthy();
    expect(tauri.startPatrol).toHaveBeenCalledTimes(1);
  });

  it("keeps steps on first mount, rehydrate, and null-to-id", async () => {
    cameraState.activeCameraId = null;
    const { rerender } = await renderEditor();
    addStep();
    expect(selects()[0].value).toBe("1");
    expect(selects()[0].selectedOptions[0].textContent).toBe("1: (missing)");
    expect(screen.getByText("A step points at a missing preset.")).toBeTruthy();

    cameraState.activeCameraId = "cam-1";
    rerender(<PatrolSequenceEditor />);

    expect(selects()).toHaveLength(1);
    expect(selects()[0].value).toBe("1");
    expect(selects()[0].selectedOptions[0].textContent).toBe("1: (missing)");

    fireEvent.change(selects()[0], { target: { value: "4" } });
    rerender(<PatrolSequenceEditor />);

    expect(selects()).toHaveLength(1);
    expect(selects()[0].value).toBe("4");
    expect(screen.queryByText("No steps")).toBeNull();
  });

  it("StrictMode double effects on the same camera do not clear steps", async () => {
    const { rerender } = render(
      <StrictMode>
        <PatrolSequenceEditor />
      </StrictMode>,
    );
    await act(async () => {
      await Promise.resolve();
    });
    addStep();
    expect(selects()).toHaveLength(1);
    expect(selects()[0].value).toBe("4");

    rerender(
      <StrictMode>
        <PatrolSequenceEditor />
      </StrictMode>,
    );

    expect(selects()).toHaveLength(1);
    expect(selects()[0].value).toBe("4");
    expect(screen.queryByText("No steps")).toBeNull();
  });

  it("unmount during start does not set state or leave the latch stuck", async () => {
    let release: (error?: unknown) => void = () => {};
    tauri.startPatrol.mockImplementation(
      () =>
        new Promise<void>((resolve, reject) => {
          release = (error) => (error ? reject(error) : resolve());
        }),
    );
    const { unmount } = await renderEditor();
    addStep();
    fireEvent.click(startButton());
    expect(tauri.startPatrol).toHaveBeenCalledTimes(1);

    unmount();
    await act(async () => {
      release({ code: "Patrol", message: "servo busy", detail: null });
    });

    await renderEditor();
    addStep();
    expect(startButton().disabled).toBe(false);
    fireEvent.click(startButton());
    expect(tauri.startPatrol).toHaveBeenCalledTimes(2);
  });
  function deferMountQuery(): () => (value: boolean) => void {
    let resolveQuery: (value: boolean) => void = () => {};
    tauri.isPatrolRunning.mockImplementation(
      () =>
        new Promise<boolean>((resolve) => {
          resolveQuery = resolve;
        }),
    );
    return () => resolveQuery;
  }

  async function renderWithPendingQuery() {
    await act(async () => {
      render(<PatrolSequenceEditor />);
    });
  }

  it("late is_patrol_running false after Start keeps Stop shown", async () => {
    const query = deferMountQuery();
    await renderWithPendingQuery();
    addStep();
    fireEvent.click(startButton());
    expect(await screen.findByRole("button", { name: "Stop" })).toBeTruthy();

    await act(async () => {
      query()(false);
    });

    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start patrol" })).toBeNull();
  });

  it("late is_patrol_running true after stopped progress keeps Start shown", async () => {
    const query = deferMountQuery();
    await renderWithPendingQuery();
    addStep();
    await act(async () => {
      patrolEvents.handler?.({
        camera_id: "cam-1",
        preset_number: 0,
        step_index: 0,
        step_count: 1,
        running: false,
        message: "Patrol stopped",
      });
    });
    expect(startButton()).toBeTruthy();

    await act(async () => {
      query()(true);
    });

    expect(startButton()).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("mount query applies when no newer state arrived", async () => {
    const query = deferMountQuery();
    await renderWithPendingQuery();
    addStep();

    await act(async () => {
      query()(true);
    });

    expect(await screen.findByRole("button", { name: "Stop" })).toBeTruthy();
  });
});
