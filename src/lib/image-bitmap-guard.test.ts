import { describe, expect, it } from "vitest";

const srcModules = import.meta.glob<string>(
  ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

const CREATE_BITMAP = /\bcreateImageBitmap\s*\(/;
const BUSY = /\b(\w*[bB]usy\w*)\b/;
const CLOSE_COUNT = /\.close\(\)/g;

/** Drop line comments so commented-out calls do not count as callers. */
function stripComments(source: string): string {
  return source.replace(/\/\/.*$/gm, "");
}

const callers = Object.entries(srcModules)
  .filter(([, source]) => CREATE_BITMAP.test(stripComments(source)))
  .map(([path]) => path)
  .sort();

describe("image bitmap decoding is single-flight and closes stale bitmaps", () => {
  it("detects the expected createImageBitmap callers", () => {
    expect(callers).toEqual(
      expect.arrayContaining([
        "../components/camera/camera-feed.tsx",
        "../components/config/video-test-preview.tsx",
      ]),
    );
  });

  for (const path of callers) {
    it(`${path} uses a busy guard and closes replaced/stale bitmaps`, () => {
      const source = stripComments(srcModules[path]);

      const busy = source.match(new RegExp(`${BUSY.source}\\s*=\\s*true`));
      expect(
        busy,
        `${path} must set a single-flight busy flag before decoding`,
      ).not.toBeNull();
      const name = busy?.[1];
      expect(name).toBeTruthy();
      expect(source).toMatch(
        new RegExp(`\\b${name}\\s*=\\s*false\\b`),
      );

      expect(source).toContain(".close()");
      const closeCount = (source.match(CLOSE_COUNT) ?? []).length;
      expect(
        closeCount,
        `${path} must close both the replaced and the stale bitmap`,
      ).toBeGreaterThanOrEqual(2);
    });
  }
});
