import { describe, expect, it } from "vitest";
import { evaluateBezier, isMonotonic, sampleBezierCurve } from "./bezier-math";
import type { BezierParams } from "./constants";

const defaultBezier: BezierParams = { x1: 0, y1: 0, x2: 1, y2: 1 };

describe("evaluateBezier", () => {
  it("returns zero at zero", () => {
    expect(evaluateBezier(0, defaultBezier)).toBeCloseTo(0, 4);
  });

  it("returns one at one", () => {
    expect(evaluateBezier(1, defaultBezier)).toBeCloseTo(1, 4);
  });

  it("clamps inputs below zero and above one", () => {
    expect(evaluateBezier(-1, defaultBezier)).toBeCloseTo(0, 4);
    expect(evaluateBezier(-0.1, defaultBezier)).toBeCloseTo(0, 4);
    expect(evaluateBezier(1.5, defaultBezier)).toBeCloseTo(1, 4);
  });

  it("is the identity curve for default params", () => {
    for (const t of [0, 0.5, 1]) {
      expect(evaluateBezier(t, defaultBezier)).toBeCloseTo(t, 4);
    }
  });

  it("evaluates a custom curve at 0.5", () => {
    const custom: BezierParams = { x1: 0.25, y1: 0.1, x2: 0.75, y2: 0.9 };
    const result = evaluateBezier(0.5, custom);
    expect(result).toBeGreaterThan(0);
    expect(result).toBeLessThan(1);
    expect(result).toBeCloseTo(0.5, 4);
  });

  it("falls back to linear output for non-monotonic params", () => {
    const rustFallbackCase: BezierParams = { x1: 0.5, y1: 0.5, x2: 0.5, y2: 0.5 };
    expect(evaluateBezier(0.5, rustFallbackCase)).toBeCloseTo(0.5, 4);

    const nonMonotonic: BezierParams = { x1: -0.1, y1: 0, x2: 1, y2: 1 };
    expect(isMonotonic(nonMonotonic)).toBe(false);
    expect(evaluateBezier(0.25, nonMonotonic)).toBeCloseTo(0.25, 4);
    expect(evaluateBezier(0.5, nonMonotonic)).toBeCloseTo(0.5, 4);

    const secondNonMonotonic: BezierParams = { x1: 0, y1: 0, x2: 1.5, y2: 1 };
    expect(isMonotonic(secondNonMonotonic)).toBe(false);
    expect(evaluateBezier(0.5, secondNonMonotonic)).toBeCloseTo(0.5, 4);
  });
});

describe("isMonotonic", () => {
  it("accepts default params", () => {
    expect(isMonotonic(defaultBezier)).toBe(true);
  });

  it("rejects x1 or x2 outside [0, 1]", () => {
    expect(isMonotonic({ x1: -0.1, y1: 0, x2: 1, y2: 1 })).toBe(false);
    expect(isMonotonic({ x1: 0, y1: 0, x2: 1.5, y2: 1 })).toBe(false);
  });
});

describe("sampleBezierCurve", () => {
  it("starts at t=0/output=0 and ends at t=1/output=1", () => {
    const points = sampleBezierCurve(defaultBezier, 4);
    expect(points).toHaveLength(5);
    expect(points[0]).toEqual({ t: 0, output: 0 });
    expect(points[points.length - 1]).toEqual({ t: 1, output: 1 });
  });

  it("uses 50 samples by default", () => {
    expect(sampleBezierCurve(defaultBezier)).toHaveLength(51);
  });
});
