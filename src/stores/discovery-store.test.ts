// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));

import { useDiscoveryStore } from "./discovery-store";

const udpError = { code: "UdpError", message: "x" };

beforeEach(() => {
  h.invoke.mockReset();
  useDiscoveryStore.getState().cleanup();
  useDiscoveryStore.setState({ devices: [], scanning: false, error: null });
});

afterEach(() => {
  useDiscoveryStore.getState().cleanup();
});

describe("discovery store errors", () => {
  it("start invokes start_discovery with timeoutMs and sets scanning", async () => {
    h.invoke.mockResolvedValue(undefined);

    await useDiscoveryStore.getState().startScan(1500);

    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("start_discovery", { timeoutMs: 1500 });
    expect(useDiscoveryStore.getState().scanning).toBe(true);
    expect(useDiscoveryStore.getState().error).toBeNull();
  });

  it("start rejection stores the dto message and clears scanning", async () => {
    h.invoke.mockRejectedValue(udpError);

    await useDiscoveryStore.getState().startScan(1500);

    expect(h.invoke).toHaveBeenCalledWith("start_discovery", { timeoutMs: 1500 });
    expect(useDiscoveryStore.getState().error).toBe("x");
    expect(useDiscoveryStore.getState().error).not.toBe("[object Object]");
    expect(useDiscoveryStore.getState().scanning).toBe(false);
  });

  it("stop rejection stores the dto message", async () => {
    h.invoke.mockRejectedValue({ code: "UdpError", message: "socket closed", detail: null });

    await useDiscoveryStore.getState().stopScan();

    expect(h.invoke).toHaveBeenCalledWith("stop_discovery");
    expect(useDiscoveryStore.getState().error).toBe("socket closed");
    expect(useDiscoveryStore.getState().error).not.toBe("[object Object]");
  });
});

const notRunning = {
  code: "Internal",
  message: "Discovery is not running",
  detail: null,
};

describe("discovery stop fallback", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    useDiscoveryStore.getState().cleanup();
    vi.useRealTimers();
  });

  it("clears scanning without an error when the fallback stop is rejected as not running", async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "stop_discovery") throw notRunning;
      return undefined;
    });

    await useDiscoveryStore.getState().startScan(5000);

    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("start_discovery", { timeoutMs: 5000 });
    expect(useDiscoveryStore.getState().scanning).toBe(true);

    await vi.advanceTimersByTimeAsync(5999);
    expect(h.invoke).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(1);

    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(h.invoke).toHaveBeenLastCalledWith("stop_discovery");
    expect(useDiscoveryStore.getState().scanning).toBe(false);
    expect(useDiscoveryStore.getState().error).toBeNull();
  });

  it("user stop rejection clears scanning and keeps the error", async () => {
    useDiscoveryStore.setState({ scanning: true, error: null });
    h.invoke.mockRejectedValue(notRunning);

    await useDiscoveryStore.getState().stopScan();

    expect(h.invoke).toHaveBeenCalledWith("stop_discovery");
    expect(useDiscoveryStore.getState().scanning).toBe(false);
    expect(useDiscoveryStore.getState().error).toBe("Discovery is not running");
  });

  it("setScanning(false) clears the fallback timer so stop_discovery is not invoked late", async () => {
    h.invoke.mockResolvedValue(undefined);

    await useDiscoveryStore.getState().startScan(5000);
    expect(h.invoke).toHaveBeenCalledTimes(1);

    useDiscoveryStore.getState().setScanning(false);
    await vi.advanceTimersByTimeAsync(6000);

    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke.mock.calls.some((call) => call[0] === "stop_discovery")).toBe(false);
    expect(useDiscoveryStore.getState().scanning).toBe(false);
  });

  it("cleanup during a scan clears scanning and stops discovery once", async () => {
    h.invoke.mockResolvedValue(undefined);

    await useDiscoveryStore.getState().startScan(5000);
    expect(useDiscoveryStore.getState().scanning).toBe(true);
    expect(h.invoke).toHaveBeenCalledTimes(1);

    useDiscoveryStore.getState().cleanup();
    await vi.advanceTimersByTimeAsync(6000);

    const stops = h.invoke.mock.calls.filter((call) => call[0] === "stop_discovery");
    expect(stops).toHaveLength(1);
    expect(stops[0]).toEqual(["stop_discovery"]);
    expect(useDiscoveryStore.getState().scanning).toBe(false);
    expect(useDiscoveryStore.getState().error).toBeNull();
  });

  it("cleanup when idle does not invoke stop_discovery", () => {
    expect(useDiscoveryStore.getState().scanning).toBe(false);

    useDiscoveryStore.getState().cleanup();

    expect(h.invoke).not.toHaveBeenCalled();
    expect(useDiscoveryStore.getState().scanning).toBe(false);
  });

  it("a not-running rejection from cleanup's stop is not shown as an error", async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "stop_discovery") throw notRunning;
      return undefined;
    });

    await useDiscoveryStore.getState().startScan(5000);
    expect(useDiscoveryStore.getState().scanning).toBe(true);
    expect(useDiscoveryStore.getState().error).toBeNull();

    useDiscoveryStore.getState().cleanup();
    await vi.advanceTimersByTimeAsync(0);

    expect(h.invoke).toHaveBeenLastCalledWith("stop_discovery");
    expect(useDiscoveryStore.getState().scanning).toBe(false);
    expect(useDiscoveryStore.getState().error).toBeNull();
  });
});
