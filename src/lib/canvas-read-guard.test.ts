import { describe, expect, it } from "vitest";

/** Drop block and line comments so commented-out hints do not count. */
function stripComments(source: string): string {
  return source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
}

const srcModules = import.meta.glob<string>(
  ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

export function findNeedlessReadHint(source: string): boolean {
  const stripped = stripComments(source);
  return (
    /willReadFrequently\s*:\s*true/.test(stripped) &&
    !stripped.includes("getImageData")
  );
}

describe("canvas contexts do not request willReadFrequently without readback", () => {
  it("no src module sets willReadFrequently without getImageData", () => {
    const offenders = Object.entries(srcModules)
      .filter(([, source]) => findNeedlessReadHint(source))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
  });

  it("flags a read hint without getImageData", () => {
    const source = `const ctx = c.getContext("2d", { willReadFrequently: true });`;
    expect(findNeedlessReadHint(source)).toBe(true);
  });

  it("allows a read hint when getImageData is used", () => {
    const source = `
      const ctx = c.getContext("2d", { willReadFrequently: true });
      const pixels = ctx.getImageData(0, 0, 1, 1);
    `;
    expect(findNeedlessReadHint(source)).toBe(false);
  });
});
