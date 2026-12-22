import { describe, expect, it } from "vitest";

const sources = {
  ...import.meta.glob<string>(
    ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
    { query: "?raw", import: "default", eager: true },
  ),
  ...import.meta.glob<string>(["../../src-tauri/src/**/*.rs"], {
    query: "?raw",
    import: "default",
    eager: true,
  }),
};

const SUPPRESSION =
  /#!?\[[^\]\n]*\b(?:allow|expect)\(|eslint-disable|@ts-(?:ignore|expect-error|nocheck)/g;

// Shrink-only. Per-file count of lint and type suppressions at the time this ratchet landed.
// Lower a number when you remove a suppression. Raising one needs a human's approval, a reason
// on the suppressed line, and an expiry date; fix the warning or delete the dead code instead.
const BASELINE: Record<string, number> = {
  "../../src-tauri/src/commands/controller_commands.rs": 1,
  "../../src-tauri/src/commands/monitoring_memory.rs": 2,
  "../../src-tauri/src/commands/video_commands.rs": 1,
  "../../src-tauri/src/models/mod.rs": 1,
  // +1: temporary EPIC-006-PID #[cfg_attr(not(test), expect(dead_code))] until US-006-2 2.2+ wires it in.
  "../../src-tauri/src/services/mod.rs": 2,
  "../../src-tauri/src/transports/mod.rs": 8,
  "../../src-tauri/src/transports/traits.rs": 1,
  "../../src-tauri/src/transports/uvc_control.rs": 6,
  "../../src-tauri/src/video/mod.rs": 1,
  "../../src-tauri/src/video/uvc_resolve.rs": 1,
  "../../src-tauri/src/video/ndi_source.rs": 1,
  "../../src-tauri/src/video/rtmp_stub.rs": 2,
  "../../src-tauri/src/video/traits.rs": 1,
  "../components/camera/camera-grid.tsx": 1,
  "../components/config/camera-config-dialog.tsx": 1,
  "../components/config/video-test-preview.tsx": 1,
  "../components/controller/controller-remap-dialog.tsx": 1,
  "../components/ptz/ptz-control-panel.tsx": 1,
};

function counts(): Record<string, number> {
  const found: Record<string, number> = {};
  for (const [path, source] of Object.entries(sources)) {
    const n = source.match(SUPPRESSION)?.length ?? 0;
    if (n > 0) found[path] = n;
  }
  return found;
}

describe("lint and type suppressions only shrink", () => {
  const found = counts();

  it("catches #[expect(..)] and cfg_attr expect attributes", () => {
    expect("#[expect(dead_code)]".match(SUPPRESSION)).not.toBeNull();
    expect(
      "#[cfg_attr(not(test), expect(dead_code))]".match(SUPPRESSION),
    ).not.toBeNull();
    expect('value.expect("msg")'.match(SUPPRESSION)).toBeNull();
  });

  it("adds none beyond the baseline", () => {
    const grew = Object.entries(found)
      .filter(([path, n]) => n > (BASELINE[path] ?? 0))
      .map(([path, n]) => `${path}: ${n} > ${BASELINE[path] ?? 0}`);
    expect(
      grew,
      "New #[allow(..)] / #[expect(..)], eslint-disable, or @ts-ignore. Fix the warning, or delete the dead code it hides, instead of suppressing it.",
    ).toEqual([]);
  });

  it("lowers the baseline when suppressions are removed", () => {
    const shrank = Object.entries(BASELINE)
      .filter(([path, n]) => (found[path] ?? 0) < n)
      .map(([path, n]) => `${path}: ${found[path] ?? 0} < ${n}`);
    expect(
      shrank,
      "Suppressions were removed. Lower these numbers in BASELINE (or delete the entry) in src/lib/suppression-ratchet.test.ts.",
    ).toEqual([]);
  });
});
