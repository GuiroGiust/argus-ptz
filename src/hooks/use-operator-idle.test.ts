// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useOperatorIdle } from "./use-operator-idle";

function advance(ms: number) {
  act(() => {
    vi.advanceTimersByTime(ms);
  });
}

function dispatch(type: string) {
  act(() => {
    window.dispatchEvent(new Event(type));
  });
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe("useOperatorIdle", () => {
  it("stays active through 30s and turns idle on the next 1s poll", () => {
    const { result } = renderHook(() => useOperatorIdle());
    expect(result.current).toBe(false);

    // The poll uses a strict greater-than against the 30s timeout, so the
    // tick at exactly 30s does not flip the flag. The following 1s tick does.
    advance(30_000);
    expect(result.current).toBe(false);
    advance(1_000);
    expect(result.current).toBe(true);
  });

  it("clears idle on keydown, pointerdown, and wheel", () => {
    const { result } = renderHook(() => useOperatorIdle());

    for (const type of ["keydown", "pointerdown", "wheel"]) {
      advance(31_000);
      expect(result.current).toBe(true);
      dispatch(type);
      expect(result.current).toBe(false);
    }
  });

  it("ignores mousemove within 1s of the last activity", () => {
    const { result } = renderHook(() => useOperatorIdle());

    advance(30_100);
    dispatch("keydown");
    expect(result.current).toBe(false);

    advance(900);
    dispatch("mousemove");

    // 30s after the keydown (t = 61s). A move 900ms later must not push the deadline.
    advance(30_000);
    expect(result.current).toBe(true);
  });

  it("counts mousemove once 1s has passed since the last activity", () => {
    const { result } = renderHook(() => useOperatorIdle());

    advance(31_000);
    expect(result.current).toBe(true);
    dispatch("mousemove");
    expect(result.current).toBe(false);

    advance(30_100);
    dispatch("keydown");
    advance(1_000);
    dispatch("mousemove");

    // Move landed on the 1s boundary, so it reset the clock. 30s later is not yet idle.
    advance(30_000);
    expect(result.current).toBe(false);
    advance(1_000);
    expect(result.current).toBe(true);
  });

  it("honors a custom idle timeout", () => {
    const { result } = renderHook(() => useOperatorIdle(5_000));

    advance(5_000);
    expect(result.current).toBe(false);
    advance(1_000);
    expect(result.current).toBe(true);
  });

  it("clears the idle interval on unmount", () => {
    const ids: Array<ReturnType<typeof window.setInterval>> = [];
    const schedule = window.setInterval.bind(window);
    vi.spyOn(window, "setInterval").mockImplementation(((
      handler: TimerHandler,
      timeout?: number,
    ) => {
      const id = schedule(handler, timeout);
      ids.push(id);
      return id;
    }) as typeof window.setInterval);
    const clear = vi.spyOn(window, "clearInterval");

    const { unmount } = renderHook(() => useOperatorIdle());
    expect(ids).toHaveLength(1);

    unmount();
    expect(clear).toHaveBeenCalledWith(ids[0]);

    advance(31_000);
  });
});
