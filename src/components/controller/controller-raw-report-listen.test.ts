import { describe, expect, it, vi, type Mock } from "vitest";
import {
  bindControllerRawReportListen,
  type ListenControllerRawReport,
  type UnlistenControllerRawReport,
} from "./controller-raw-report-listen";
import type { RawReportPayload } from "../../lib/constants";

function makePayload(controllerId: string): RawReportPayload {
  return {
    controller_id: controllerId,
    report_id: 1,
    bytes: [0, 128, 255],
    deltas: [{ offset: 1, is_active: true }],
  };
}

function deferredUnlisten(): { promise: Promise<UnlistenControllerRawReport>; resolve: (fn: UnlistenControllerRawReport) => void } {
  let resolve: (fn: UnlistenControllerRawReport) => void = () => {};
  const promise = new Promise<UnlistenControllerRawReport>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function makeListen(promise: Promise<UnlistenControllerRawReport>): Mock<ListenControllerRawReport> {
  return vi.fn<ListenControllerRawReport>(() => promise);
}

describe("bindControllerRawReportListen", () => {
  it("does not listen while loadingProfile is true; cleanup is safe", () => {
    const listen = makeListen(deferredUnlisten().promise);
    const cleanup = bindControllerRawReportListen({
      loadingProfile: true,
      controllerId: "c1",
      onReport: vi.fn(),
      listen,
    });

    expect(listen).toHaveBeenCalledTimes(0);
    expect(() => cleanup()).not.toThrow();
  });

  it("listens exactly once with the controller-raw-report event after load", () => {
    const { promise, resolve } = deferredUnlisten();
    const listen = makeListen(promise);
    const cleanup = bindControllerRawReportListen({
      loadingProfile: false,
      controllerId: "c1",
      onReport: vi.fn(),
      listen,
    });

    expect(listen).toHaveBeenCalledTimes(1);
    expect(listen.mock.calls[0][0]).toBe("controller-raw-report");
    resolve(vi.fn());
    cleanup();
  });

  it("calls unlisten on cleanup after the listen promise resolved", async () => {
    const { promise, resolve } = deferredUnlisten();
    const listen = makeListen(promise);
    const cleanup = bindControllerRawReportListen({
      loadingProfile: false,
      controllerId: "c1",
      onReport: vi.fn(),
      listen,
    });

    const unlisten = vi.fn();
    resolve(unlisten);
    await promise;

    cleanup();
    expect(unlisten).toHaveBeenCalledTimes(1);
    cleanup();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("invokes the resolved unlisten once when cleanup ran before resolution", async () => {
    const { promise, resolve } = deferredUnlisten();
    const listen = makeListen(promise);
    const cleanup = bindControllerRawReportListen({
      loadingProfile: false,
      controllerId: "c1",
      onReport: vi.fn(),
      listen,
    });

    cleanup();
    const unlisten = vi.fn();
    resolve(unlisten);
    await promise;

    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("only reports payloads matching the controller id", () => {
    const { promise } = deferredUnlisten();
    const listen = makeListen(promise);
    const onReport = vi.fn();
    bindControllerRawReportListen({
      loadingProfile: false,
      controllerId: "c1",
      onReport,
      listen,
    });

    const handler = listen.mock.calls[0][1];
    handler({ payload: makePayload("c2") });
    expect(onReport).toHaveBeenCalledTimes(0);

    handler({ payload: makePayload("c1") });
    expect(onReport).toHaveBeenCalledTimes(1);
    expect(onReport).toHaveBeenCalledWith(makePayload("c1"));
  });
});
