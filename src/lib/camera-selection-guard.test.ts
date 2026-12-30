import { describe, expect, it } from "vitest";

/**
 * Components must not check a reply against the camera by comparing
 * `activeCameraId` with a saved id: that misses A -> B -> A. Use
 * `selectionToken()` / `isStillOn()` from the camera store instead.
 */
const componentSources = import.meta.glob<string>(["../components/**/*.{ts,tsx}"], {
  query: "?raw",
  import: "default",
  eager: true,
});

const RAW_COMPARE = [
  /getState\(\)\.activeCameraId\s*[!=]==/,
  /[!=]==\s*[\w.]*getState\(\)\.activeCameraId\b/,
  /\bstartedOn\s*[!=]==/,
  /[!=]==\s*startedOn\b/,
];

function rawCompares(source: string): string[] {
  return source
    .split("\n")
    .map((line, i) => ({ line: line.trim(), n: i + 1 }))
    .filter(({ line }) => !line.startsWith("//") && RAW_COMPARE.some((re) => re.test(line)))
    .map(({ line, n }) => `${n}: ${line}`);
}

describe("camera selection guard", () => {
  it("scanner catches the hand-rolled compare", () => {
    expect(rawCompares("if (useCameraStore.getState().activeCameraId !== startedOn) return;")).toHaveLength(1);
    expect(rawCompares("if (startedOn === useCameraStore.getState().activeCameraId) x();")).toHaveLength(1);
    expect(rawCompares("if (useCameraStore.getState().activeCameraId === id) x();")).toHaveLength(1);
    expect(rawCompares("s.cameras.find((c) => c.id === s.activeCameraId)")).toEqual([]);
    expect(rawCompares("if (!isStillOn(useCameraStore.getState(), startedOn)) return;")).toEqual([]);
  });

  it("components use isStillOn instead of comparing activeCameraId", () => {
    expect(Object.keys(componentSources).length).toBeGreaterThan(0);
    const found = Object.entries(componentSources)
      .filter(([path]) => !/\.test\.tsx?$/.test(path))
      .flatMap(([path, source]) => rawCompares(source).map((hit) => `${path}:${hit}`));
    expect(found, "Use selectionToken()/isStillOn() from camera-store.").toEqual([]);
  });
});
