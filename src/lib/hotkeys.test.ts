import { describe, expect, it } from "vitest";
import {
  ALL_HOTKEY_ACTIONS,
  APP_ACTIONS,
  canonicalizeChord,
  chordsEqual,
  codeToLabel,
  defaultHotkeyBindings,
  findChordConflict,
  formatChord,
  HOTKEY_CATEGORIES,
  isAppAction,
  isHoldAction,
  isModifierCode,
} from "./hotkeys";

describe("canonicalizeChord", () => {
  it("rejects empty and modifier-only keys", () => {
    expect(canonicalizeChord({ ctrl: true, alt: false, shift: false, key: "" })).toBeNull();
    expect(
      canonicalizeChord({ ctrl: true, alt: false, shift: false, key: "ControlLeft" }),
    ).toBeNull();
  });

  it("keeps non-modifier codes", () => {
    expect(canonicalizeChord({ ctrl: true, alt: true, shift: false, key: "KeyQ" })).toEqual({
      ctrl: true,
      alt: true,
      shift: false,
      key: "KeyQ",
    });
  });
});

describe("formatChord / codeToLabel", () => {
  it("orders Ctrl Alt Shift then key", () => {
    expect(
      formatChord({ ctrl: true, alt: true, shift: true, key: "KeyT" }),
    ).toBe("Ctrl+Alt+Shift+T");
  });

  it("labels arrows and digits", () => {
    expect(codeToLabel("ArrowLeft")).toBe("←");
    expect(codeToLabel("Digit3")).toBe("3");
    expect(codeToLabel("F5")).toBe("F5");
  });
});

describe("findChordConflict", () => {
  it("finds another action with the same chord", () => {
    const chord = { ctrl: false, alt: false, shift: false, key: "F1" };
    const bindings = {
      "Select Camera 1": chord,
      "Select Camera 2": { ctrl: false, alt: false, shift: false, key: "F2" },
    };
    expect(findChordConflict(bindings, chord, "Select Camera 2")).toBe("Select Camera 1");
    expect(findChordConflict(bindings, chord, "Select Camera 1")).toBeNull();
  });
});

describe("defaults and holds", () => {
  it("seeds arrow PTZ holds", () => {
    const d = defaultHotkeyBindings();
    expect(d["Pan Left"]?.key).toBe("ArrowLeft");
    expect(d["Zoom In"]?.key).toBe("PageUp");
  });

  it("detects hold actions", () => {
    expect(isHoldAction("Tilt Up")).toBe(true);
    expect(isHoldAction("Preset Load 1")).toBe(false);
  });

  it("chordsEqual", () => {
    const a = { ctrl: true, alt: false, shift: false, key: "KeyA" };
    expect(chordsEqual(a, { ...a })).toBe(true);
    expect(chordsEqual(a, { ...a, shift: true })).toBe(false);
  });

  it("isModifierCode", () => {
    expect(isModifierCode("ShiftLeft")).toBe(true);
    expect(isModifierCode("KeyA")).toBe(false);
  });
});

describe("App category", () => {
  it("Hotkeys panel / HOTKEY_CATEGORIES lists the App category", () => {
    const app = HOTKEY_CATEGORIES.find((c) => c.label === "App");
    expect(app?.actions).toEqual([
      "Layout Next",
      "Layout Grid",
      "Layout Pip",
      "Layout List",
      "Go to Cameras",
      "Go to Settings",
      "Go to Controller",
      "Go to Hotkeys",
      "Go to Advanced",
    ]);
    for (const action of APP_ACTIONS) {
      expect(ALL_HOTKEY_ACTIONS).toContain(action);
    }
  });

  it("app actions are unbound by default", () => {
    const defaults = defaultHotkeyBindings();
    for (const action of APP_ACTIONS) {
      expect(defaults[action]).toBeUndefined();
    }
  });

  it("isAppAction", () => {
    expect(isAppAction("Layout Next")).toBe(true);
    expect(isAppAction("Go to Settings")).toBe(true);
    expect(isAppAction("Preset Load 1")).toBe(false);
    expect(isAppAction("Pan Left")).toBe(false);
  });
});
