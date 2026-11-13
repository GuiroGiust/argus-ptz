// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => {
  const invoke = vi.fn(
    async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> =>
      undefined,
  );
  class Channel<T = unknown> {
    onmessage: (raw: T) => void = () => {};
  }
  return { invoke, Channel };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke, Channel: h.Channel }));

import {
  startVideoSession,
  stopVideoSession,
  type StopVideoOutcome,
  type VideoFrameChannel,
  type VideoLease,
} from "./video-lease";
import { useTauri } from "../hooks/use-tauri";

const lease = (value: string) => value as VideoLease;

function channel(): VideoFrameChannel {
  return new h.Channel() as unknown as VideoFrameChannel;
}

beforeEach(() => {
  h.invoke.mockReset();
});

describe("startVideoSession", () => {
  it("passes exactly the cameraId and channel and resolves the lease", async () => {
    const ch = channel();
    h.invoke.mockResolvedValue("vl-1");

    await expect(startVideoSession("cam", ch)).resolves.toBe("vl-1");
    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("start_video", {
      cameraId: "cam",
      onFrame: ch,
    });
  });

  it("rejects when invoke resolves undefined", async () => {
    h.invoke.mockResolvedValue(undefined);

    await expect(startVideoSession("cam", channel())).rejects.toThrow(
      /start_video returned no lease for cam/,
    );
  });

  it("rejects when invoke resolves an empty string", async () => {
    h.invoke.mockResolvedValue("");

    await expect(startVideoSession("cam", channel())).rejects.toThrow(
      /start_video returned no lease for cam/,
    );
  });
});

describe("stopVideoSession", () => {
  it("passes exactly the cameraId and lease", async () => {
    h.invoke.mockResolvedValue("scheduled");

    await stopVideoSession("cam", lease("vl-1"));
    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("stop_video", {
      cameraId: "cam",
      lease: "vl-1",
    });
  });

  it.each<StopVideoOutcome>(["scheduled", "alreadyPending", "stale"])(
    "resolves the %s outcome",
    async (outcome) => {
      h.invoke.mockResolvedValue(outcome);

      await expect(stopVideoSession("cam", lease("vl-1"))).resolves.toBe(
        outcome,
      );
    },
  );

  it.each(["stopped", undefined])(
    "rejects on unexpected outcome %s",
    async (outcome) => {
      h.invoke.mockResolvedValue(outcome);

      await expect(stopVideoSession("cam", lease("vl-1"))).rejects.toThrow(
        /stop_video returned unexpected outcome for cam/,
      );
    },
  );

  it("propagates an invoke rejection", async () => {
    const failure = new Error("ipc down");
    h.invoke.mockRejectedValue(failure);

    await expect(stopVideoSession("cam", lease("vl-1"))).rejects.toBe(failure);
  });
});

describe("useTauri video helpers", () => {
  it("startVideo forwards the same args and resolves the lease", async () => {
    const ch = channel();
    h.invoke.mockResolvedValue("vl-1");

    await expect(useTauri().startVideo("cam", ch)).resolves.toBe("vl-1");
    expect(h.invoke).toHaveBeenCalledWith("start_video", {
      cameraId: "cam",
      onFrame: ch,
    });
  });

  it("stopVideo forwards the same args and resolves the outcome", async () => {
    h.invoke.mockResolvedValue("alreadyPending");

    await expect(
      useTauri().stopVideo("cam", lease("vl-1")),
    ).resolves.toBe("alreadyPending");
    expect(h.invoke).toHaveBeenCalledWith("stop_video", {
      cameraId: "cam",
      lease: "vl-1",
    });
  });
});
