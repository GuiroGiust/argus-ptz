import { describe, expect, it } from "vitest";
import {
  clampAxis,
  clampSpeedMult,
  clampStickVector,
  zoomFromNormalizedTrackY,
} from "./joystick-math";

describe("clampStickVector", () => {
  it("passes through unit disk interior", () => {
    expect(clampStickVector(0.5, -0.25)).toEqual({ pan: 0.5, tilt: -0.25 });
  });

  it("clamps outside disk to length 1", () => {
    const v = clampStickVector(2, 0);
    expect(v.pan).toBe(1);
    expect(v.tilt).toBe(0);
    const d = clampStickVector(3, 4);
    expect(Math.hypot(d.pan, d.tilt)).toBeCloseTo(1, 5);
  });

  it("rounds to 3 decimals", () => {
    const v = clampStickVector(1 / 3, 0);
    expect(v.pan).toBe(0.333);
  });
});

describe("clampAxis", () => {
  it("clamps to [-1, 1]", () => {
    expect(clampAxis(-2)).toBe(-1);
    expect(clampAxis(2)).toBe(1);
    expect(clampAxis(0.25)).toBe(0.25);
  });
});

describe("zoomFromNormalizedTrackY", () => {
  it("maps track-up (negative from mid) to +zoom", () => {
    expect(zoomFromNormalizedTrackY(-1)).toBe(1);
    expect(zoomFromNormalizedTrackY(1)).toBe(-1);
    expect(zoomFromNormalizedTrackY(0)).toBeCloseTo(0);
  });
});

describe("clampSpeedMult", () => {
  it("clamps to [0.05, 1]", () => {
    expect(clampSpeedMult(0)).toBe(0.05);
    expect(clampSpeedMult(2)).toBe(1);
    expect(clampSpeedMult(0.4)).toBe(0.4);
  });
});
