import { describe, expect, it } from "vitest";

const sources = import.meta.glob<string>(
  ["../components/camera/*overlay.tsx", "!../components/camera/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

const SVG_TEXT = /<text[\s>]|<tspan[\s>]/;

function stripComments(source: string): string {
  return source.replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, "");
}

describe("camera overlays draw text as HTML, not SVG <text>", () => {
  it("finds the camera overlay components", () => {
    const keys = Object.keys(sources);
    expect(keys.length).toBeGreaterThanOrEqual(2);
    expect(keys.some((key) => key.endsWith("hero-overlay.tsx"))).toBe(true);
    expect(keys.some((key) => key.endsWith("tracking-overlay.tsx"))).toBe(true);
  });

  it("has no SVG <text> or <tspan> in camera overlays", () => {
    const offenders = Object.entries(sources)
      .filter(([, source]) => SVG_TEXT.test(stripComments(source)))
      .map(([path]) => path);
    expect(
      offenders,
      "Camera overlays are scaled in frame units; use HTML text (e.g. <span className=\"text-[14px]\">) instead of SVG <text> or <tspan>.",
    ).toEqual([]);
  });

  it("detects SVG text", () => {
    expect("<text x={1}>a</text>".match(SVG_TEXT)).not.toBeNull();
    expect("<tspan>a</tspan>".match(SVG_TEXT)).not.toBeNull();
    expect("<textarea>".match(SVG_TEXT)).toBeNull();
  });
});
