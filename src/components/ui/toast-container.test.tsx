// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TOAST_DISMISS_MS, TOAST_ERROR_DISMISS_MS, useToastStore } from "../../stores/toast-store";
import { ToastContainer } from "./toast-container";

function dismissAll() {
  for (const toast of [...useToastStore.getState().toasts]) {
    useToastStore.getState().dismiss(toast.id);
  }
}

beforeEach(() => {
  vi.useFakeTimers();
  dismissAll();
});

afterEach(() => {
  cleanup();
  dismissAll();
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe("ToastContainer", () => {
  it("renders pushed toasts top-right and dismiss removes one", () => {
    useToastStore.getState().push("No active camera selected", "error");
    useToastStore.getState().push("Camera file was not written", "error");

    render(<ToastContainer />);

    const status = screen.getByRole("status");
    expect(status.getAttribute("aria-live")).toBe("polite");
    expect(status.className).toContain("fixed");
    expect(status.className).toContain("top-12");
    expect(status.className).toContain("right-4");
    expect(status.className).toContain("text-content-primary");

    const first = screen.getByText("No active camera selected");
    const card = first.closest("[data-toast-kind]");
    expect(card?.className).toContain("bg-surface-primary");
    expect(card?.getAttribute("data-toast-kind")).toBe("error");
    expect(screen.getByText("Camera file was not written")).not.toBeNull();

    fireEvent.click(screen.getAllByRole("button", { name: "Dismiss" })[0]);

    expect(screen.queryByText("No active camera selected")).toBeNull();
    expect(screen.getByText("Camera file was not written")).not.toBeNull();
    expect(useToastStore.getState().toasts.map((toast) => toast.message)).toEqual([
      "Camera file was not written",
    ]);
  });

  it("unmount clears auto-dismiss timers and remount rearms them", () => {
    useToastStore.getState().push("No active camera selected", "info");
    const { unmount } = render(<ToastContainer />);
    expect(screen.getByText("No active camera selected")).not.toBeNull();

    unmount();

    act(() => {
      vi.advanceTimersByTime(TOAST_DISMISS_MS);
    });
    expect(useToastStore.getState().toasts).toHaveLength(1);

    const again = render(<ToastContainer />);
    expect(screen.getByText("No active camera selected")).not.toBeNull();

    act(() => {
      vi.advanceTimersByTime(TOAST_DISMISS_MS - 1);
    });
    expect(useToastStore.getState().toasts).toHaveLength(1);

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(useToastStore.getState().toasts).toHaveLength(0);
    expect(screen.queryByText("No active camera selected")).toBeNull();
    again.unmount();
  });

  it("clicking close removes an error toast early and clears its timer", () => {
    useToastStore.getState().push("Couldn't save camera settings", "error");
    render(<ToastContainer />);
    expect(vi.getTimerCount()).toBe(1);

    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));

    expect(screen.queryByText("Couldn't save camera settings")).toBeNull();
    expect(useToastStore.getState().toasts).toHaveLength(0);
    expect(vi.getTimerCount()).toBe(0);

    act(() => {
      vi.advanceTimersByTime(TOAST_ERROR_DISMISS_MS);
    });
    expect(useToastStore.getState().toasts).toHaveLength(0);
  });
});
