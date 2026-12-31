// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CameraFeed } from "./camera-feed";
import { resetCameraStoreModuleStateForTests, useCameraStore } from "../../stores/camera-store";
import { EVENTS, type CameraConnectionStatus, type CameraSource } from "../../lib/constants";
const h = vi.hoisted(() => {
  type Handler = (event: { payload: unknown }) => void;
  const channels: Array<{ onmessage: (raw: unknown) => void }> = [];
  const handlers = new Map<string, Set<Handler>>();
  let nextLease = 1;
  const minted: string[] = [];
  const current = new Map<string, string>();
  const reset = () => {
    nextLease = 1;
    minted.length = 0;
    current.clear();
  };
  const defaultInvoke = async (
    cmd: string,
    args?: Record<string, unknown>,
  ): Promise<unknown> => {
    const cameraId = args?.cameraId as string | undefined;
    if (cmd === "start_video") {
      const lease = `vl-${nextLease++}`;
      minted.push(lease);
      if (cameraId !== undefined) current.set(cameraId, lease);
      return lease;
    }
    if (cmd === "stop_video") {
      const lease = args?.lease as string | undefined;
      if (cameraId !== undefined && current.get(cameraId) === lease) {
        current.delete(cameraId);
        return "scheduled";
      }
      return "stale";
    }
    return undefined;
  };
  const invoke = vi.fn(defaultInvoke);
  const listen = vi.fn(async (event: string, handler: Handler) => {
    const set = handlers.get(event) ?? new Set<Handler>();
    handlers.set(event, set);
    set.add(handler);
    return () => set.delete(handler);
  });
  class Channel {
    onmessage: (raw: unknown) => void = () => {};
    constructor() {
      channels.push(this);
    }
  }
  return {
    Channel,
    channels,
    handlers,
    invoke,
    listen,
    defaultInvoke,
    reset,
    current,
    minted,
  };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke, Channel: h.Channel }));
vi.mock("@tauri-apps/api/event", () => ({ listen: h.listen }));
vi.mock("../../hooks/use-camera-cell-size", () => ({ useCameraCellSize: () => {} }));
vi.mock("./hero-overlay", () => ({ HeroOverlay: () => null }));

const globals = globalThis as typeof globalThis & {
  IS_REACT_ACT_ENVIRONMENT?: boolean;
  requestAnimationFrame?: (callback: FrameRequestCallback) => number;
  cancelAnimationFrame?: (handle: number) => void;
};
globals.IS_REACT_ACT_ENVIRONMENT = true;
if (!globals.requestAnimationFrame) globals.requestAnimationFrame = () => 0;
if (!globals.cancelAnimationFrame) globals.cancelAnimationFrame = () => {};

type Status = CameraConnectionStatus;
type InvokeArgs = {
  cameraId?: string;
  onFrame?: unknown;
  mode?: string;
  lease?: string;
};
interface FeedProps {
  cameraId: string;
  status: Status;
  active?: boolean;
  multiTile?: boolean;
}

function flush() {
  return act(async () => {});
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** Lease minted for the index-th `start_video` call (in call order). */
function leaseOf(startCallIndex: number): string | undefined {
  return h.minted[startCallIndex];
}

function resetVideoBackend() {
  h.reset();
  h.invoke.mockReset();
  h.invoke.mockImplementation(h.defaultInvoke);
  h.channels.length = 0;
  h.handlers.clear();
}

async function emit(event: string, payload: unknown) {
  const set = h.handlers.get(event);
  await act(async () => {
    set?.forEach((handler) => handler({ payload }));
  });
}

function callIndices(cmd: string, id: string): number[] {
  const result: number[] = [];
  h.invoke.mock.calls.forEach(([callCmd, args], index) => {
    if (callCmd === cmd && (args as InvokeArgs | undefined)?.cameraId === id) {
      result.push(index);
    }
  });
  return result;
}

const startCalls = (id: string) =>
  h.invoke.mock.calls.filter(
    ([cmd, args]) =>
      cmd === "start_video" &&
      (args as InvokeArgs | undefined)?.cameraId === id,
  );

const stopCalls = (id: string) =>
  h.invoke.mock.calls.filter(
    ([cmd, args]) =>
      cmd === "stop_video" &&
      (args as InvokeArgs | undefined)?.cameraId === id,
  );

/** Valid AFPk packed JPEG frame: 28-byte header + id + 16 bytes JPEG data. */
function jpegFrame(id: string): Uint8Array {
  const idBytes = new TextEncoder().encode(id);
  const buf = new Uint8Array(28 + idBytes.length + 16);
  const view = new DataView(buf.buffer);
  buf.set([0x41, 0x46, 0x50, 0x6b], 0);
  buf[4] = 1; // version
  buf[5] = 1; // PixelFormat.Jpeg
  view.setUint16(8, 2, true); // width
  view.setUint16(10, 2, true); // height
  view.setBigUint64(16, 0n, true); // timestamp
  view.setUint32(24, idBytes.length, true);
  buf.set(idBytes, 28);
  buf.set([0xff, 0xd8, 0xff, 0xd9], 28 + idBytes.length);
  return buf;
}

/** Handler passed to the index-th VIDEO_ERROR `listen` call (retained by Tauri). */
function staleVideoErrorHandler(index = 0) {
  const calls = h.listen.mock.calls.filter(
    ([event]) => event === EVENTS.VIDEO_ERROR,
  );
  const entry = calls[index];
  if (!entry) throw new Error(`missing VIDEO_ERROR listener at ${index}`);
  return entry[1];
}

function elementProps(props: FeedProps) {
  const { cameraId, status, active = true, multiTile = false } = props;
  return { cameraId, label: "Cam", status, active, onSelect: () => {}, multiTile };
}

async function render(initial: FeedProps) {
  let current = initial;
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);

  const paint = async (next: FeedProps) => {
    current = next;
    await act(() => {
      root.render(createElement(CameraFeed, elementProps(current)));
    });
    await flush();
  };

  await paint(initial);

  return {
    container,
    async rerender(next: Status | FeedProps) {
      await paint(
        typeof next === "string"
          ? { ...current, status: next }
          : { ...current, ...next },
      );
    },
    async unmount() {
      await act(() => {
        root.unmount();
      });
      await flush();
      container.remove();
    },
  };
}

beforeEach(() => {
  vi.restoreAllMocks();
  resetVideoBackend();
  h.listen.mockClear();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  vi.spyOn(console, "error").mockImplementation(() => {});
});

describe("CameraFeed recovery lifecycle", () => {
  it("starts once with the latest channel on a Connected mount", async () => {
    await render({ cameraId: "cam", status: "Connected" });
    const starts = startCalls("cam");
    expect(starts).toHaveLength(1);
    expect(starts[0][1]?.onFrame).toBe(h.channels[h.channels.length - 1]);
    expect(stopCalls("cam")).toHaveLength(0);
  });
  it("restarts exactly once after video-error recovery", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "boom" });
    await view.rerender("Error");
    await view.rerender("Connected");
    expect(startCalls("cam")).toHaveLength(2);
    expect(stopCalls("cam")).toHaveLength(0);
    const second = startCalls("cam")[1][1]?.onFrame;
    expect(second).toBe(h.channels[1]);
    expect(second).not.toBe(h.channels[0]);
    await view.rerender("Streaming");
    await view.rerender("Connected");
    expect(startCalls("cam")).toHaveLength(2);
  });
  it("ignores frames on the old channel after an error", async () => {
    const probe = await render({ cameraId: "cam", status: "Streaming" });
    await act(() => {
      h.channels[0].onmessage(jpegFrame("cam"));
    });
    expect(probe.container.textContent).not.toContain("…");
    await probe.unmount();
    h.invoke.mockClear();
    h.channels.length = 0;

    const view = await render({ cameraId: "cam", status: "Streaming" });
    const oldChannel = h.channels[0];
    await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "boom" });
    await view.rerender("Error");
    expect(view.container.textContent).toContain("No signal");
    await act(() => {
      oldChannel.onmessage(jpegFrame("cam"));
    });
    expect(view.container.textContent).toContain("No signal");
    await view.unmount();
    expect(stopCalls("cam")).toHaveLength(0);
    const normal = await render({ cameraId: "cam", status: "Connected" });
    await normal.unmount();
    expect(stopCalls("cam")).toHaveLength(1);
  });
  it("does not restart on ordinary status transitions", async () => {
    const view = await render({ cameraId: "cam", status: "Connected" });
    await view.rerender("Streaming");
    await view.rerender("Connected");
    await view.rerender("Streaming");
    await view.rerender("Connecting");
    await view.rerender("Connected");
    expect(startCalls("cam")).toHaveLength(1);
  });
  it("stays stopped after a deliberate disconnect", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.rerender("Error");
    await view.rerender("Disconnected");
    await view.rerender("Connected");
    expect(startCalls("cam")).toHaveLength(1);
  });
  it("restarts once on the user retry path", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.rerender("Error");
    await view.rerender("Connecting");
    await view.rerender("Connected");
    expect(startCalls("cam")).toHaveLength(2);
  });
  it("stops the old session before restarting after control-only Error", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.rerender("Error");
    await view.rerender("Connected");
    const starts = callIndices("start_video", "cam");
    const stops = callIndices("stop_video", "cam");
    expect(starts).toHaveLength(2);
    expect(stops).toHaveLength(1);
    expect(stops[0]).toBeLessThan(starts[1]);
  });
  it("restarts after a rejected start_video", async () => {
    let first = true;
    h.invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "start_video" && first) {
        first = false;
        throw new Error("open failed");
      }
      return h.defaultInvoke(cmd, args);
    });
    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.rerender("Error");
    await view.rerender("Connected");
    expect(startCalls("cam")).toHaveLength(2);
  });
  it("ignores late events after unmount", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "boom" });
    await view.rerender("Error");
    await view.unmount();
    await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "late" });
    expect(startCalls("cam")).toHaveLength(1);
  });
  it("replaces the session when the camera id changes", async () => {
    const view = await render({ cameraId: "a", status: "Error" });
    await view.rerender({ cameraId: "b", status: "Connected" });
    expect(startCalls("a")).toHaveLength(1);
    expect(startCalls("b")).toHaveLength(1);
    expect(stopCalls("a")).toHaveLength(1);
    await emit(EVENTS.VIDEO_ERROR, { camera_id: "a", message: "late" });
    await view.rerender({ cameraId: "b", status: "Connected" });
    expect(startCalls("a")).toHaveLength(1);
    expect(startCalls("b")).toHaveLength(1);
  });
  it("recovers a non-active grid tile", async () => {
    const view = await render({
      cameraId: "cam",
      status: "Streaming",
      active: false,
      multiTile: true,
    });
    await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "boom" });
    await view.rerender("Error");
    await view.rerender("Connected");
    expect(startCalls("cam")).toHaveLength(2);
  });
  it("ignores a retained VIDEO_ERROR callback after the camera is replaced", async () => {
    const view = await render({ cameraId: "a", status: "Connected" });
    const stale = staleVideoErrorHandler(0);
    await view.rerender({ cameraId: "b", status: "Streaming" });
    await act(async () => {
      stale({ payload: { camera_id: "a", message: "late" } });
    });
    expect(view.container.textContent).not.toContain("No signal");
    await view.rerender({ cameraId: "b", status: "Connected" });
    expect(startCalls("b")).toHaveLength(1);
    await view.unmount();
    expect(stopCalls("b")).toHaveLength(1);
  });
  it("ignores a retained VIDEO_ERROR callback after unmount", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    const stale = staleVideoErrorHandler(0);
    await view.unmount();
    await act(async () => {
      stale({ payload: { camera_id: "cam", message: "late" } });
    });
    expect(startCalls("cam")).toHaveLength(1);
    expect(stopCalls("cam")).toHaveLength(1);
  });
  it("lets a video-error after a recovery restart end the new session", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    const stale = staleVideoErrorHandler(0);
    await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "boom" });
    await view.rerender("Error");
    await view.rerender("Connected");
    expect(startCalls("cam")).toHaveLength(2);
    void stale;
    await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "late" });
    await view.unmount();
    expect(stopCalls("cam")).toHaveLength(0);
  });
  it("drops an async JPEG decode that settles after video-error", async () => {
    let resolveBitmap!: (value: ImageBitmap) => void;
    const bitmap = {
      width: 2,
      height: 2,
      close: vi.fn(),
    } as unknown as ImageBitmap;
    const pending = new Promise<ImageBitmap>((resolve) => {
      resolveBitmap = resolve;
    });
    const createBitmap = vi.fn(() => pending);
    const original = globalThis.createImageBitmap as
      | typeof globalThis.createImageBitmap
      | undefined;
    globalThis.createImageBitmap =
      createBitmap as typeof globalThis.createImageBitmap;
    try {
      const view = await render({ cameraId: "cam", status: "Streaming" });
      await act(async () => {
        h.channels[0].onmessage(jpegFrame("cam"));
      });
      expect(createBitmap).toHaveBeenCalledTimes(1);
      await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "boom" });
      await act(async () => {
        resolveBitmap(bitmap);
      });
      await flush();
      expect(bitmap.close).toHaveBeenCalledTimes(1);
      await view.unmount();
    } finally {
      if (original) globalThis.createImageBitmap = original;
      else Reflect.deleteProperty(globalThis, "createImageBitmap");
    }
  });
  it("draws at most once per delivered JPEG frame", async () => {
    const cbs: FrameRequestCallback[] = [];
    const prevRaf = globals.requestAnimationFrame;
    const prevCancel = globals.cancelAnimationFrame;
    globals.requestAnimationFrame = (cb) => {
      cbs.push(cb);
      return cbs.length;
    };
    globals.cancelAnimationFrame = () => {};
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
      drawImage,
      fillRect: vi.fn(),
      fillStyle: "",
    } as unknown as CanvasRenderingContext2D);
    const original = globalThis.createImageBitmap;
    globalThis.createImageBitmap = vi.fn(async () => ({
      width: 2,
      height: 2,
      close: vi.fn(),
    })) as unknown as typeof createImageBitmap;
    const tick = () => {
      const queued = cbs.splice(0);
      for (const cb of queued) cb(0);
    };
    try {
      const view = await render({ cameraId: "cam", status: "Streaming" });
      await act(async () => {
        h.channels[0].onmessage(jpegFrame("cam"));
      });
      await flush();
      for (let i = 0; i < 5; i += 1) tick();
      expect(drawImage).toHaveBeenCalledTimes(1);

      await act(async () => {
        h.channels[0].onmessage(jpegFrame("cam"));
      });
      await flush();
      for (let i = 0; i < 5; i += 1) tick();
      expect(drawImage).toHaveBeenCalledTimes(2);
      await view.unmount();
    } finally {
      globals.requestAnimationFrame = prevRaf;
      globals.cancelAnimationFrame = prevCancel;
      if (original) globalThis.createImageBitmap = original;
      else Reflect.deleteProperty(globalThis, "createImageBitmap");
    }
  });
  it("holds frames while hidden and decodes only the newest on visible", async () => {
    let hiddenFlag = true;
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => hiddenFlag,
    });
    const original = globalThis.createImageBitmap;
    const createBitmap = vi.fn(async () => ({
      width: 2,
      height: 2,
      close: vi.fn(),
    }));
    globalThis.createImageBitmap =
      createBitmap as unknown as typeof createImageBitmap;
    try {
      const view = await render({ cameraId: "cam", status: "Streaming" });
      for (let i = 0; i < 3; i += 1) {
        await act(async () => {
          h.channels[0].onmessage(jpegFrame("cam"));
        });
      }
      await flush();
      expect(createBitmap).not.toHaveBeenCalled();

      hiddenFlag = false;
      await act(async () => {
        document.dispatchEvent(new Event("visibilitychange"));
      });
      await flush();
      expect(createBitmap).toHaveBeenCalledTimes(1);
      await view.unmount();
    } finally {
      Reflect.deleteProperty(document, "hidden");
      if (original) globalThis.createImageBitmap = original;
      else Reflect.deleteProperty(globalThis, "createImageBitmap");
    }
  });

  it("drops a held hidden frame when a newer visible frame decodes before visibilitychange", async () => {
    let hiddenFlag = true;
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => hiddenFlag,
    });
    const original = globalThis.createImageBitmap;
    const tags: number[] = [];
    const tagged = (tag: number) => {
      const frame = jpegFrame("cam");
      frame[frame.length - 1] = tag;
      return frame;
    };
    const createBitmap = vi.fn(async (input: Blob) => {
      const bytes = new Uint8Array(await input.arrayBuffer());
      tags.push(bytes[bytes.length - 1]);
      return { width: 2, height: 2, close: vi.fn() } as unknown as ImageBitmap;
    });
    globalThis.createImageBitmap =
      createBitmap as unknown as typeof createImageBitmap;
    try {
      const view = await render({ cameraId: "cam", status: "Streaming" });
      await act(async () => {
        h.channels[0].onmessage(tagged(1));
      });
      await flush();

      hiddenFlag = false;
      await act(async () => {
        h.channels[0].onmessage(tagged(2));
      });
      await flush();

      await act(async () => {
        document.dispatchEvent(new Event("visibilitychange"));
      });
      await flush();

      expect(tags).toEqual([2]);
      await view.unmount();
    } finally {
      Reflect.deleteProperty(document, "hidden");
      if (original) globalThis.createImageBitmap = original;
      else Reflect.deleteProperty(globalThis, "createImageBitmap");
    }
  });
});

describe("CameraFeed video lease ownership", () => {
  it("stops with the lease its own start returned", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    const lease = leaseOf(0);
    await view.unmount();

    const stops = stopCalls("cam");
    expect(stops).toHaveLength(1);
    expect(stops[0][1]).toEqual({ cameraId: "cam", lease });
    expect(console.error).not.toHaveBeenCalled();
  });

  it("disposes a cancelled pending start exactly once", async () => {
    const pending = deferred<string>();
    h.invoke.mockImplementation(
      async (cmd: string, args?: Record<string, unknown>) =>
        cmd === "start_video" ? pending.promise : h.defaultInvoke(cmd, args),
    );

    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.unmount();
    expect(stopCalls("cam")).toHaveLength(0);

    await act(async () => {
      pending.resolve("vl-1");
    });
    await flush();
    const stops = stopCalls("cam");
    expect(stops).toHaveLength(1);
    expect(stops[0][1]).toEqual({ cameraId: "cam", lease: "vl-1" });

    await flush();
    expect(stopCalls("cam")).toHaveLength(1);
  });

  async function runOldCompletionOrder(d2First: boolean) {
    const d1 = deferred<string>();
    const d2 = deferred<string>();
    let starts = 0;
    h.invoke.mockImplementation(
      async (cmd: string, args?: Record<string, unknown>) => {
        if (cmd === "start_video") {
          starts += 1;
          const lease = starts === 1 ? "vl-1" : "vl-2";
          h.minted.push(lease);
          h.current.set("cam", lease);
          return starts === 1 ? d1.promise : d2.promise;
        }
        return h.defaultInvoke(cmd, args);
      },
    );

    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.rerender("Error");
    await view.rerender("Connected");
    expect(starts).toBe(2);

    if (d2First) {
      await act(async () => {
        d2.resolve("vl-2");
      });
      await flush();
      await act(async () => {
        d1.resolve("vl-1");
      });
      await flush();
    } else {
      await act(async () => {
        d1.resolve("vl-1");
      });
      await flush();
      await act(async () => {
        d2.resolve("vl-2");
      });
      await flush();
    }

    const stops = stopCalls("cam");
    expect(stops).toHaveLength(1);
    expect(stops[0][1]).toEqual({ cameraId: "cam", lease: "vl-1" });
    expect(h.current.get("cam")).toBe("vl-2");

    await act(async () => {
      const lastChannel = h.channels[h.channels.length - 1];
      lastChannel.onmessage(jpegFrame("cam"));
    });
    // Newer feed still renders frames: the green Live dot, no stop with its lease.
    expect(view.container.querySelector('[title="Live"]')).not.toBeNull();

    await view.unmount();
    const after = stopCalls("cam");
    expect(after).toHaveLength(2);
    expect(after[1][1]).toEqual({ cameraId: "cam", lease: "vl-2" });
  }

  it("old completion cannot stop the newer effect", async () => {
    for (let i = 0; i < 5; i += 1) {
      resetVideoBackend();
      await runOldCompletionOrder(true);
    }
  });

  it("old completion cannot stop the newer effect (reverse resolve order)", async () => {
    for (let i = 0; i < 5; i += 1) {
      resetVideoBackend();
      await runOldCompletionOrder(false);
    }
  });

  it("rejected start sends no stop", async () => {
    h.invoke.mockImplementation(
      async (cmd: string, args?: Record<string, unknown>) => {
        if (cmd === "start_video") throw new Error("open failed");
        return h.defaultInvoke(cmd, args);
      },
    );

    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.unmount();
    expect(stopCalls("cam")).toHaveLength(0);
  });

  it("ended capture skips stop", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "boom" });
    await view.unmount();
    expect(stopCalls("cam")).toHaveLength(0);
  });

  it("recovery stop uses the old lease, then the new", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.rerender("Error");
    await view.rerender("Connected");

    const firstStops = stopCalls("cam");
    expect(firstStops).toHaveLength(1);
    expect(firstStops[0][1]).toEqual({
      cameraId: "cam",
      lease: leaseOf(0),
    });

    await view.unmount();
    const stops = stopCalls("cam");
    expect(stops).toHaveLength(2);
    expect(stops[1][1]).toEqual({ cameraId: "cam", lease: leaseOf(1) });
  });

  it("logs an unexpected stop rejection", async () => {
    h.invoke.mockImplementation(
      async (cmd: string, args?: Record<string, unknown>) => {
        if (cmd === "stop_video") throw new Error("missing lease");
        return h.defaultInvoke(cmd, args);
      },
    );

    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.unmount();
    await flush();

    expect(console.error).toHaveBeenCalledWith(
      expect.stringContaining("stop_video failed"),
      expect.any(Error),
    );
  });

  it("does not log a stale stop outcome", async () => {
    h.invoke.mockImplementation(
      async (cmd: string, args?: Record<string, unknown>) =>
        cmd === "stop_video" ? "stale" : h.defaultInvoke(cmd, args),
    );

    const view = await render({ cameraId: "cam", status: "Streaming" });
    await view.unmount();
    await flush();

    expect(console.error).not.toHaveBeenCalled();
  });
});

describe("CameraFeed per-lease capture mode", () => {
  const modeCalls = () =>
    h.invoke.mock.calls.filter(([cmd]) => cmd === "set_camera_capture_mode");

  it("sends no capture mode before start_video resolves, then sends it with the lease", async () => {
    const start = deferred<string>();
    h.invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) =>
      cmd === "start_video" ? start.promise : h.defaultInvoke(cmd, args),
    );

    const view = await render({ cameraId: "cam", status: "Streaming" });
    expect(modeCalls()).toHaveLength(0);

    await act(async () => {
      start.resolve("vl-42");
    });
    await flush();
    expect(modeCalls().slice(-1)[0]?.[1]).toEqual({ cameraId: "cam", mode: "Live", leaseId: "vl-42" });
    await view.unmount();
  });

  it("re-sends the capture mode with the new lease after a recovery restart", async () => {
    const view = await render({ cameraId: "cam", status: "Streaming" });
    expect(modeCalls().slice(-1)[0]?.[1]).toEqual({
      cameraId: "cam",
      mode: "Live",
      leaseId: leaseOf(0),
    });

    await emit(EVENTS.VIDEO_ERROR, { camera_id: "cam", message: "boom" });
    await view.rerender("Error");
    await view.rerender("Connected");
    expect(startCalls("cam")).toHaveLength(2);
    expect(modeCalls().slice(-1)[0]?.[1]).toEqual({
      cameraId: "cam",
      mode: "Live",
      leaseId: leaseOf(1),
    });
    await view.unmount();
  });
});

describe("CameraFeed video identity restart", () => {
  const camera = (patch: Partial<CameraSource> = {}): CameraSource => ({
    id: "cam-ident",
    source_name: "Studio",
    video: { protocol: "Ndi", source_name: "NDI-A", url: "" },
    control: {
      protocol: "ViscaUdp",
      ip_address: "10.0.0.8",
      port: 1259,
      serial_port: "",
      default_pan_tilt_speed: 10,
      default_zoom_speed: 5,
    },
    uvc: { device_index: 0, device_name: "Cam A", width: 1920, height: 1080, frame_rate: 30 },
    presets: [],
    preset_offset: [0, 0, 0],
    status: "Streaming",
    is_active: true,
    ...patch,
  });

  const setCamera = async (next: CameraSource) => {
    await act(async () => {
      useCameraStore.setState({ cameras: [next] });
    });
    await flush();
  };

  beforeEach(() => {
    resetCameraStoreModuleStateForTests();
    useCameraStore.setState({ cameras: [camera()] });
  });

  afterEach(() => {
    useCameraStore.setState({ cameras: [] });
  });

  it("stops the old lease and starts again when the NDI source changes", async () => {
    const view = await render({ cameraId: "cam-ident", status: "Streaming" });
    const first = leaseOf(0);
    expect(startCalls("cam-ident")).toHaveLength(1);

    await setCamera(camera({ video: { protocol: "Ndi", source_name: "NDI-B", url: "" } }));

    expect(stopCalls("cam-ident").map(([, args]) => args)).toEqual([{ cameraId: "cam-ident", lease: first }]);
    expect(startCalls("cam-ident")).toHaveLength(2);
    await view.unmount();
  });

  it("stops the old lease and starts again when the UVC device or protocol changes", async () => {
    useCameraStore.setState({
      cameras: [camera({ video: { protocol: "Uvc", source_name: "", url: "" } })],
    });
    const view = await render({ cameraId: "cam-ident", status: "Streaming" });
    expect(startCalls("cam-ident")).toHaveLength(1);

    await setCamera(
      camera({
        video: { protocol: "Uvc", source_name: "", url: "" },
        uvc: { device_index: 1, device_name: "Cam B", width: 1920, height: 1080, frame_rate: 30 },
      }),
    );
    expect(stopCalls("cam-ident")).toHaveLength(1);
    expect(startCalls("cam-ident")).toHaveLength(2);

    await setCamera(camera({ video: { protocol: "Ndi", source_name: "NDI-A", url: "" } }));
    expect(stopCalls("cam-ident")).toHaveLength(2);
    expect(startCalls("cam-ident")).toHaveLength(3);
    await view.unmount();
  });

  it("does not restart the stream on non-video edits", async () => {
    const view = await render({ cameraId: "cam-ident", status: "Streaming" });

    await setCamera(camera({ source_name: "Renamed" }));
    await setCamera(
      camera({
        source_name: "Renamed",
        uvc: { device_index: 0, device_name: "Cam A", width: 1280, height: 720, frame_rate: 60 },
      }),
    );
    await setCamera(camera({ video: { protocol: "ndi", source_name: "NDI-A", url: "" } }));

    expect(startCalls("cam-ident")).toHaveLength(1);
    expect(stopCalls("cam-ident")).toHaveLength(0);
    await view.unmount();
  });
});

describe("CameraFeed video identity appears after mount", () => {
  afterEach(() => {
    useCameraStore.setState({ cameras: [] });
  });

  it("does not restart when the camera first shows up in the store", async () => {
    useCameraStore.setState({ cameras: [] });
    const view = await render({ cameraId: "cam-ident", status: "Streaming" });
    expect(startCalls("cam-ident")).toHaveLength(1);

    const loaded: CameraSource = {
      id: "cam-ident",
      source_name: "Studio",
      video: { protocol: "Ndi", source_name: "NDI-A", url: "" },
      control: {
        protocol: "ViscaUdp",
        ip_address: "10.0.0.8",
        port: 1259,
        serial_port: "",
        default_pan_tilt_speed: 10,
        default_zoom_speed: 5,
      },
      uvc: { device_index: 0, device_name: "Cam A", width: 1920, height: 1080, frame_rate: 30 },
      presets: [],
      preset_offset: [0, 0, 0],
      status: "Streaming",
      is_active: true,
    };
    await act(async () => {
      useCameraStore.setState({ cameras: [loaded] });
    });
    await flush();
    expect(startCalls("cam-ident")).toHaveLength(1);
    expect(stopCalls("cam-ident")).toHaveLength(0);

    await act(async () => {
      useCameraStore.setState({
        cameras: [{ ...loaded, video: { protocol: "Ndi", source_name: "NDI-B", url: "" } }],
      });
    });
    await flush();
    expect(stopCalls("cam-ident")).toHaveLength(1);
    expect(startCalls("cam-ident")).toHaveLength(2);
    await view.unmount();
  });
});
