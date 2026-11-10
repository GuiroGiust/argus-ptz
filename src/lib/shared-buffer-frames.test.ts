import { describe, expect, it, vi } from "vitest";
import { consumeSharedBuffer, readSharedBufferMeta } from "./shared-buffer-frames";

describe("readSharedBufferMeta", () => {
  it("reads cam and seq from an object or a JSON string", () => {
    expect(readSharedBufferMeta({ cam: "cam-1", seq: 7 })).toEqual({
      cam: "cam-1",
      seq: 7,
    });
    expect(readSharedBufferMeta('{"cam":"preview","seq":3}')).toEqual({
      cam: "preview",
      seq: 3,
    });
  });

  it("rejects payloads that cannot be routed", () => {
    expect(readSharedBufferMeta(null)).toBeNull();
    expect(readSharedBufferMeta({})).toBeNull();
    expect(readSharedBufferMeta({ seq: 1 })).toBeNull();
    expect(readSharedBufferMeta("{")).toBeNull();
    expect(readSharedBufferMeta({ cam: "c" })).toEqual({ cam: "c", seq: 0 });
  });
});

describe("consumeSharedBuffer", () => {
  it("releases only after the decode promise settles", async () => {
    const order: string[] = [];
    let releaseGate: () => void = () => {};
    const decodeDone = new Promise<void>((resolve) => {
      releaseGate = resolve;
    });
    const buffer = new ArrayBuffer(8);
    const release = vi.fn(() => {
      order.push("release");
    });

    const pending = consumeSharedBuffer({
      meta: { cam: "c", seq: 1 },
      buffer,
      handler: async () => {
        order.push("decode");
        await decodeDone;
        order.push("settled");
      },
      release,
    });

    await Promise.resolve();
    expect(order).toEqual(["decode"]);
    expect(release).not.toHaveBeenCalled();

    releaseGate();
    await pending;
    expect(order).toEqual(["decode", "settled", "release"]);
    expect(release).toHaveBeenCalledTimes(1);
    expect(release).toHaveBeenCalledWith(buffer);
  });

  it("releases when there is no handler", async () => {
    const buffer = new ArrayBuffer(4);
    const release = vi.fn();
    await consumeSharedBuffer({
      meta: null,
      buffer,
      handler: () => {
        throw new Error("should not run");
      },
      release,
    });
    expect(release).toHaveBeenCalledTimes(1);
    expect(release).toHaveBeenCalledWith(buffer);
  });

  it("releases when the handler throws", async () => {
    const buffer = new ArrayBuffer(2);
    const release = vi.fn();
    await consumeSharedBuffer({
      meta: { cam: "c", seq: 0 },
      buffer,
      handler: () => {
        throw new Error("decode");
      },
      release,
    });
    expect(release).toHaveBeenCalledTimes(1);
  });
});
