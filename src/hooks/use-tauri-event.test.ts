// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { UnlistenFn } from "@tauri-apps/api/event";

type ListenHandler = (event: { payload: unknown }) => void;

const { listenMock } = vi.hoisted(() => ({
  listenMock: vi.fn(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));

import { useTauriEvent } from "./use-tauri-event";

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

afterEach(() => {
  cleanup();
  listenMock.mockReset();
});

describe("useTauriEvent", () => {
  it("calls the returned unlisten once and never runs the handler when listen resolves after unmount", async () => {
    const pending = installDeferredListen();
    const handler = vi.fn();
    const { unmount } = renderHook(() => useTauriEvent("camera-status", handler));

    expect(listenMock).toHaveBeenCalledTimes(1);
    expect(pending).toHaveLength(1);
    unmount();

    const unlisten = vi.fn();
    const subscription = pending[0];
    await act(async () => {
      subscription.resolve(unlisten);
      await Promise.resolve();
    });

    expect(unlisten).toHaveBeenCalledTimes(1);
    subscription.handler({ payload: { id: "cam-1" } });
    expect(handler).not.toHaveBeenCalled();
  });

  it("unlistens once on unmount after listen has resolved", async () => {
    const pending = installDeferredListen();
    const handler = vi.fn();
    const { unmount } = renderHook(() => useTauriEvent("camera-status", handler));

    const unlisten = vi.fn();
    const subscription = pending[0];
    await act(async () => {
      subscription.resolve(unlisten);
      await Promise.resolve();
    });

    subscription.handler({ payload: "live" });
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith("live");

    unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);
    expect(listenMock).toHaveBeenCalledTimes(1);
  });

  it("uses the latest handler after a swap without re-subscribing", async () => {
    const pending = installDeferredListen();
    const first = vi.fn();
    const second = vi.fn();
    const { rerender } = renderHook(
      ({ handler }: { handler: (payload: string) => void }) =>
        useTauriEvent("controller-axis-changed", handler),
      { initialProps: { handler: first } },
    );

    const subscription = pending[0];
    await act(async () => {
      subscription.resolve(vi.fn());
      await Promise.resolve();
    });

    rerender({ handler: second });
    expect(listenMock).toHaveBeenCalledTimes(1);

    subscription.handler({ payload: "next" });
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledTimes(1);
    expect(second).toHaveBeenCalledWith("next");
  });

  it("re-subscribes once when the event name changes", async () => {
    const pending = installDeferredListen();
    const handler = vi.fn();
    const { rerender } = renderHook(
      ({ event }: { event: string }) => useTauriEvent(event, handler),
      { initialProps: { event: "device-discovered" } },
    );

    const firstUnlisten = vi.fn();
    const first = pending[0];
    await act(async () => {
      first.resolve(firstUnlisten);
      await Promise.resolve();
    });

    rerender({ event: "device-removed" });

    expect(firstUnlisten).toHaveBeenCalledTimes(1);
    expect(listenMock).toHaveBeenCalledTimes(2);
    expect(listenMock.mock.calls[1][0]).toBe("device-removed");
    expect(pending).toHaveLength(2);

    const secondUnlisten = vi.fn();
    await act(async () => {
      pending[1].resolve(secondUnlisten);
      await Promise.resolve();
    });

    expect(listenMock).toHaveBeenCalledTimes(2);
    pending[1].handler({ payload: "gone" });
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith("gone");
    expect(secondUnlisten).not.toHaveBeenCalled();
  });

  it("does not listen while enabled is false, then listens once when enabled becomes true", async () => {
    const pending = installDeferredListen();
    const handler = vi.fn();
    const { rerender } = renderHook(
      ({ enabled }: { enabled: boolean }) => useTauriEvent("camera-status", handler, [], enabled),
      { initialProps: { enabled: false } },
    );

    expect(listenMock).not.toHaveBeenCalled();

    rerender({ enabled: true });
    expect(listenMock).toHaveBeenCalledTimes(1);
    expect(listenMock.mock.calls[0][0]).toBe("camera-status");

    const unlisten = vi.fn();
    await act(async () => {
      pending[0].resolve(unlisten);
      await Promise.resolve();
    });

    pending[0].handler({ payload: "live" });
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith("live");
    expect(unlisten).not.toHaveBeenCalled();
  });

  it("calls unlisten immediately if listen resolves after enabled becomes false, and does not run the handler", async () => {
    const pending = installDeferredListen();
    const handler = vi.fn();
    const { rerender } = renderHook(
      ({ enabled }: { enabled: boolean }) => useTauriEvent("camera-status", handler, [], enabled),
      { initialProps: { enabled: true } },
    );

    expect(pending).toHaveLength(1);
    rerender({ enabled: false });

    const unlisten = vi.fn();
    await act(async () => {
      pending[0].resolve(unlisten);
      await Promise.resolve();
    });

    expect(unlisten).toHaveBeenCalledTimes(1);
    pending[0].handler({ payload: "late" });
    expect(handler).not.toHaveBeenCalled();
    expect(listenMock).toHaveBeenCalledTimes(1);
  });

  it("toggling enabled off then on unlistens once, does not double-subscribe, and delivers events after resubscribe", async () => {
    const pending = installDeferredListen();
    const handler = vi.fn();
    const { rerender } = renderHook(
      ({ enabled }: { enabled: boolean }) => useTauriEvent("camera-status", handler, [], enabled),
      { initialProps: { enabled: true } },
    );

    const firstUnlisten = vi.fn();
    await act(async () => {
      pending[0].resolve(firstUnlisten);
      await Promise.resolve();
    });

    pending[0].handler({ payload: "before" });
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith("before");

    rerender({ enabled: false });
    expect(firstUnlisten).toHaveBeenCalledTimes(1);

    pending[0].handler({ payload: "while-disabled" });
    expect(handler).toHaveBeenCalledTimes(1);

    rerender({ enabled: true });
    expect(listenMock).toHaveBeenCalledTimes(2);
    expect(pending).toHaveLength(2);

    const secondUnlisten = vi.fn();
    await act(async () => {
      pending[1].resolve(secondUnlisten);
      await Promise.resolve();
    });

    pending[1].handler({ payload: "after" });
    expect(handler).toHaveBeenCalledTimes(2);
    expect(handler).toHaveBeenCalledWith("after");
    expect(secondUnlisten).not.toHaveBeenCalled();
    expect(firstUnlisten).toHaveBeenCalledTimes(1);
  });
});
