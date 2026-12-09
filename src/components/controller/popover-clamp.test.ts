import { describe, expect, it } from "vitest";
import { clampPopoverPosition, POPOVER_GAP, POPOVER_MARGIN } from "./popover-clamp";

const popover = { width: 260, height: 480 };
const viewport = { width: 1264, height: 681 };

describe("clampPopoverPosition", () => {
  it("opens below the anchor when the box fits", () => {
    const anchor = { top: 40, left: 80, right: 112, bottom: 72 };
    const pos = clampPopoverPosition(anchor, popover, viewport);
    expect(pos.top).toBe(anchor.bottom + POPOVER_GAP);
    expect(pos.left).toBe(anchor.left);
    expect(pos.top + popover.height).toBeLessThanOrEqual(viewport.height - POPOVER_MARGIN);
    expect(pos.left + popover.width).toBeLessThanOrEqual(viewport.width - POPOVER_MARGIN);
  });

  it("flips above a bottom-edge anchor and keeps the box inside the viewport", () => {
    const anchor = { top: 640, left: 980, right: 1012, bottom: 672 };
    const pos = clampPopoverPosition(anchor, popover, viewport);
    expect(pos.top).toBeGreaterThanOrEqual(POPOVER_MARGIN);
    expect(pos.left).toBeGreaterThanOrEqual(POPOVER_MARGIN);
    expect(pos.top + popover.height).toBeLessThanOrEqual(viewport.height - POPOVER_MARGIN);
    expect(pos.left + popover.width).toBeLessThanOrEqual(viewport.width - POPOVER_MARGIN);
    expect(pos.top).toBeLessThan(anchor.top);
  });

  it("clamps a box taller than the viewport to the margin", () => {
    const tall = { width: 260, height: 900 };
    const anchor = { top: 300, left: 20, right: 52, bottom: 332 };
    const pos = clampPopoverPosition(anchor, tall, viewport);
    const usedHeight = Math.min(tall.height, viewport.height - POPOVER_MARGIN * 2);
    expect(pos.top).toBe(POPOVER_MARGIN);
    expect(pos.top + usedHeight).toBeLessThanOrEqual(viewport.height - POPOVER_MARGIN);
    expect(pos.left).toBeGreaterThanOrEqual(POPOVER_MARGIN);
  });

  it("clamps a left overflow back inside the viewport", () => {
    const anchor = { top: 40, left: -40, right: -8, bottom: 72 };
    const pos = clampPopoverPosition(anchor, popover, viewport);
    expect(pos.left).toBe(POPOVER_MARGIN);
    expect(pos.left + popover.width).toBeLessThanOrEqual(viewport.width - POPOVER_MARGIN);
  });
});
