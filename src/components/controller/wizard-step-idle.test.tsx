// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup, act } from "@testing-library/react";
import { WizardStepIdle } from "./wizard-step-idle";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

describe("WizardStepIdle", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it("completes calibration after 4000ms", () => {
    render(<WizardStepIdle controllerId="c1" onComplete={vi.fn()} />);

    fireEvent.click(screen.getByRole("button", { name: "Start Calibration" }));

    act(() => {
      vi.advanceTimersByTime(2000);
    });
    expect(screen.getByText("Calibrating...")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Next" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Recalibrate" })).toBeNull();

    act(() => {
      vi.advanceTimersByTime(2000);
    });
    expect(screen.getByRole("button", { name: "Next" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Recalibrate" })).toBeTruthy();
  });
});
