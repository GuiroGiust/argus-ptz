function channelBytesAreUsable(raw: unknown): boolean {
  return (
    raw instanceof Uint8Array ||
    raw instanceof ArrayBuffer ||
    ArrayBuffer.isView(raw) ||
    Array.isArray(raw)
  );
}

/**
 * JPEG bytes to pass to `new Blob([bytes], { type: "image/jpeg" })`.
 *
 * Returns `jpeg` unchanged when those bytes are already usable:
 * - `raw` is a `Uint8Array` (or another array-buffer view)
 * - `raw` is an `ArrayBuffer` (Tauri raw channel body)
 * - `raw` is a `number[]` — `parseBinaryFrame` already copied it into `jpeg`
 *
 * `Blob` copies the view synchronously, so a second `Uint8Array` only adds
 * allocator traffic. Unknown payloads, and any SharedArrayBuffer view, still
 * get an owned copy (`Blob` cannot take a shared buffer).
 */
export function jpegBytesForDecode(
  raw: unknown,
  jpeg: Uint8Array,
): Uint8Array<ArrayBuffer> {
  if (channelBytesAreUsable(raw) && jpeg.buffer instanceof ArrayBuffer) {
    return jpeg as Uint8Array<ArrayBuffer>;
  }
  const copy = new Uint8Array(jpeg.byteLength);
  copy.set(jpeg);
  return copy;
}
