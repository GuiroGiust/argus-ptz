import { describe, expect, it } from "vitest";
import {
  effectiveSpeedMultiplier,
  effectiveSpeedMultiplierForAxis,
  speedAxisPressAmount,
} from "./speed-multiplier";

describe("speedAxisPressAmount", () => {
  it("maps trigger-style rest=-1 from idle to full", () => {
    expect(speedAxisPressAmount(-1, -1)).toBeCloseTo(0);
    expect(speedAxisPressAmount(1, -1)).toBeCloseTo(1);
    expect(speedAxisPressAmount(0, -1)).toBeCloseTo(0.5);
  });

  it("maps stick-style rest=0 by absolute deflection", () => {
    expect(speedAxisPressAmount(0, 0)).toBeCloseTo(0);
    expect(speedAxisPressAmount(1, 0)).toBeCloseTo(1);
    expect(speedAxisPressAmount(-0.5, 0)).toBeCloseTo(0.5);
  });
});

describe("effectiveSpeedMultiplier", () => {
  it("uses default mult inside dead zone", () => {
    expect(effectiveSpeedMultiplier(-1, 0.1, 0.4, -1)).toBeCloseTo(0.4);
  });

  it("replaces default with press above dead zone", () => {
    // raw 1 with rest -1 → press 1
    expect(effectiveSpeedMultiplier(1, 0.05, 0.4, -1)).toBeCloseTo(1);
  });
});

describe("effectiveSpeedMultiplierForAxis", () => {
  it("returns default mult when no axis mapped", () => {
    expect(effectiveSpeedMultiplierForAxis(0.9, 0.05, "", null, 0.35)).toBeCloseTo(0.35);
  });
});
