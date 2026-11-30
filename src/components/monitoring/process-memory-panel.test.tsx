// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import { getErrorMessage } from "../../lib/error-message";
import { ProcessMemoryPanel } from "./process-memory-panel";

/** Spec §8.1 — idle <100, 1-cam <130, 4-cam <250 MB. Poll is 5s. */
const SPEC_IDLE_MB = 100;
const SPEC_ONE_CAM_MB = 130;
const SPEC_FOUR_CAM_MB = 250;
const SPEC_POLL_MS = 5000;

interface ProcessMemoryDto {
  working_set_mb: number;
  private_mb: number;
  tree_working_set_mb?: number | null;
  process_count: number;
  platform: string;
  note: string;
}

const invoke = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({
  invoke,
}));

vi.mock("../../hooks/use-tauri", () => ({
  useTauri: () => ({
    getErrorMessage: (e: unknown) => String(e),
  }),
}));

function reading(
  tree: number | null | undefined,
  working = 10,
): ProcessMemoryDto {
  const dto: ProcessMemoryDto = {
    working_set_mb: working,
    private_mb: 33.3,
    process_count: 3,
    platform: "linux",
    note: "",
  };
  if (tree !== undefined) dto.tree_working_set_mb = tree;
  return dto;
}

function budgetLine(label: string): string {
  const el = screen.getByText((_, node) => {
    return node?.tagName === "P" && (node.textContent?.includes(label) ?? false);
  });
  return el.textContent ?? "";
}

function metric(label: string): string {
  const el = screen.getByText(label);
  return el.parentElement?.textContent ?? "";
}

async function flush() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

async function show(tree: number | null | undefined, working = 10) {
  cleanup();
  invoke.mockReset();
  invoke.mockResolvedValue(reading(tree, working));
  render(<ProcessMemoryPanel />);
  await flush();
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-01-01T00:00:00.000Z"));
  invoke.mockReset();
  invoke.mockResolvedValue(reading(SPEC_IDLE_MB - 0.1));
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("ProcessMemoryPanel budgets", () => {
  it("marks tree 99.9 under the idle budget and 100 as over / N/A", async () => {
    await show(SPEC_IDLE_MB - 0.1);
    expect(invoke).toHaveBeenCalledWith("get_process_memory");
    expect(metric("Tree WS (budget)")).toContain("99.9");
    expect(budgetLine(`Idle target <${SPEC_IDLE_MB} MiB`)).toContain("under");
    expect(budgetLine(`1-cam hint <${SPEC_ONE_CAM_MB} MiB`)).toContain("under");
    expect(budgetLine(`4-cam target <${SPEC_FOUR_CAM_MB} MiB`)).toContain("under");

    await show(SPEC_IDLE_MB);
    expect(metric("Tree WS (budget)")).toContain("100.0");
    expect(budgetLine(`Idle target <${SPEC_IDLE_MB} MiB`)).toContain("over / N/A");
    expect(budgetLine(`1-cam hint <${SPEC_ONE_CAM_MB} MiB`)).toContain("under");
    expect(budgetLine(`4-cam target <${SPEC_FOUR_CAM_MB} MiB`)).toContain("under");
  });

  it("marks 129.9 under the 1-cam hint and 130 over", async () => {
    await show(SPEC_ONE_CAM_MB - 0.1);
    expect(budgetLine(`1-cam hint <${SPEC_ONE_CAM_MB} MiB`)).toContain("under");
    expect(budgetLine(`Idle target <${SPEC_IDLE_MB} MiB`)).toContain("over / N/A");

    await show(SPEC_ONE_CAM_MB);
    expect(budgetLine(`1-cam hint <${SPEC_ONE_CAM_MB} MiB`)).toContain("over");
    expect(budgetLine(`1-cam hint <${SPEC_ONE_CAM_MB} MiB`)).not.toContain("under");
    expect(budgetLine(`4-cam target <${SPEC_FOUR_CAM_MB} MiB`)).toContain("under");
  });

  it("marks tree 249.9 under the 4-cam budget and 250 over", async () => {
    await show(SPEC_FOUR_CAM_MB - 0.1);
    expect(metric("Tree WS (budget)")).toContain("249.9");
    expect(budgetLine(`4-cam target <${SPEC_FOUR_CAM_MB} MiB`)).toContain("under");
    expect(budgetLine(`Idle target <${SPEC_IDLE_MB} MiB`)).toContain("over / N/A");
    expect(budgetLine(`1-cam hint <${SPEC_ONE_CAM_MB} MiB`)).toContain("over");

    await show(SPEC_FOUR_CAM_MB);
    expect(metric("Tree WS (budget)")).toContain("250.0");
    expect(budgetLine(`4-cam target <${SPEC_FOUR_CAM_MB} MiB`)).toContain("over");
    expect(budgetLine(`4-cam target <${SPEC_FOUR_CAM_MB} MiB`)).not.toContain("under");
  });

  it("falls back to working_set_mb when tree is missing", async () => {
    await show(null, 80.2);
    expect(metric("Tree WS (budget)")).toContain("80.2");
    expect(metric("Main only")).toContain("80.2");
    expect(metric("Main private")).toContain("33.3");
    expect(budgetLine(`Idle target <${SPEC_IDLE_MB} MiB`)).toContain("under");
    expect(budgetLine(`Idle target <${SPEC_IDLE_MB} MiB`)).not.toContain("—");
  });

  it("shows getErrorMessage text when the probe rejects", async () => {
    const err = {
      code: "UdpError",
      message: "memory probe failed",
      detail: null,
    };
    invoke.mockReset();
    invoke.mockRejectedValue(err);
    render(<ProcessMemoryPanel />);
    await flush();

    expect(screen.getByText(getErrorMessage(err))).toBeTruthy();
    expect(screen.queryByText("Tree WS (budget)")).toBeNull();
  });
});

describe("ProcessMemoryPanel log", () => {
  it("reports no sample yet and does not invoke again before the first reading", async () => {
    let release: (value: ProcessMemoryDto) => void = () => {};
    invoke.mockReset();
    invoke.mockImplementation(
      () =>
        new Promise<ProcessMemoryDto>((resolve) => {
          release = resolve;
        }),
    );

    render(<ProcessMemoryPanel />);
    await flush();
    expect(invoke).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Log: idle / no feeds" }));

    expect(
      screen.getByText("No sample yet — wait a moment or press Refresh."),
    ).toBeTruthy();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("listitem")).toBeNull();

    await act(async () => {
      release(reading(99.9));
    });
  });

  it("stamps the last sample without invoking and keeps 8 entries", async () => {
    await show(99.9, 11);
    expect(invoke).toHaveBeenCalledTimes(1);
    invoke.mockResolvedValue(reading(500, 500));

    const base = new Date("2026-01-01T00:00:00.000Z").getTime();
    for (let i = 0; i < 9; i += 1) {
      vi.setSystemTime(new Date(base + i * 1000));
      fireEvent.click(screen.getByRole("button", { name: "Log: idle / no feeds" }));
    }

    expect(invoke).toHaveBeenCalledTimes(1);
    const items = screen.getAllByRole("listitem");
    expect(items).toHaveLength(8);
    expect(items[0]?.textContent).toContain("00:00:08");
    expect(items[0]?.textContent).toContain("tree 99.9 MiB");
    expect(items[0]?.textContent).toContain("main WS 11 MiB");
    expect(items[7]?.textContent).toContain("00:00:01");
    expect(screen.queryByText(/00:00:00/)).toBeNull();
  });
});

describe("ProcessMemoryPanel poll", () => {
  it("clears the 5s interval on unmount", async () => {
    invoke.mockReset();
    invoke.mockResolvedValue(reading(99.9));
    const view = render(<ProcessMemoryPanel />);
    await flush();
    expect(invoke).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(SPEC_POLL_MS - 1);
    });
    expect(invoke).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(invoke).toHaveBeenCalledTimes(2);

    view.unmount();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(SPEC_POLL_MS * 4);
    });
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("a slow sample blocks the next tick", async () => {
    let release: (value: ProcessMemoryDto) => void = () => {};
    invoke.mockReset();
    invoke.mockImplementation(
      () =>
        new Promise<ProcessMemoryDto>((resolve) => {
          release = resolve;
        }),
    );

    render(<ProcessMemoryPanel />);
    await flush();
    expect(invoke).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(invoke).toHaveBeenCalledTimes(1);

    invoke.mockResolvedValue(reading(99.9));
    await act(async () => {
      release(reading(99.9));
    });
    await flush();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(SPEC_POLL_MS);
    });
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("no polling while hidden", async () => {
    let visibility: DocumentVisibilityState = "visible";
    const original = Object.getOwnPropertyDescriptor(document, "visibilityState");
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      get: () => visibility,
    });
    try {
      invoke.mockReset();
      invoke.mockResolvedValue(reading(99.9));
      render(<ProcessMemoryPanel />);
      await flush();
      expect(invoke).toHaveBeenCalledTimes(1);

      visibility = "hidden";
      await act(async () => {
        await vi.advanceTimersByTimeAsync(15_000);
      });
      expect(invoke).toHaveBeenCalledTimes(1);

      visibility = "visible";
      await act(async () => {
        await vi.advanceTimersByTimeAsync(SPEC_POLL_MS);
      });
      expect(invoke).toHaveBeenCalledTimes(2);
    } finally {
      if (original) Object.defineProperty(document, "visibilityState", original);
      else Reflect.deleteProperty(document, "visibilityState");
    }
  });

  it("refresh button during an in-flight sample does not double-invoke", async () => {
    let release: (value: ProcessMemoryDto) => void = () => {};
    invoke.mockReset();
    invoke.mockImplementation(
      () =>
        new Promise<ProcessMemoryDto>((resolve) => {
          release = resolve;
        }),
    );

    render(<ProcessMemoryPanel />);
    await flush();
    expect(invoke).toHaveBeenCalledTimes(1);

    const refreshBtn = screen.getByRole("button", { name: "…" });
    expect(refreshBtn).toHaveProperty("disabled", true);
    fireEvent.click(refreshBtn);
    expect(invoke).toHaveBeenCalledTimes(1);

    invoke.mockResolvedValue(reading(99.9));
    await act(async () => {
      release(reading(99.9));
    });
    await flush();

    const again = screen.getByRole("button", { name: "Refresh" });
    expect(again).toHaveProperty("disabled", false);
    fireEvent.click(again);
    await flush();
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("drops a late sample after unmount and can poll again on remount", async () => {
    let release: (value: ProcessMemoryDto) => void = () => {};
    invoke.mockReset();
    invoke.mockImplementation(
      () =>
        new Promise<ProcessMemoryDto>((resolve) => {
          release = resolve;
        }),
    );

    const view = render(<ProcessMemoryPanel />);
    await flush();
    expect(invoke).toHaveBeenCalledTimes(1);

    view.unmount();
    await act(async () => {
      release(reading(99.9));
    });
    await flush();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(SPEC_POLL_MS * 3);
    });
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("heading", { name: "Process memory" })).toBeNull();

    invoke.mockResolvedValue(reading(50));
    render(<ProcessMemoryPanel />);
    await flush();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(screen.getByRole("heading", { name: "Process memory" })).toBeTruthy();
  });
});
