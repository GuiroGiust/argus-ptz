import { describe, expect, it } from "vitest";
import {
  normalizeBipolar,
  rangeMid,
  snapEpsilon,
  snapIdleRaw,
} from "./axis-rest";

describe("rangeMid", () => {
  it("biases 0..255 mid to 128", () => {
    expect(rangeMid(0, 255)).toBe(128);
  });
});

describe("snapEpsilon", () => {
  it("uses ~2 for 8-bit", () => {
    expect(snapEpsilon(8, 0, 255)).toBe(2);
  });
});

describe("snapIdleRaw", () => {
  it("snaps near mid toward 128", () => {
    expect(snapIdleRaw(0x7f, 0, 255, 8)).toBe(128);
  });

  it("leaves values far from lo/mid/hi", () => {
    expect(snapIdleRaw(40, 0, 255, 8)).toBe(40);
  });
});

describe("normalizeBipolar", () => {
  it("maps mid to ~0 and ends to ±1", () => {
    expect(normalizeBipolar(128, 0, 255, 8)).toBeCloseTo(0, 2);
    expect(normalizeBipolar(0, 0, 255, 8)).toBeCloseTo(-1, 2);
    expect(normalizeBipolar(255, 0, 255, 8)).toBeCloseTo(1, 2);
  });
});
