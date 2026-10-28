/**
 * Pure math for JoystickPreview — unit-tested without DOM/SVG.
 * Convention: +pan = right, +tilt = up (matches live stick display).
 */

/** Clamp a vector so its length is ≤ 1; round to 3 decimals. */
export function clampStickVector(dx: number, dy: number): { pan: number; tilt: number } {
  let x = dx;
  let y = dy;
  const dist = Math.sqrt(x * x + y * y);
  if (dist > 1) {
    x /= dist;
    y /= dist;
  }
  return {
    pan: Math.round(x * 1000) / 1000,
    tilt: Math.round(y * 1000) / 1000,
  };
}

/** Clamp any axis to [-1, 1]. */
export function clampAxis(value: number): number {
  return Math.max(-1, Math.min(1, value));
}

/**
 * Map SVG-relative Y on the zoom track (0 = top, 1 = bottom of half-track from mid)
 * to zoom command [-1, 1]. Screen-up → +zoom (tele).
 */
export function zoomFromNormalizedTrackY(normalizedFromMid: number): number {
  return clampAxis(-normalizedFromMid);
}

/** Speed / sensitivity mult for UI bars [0.05, 1]. */
export function clampSpeedMult(value: number): number {
  return Math.max(0.05, Math.min(1, value));
}
