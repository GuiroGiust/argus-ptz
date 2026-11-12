import { describe, expect, it } from "vitest";
import type { VendorProfile } from "./constants";
import { contractTiltFromAxis, isStickYAxis, vendorAxisInverted } from "./tilt-contract";

function profileWithAxes(axes: VendorProfile["axes"]): VendorProfile {
  return { name: "t", report_id: 1, axes };
}

describe("isStickYAxis", () => {
  it("recognizes stick Y axes case-insensitively and with spaces", () => {
    expect(isStickYAxis("LEFT_Y")).toBe(true);
    expect(isStickYAxis("left_y")).toBe(true);
    expect(isStickYAxis("left y")).toBe(true);
    expect(isStickYAxis(" Right_Y ")).toBe(true);
  });

  it("rejects non stick Y axes", () => {
    expect(isStickYAxis("LEFT_X")).toBe(false);
    expect(isStickYAxis("")).toBe(false);
    expect(isStickYAxis("TILT")).toBe(false);
  });
});

describe("contractTiltFromAxis", () => {
  it("maps HID stick up (-1) to contract up (+1)", () => {
    expect(contractTiltFromAxis("LEFT_Y", -1, false)).toBe(1);
    expect(contractTiltFromAxis("LEFT_Y", 1, false)).toBe(-1);
  });

  it("is idempotent with the vendor invert", () => {
    expect(contractTiltFromAxis("LEFT_Y", -1, false)).toBe(
      contractTiltFromAxis("LEFT_Y", 1, true),
    );
    expect(contractTiltFromAxis("LEFT_Y", -1, false)).toBe(1);
    expect(contractTiltFromAxis("right y", -1, false)).toBe(
      contractTiltFromAxis("right y", 1, true),
    );
    expect(contractTiltFromAxis("right y", -1, false)).toBe(1);
  });

  it("passes non stick axes through unchanged", () => {
    expect(contractTiltFromAxis("Z_AXIS", 0.4, false)).toBe(0.4);
    expect(contractTiltFromAxis("Z_AXIS", 0.4, true)).toBe(0.4);
  });

  it("does not return negative zero", () => {
    const result = contractTiltFromAxis("LEFT_Y", 0, false);
    expect(result).toBe(0);
    expect(Object.is(result, -0)).toBe(false);
  });
});

describe("vendorAxisInverted", () => {
  it("returns false for a null profile", () => {
    expect(vendorAxisInverted(null, "LEFT_Y")).toBe(false);
  });

  it("matches inverted axes case-insensitively and with spaces", () => {
    const vp = profileWithAxes({
      left_y: {
        offset: 0,
        logical_min: 0,
        logical_max: 255,
        mapping_type: "axis",
        inverted: true,
      },
    });
    expect(vendorAxisInverted(vp, "LEFT_Y")).toBe(true);
    expect(vendorAxisInverted(vp, "left y")).toBe(true);
  });

  it("returns false when the axis is not inverted", () => {
    const vp = profileWithAxes({
      left_y: {
        offset: 0,
        logical_min: 0,
        logical_max: 255,
        mapping_type: "axis",
        inverted: false,
      },
    });
    expect(vendorAxisInverted(vp, "LEFT_Y")).toBe(false);
  });

  it("ignores dpad entries", () => {
    const vp = profileWithAxes({
      left_y: {
        offset: 0,
        logical_min: 0,
        logical_max: 255,
        mapping_type: "dpad",
        inverted: true,
      },
    });
    expect(vendorAxisInverted(vp, "LEFT_Y")).toBe(false);
  });

  it("returns false for a missing axis", () => {
    const vp = profileWithAxes({});
    expect(vendorAxisInverted(vp, "LEFT_Y")).toBe(false);
  });
});
