import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createAxisIpcThrottle } from "./axis-ipc-throttle";

describe("createAxisIpcThrottle", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(0);
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("quick drag inside one window sends final value after window", () => {
    const send = vi.fn();
    const throttle = createAxisIpcThrottle({
      intervalMs: 50,
      send,
      now: () => Date.now(),
    });

    const first = { pan: 0.1, tilt: 0, zoom: 0 };
    const second = { pan: 0.2, tilt: 0, zoom: 0 };
    const third = { pan: 0.3, tilt: 0, zoom: 0 };
    const last = { pan: 0.4, tilt: 0, zoom: 0 };

    throttle.schedule(first);
    expect(send).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenLastCalledWith(first);

    vi.advanceTimersByTime(10);
    throttle.schedule(second);
    vi.advanceTimersByTime(10);
    throttle.schedule(third);
    vi.advanceTimersByTime(10);
    throttle.schedule(last);

    expect(send).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(50);

    expect(send).toHaveBeenCalledTimes(2);
    expect(send).toHaveBeenLastCalledWith(last);
  });

  it("release after pending trailing sends stop path and no stale value", () => {
    const send = vi.fn();
    const throttle = createAxisIpcThrottle({
      intervalMs: 50,
      send,
      now: () => Date.now(),
    });

    const first = { pan: 0.1, tilt: 0.1, zoom: 0 };
    const pending = { pan: 0.5, tilt: 0.5, zoom: 0 };

    throttle.schedule(first);
    expect(send).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(10);
    throttle.schedule(pending);
    expect(send).toHaveBeenCalledTimes(1);

    throttle.cancel();
    vi.advanceTimersByTime(500);

    expect(send).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenLastCalledWith(first);
  });
});
