/** Gap between the anchor edge and the popover. */
export const POPOVER_GAP = 4;
/** Minimum space between the popover and the viewport edge. */
export const POPOVER_MARGIN = 8;

export interface PopoverAnchorBox {
  top: number;
  left: number;
  right: number;
  bottom: number;
}

export interface PopoverSize {
  width: number;
  height: number;
}

export interface ViewportSize {
  width: number;
  height: number;
}

/**
 * Place a popover under the anchor, flipping above or toward the opposite
 * side when that side fits, then clamp so the box stays inside the viewport.
 * Pass a size that is already capped (max-height / max-width).
 */
export function clampPopoverPosition(
  anchor: PopoverAnchorBox,
  popover: PopoverSize,
  viewport: ViewportSize,
  margin = POPOVER_MARGIN,
  gap = POPOVER_GAP,
): { top: number; left: number } {
  const width = Math.min(Math.max(popover.width, 0), Math.max(0, viewport.width - margin * 2));
  const height = Math.min(Math.max(popover.height, 0), Math.max(0, viewport.height - margin * 2));
  const maxLeft = Math.max(margin, viewport.width - margin - width);
  const maxTop = Math.max(margin, viewport.height - margin - height);

  let left = anchor.left;
  if (left + width > viewport.width - margin) {
    const flipped = anchor.right - width;
    left = flipped >= margin ? flipped : left;
  }
  left = Math.min(Math.max(left, margin), maxLeft);

  let top = anchor.bottom + gap;
  if (top + height > viewport.height - margin) {
    const flipped = anchor.top - gap - height;
    top = flipped >= margin ? flipped : top;
  }
  top = Math.min(Math.max(top, margin), maxTop);

  return { top, left };
}
