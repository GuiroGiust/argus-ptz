/**
 * JPEG bytes to pass to `new Blob([bytes], { type: "image/jpeg" })`.
 *
 * Returns `jpeg` unchanged when those bytes are already usable:
 * - `raw` is a `Uint8Array` (or another array-buffer view)
 * - `raw` is an `ArrayBuffer` (Tauri raw channel body)
 * - `raw` is a `number[]` — `parseBinaryFrame` already copied it into `jpeg`
 *
 * `Blob` copies the view synchronously, so a second `Uint8Array` only adds
 * allocator traffic. Unknown payloads still get an owned copy.
 */
export function jpegBytesForDecode(raw: unknown, jpeg: Uint8Array): Uint8Array {
  if (raw instanceof Uint8Array) return jpeg;
  if (raw instanceof ArrayBuffer || ArrayBuffer.isView(raw) || Array.isArray(raw)) {
    return jpeg;
  }
  const copy = new Uint8Array(jpeg.byteLength);
  copy.set(jpeg);
  return copy;
}
