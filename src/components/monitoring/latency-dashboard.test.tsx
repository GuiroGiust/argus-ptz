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
  useCameraStore: (sel: (state: typeof cameraState) => unknown) => sel(cameraState),
}));

function sample(
  rtt: number | null,
  ok = true,
  message = "probe",
): LatencySample {
  return {
    camera_id: "cam-1",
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
