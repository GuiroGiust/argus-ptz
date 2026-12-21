import { describe, expect, it } from "vitest";

const srcModules = import.meta.glob<string>(
  ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

const THEME_OPACITY =
  /(?<![\w-])(?:[\w\[\]=.-]+:)*(?:bg|text|border(?:-[trblxyse])?|ring|ring-offset|from|to|via|outline|divide|fill|stroke|decoration|shadow|placeholder|caret|accent)-(?:surface|content|accent|border|sidebar)(?:-[a-z]+)?\/(?:\[[^\]]+\]|\d+(?:\.\d+)?)/g;

// Shrink-only. Per-file count of Tailwind opacity modifiers on theme colors at the time this
// ratchet landed. Lower a number when you remove one. Raising one needs a human's approval.
const BASELINE: Record<string, number> = {
  "../components/camera/camera-feed.tsx": 3,
  "../components/camera/camera-grid.tsx": 8,
  "../components/config/camera-config-dialog.tsx": 2,
  "../components/config/control-connection-form.tsx": 8,
  "../components/config/discovery-panel.tsx": 10,
  "../components/config/video-connection-form.tsx": 6,
  "../components/config/video-test-preview.tsx": 1,
  "../components/controller/axis-value-indicator.tsx": 3,
  "../components/controller/bezier-curve-editor.tsx": 9,
  "../components/controller/byte-cell-popover.tsx": 7,
  "../components/controller/controller-byte-mapper.tsx": 5,
  "../components/controller/controller-remap-dialog.tsx": 21,
  "../components/controller/controller-setup-wizard.tsx": 4,
  "../components/controller/overview-table.tsx": 12,
  "../components/controller/raw-bytes-grid.tsx": 14,
  "../components/controller/wizard-step-axis.tsx": 9,
  "../components/controller/wizard-step-button.tsx": 6,
  "../components/controller/wizard-step-dpad.tsx": 8,
  "../components/controller/wizard-step-idle.tsx": 2,
  "../components/controller/wizard-step-review.tsx": 9,
  "../components/hotkeys/hotkeys-panel.tsx": 15,
  "../components/layout/app-shell.tsx": 14,
  "../components/monitoring/latency-dashboard.tsx": 3,
  "../components/monitoring/process-memory-panel.tsx": 16,
  "../components/obs/obs-settings-panel.tsx": 3,
  "../components/patrol/patrol-sequence-editor.tsx": 3,
  "../components/ptz/joystick-preview.tsx": 3,
  "../components/ptz/preset-grid.tsx": 7,
  "../components/ptz/ptz-control-panel.tsx": 11,
  "../components/ui/context-menu.tsx": 3,
  "../components/uvc/uvc-image-panel.tsx": 2,
};

function counts(): Record<string, number> {
  const found: Record<string, number> = {};
  for (const [path, source] of Object.entries(srcModules)) {
    const n = source.match(THEME_OPACITY)?.length ?? 0;
    if (n > 0) found[path] = n;
  }
  return found;
}

describe("theme-color opacity modifiers only shrink", () => {
  const found = counts();

  it("adds none beyond the baseline", () => {
    const grew = Object.entries(found)
      .filter(([path, n]) => n > (BASELINE[path] ?? 0))
      .map(([path, n]) => `${path}: ${n} > ${BASELINE[path] ?? 0}`);
    expect(
      grew,
      "New Tailwind opacity modifier on a theme color (surface-*, content-*, accent*, border*, sidebar-*). These colors are plain var(--color-...) without <alpha-value>, so the class emits no CSS (#149). Use the solid theme color, or a palette color like bg-black/30 that supports opacity.",
    ).toEqual([]);
  });

  it("lowers the baseline when they are removed", () => {
    const shrank = Object.entries(BASELINE)
      .filter(([path, n]) => (found[path] ?? 0) < n)
      .map(([path, n]) => `${path}: ${found[path] ?? 0} < ${n}`);
    expect(
      shrank,
      "Theme opacity classes were removed. Lower these numbers in BASELINE (or delete the entry) in src/lib/theme-opacity-ratchet.test.ts.",
    ).toEqual([]);
  });
});
