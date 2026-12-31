// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { VideoTestPreview } from "./video-test-preview";

const h = vi.hoisted(() => {
  type Handler = (event: { payload: unknown }) => void;
  const channels: Array<{ onmessage: (raw: unknown) => void }> = [];
  const handlers = new Map<string, Set<Handler>>();
  const invoke = vi.fn(
    async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> =>
      undefined,
  );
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
  return { Channel, channels, handlers, invoke, listen };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke, Channel: h.Channel }));
vi.mock("@tauri-apps/api/event", () => ({ listen: h.listen }));

const globals = globalThis as typeof globalThis & {
  IS_REACT_ACT_ENVIRONMENT?: boolean;
  requestAnimationFrame?: (callback: FrameRequestCallback) => number;
  cancelAnimationFrame?: (handle: number) => void;
};
globals.IS_REACT_ACT_ENVIRONMENT = true;
globals.requestAnimationFrame = () => 0;
globals.cancelAnimationFrame = () => {};

type StatusFn = (message: string | null, kind: "ok" | "err" | "info") => void;

interface PreviewProps {
  active: boolean;
  onStatus: StatusFn;
}

const originalCreateImageBitmap = globalThis.createImageBitmap;

function flush() {
  return act(async () => {});
}

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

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

function fakeBitmap() {
  return {
    width: 2,
    height: 2,
    close: vi.fn(),
  } as unknown as ImageBitmap;
}

function stubCreateImageBitmap(
  impl: (...args: Parameters<typeof createImageBitmap>) => Promise<ImageBitmap>,
) {
  globalThis.createImageBitmap = vi.fn(impl) as unknown as typeof createImageBitmap;
}

const stopCalls = () =>
  h.invoke.mock.calls.filter(([cmd]) => cmd === "stop_video_preview");

async function renderPreview(onStatus: StatusFn = vi.fn()) {
  let props: PreviewProps = { active: true, onStatus };
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);

  const paint = async () => {
    await act(async () => {
      root.render(
        createElement(VideoTestPreview, {
          deviceIndex: 0,
          width: 640,
          height: 480,
          frameRate: 30,
          active: props.active,
          onStatus: props.onStatus,
        }),
      );
    });
    await flush();
  };

  await paint();

  return {
    container,
    async rerender(active: boolean) {
      props = { ...props, active };
      await paint();
    },
    async unmount() {
      await act(async () => {
        root.unmount();
      });
      await flush();
      container.remove();
    },
  };
}

beforeEach(() => {
  vi.restoreAllMocks();
  h.channels.length = 0;
  h.handlers.clear();
  h.listen.mockClear();
  h.invoke.mockReset();
  h.invoke.mockImplementation(async () => undefined);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
    drawImage: vi.fn(),
    putImageData: vi.fn(),
  } as unknown as CanvasRenderingContext2D);
  vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  if (originalCreateImageBitmap) {
    globalThis.createImageBitmap = originalCreateImageBitmap;
  } else {
    Reflect.deleteProperty(globalThis, "createImageBitmap");
  }
});

describe("VideoTestPreview lifecycle", () => {
  it("stops a session whose start resolves after unmount", async () => {
    const start = deferred<void>();
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "start_video_preview") return start.promise;
      return undefined;
    });
    const onStatus = vi.fn();
    const view = await renderPreview(onStatus);
    await view.unmount();
    expect(stopCalls()).toHaveLength(0);

    const statusCallsAtUnmount = onStatus.mock.calls.length;
    await act(async () => {
      start.resolve();
    });
    await flush();

    expect(stopCalls().length).toBeGreaterThanOrEqual(1);
    expect(onStatus.mock.calls.length).toBe(statusCallsAtUnmount);
  });

  it("stops on a normal unmount after start resolved", async () => {
    const view = await renderPreview();
    await view.unmount();
    expect(stopCalls()).toHaveLength(1);
  });

  it("decodes one JPEG at a time and closes only the replaced bitmap", async () => {
    const d1 = deferred<ImageBitmap>();
    const d2 = deferred<ImageBitmap>();
    let calls = 0;
    stubCreateImageBitmap(() => (++calls === 1 ? d1.promise : d2.promise));
    const bitmap1 = fakeBitmap();
    const bitmap2 = fakeBitmap();

    const view = await renderPreview();
    await act(async () => {
      h.channels[0].onmessage(jpegFrame("preview"));
    });
    expect(calls).toBe(1);

    await act(async () => {
      h.channels[0].onmessage(jpegFrame("preview"));
    });
    expect(calls).toBe(1);

    await act(async () => {
      d1.resolve(bitmap1);
    });
    await flush();
    expect(bitmap1.close).not.toHaveBeenCalled();

    await act(async () => {
      h.channels[0].onmessage(jpegFrame("preview"));
    });
    expect(calls).toBe(2);

    await act(async () => {
      d2.resolve(bitmap2);
    });
    await flush();
    expect(bitmap1.close).toHaveBeenCalledTimes(1);

    await view.unmount();
  });

  it("closes a bitmap that resolves after unmount", async () => {
    const pending = deferred<ImageBitmap>();
    stubCreateImageBitmap(() => pending.promise);
    const bitmap = fakeBitmap();

    const view = await renderPreview();
    await act(async () => {
      h.channels[0].onmessage(jpegFrame("preview"));
    });
    await view.unmount();
    await act(async () => {
      pending.resolve(bitmap);
    });
    await flush();

    expect(bitmap.close).toHaveBeenCalledTimes(1);
  });

  it("does not let a late start resolution stop a newer run", async () => {
    const first = deferred<void>();
    let starts = 0;
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "start_video_preview") {
        starts += 1;
        return starts === 1 ? first.promise : undefined;
      }
      return undefined;
    });

    const view = await renderPreview();
    await view.rerender(false);
    await view.rerender(true);
    // Serialized: B waits for A's start+stop to settle.
    expect(starts).toBe(1);
    const stopsBefore = stopCalls().length;

    await act(async () => {
      first.resolve();
    });
    await flush();

    expect(starts).toBe(2);
    expect(stopCalls().length).toBeGreaterThanOrEqual(stopsBefore + 1);
    const stopAfterRestart = stopCalls().length;

    await view.unmount();
    expect(stopCalls().length).toBe(stopAfterRestart + 1);
  });

  it("serializes a restart while start A is pending", async () => {
    const first = deferred<void>();
    let starts = 0;
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "start_video_preview") {
        starts += 1;
        return starts === 1 ? first.promise : undefined;
      }
      return undefined;
    });

    const stopA = deferred<void>();
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "start_video_preview") {
        starts += 1;
        return starts === 1 ? first.promise : undefined;
      }
      if (cmd === "stop_video_preview") return stopA.promise;
      return undefined;
    });

    const view = await renderPreview();
    await view.rerender(false);
    await view.rerender(true);

    expect(starts).toBe(1);

    await act(async () => {
      first.resolve();
    });
    await flush();

    // A's stop is still pending: B must not start yet.
    expect(stopCalls()).toHaveLength(1);
    expect(starts).toBe(1);

    await act(async () => {
      stopA.resolve();
    });
    await flush();
    expect(starts).toBe(2);
    const cmds = h.invoke.mock.calls.map(([cmd]) => cmd);
    expect(cmds.indexOf("stop_video_preview")).toBeLessThan(
      cmds.lastIndexOf("start_video_preview"),
    );

    await view.unmount();
    expect(stopCalls().length).toBeGreaterThanOrEqual(2);
  });

  it("does not start B when B unmounts while waiting for A", async () => {
    const first = deferred<void>();
    let starts = 0;
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "start_video_preview") {
        starts += 1;
        return starts === 1 ? first.promise : undefined;
      }
      return undefined;
    });

    const view = await renderPreview();
    await view.rerender(false);
    await view.rerender(true);
    await view.rerender(false); // cancel B while it waits for A
    expect(starts).toBe(1);

    await act(async () => {
      first.resolve();
    });
    await flush();

    expect(starts).toBe(1);
    expect(stopCalls().length).toBeGreaterThanOrEqual(1);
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
      putImageData: vi.fn(),
    } as unknown as CanvasRenderingContext2D);
    stubCreateImageBitmap(async () => fakeBitmap());
    const tick = () => {
      const queued = cbs.splice(0);
      for (const cb of queued) cb(0);
    };
    try {
      const view = await renderPreview();
      await act(async () => {
        h.channels[0].onmessage(jpegFrame("preview"));
      });
      await flush();
      for (let i = 0; i < 5; i += 1) tick();
      expect(drawImage).toHaveBeenCalledTimes(1);

      await act(async () => {
        h.channels[0].onmessage(jpegFrame("preview"));
      });
      await flush();
      for (let i = 0; i < 5; i += 1) tick();
      expect(drawImage).toHaveBeenCalledTimes(2);
      await view.unmount();
    } finally {
      globals.requestAnimationFrame = prevRaf;
      globals.cancelAnimationFrame = prevCancel;
    }
  });

  it("holds frames while hidden and decodes only the newest on visible", async () => {
    let hiddenFlag = true;
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => hiddenFlag,
    });
    const createBitmap = vi.fn(async () => fakeBitmap());
    stubCreateImageBitmap(createBitmap);
    try {
      const view = await renderPreview();
      for (let i = 0; i < 3; i += 1) {
        await act(async () => {
          h.channels[0].onmessage(jpegFrame("preview"));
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
    }
  });

  it("drops a held hidden frame when a newer visible frame decodes before visibilitychange", async () => {
    let hiddenFlag = true;
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => hiddenFlag,
    });
    const tags: number[] = [];
    const tagged = (tag: number) => {
      const frame = jpegFrame("preview");
      frame[frame.length - 1] = tag;
      return frame;
    };
    stubCreateImageBitmap(async (input: ImageBitmapSource) => {
      if (!(input instanceof Blob)) throw new Error("expected a Blob");
      const bytes = new Uint8Array(await input.arrayBuffer());
      tags.push(bytes[bytes.length - 1]);
      return fakeBitmap();
    });
    try {
      const view = await renderPreview();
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
    }
  });
});
