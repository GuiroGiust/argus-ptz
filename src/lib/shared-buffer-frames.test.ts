import { describe, expect, it, vi } from "vitest";
import { consumeSharedBuffer, readSharedBufferMeta } from "./shared-buffer-frames";
import { parseBinaryFrame } from "./frame-packet";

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

  it("releases immediately when the handler drops the frame (decode in flight)", async () => {
    const buffer = new ArrayBuffer(4);
    const release = vi.fn();
    let busy = true;
    await consumeSharedBuffer({
      meta: { cam: "c", seq: 2 },
      buffer,
      handler: () => {
        if (busy) return;
        busy = true;
      },
      release,
    });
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

describe("AFPk parse from a SharedBuffer ArrayBuffer", () => {
  it("drops non-JPEG AFPk formats and releases once", async () => {
    for (const format of [0, 255]) {
      const id = new TextEncoder().encode("cam-1");
      const header = 28;
      const buf = new ArrayBuffer(header + id.length + 2);
      const bytes = new Uint8Array(buf);
      const view = new DataView(buf);
      bytes.set([0x41, 0x46, 0x50, 0x6b], 0);
      bytes[4] = 1;
      bytes[5] = format;
      view.setUint16(8, 1, true);
      view.setUint16(10, 1, true);
      view.setUint32(24, id.length, true);
      bytes.set(id, header);

      expect(parseBinaryFrame(new Uint8Array(buf))).toBeNull();

      const release = vi.fn();
      await consumeSharedBuffer({
        meta: { cam: "cam-1", seq: 1 },
        buffer: buf,
        handler: (raw) => {
          expect(parseBinaryFrame(raw)).toBeNull();
        },
        release,
      });
      expect(release).toHaveBeenCalledTimes(1);
      expect(release).toHaveBeenCalledWith(buf);
    }
  });

  it("round-trips a packed AFPk jpeg through parseBinaryFrame", () => {
    const cameraId = "cam-1";
    const payload = [0xff, 0xd8, 0x11, 0x22];
    const id = new TextEncoder().encode(cameraId);
    const header = 28;
    const buf = new ArrayBuffer(header + id.length + payload.length);
    const bytes = new Uint8Array(buf);
    const view = new DataView(buf);
    bytes.set([0x41, 0x46, 0x50, 0x6b], 0);
    bytes[4] = 1;
    bytes[5] = 1;
    view.setUint16(8, 640, true);
    view.setUint16(10, 360, true);
    view.setBigUint64(16, 99n, true);
    view.setUint32(24, id.length, true);
    bytes.set(id, header);
    bytes.set(payload, header + id.length);

    const packet = parseBinaryFrame(buf);
    expect(packet).toMatchObject({
      camera_id: cameraId,
      width: 640,
      height: 360,
      timestamp_ms: 99,
    });
    expect([...(packet?.data ?? [])]).toEqual(payload);
  });
});
