// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type { RawReportPayload } from "../lib/constants";

type ListenHandler = (event: { payload: unknown }) => void;

const { listenMock } = vi.hoisted(() => ({ listenMock: vi.fn() }));

vi.mock("@tauri-apps/api/event", () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));

import { useControllerRawReport } from "./use-controller-raw-report";

interface PendingListen {
  event: string;
  handler: ListenHandler;
  resolve: (fn: UnlistenFn) => void;
}

function installDeferredListen(): PendingListen[] {
  const pending: PendingListen[] = [];
  listenMock.mockImplementation((event: string, handler: ListenHandler) => {
    return new Promise<UnlistenFn>((resolve) => {
      pending.push({ event, handler, resolve });
    });
  });
  return pending;
}

function report(controller_id: string, bytes: number[]): RawReportPayload {
  return { controller_id, report_id: 1, bytes, deltas: [] };
}

async function resolveListen(pending: PendingListen[], unlisten: UnlistenFn = vi.fn()) {
  const subscription = pending[pending.length - 1];
  await act(async () => {
    subscription.resolve(unlisten);
    await Promise.resolve();
  });
  return { subscription, unlisten };
}

afterEach(() => {
  cleanup();
  listenMock.mockReset();
});

describe("useControllerRawReport", () => {
  it("delivers only reports for its controller and does not resubscribe when the id changes", async () => {
    const pending = installDeferredListen();
    const onReport = vi.fn();
    const { rerender } = renderHook(
      ({ controllerId }: { controllerId: string }) =>
        useControllerRawReport(controllerId, onReport),
      { initialProps: { controllerId: "pad-1" } },
    );

    const { subscription } = await resolveListen(pending);
    expect(listenMock.mock.calls[0][0]).toBe("controller-raw-report");

    subscription.handler({ payload: report("pad-2", [1]) });
    subscription.handler({ payload: report("pad-1", [2]) });
    expect(onReport).toHaveBeenCalledTimes(1);
    expect(onReport).toHaveBeenCalledWith(report("pad-1", [2]));

    onReport.mockClear();
    rerender({ controllerId: "pad-2" });
    expect(listenMock).toHaveBeenCalledTimes(1);

    subscription.handler({ payload: report("pad-1", [3]) });
    subscription.handler({ payload: report("pad-2", [4]) });
    expect(onReport).toHaveBeenCalledTimes(1);
    expect(onReport).toHaveBeenCalledWith(report("pad-2", [4]));
  });

  it("drops reports until a controller id is set", async () => {
    const pending = installDeferredListen();
    const onReport = vi.fn();
    const { rerender } = renderHook(
      ({ controllerId }: { controllerId: string }) =>
        useControllerRawReport(controllerId, onReport),
      { initialProps: { controllerId: "" } },
    );

    const { subscription } = await resolveListen(pending);
    subscription.handler({ payload: report("pad-1", [1]) });
    expect(onReport).not.toHaveBeenCalled();

    rerender({ controllerId: "pad-1" });
    expect(listenMock).toHaveBeenCalledTimes(1);
    subscription.handler({ payload: report("pad-1", [2]) });
    expect(onReport).toHaveBeenCalledTimes(1);
    expect(onReport).toHaveBeenCalledWith(report("pad-1", [2]));
  });

  it("unlistens immediately if listen resolves after unmount and does not deliver late reports", async () => {
    const pending = installDeferredListen();
    const onReport = vi.fn();
    const { unmount } = renderHook(() => useControllerRawReport("pad-1", onReport));

    expect(pending).toHaveLength(1);
    unmount();

    const unlisten = vi.fn();
    const subscription = pending[0];
    await act(async () => {
      subscription.resolve(unlisten);
      await Promise.resolve();
    });

    expect(unlisten).toHaveBeenCalledTimes(1);
    subscription.handler({ payload: report("pad-1", [1]) });
    expect(onReport).not.toHaveBeenCalled();
  });

  it("unlistens on unmount and ignores reports after unmount", async () => {
    const pending = installDeferredListen();
    const onReport = vi.fn();
    const { unmount } = renderHook(() => useControllerRawReport("pad-1", onReport));

    const { subscription, unlisten } = await resolveListen(pending);
    unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);
    subscription.handler({ payload: report("pad-1", [1]) });
    expect(onReport).not.toHaveBeenCalled();
  });
});
