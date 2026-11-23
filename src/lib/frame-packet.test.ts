import { describe, expect, it } from "vitest";
import {
  FRAME_HEADER_FIXED,
  PixelFormat,
  parseBinaryFrame,
} from "./frame-packet";

/** 2^40+5 — low 32 bits are 5, so a u32 read cannot see the high half. */
const TIMESTAMP_MS = 2 ** 40 + 5;
const CAMERA_ID = "cam-1";
const PAYLOAD = [0xff, 0xd8, 0x11, 0x22];

/**
 * Build a buffer the way `FramePacket::to_binary_wire` does
 * (`src-tauri/src/video/frame.rs` header layout).
 */
function packWire(opts: {
  format: number;
  width: number;
  height: number;
  timestampMs: bigint;
  cameraId: string;
  payload: readonly number[];
  version?: number;
  magic?: readonly number[];
}): Uint8Array {
  const id = new TextEncoder().encode(opts.cameraId);
  const payload = Uint8Array.from(opts.payload);
  const buf = new Uint8Array(FRAME_HEADER_FIXED + id.length + payload.length);
  const view = new DataView(buf.buffer);
  buf.set(opts.magic ?? [0x41, 0x46, 0x50, 0x6b], 0);
  buf[4] = opts.version ?? 1;
  buf[5] = opts.format;
  view.setUint16(6, 0, true);
  view.setUint16(8, opts.width, true);
  view.setUint16(10, opts.height, true);
  const stride = opts.format === 0 ? (opts.width * 4) >>> 0 : 0;
  view.setUint32(12, stride, true);
  view.setBigUint64(16, opts.timestampMs, true);
  view.setUint32(24, id.length, true);
  buf.set(id, FRAME_HEADER_FIXED);
  buf.set(payload, FRAME_HEADER_FIXED + id.length);
  return buf;
}

function goldenJpeg(): Uint8Array {
  return packWire({
    format: 1,
    width: 1920,
    height: 1080,
    timestampMs: BigInt(TIMESTAMP_MS),
    cameraId: CAMERA_ID,
    payload: PAYLOAD,
  });
}

const GOLDEN_FIELDS = {
  camera_id: CAMERA_ID,
  width: 1920,
  height: 1080,
  format: PixelFormat.Jpeg,
  timestamp_ms: TIMESTAMP_MS,
};

describe("parseBinaryFrame", () => {
  it("decodes the golden AFPk v1 jpeg frame and returns data as a subarray", () => {
    const buf = goldenJpeg();
    const packet = parseBinaryFrame(buf);

    expect(packet).toMatchObject(GOLDEN_FIELDS);
    expect([...(packet?.data ?? [])]).toEqual(PAYLOAD);

    const payloadStart =
      FRAME_HEADER_FIXED + new TextEncoder().encode(CAMERA_ID).length;
    const data = packet!.data;
    expect(data.buffer).toBe(buf.buffer);
    expect(data.byteOffset).toBe(payloadStart);
    expect(data.byteLength).toBe(PAYLOAD.length);
    buf[payloadStart] ^= 0xff;
    expect(data[0]).toBe(buf[payloadStart]);
  });

  it("maps format 0 to Rgba8", () => {
    const buf = packWire({
      format: 0,
      width: 320,
      height: 240,
      timestampMs: 0n,
      cameraId: CAMERA_ID,
      payload: [1, 2, 3, 4],
    });
    const packet = parseBinaryFrame(buf);

    expect(packet).toMatchObject({
      camera_id: CAMERA_ID,
      width: 320,
      height: 240,
      format: PixelFormat.Rgba8,
      timestamp_ms: 0,
    });
    expect([...(packet?.data ?? [])]).toEqual([1, 2, 3, 4]);
  });

  it("accepts ArrayBuffer, number[], and DataView", () => {
    const buf = goldenJpeg();
    const padded = new Uint8Array(4 + buf.length);
    padded.set(buf, 4);
    const view = new DataView(padded.buffer, 4, buf.length);

    const fromBuffer = parseBinaryFrame(buf.buffer);
    const fromArray = parseBinaryFrame(Array.from(buf));
    const fromView = parseBinaryFrame(view);

    for (const packet of [fromBuffer, fromArray, fromView]) {
      expect(packet).toMatchObject(GOLDEN_FIELDS);
      expect([...(packet?.data ?? [])]).toEqual(PAYLOAD);
    }
    expect(fromBuffer!.data.buffer).toBe(buf.buffer);
    expect(fromView!.data.buffer).toBe(padded.buffer);
    expect(fromView!.data.byteOffset).toBe(
      4 + FRAME_HEADER_FIXED + CAMERA_ID.length,
    );
  });

  it("returns null when the buffer is shorter than the fixed header", () => {
    const buf = goldenJpeg();
    expect(parseBinaryFrame(buf.subarray(0, FRAME_HEADER_FIXED - 1))).toBeNull();
    expect(parseBinaryFrame(new Uint8Array(0))).toBeNull();
  });

  it("returns null for a bad magic", () => {
    const buf = goldenJpeg();
    buf[0] = 0x00;
    expect(parseBinaryFrame(buf)).toBeNull();
  });

  it("returns null for version 2", () => {
    const buf = goldenJpeg();
    buf[4] = 2;
    expect(parseBinaryFrame(buf)).toBeNull();
  });

  it("returns null when id_len runs past the end", () => {
    const buf = goldenJpeg();
    const view = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
    view.setUint32(24, buf.length - FRAME_HEADER_FIXED + 1, true);
    expect(parseBinaryFrame(buf)).toBeNull();
  });

  it("returns null for an unknown input type", () => {
    expect(parseBinaryFrame({ camera_id: CAMERA_ID })).toBeNull();
    expect(parseBinaryFrame("AFPk")).toBeNull();
    expect(parseBinaryFrame(1)).toBeNull();
    expect(parseBinaryFrame(null)).toBeNull();
    expect(parseBinaryFrame(undefined)).toBeNull();
  });
});
