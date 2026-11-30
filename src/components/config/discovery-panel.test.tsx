// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import type { DiscoveredDevice } from "../../lib/constants";
import { useDiscoveryStore } from "../../stores/discovery-store";
import { DiscoveryPanel } from "./discovery-panel";

const invoke = vi.hoisted(() =>
  vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined),
);

vi.mock("@tauri-apps/api/core", () => ({ invoke }));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

function device(
  partial: Partial<DiscoveredDevice> & Pick<DiscoveredDevice, "id" | "protocol">,
): DiscoveredDevice {
  return {
    name: partial.id,
    address: "10.0.0.8",
    port: 52381,
    ...partial,
  };
}

beforeEach(() => {
  vi.useFakeTimers();
  invoke.mockReset();
  invoke.mockResolvedValue(undefined);
  useDiscoveryStore.getState().cleanup();
  useDiscoveryStore.setState({ devices: [], scanning: false, error: null });
});

afterEach(() => {
  cleanup();
  useDiscoveryStore.getState().cleanup();
  vi.useRealTimers();
});

async function clickScan() {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Scan" }));
  });
}

describe("DiscoveryPanel", () => {
  it("starts discovery with the selected timeout, including no timeout", async () => {
    render(<DiscoveryPanel inline />);

    fireEvent.change(screen.getByRole("combobox"), { target: { value: "5000" } });
    await clickScan();
    expect(invoke).toHaveBeenCalledWith("start_discovery", { timeoutMs: 5000 });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    });

    fireEvent.change(screen.getByRole("combobox"), { target: { value: "0" } });
    await clickScan();
    expect(invoke).toHaveBeenCalledWith("start_discovery", { timeoutMs: 0 });
  });

  it("flips the button between Stop and Scan and disables the timeout while scanning", async () => {
    render(<DiscoveryPanel inline />);
    expect((screen.getByRole("combobox") as HTMLSelectElement).disabled).toBe(false);

    await clickScan();

    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
    expect((screen.getByRole("combobox") as HTMLSelectElement).disabled).toBe(true);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    });

    expect(screen.getByRole("button", { name: "Scan" })).toBeTruthy();
    expect((screen.getByRole("combobox") as HTMLSelectElement).disabled).toBe(false);
  });

  it("calls onSelectDevice with the row id", () => {
    const onSelectDevice = vi.fn();
    useDiscoveryStore.setState({
      devices: [device({ id: "cam-9", name: "Hall Cam", protocol: "ViscaUdp" })],
    });

    render(<DiscoveryPanel inline onSelectDevice={onSelectDevice} />);
    fireEvent.click(screen.getByText("Hall Cam"));

    expect(onSelectDevice).toHaveBeenCalledTimes(1);
    expect(onSelectDevice).toHaveBeenCalledWith("cam-9");
  });

  it("renders an Unknown badge for an unrecognized protocol", () => {
    useDiscoveryStore.setState({
      devices: [
        device({
          id: "cam-x",
          name: "Mystery",
          protocol: "NotAProtocol" as DiscoveredDevice["protocol"],
        }),
      ],
    });

    render(<DiscoveryPanel inline />);

    expect(screen.getByText("Unknown")).toBeTruthy();
  });

  it("renders the store error", () => {
    useDiscoveryStore.setState({ error: "socket closed" });

    render(<DiscoveryPanel inline />);

    expect(screen.getByText("socket closed")).toBeTruthy();
  });

  it("clears the fallback timer on unmount so stop_discovery is not invoked late", async () => {
    render(<DiscoveryPanel inline />);
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "5000" } });
    await clickScan();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("start_discovery", { timeoutMs: 5000 });

    cleanup();

    expect(invoke).toHaveBeenCalledTimes(2);
    expect(invoke).toHaveBeenLastCalledWith("stop_discovery");
    expect(useDiscoveryStore.getState().scanning).toBe(false);

    await vi.advanceTimersByTimeAsync(6000);

    expect(invoke).toHaveBeenCalledTimes(2);
    expect(invoke.mock.calls.filter((call) => call[0] === "stop_discovery")).toHaveLength(1);
  });
});
