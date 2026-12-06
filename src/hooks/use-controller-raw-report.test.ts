// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

type ListenHandler = (event: { payload: unknown }) => void;

const { listenMock } = vi.hoisted(() => ({ listenMock: vi.fn() }));

vi.mock("@tauri-apps/api/event", () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));

import { useControllerRawReport } from "./use-controller-raw-report";

afterEach(() => {
  cleanup();
  listenMock.mockReset();
});

describe("useControllerRawReport", () => {
  it("delivers only reports for its controller and unlistens on unmount", async () => {
    let handler: ListenHandler | undefined;
    const unlisten = vi.fn();
    listenMock.mockImplementation((_event: string, h: ListenHandler) => {
      handler = h;
      return Promise.resolve(unlisten);
    });
    const onReport = vi.fn();
    const { unmount } = renderHook(() => useControllerRawReport("pad-1", onReport));
    await act(async () => {
      await Promise.resolve();
    });

    expect(listenMock.mock.calls[0][0]).toBe("controller-raw-report");
    handler?.({ payload: { controller_id: "pad-2", bytes: [1] } });
    handler?.({ payload: { controller_id: "pad-1", bytes: [2] } });
    expect(onReport).toHaveBeenCalledTimes(1);
    expect(onReport).toHaveBeenCalledWith({ controller_id: "pad-1", bytes: [2] });

    unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});
