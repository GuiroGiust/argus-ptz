// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import { getErrorMessage } from "../../lib/error-message";
import { LatencyDashboard } from "./latency-dashboard";

/** Spec §8.2 — PTZ round-trip ideal 50ms, target <100ms. History cap is 60. */
const SPEC_OK_MS = 50;
const SPEC_WARN_MS = 100;
const HISTORY_CAP = 60;

interface LatencySample {
  camera_id: string;
  rtt_ms: number | null;
  min_ms: number;
  max_ms: number;
  avg_ms: number;
  ok: boolean;
  message: string;
}

const tauri = vi.hoisted(() => ({
  toggleLatencyMonitor: vi.fn<(enabled?: boolean) => Promise<boolean>>(),
  isLatencyMonitorRunning: vi.fn<() => Promise<boolean>>(),
}));

const latencyEvents = vi.hoisted(() => ({
  event: "" as string,
  handler: null as ((payload: LatencySample) => void) | null,
}));

const cameraState = vi.hoisted(() => ({
  activeCameraId: "cam-1" as string | null,
  cameras: [{ id: "cam-1", source_name: "Stage A" }],
}));

vi.mock("../../hooks/use-tauri", async () => {
  const { getErrorMessage: mapError } = await import("../../lib/error-message");
  return {
    useTauri: () => ({ ...tauri, getErrorMessage: mapError }),
  };
});

vi.mock("../../hooks/use-tauri-event", () => ({
  useTauriEvent: (event: string, handler: (payload: LatencySample) => void) => {
    latencyEvents.event = event;
    latencyEvents.handler = handler;
  },
}));

vi.mock("../../stores/camera-store", () => ({
  useCameraStore: Object.assign(
    (sel: (state: typeof cameraState) => unknown) => sel(cameraState),
    { getState: () => cameraState },
  ),
}));

function sample(
  rtt: number | null,
  ok = true,
  message = "probe",
  cameraId = "cam-1",
): LatencySample {
  return {
    camera_id: cameraId,
    rtt_ms: rtt,
    min_ms: 10,
    max_ms: 120,
    avg_ms: 40,
    ok,
    message,
  };
}

function emit(payload: LatencySample) {
  const handler = latencyEvents.handler;
  if (!handler) throw new Error("latency handler not registered");
  act(() => {
    handler(payload);
  });
}

function lastValue(): HTMLElement {
  const label = screen.getByText("Last");
  const value = label.parentElement?.querySelector(".font-mono");
  if (!(value instanceof HTMLElement)) throw new Error("missing last value");
  return value;
}

function statValue(label: "Min" | "Max" | "Avg" | "Last"): string {
  const value = screen.getByText(label).parentElement?.querySelector(".font-mono");
  if (!(value instanceof HTMLElement)) throw new Error(`missing ${label} value`);
  return value.textContent ?? "";
}

function pointCount(): number {
  const poly = document.querySelector("polyline");
  const raw = poly?.getAttribute("points")?.trim() ?? "";
  return raw ? raw.split(/\s+/).length : 0;
}

async function renderDash() {
  render(<LatencyDashboard />);
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

beforeEach(() => {
  tauri.toggleLatencyMonitor.mockReset();
  tauri.toggleLatencyMonitor.mockImplementation(async (enabled) => enabled ?? false);
  tauri.isLatencyMonitorRunning.mockReset();
  tauri.isLatencyMonitorRunning.mockResolvedValue(false);
  latencyEvents.event = "";
  latencyEvents.handler = null;
  cameraState.activeCameraId = "cam-1";
  cameraState.cameras = [{ id: "cam-1", source_name: "Stage A" }];
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("LatencyDashboard thresholds", () => {
  it("colors 50 green, 100 yellow, and 101 red against the spec limits", async () => {
    await renderDash();

    expect(
      screen.getByText(new RegExp(`${SPEC_OK_MS}/${SPEC_WARN_MS} ms`)),
    ).toBeTruthy();
    expect(latencyEvents.event).toBe("latency-sample");

    emit(sample(SPEC_OK_MS));
    expect(lastValue().textContent).toBe("50.0");
    expect(lastValue().className).toContain("text-green-400");

    emit(sample(SPEC_WARN_MS));
    expect(lastValue().textContent).toBe("100.0");
    expect(lastValue().className).toContain("text-yellow-400");
    expect(lastValue().className).not.toContain("text-green-400");

    emit(sample(SPEC_WARN_MS + 1));
    expect(lastValue().textContent).toBe("101.0");
    expect(lastValue().className).toContain("text-red-400");
    expect(lastValue().className).not.toContain("text-yellow-400");
  });

  it("does not append history when ok is false or rtt is null", async () => {
    await renderDash();
    emit(sample(30, true, "a"));
    emit(sample(40, true, "b"));
    expect(pointCount()).toBe(2);

    emit(sample(80, false, "rejected"));
    emit(sample(null, true, "no-rtt"));
    expect(pointCount()).toBe(2);
    expect(screen.getByText("no-rtt")).toBeTruthy();
  });

  it("keeps 60 history points after 61 samples", async () => {
    await renderDash();
    for (let rtt = 1; rtt <= HISTORY_CAP + 1; rtt += 1) {
      emit(sample(rtt, true, `n${rtt}`));
    }
    expect(pointCount()).toBe(HISTORY_CAP);
    expect(lastValue().textContent).toBe("61.0");
  });
});

describe("LatencyDashboard toggle", () => {
  it("shows getErrorMessage text when toggle rejects", async () => {
    const err = {
      code: "VideoError",
      message: "latency probe unavailable",
      detail: null,
    };
    tauri.toggleLatencyMonitor.mockRejectedValue(err);
    await renderDash();

    fireEvent.click(screen.getByRole("button", { name: "Start" }));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByText(getErrorMessage(err))).toBeTruthy();
    expect(screen.queryByText("Stopped")).toBeNull();
    expect(screen.getByRole("button", { name: "Start" })).toBeTruthy();
  });

  it("clears history and shows Stopped when monitoring stops", async () => {
    await renderDash();
    fireEvent.click(screen.getByRole("button", { name: "Start" }));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(tauri.toggleLatencyMonitor).toHaveBeenCalledWith(true);
    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();

    emit(sample(40, true, "live"));
    emit(sample(41, true, "live"));
    expect(pointCount()).toBe(2);

    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(tauri.toggleLatencyMonitor).toHaveBeenCalledWith(false);
    expect(pointCount()).toBe(0);
    expect(screen.getByText("Stopped")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Start" })).toBeTruthy();
  });
});

describe("LatencyDashboard camera history", () => {
  it("samples from a new camera reset the history", async () => {
    await renderDash();
    emit(sample(10, true, "a", "cam-1"));
    emit(sample(20, true, "a", "cam-1"));
    emit(sample(30, true, "a", "cam-1"));
    expect(pointCount()).toBe(3);

    cameraState.activeCameraId = "cam-2";
    cameraState.cameras = [
      { id: "cam-1", source_name: "Stage A" },
      { id: "cam-2", source_name: "Stage B" },
    ];
    emit({
      ...sample(80, true, "cam-b", "cam-2"),
      min_ms: 80,
      max_ms: 80,
      avg_ms: 80,
    });

    expect(pointCount()).toBe(1);
    expect(lastValue().textContent).toBe("80.0");
    expect(screen.queryByText("120.0")).toBeNull();
    expect(screen.getAllByText("80.0").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText(/Stage B/)).toBeTruthy();
    const y = Number(
      document.querySelector("polyline")?.getAttribute("points")?.split(",")[1],
    );
    expect(y).toBeCloseTo(100 - 4 - (80 / 120) * (100 - 12), 5);
  });

  it("samples for a non-active camera are ignored", async () => {
    await renderDash();
    emit(sample(11, true, "live-a"));
    emit(sample(22, true, "live-a"));
    expect(pointCount()).toBe(2);
    expect(lastValue().textContent).toBe("22.0");

    emit({
      ...sample(99, true, "other-cam", "cam-2"),
      min_ms: 1,
      max_ms: 500,
      avg_ms: 9,
    });

    expect(pointCount()).toBe(2);
    expect(lastValue().textContent).toBe("22.0");
    expect(screen.getByText("live-a")).toBeTruthy();
    expect(screen.queryByText("other-cam")).toBeNull();
    // Max is derived from this camera's history (11, 22), not the payload.
    expect(statValue("Max")).toBe("22.0");
    expect(screen.queryByText("120.0")).toBeNull();
    expect(screen.queryByText("500.0")).toBeNull();

    emit(sample(33, true, "live-a"));
    expect(pointCount()).toBe(3);
    expect(lastValue().textContent).toBe("33.0");
  });

  it("same-camera samples still cap at 60", async () => {
    await renderDash();
    for (let rtt = 1; rtt <= HISTORY_CAP + 1; rtt += 1) {
      emit(sample(rtt, true, `n${rtt}`, "cam-1"));
    }
    expect(pointCount()).toBe(HISTORY_CAP);
    expect(lastValue().textContent).toBe("61.0");
  });
});

describe("LatencyDashboard per-camera stats", () => {
  function switchToCam2() {
    cameraState.activeCameraId = "cam-2";
    cameraState.cameras = [
      { id: "cam-1", source_name: "Stage A" },
      { id: "cam-2", source_name: "Stage B" },
    ];
  }

  function expectStats(min: string, max: string, avg: string, last: string) {
    expect(statValue("Min")).toBe(min);
    expect(statValue("Max")).toBe(max);
    expect(statValue("Avg")).toBe(avg);
    expect(statValue("Last")).toBe(last);
  }

  async function clickToggle(name: "Start" | "Stop") {
    fireEvent.click(screen.getByRole("button", { name }));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
  }

  it("min/max/avg follow the new camera after an active-camera switch", async () => {
    await renderDash();
    emit(sample(10, true, "a", "cam-1"));
    emit(sample(30, true, "a", "cam-1"));
    emit(sample(20, true, "a", "cam-1"));
    expectStats("10.0", "30.0", "20.0", "20.0");

    switchToCam2();
    // Payload min/max/avg still cover the whole run, including cam-1.
    emit({ ...sample(80, true, "cam-b", "cam-2"), min_ms: 10, max_ms: 120, avg_ms: 40 });

    expect(pointCount()).toBe(1);
    expectStats("80.0", "80.0", "80.0", "80.0");
    expect(screen.queryByText("120.0")).toBeNull();
  });

  it("stats reset when the new camera's first sample failed", async () => {
    await renderDash();
    emit(sample(10, true, "a", "cam-1"));
    emit(sample(30, true, "a", "cam-1"));
    expectStats("10.0", "30.0", "20.0", "30.0");

    switchToCam2();
    emit(sample(null, false, "cam-b failed", "cam-2"));

    expect(pointCount()).toBe(0);
    expectStats("—", "—", "—", "—");

    emit(sample(60, true, "cam-b", "cam-2"));
    expect(pointCount()).toBe(1);
    expectStats("60.0", "60.0", "60.0", "60.0");
  });

  it("stop clears min/max/avg/last", async () => {
    await renderDash();
    await clickToggle("Start");
    emit(sample(20, true, "live"));
    emit(sample(40, true, "live"));
    expectStats("20.0", "40.0", "30.0", "40.0");

    await clickToggle("Stop");

    expect(pointCount()).toBe(0);
    expectStats("—", "—", "—", "—");
    expect(screen.getByText("Stopped")).toBeTruthy();
  });

  it("stats ignore samples from a non-active camera", async () => {
    await renderDash();
    emit(sample(20, true, "live-a"));
    emit(sample(40, true, "live-a"));
    expectStats("20.0", "40.0", "30.0", "40.0");

    emit({ ...sample(99, true, "other-cam", "cam-2"), min_ms: 1, max_ms: 500, avg_ms: 9 });

    expect(pointCount()).toBe(2);
    expectStats("20.0", "40.0", "30.0", "40.0");
    expect(screen.queryByText("other-cam")).toBeNull();

    emit(sample(null, false, "other-cam failed", "cam-2"));
    expectStats("20.0", "40.0", "30.0", "40.0");
  });

  it("last shows — for a failed sample on the same camera while min/max/avg stay", async () => {
    await renderDash();
    emit(sample(20, true, "live-a"));
    emit(sample(40, true, "live-a"));
    emit(sample(90, false, "rejected"));
    expect(pointCount()).toBe(2);
    expectStats("20.0", "40.0", "30.0", "—");
  });
});

describe("LatencyDashboard stale running query", () => {
  function deferMountQuery(): () => (value: boolean) => void {
    let resolveQuery: (value: boolean) => void = () => {};
    tauri.isLatencyMonitorRunning.mockImplementation(
      () =>
        new Promise<boolean>((resolve) => {
          resolveQuery = resolve;
        }),
    );
    return () => resolveQuery;
  }

  async function clickToggle(name: "Start" | "Stop") {
    fireEvent.click(screen.getByRole("button", { name }));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
  }

  it("late is_latency_monitor_running false after Start keeps Stop shown", async () => {
    const query = deferMountQuery();
    await renderDash();
    await clickToggle("Start");
    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();

    await act(async () => {
      query()(false);
    });

    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start" })).toBeNull();
  });

  it("late is_latency_monitor_running true after Stop keeps Start shown", async () => {
    const query = deferMountQuery();
    await renderDash();
    await clickToggle("Start");
    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
    await clickToggle("Stop");
    expect(screen.getByRole("button", { name: "Start" })).toBeTruthy();

    await act(async () => {
      query()(true);
    });

    expect(screen.getByRole("button", { name: "Start" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("mount query still sets enabled when the user has not toggled", async () => {
    const query = deferMountQuery();
    await renderDash();
    expect(screen.getByRole("button", { name: "Start" })).toBeTruthy();

    await act(async () => {
      query()(true);
    });

    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
  });
});
