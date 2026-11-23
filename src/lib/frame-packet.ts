export enum PixelFormat {
  Rgba8 = 0,
  Jpeg = 1,
}

/** Internal frame used for rendering. */
export interface FramePacket {
  camera_id: string;
  width: number;
  height: number;
  format: PixelFormat;
  timestamp_ms: number;
  data: Uint8Array;
}

/** Packed binary header size through id_len (see Rust `FRAME_HEADER_FIXED`). */
export const FRAME_HEADER_FIXED = 28;
export const FRAME_MAGIC = "AFPk";

function toUint8Array(data: unknown): Uint8Array | null {
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) {
    const v = data as ArrayBufferView;
    return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
  }
  if (Array.isArray(data)) return new Uint8Array(data);
  return null;
}

/**
 * Parse Option-B packed binary frame from Tauri Channel&lt;Vec&lt;u8&gt;&gt;.
 * Returns null if magic/version invalid.
 */
export function parseBinaryFrame(raw: unknown): FramePacket | null {
  const buf = toUint8Array(raw);
  if (!buf || buf.length < FRAME_HEADER_FIXED) return null;

  if (
    buf[0] !== 0x41 ||
    buf[1] !== 0x46 ||
    buf[2] !== 0x50 ||
    buf[3] !== 0x6b
  ) {
    // Not AFPk — maybe legacy JSON object slipped through
    return null;
  }
  if (buf[4] !== 1) return null; // version

  const format = buf[5] === 1 ? PixelFormat.Jpeg : PixelFormat.Rgba8;
  const width = buf[8] | (buf[9] << 8);
  const height = buf[10] | (buf[11] << 8);
  // stride at 12..16 unused for JPEG
  const ts =
    buf[16] |
    (buf[17] << 8) |
    (buf[18] << 16) |
    (buf[19] << 24) |
    // full u64: use DataView for high bits
    0;
  const view = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  const timestamp_ms = Number(view.getBigUint64(16, true));
  const idLen = view.getUint32(24, true);
  if (FRAME_HEADER_FIXED + idLen > buf.length) return null;
  const idBytes = buf.subarray(FRAME_HEADER_FIXED, FRAME_HEADER_FIXED + idLen);
  let camera_id = "";
  try {
    camera_id = new TextDecoder().decode(idBytes);
  } catch {
    camera_id = "";
  }
  const data = buf.subarray(FRAME_HEADER_FIXED + idLen);

  return {
    camera_id,
    width,
    height,
    format,
    timestamp_ms: timestamp_ms || ts,
    data,
  };
}

export interface WebcamDeviceInfo {
  index: number;
  name: string;
}

export interface ResolutionInfo {
  width: number;
  height: number;
  fps: number;
}
