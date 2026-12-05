import { describe, expect, it } from "vitest";
import {
  controlNamesEqual,
  formatPressedButtons,
  normalizeButtonMapping,
  normalizeControlName,
  resolveButtonCommand,
  type ButtonMappingLike,
} from "./control-names";

function mapping(
  action: string,
  primary_button: string,
  secondary_button: string | null,
): ButtonMappingLike {
  return { action, primary_button, secondary_button };
}

describe("normalizeControlName", () => {
  it("trims, uppercases, and turns spaces into underscores", () => {
    expect(normalizeControlName("  l1  ")).toBe("L1");
    expect(normalizeControlName("dpad up")).toBe("DPAD_UP");
    expect(normalizeControlName("dpad  up left")).toBe("DPAD_UP_LEFT");
  });
});

describe("controlNamesEqual", () => {
  it("treats two empty names as equal and a name against empty as not", () => {
    expect(controlNamesEqual("", "")).toBe(true);
    expect(controlNamesEqual("x", "")).toBe(false);
  });

  it("compares normalized names", () => {
    expect(controlNamesEqual("l1", " L1 ")).toBe(true);
    expect(controlNamesEqual("x", "y")).toBe(false);
  });
});

describe("formatPressedButtons", () => {
  it("sorts names and drops blanks", () => {
    expect(formatPressedButtons(["x", "l1"])).toBe("L1+X");
    expect(formatPressedButtons(["X", "", "  ", "l1"])).toBe("L1+X");
    expect(formatPressedButtons([])).toBe("");
  });
});

describe("resolveButtonCommand", () => {
  const solo = mapping("Select Camera 1", "l1", null);
  const blankSecondary = mapping("Focus Near", " L1 ", "  ");
  const l1x = mapping("Preset Load 1", "L1", "X");
  const otherCombo = mapping("Preset Load 2", "R1", "X");
  const comboDef = mapping("Combination Button 1", "L1", null);
  const comboDefChord = mapping("Combination Button 1", "L1", "X");

  it("returns null for an empty set or more than two buttons", () => {
    const mappings = [solo, l1x];
    expect(resolveButtonCommand([], mappings)).toBeNull();
    expect(resolveButtonCommand(["", "  "], mappings)).toBeNull();
    expect(resolveButtonCommand(["L1", "X", "R1"], [solo, l1x])).toBeNull();
  });

  it("matches a solo row with a null or blank secondary and skips a row that has one", () => {
    expect(resolveButtonCommand(["l1"], [l1x, solo])).toEqual({
      action: "Select Camera 1",
      chord: "L1",
    });
    expect(resolveButtonCommand(["l1"], [l1x, blankSecondary])).toEqual({
      action: "Focus Near",
      chord: "L1",
    });
    expect(resolveButtonCommand(["l1"], [l1x])).toBeNull();
  });

  it("matches a combo in either press order and returns the chord in mapping order", () => {
    const mappings = [comboDef, otherCombo, l1x];
    const hit = { action: "Preset Load 1", chord: "L1+X" };
    expect(resolveButtonCommand(["X", "L1"], mappings)).toEqual(hit);
    expect(resolveButtonCommand(["L1", "X"], mappings)).toEqual(hit);

    expect(resolveButtonCommand(["L1", "X"], [mapping("Exposure Up", "x", "l1")])).toEqual({
      action: "Exposure Up",
      chord: "X+L1",
    });
  });

  it("never fires Combination Button rows", () => {
    expect(resolveButtonCommand(["L1"], [comboDef])).toBeNull();
    expect(resolveButtonCommand(["L1"], [comboDef, solo])).toEqual({
      action: "Select Camera 1",
      chord: "L1",
    });
    expect(resolveButtonCommand(["X", "L1"], [comboDefChord])).toBeNull();
    expect(resolveButtonCommand(["X", "L1"], [comboDefChord, l1x])).toEqual({
      action: "Preset Load 1",
      chord: "L1+X",
    });
  });

  it("counts duplicate pressed names once", () => {
    expect(resolveButtonCommand(["l1", "L1", " l1 "], [l1x, solo])).toEqual({
      action: "Select Camera 1",
      chord: "L1",
    });
    expect(resolveButtonCommand(["x", "X", "l1", "L1"], [l1x])).toEqual({
      action: "Preset Load 1",
      chord: "L1+X",
    });
  });
});

describe("normalizeButtonMapping", () => {
  it("normalizes buttons and stores a blank secondary as null", () => {
    expect(
      normalizeButtonMapping({
        action: "Preset Load 1",
        primary_button: " x ",
        secondary_button: "  ",
      }),
    ).toEqual({
      action: "Preset Load 1",
      primary_button: "X",
      secondary_button: null,
    });
    expect(
      normalizeButtonMapping({
        action: "Select Camera 1",
        primary_button: "",
        secondary_button: "",
      }),
    ).toEqual({
      action: "Select Camera 1",
      primary_button: "",
      secondary_button: null,
    });
    expect(
      normalizeButtonMapping({
        action: "Focus Near",
        primary_button: "r1",
        secondary_button: null,
      }).secondary_button,
    ).toBeNull();
    expect(
      normalizeButtonMapping({
        action: "Focus Far",
        primary_button: " l1 ",
        secondary_button: " r2 ",
      }),
    ).toEqual({
      action: "Focus Far",
      primary_button: "L1",
      secondary_button: "R2",
    });
  });
});
