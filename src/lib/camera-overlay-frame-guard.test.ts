import { describe, expect, it } from "vitest";

const sources = import.meta.glob<string>(
  ["../components/camera/*overlay.tsx", "!../components/camera/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

const PROP_VIEWBOX = /viewBox=\{`[^`]*\$\{/;

describe("camera overlays guard the frame size before building a viewBox", () => {
  const paths = Object.keys(sources);

  it("finds the camera overlay components", () => {
    expect(paths.length).toBeGreaterThanOrEqual(2);
    expect(paths).toContain("../components/camera/hero-overlay.tsx");
    expect(paths).toContain("../components/camera/tracking-overlay.tsx");
  });

  it("checks Number.isFinite before a prop-built viewBox", () => {
    const offenders = Object.entries(sources)
      .filter(([, source]) => PROP_VIEWBOX.test(source) && !source.includes("Number.isFinite("))
      .map(([path]) => path);
    expect(
      offenders,
      "Return null when the frame size is not a finite number > 0 (check Number.isFinite on the size) before building a viewBox from props.",
    ).toEqual([]);
  });

  it("detects a prop-built viewBox", () => {
    expect(PROP_VIEWBOX.test('viewBox={`0 0 ${w} ${h}`}')).toBe(true);
    expect(PROP_VIEWBOX.test('viewBox="0 0 100 100"')).toBe(false);
  });
});
