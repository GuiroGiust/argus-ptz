import { act } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TOAST_DISMISS_MS, TOAST_ERROR_DISMISS_MS, useToastStore } from "./toast-store";

function toasts() {
  return useToastStore.getState().toasts;
}

function dismissAll() {
  for (const toast of [...toasts()]) {
    useToastStore.getState().dismiss(toast.id);
  }
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-06-01T00:00:00.000Z"));
  dismissAll();
});

afterEach(() => {
  dismissAll();
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe("toast store", () => {
  it("push adds a toast and auto-dismisses after the timeout (fake timers)", () => {
    useToastStore.getState().push("No active camera selected", "info");

    expect(toasts()).toHaveLength(1);
    expect(toasts()[0]).toMatchObject({
      message: "No active camera selected",
      kind: "info",
    });
    expect(toasts()[0].id).toBeTruthy();

    act(() => {
      vi.advanceTimersByTime(TOAST_DISMISS_MS - 1);
    });
    expect(toasts()).toHaveLength(1);

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(toasts()).toHaveLength(0);
  });

  it("same message within 1s is coalesced", () => {
    const { push } = useToastStore.getState();
    push("No active camera selected", "error");
    const firstId = toasts()[0].id;

    act(() => {
      vi.advanceTimersByTime(999);
    });
    push("No active camera selected", "error");
    expect(toasts()).toHaveLength(1);
    expect(toasts()[0].id).toBe(firstId);

    // Sliding window: still one toast while each repeat lands inside 1s of the last.
    act(() => {
      vi.advanceTimersByTime(999);
    });
    push("No active camera selected", "error");
    expect(toasts()).toHaveLength(1);
    expect(toasts()[0].id).toBe(firstId);

    act(() => {
      vi.advanceTimersByTime(1000);
    });
    push("No active camera selected", "error");
    expect(toasts().map((toast) => toast.message)).toEqual([
      "No active camera selected",
      "No active camera selected",
    ]);
    expect(toasts()[1].id).not.toBe(firstId);
  });

  it("cap 3 drops the oldest", () => {
    const { push } = useToastStore.getState();
    push("one", "error");
    push("two", "warning");
    push("three", "info");
    push("four", "success");

    expect(toasts().map((toast) => toast.message)).toEqual(["two", "three", "four"]);
    expect(toasts().map((toast) => toast.kind)).toEqual(["warning", "info", "success"]);
    expect(vi.getTimerCount()).toBe(3);
  });

  it("coalescing refresh restarts the auto-dismiss timer", () => {
    useToastStore.getState().push("No active camera selected", "info");

    act(() => {
      vi.advanceTimersByTime(999);
    });
    useToastStore.getState().push("No active camera selected", "info");
    expect(toasts()).toHaveLength(1);

    // 4s from the first push would have fired; the refresh keeps it visible.
    act(() => {
      vi.advanceTimersByTime(TOAST_DISMISS_MS - 999);
    });
    expect(toasts()).toHaveLength(1);

    act(() => {
      vi.advanceTimersByTime(998);
    });
    expect(toasts()).toHaveLength(1);

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(toasts()).toHaveLength(0);
  });

  it("dismiss clears its timer", () => {
    useToastStore.getState().push("Saved", "success");
    expect(vi.getTimerCount()).toBe(1);

    const id = toasts()[0].id;
    useToastStore.getState().dismiss(id);

    expect(toasts()).toHaveLength(0);
    expect(vi.getTimerCount()).toBe(0);

    act(() => {
      vi.advanceTimersByTime(TOAST_DISMISS_MS);
    });
    expect(toasts()).toHaveLength(0);
  });

  it("error toast stays visible at 29.9s and is gone at 30s", () => {
    useToastStore.getState().push("Couldn't save camera settings", "error");

    act(() => {
      vi.advanceTimersByTime(29_900);
    });
    expect(toasts()).toHaveLength(1);

    act(() => {
      vi.advanceTimersByTime(TOAST_ERROR_DISMISS_MS - 29_900);
    });
    expect(toasts()).toHaveLength(0);
  });

  it("info toast keeps the 4s duration", () => {
    useToastStore.getState().push("Argus saved camera settings to disk.", "info");

    act(() => {
      vi.advanceTimersByTime(TOAST_DISMISS_MS - 1);
    });
    expect(toasts()).toHaveLength(1);

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(toasts()).toHaveLength(0);
  });

  it("coalesced error repeat restarts the 30s timer", () => {
    useToastStore.getState().push("Couldn't save camera settings", "error");

    act(() => {
      vi.advanceTimersByTime(999);
    });
    useToastStore.getState().push("Couldn't save camera settings", "error");
    expect(toasts()).toHaveLength(1);

    // 30s from the first push would have fired; the refresh keeps it visible.
    act(() => {
      vi.advanceTimersByTime(TOAST_ERROR_DISMISS_MS - 999);
    });
    expect(toasts()).toHaveLength(1);

    act(() => {
      vi.advanceTimersByTime(998);
    });
    expect(toasts()).toHaveLength(1);

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(toasts()).toHaveLength(0);
  });
});
