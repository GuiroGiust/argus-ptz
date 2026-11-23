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
