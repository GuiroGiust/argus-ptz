// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

const h = vi.hoisted(() => {
  let resizeListener: (() => void) | null = null;
  const unlisten = vi.fn();
  const isMaximized = vi.fn<() => Promise<boolean>>();
  const toggleMaximize = vi.fn<() => Promise<void>>(async () => {});
  const minimize = vi.fn<() => Promise<void>>(async () => {});
  const close = vi.fn<() => Promise<void>>(async () => {});
  const onResized = vi.fn((cb: () => void) => {
    resizeListener = cb;
    return Promise.resolve(unlisten);
  });
  return {
    isMaximized,
    toggleMaximize,
    minimize,
    close,
    onResized,
    unlisten,
    resizeListener: () => resizeListener,
  };
});

vi.mock("../../lib/safe-window", () => ({
  getAppWindow: () => ({
    minimize: h.minimize,
    toggleMaximize: h.toggleMaximize,
    close: h.close,
    isMaximized: h.isMaximized,
    onResized: h.onResized,
  }),
}));

import { useUiStore } from "../../stores/ui-store";
import { TitleBar } from "./menu-bar";

function defer<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function emitResize() {
  const listener = h.resizeListener();
  if (!listener) throw new Error("no resize listener");
  act(() => {
    listener();
  });
}

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

async function settle<T>(resolve: (value: T) => void, value: T) {
  await act(async () => {
    resolve(value);
    await vi.advanceTimersByTimeAsync(0);
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  h.isMaximized.mockReset();
  h.isMaximized.mockResolvedValue(false);
  h.toggleMaximize.mockClear();
  h.minimize.mockClear();
  h.close.mockClear();
  h.onResized.mockClear();
  h.unlisten.mockClear();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("TitleBar resize coalesce", () => {
  it("20 resize events in a burst → 1 isMaximized call", async () => {
    render(<TitleBar />);
    await advance(0);
    h.isMaximized.mockClear();

    const listener = h.resizeListener();
    if (!listener) throw new Error("no resize listener");
    act(() => {
      for (let i = 0; i < 20; i++) listener();
    });

    expect(h.isMaximized).not.toHaveBeenCalled();
    await advance(99);
    expect(h.isMaximized).not.toHaveBeenCalled();
    await advance(1);
    expect(h.isMaximized).toHaveBeenCalledTimes(1);
    await advance(500);
    expect(h.isMaximized).toHaveBeenCalledTimes(1);
  });

  it("an older reply resolving last does not overwrite the newer state", async () => {
    const older = defer<boolean>();
    const newer = defer<boolean>();
    h.isMaximized.mockReset();
    h.isMaximized
      .mockImplementationOnce(() => older.promise)
      .mockImplementationOnce(() => newer.promise);

    render(<TitleBar />);
    await advance(0);
    expect(h.isMaximized).toHaveBeenCalledTimes(1);

    emitResize();
    await advance(100);
    expect(h.isMaximized).toHaveBeenCalledTimes(2);

    await settle(newer.resolve, true);
    expect(screen.getByRole("button", { name: "restore" })).toBeTruthy();

    await settle(older.resolve, false);
    expect(screen.getByRole("button", { name: "restore" })).toBeTruthy();
  });

  it("isMaximized rejection is caught", async () => {
    const error = new Error("isMaximized failed");
    const unhandled: unknown[] = [];
    const onUnhandled = (event: PromiseRejectionEvent) => {
      unhandled.push(event.reason);
    };
    window.addEventListener("unhandledrejection", onUnhandled);
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});

    h.isMaximized.mockReset();
    h.isMaximized.mockResolvedValueOnce(false).mockRejectedValueOnce(error);

    try {
      render(<TitleBar />);
      await advance(0);
      emitResize();
      await advance(100);
      await advance(0);

      expect(unhandled).toEqual([]);
      expect(consoleError).toHaveBeenCalledWith(error);
      expect(screen.getByRole("button", { name: "maximize" })).toBeTruthy();
    } finally {
      window.removeEventListener("unhandledrejection", onUnhandled);
      consoleError.mockRestore();
    }
  });

  it("unmount clears the pending coalesce", async () => {
    const view = render(<TitleBar />);
    await advance(0);
    h.isMaximized.mockClear();

    emitResize();
    expect(h.isMaximized).not.toHaveBeenCalled();
    view.unmount();
    await advance(250);
    expect(h.isMaximized).not.toHaveBeenCalled();
  });

  it("layout toggle cycles grid, pip, and list", async () => {
    useUiStore.setState({ layoutMode: "grid", activeNav: "cameras" });
    render(<TitleBar />);
    await advance(0);

    const clickToggle = async (title: string) => {
      const button = screen.getByRole("button", { name: "toggle-layout" });
      expect(button.getAttribute("title")).toBe(title);
      await act(async () => {
        fireEvent.click(button);
      });
    };

    await clickToggle("Switch to PiP");
    expect(useUiStore.getState().layoutMode).toBe("pip");
    await clickToggle("Switch to list");
    expect(useUiStore.getState().layoutMode).toBe("list");
    await clickToggle("Switch to grid");
    expect(useUiStore.getState().layoutMode).toBe("grid");
  });

  it("maximize click toggles once", async () => {
    render(<TitleBar />);
    await advance(0);
    const readsAfterMount = h.isMaximized.mock.calls.length;

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "maximize" }));
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(h.toggleMaximize).toHaveBeenCalledTimes(1);
    expect(h.isMaximized).toHaveBeenCalledTimes(readsAfterMount);
  });
});
