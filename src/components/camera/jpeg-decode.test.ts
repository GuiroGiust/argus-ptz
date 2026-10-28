import { describe, expect, it } from "vitest";
import { jpegBytesForDecode } from "./jpeg-decode";

describe("jpegBytesForDecode", () => {
  const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xd9]);

  it("does not copy when raw is a Uint8Array", () => {
    const raw = new Uint8Array(32);
    raw.set(jpeg, 4);
    const view = raw.subarray(4, 8);
    expect(jpegBytesForDecode(raw, view)).toBe(view);
  });

  it("does not copy when raw is an ArrayBuffer or number[]", () => {
    expect(jpegBytesForDecode(new ArrayBuffer(8), jpeg)).toBe(jpeg);
    expect(jpegBytesForDecode([1, 2, 3], jpeg)).toBe(jpeg);
  });

  it("copies when the payload is not a byte source", () => {
    const out = jpegBytesForDecode({ nope: true }, jpeg);
    expect(out).not.toBe(jpeg);
    expect(Array.from(out)).toEqual([0xff, 0xd8, 0xff, 0xd9]);
  });

  it("sizes a Blob to the jpeg view, not the backing buffer", () => {
    const raw = new Uint8Array(16);
    raw.set(jpeg, 6);
    const view = raw.subarray(6, 10);
    const bytes = jpegBytesForDecode(raw, view);
    const blob = new Blob([bytes], { type: "image/jpeg" });
    expect(blob.size).toBe(jpeg.byteLength);
    expect(blob.type).toBe("image/jpeg");
  });
});
