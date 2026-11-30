// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup, act } from "@testing-library/react";
import type { RawReportPayload } from "../../lib/constants";
import { WizardStepButton } from "./wizard-step-button";

type ReportHandler = (event: { payload: RawReportPayload }) => void;

const { listenMock } = vi.hoisted(() => ({
  listenMock: vi.fn(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));

const CONTROLLER_ID = "c1";
const REPORT_LENGTH = 8;

let handlers: ReportHandler[] = [];
let unlistens: ReturnType<typeof vi.fn>[] = [];

function zeros(): number[] {
  return Array.from({ length: REPORT_LENGTH }, () => 0);
}

function payload(bytes: number[], controllerId = CONTROLLER_ID): RawReportPayload {
  return { controller_id: controllerId, report_id: 1, bytes, deltas: [] };
}

async function flushListen() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

function originalHandler(): ReportHandler {
  const handler = handlers[0];
  if (!handler) throw new Error("controller-raw-report listener was not registered");
  return handler;
}

async function emit(bytes: number[], controllerId = CONTROLLER_ID) {
  const handler = originalHandler();
  await act(async () => {
    handler({ payload: payload(bytes, controllerId) });
  });
}

function renderStep() {
  return render(
    <WizardStepButton
      controllerId={CONTROLLER_ID}
      noisyBits={new Set()}
      reportLength={REPORT_LENGTH}
      mappedOffsets={new Set()}
      buttonIndex={0}
      totalButtons={2}
      onBack={vi.fn()}
      onComplete={vi.fn()}
      onFinish={vi.fn()}
    />,
  );
}

/** Baseline report, then a single-bit press. Leaves the step in press mode. */
async function pressButton() {
  const view = renderStep();
  await flushListen();
  await emit(zeros());
  const pressed = zeros();
  pressed[0] = 1;
  await emit(pressed);
  return view;
}

describe("WizardStepButton release timeout", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    handlers = [];
    unlistens = [];
    listenMock.mockImplementation((_event: string, handler: ReportHandler) => {
      handlers.push(handler);
      const unlisten = vi.fn();
      unlistens.push(unlisten);
      return Promise.resolve(unlisten);
    });
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it('press without release shows "No release detected" after 2 s', async () => {
    await pressButton();
    expect(screen.getByText("Release the button to confirm...")).toBeTruthy();
    expect(vi.getTimerCount()).toBe(1);

    await act(async () => {
      vi.advanceTimersByTime(1999);
    });
    expect(screen.queryByText(/No release detected/)).toBeNull();
    expect(screen.getByText("Release the button to confirm...")).toBeTruthy();

    await act(async () => {
      vi.advanceTimersByTime(1);
    });
    expect(screen.getByText(/No release detected/)).toBeTruthy();
    expect(screen.queryByText("Release the button to confirm...")).toBeNull();
  });

  it("press then release within 2 s reaches confirm and the timer does not fire", async () => {
    await pressButton();
    expect(screen.getByText("Release the button to confirm...")).toBeTruthy();
    expect(vi.getTimerCount()).toBe(1);
    expect(listenMock).toHaveBeenCalledTimes(1);

    await emit(zeros());
    expect(screen.getByText("Button detected — release confirmed.")).toBeTruthy();
    expect(vi.getTimerCount()).toBe(0);

    await act(async () => {
      vi.advanceTimersByTime(2500);
    });
    expect(screen.getByText("Button detected — release confirmed.")).toBeTruthy();
    expect(screen.queryByText(/No release detected/)).toBeNull();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("pressing does not re-subscribe controller-raw-report", async () => {
    await pressButton();
    expect(listenMock).toHaveBeenCalledTimes(1);
    expect(listenMock.mock.calls[0][0]).toBe("controller-raw-report");
    expect(handlers).toHaveLength(1);
    expect(unlistens[0]).not.toHaveBeenCalled();
    expect(screen.getByText("Release the button to confirm...")).toBeTruthy();
  });

  it("unmount unlistens and clears the timer", async () => {
    const { unmount } = await pressButton();
    expect(unlistens).toHaveLength(1);
    expect(vi.getTimerCount()).toBe(1);

    unmount();

    expect(unlistens[0]).toHaveBeenCalledTimes(1);
    expect(vi.getTimerCount()).toBe(0);

    await act(async () => {
      vi.advanceTimersByTime(5000);
    });
    expect(vi.getTimerCount()).toBe(0);
    expect(unlistens[0]).toHaveBeenCalledTimes(1);
  });

  it("Retry from timedout goes back to idle", async () => {
    await pressButton();
    await act(async () => {
      vi.advanceTimersByTime(2000);
    });
    expect(screen.getByText(/No release detected/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Retry" }));

    expect(screen.getByText("Press a button on the controller to map it.")).toBeTruthy();
    expect(screen.queryByText(/No release detected/)).toBeNull();
    expect(screen.queryByText("Release the button to confirm...")).toBeNull();
    expect(vi.getTimerCount()).toBe(0);
  });
});
