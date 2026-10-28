import { DEFAULTS } from "./constants";
import { defaultRestForAxisName, resolveAxisRest } from "./axis-rest";

/**
 * Map bipolar axis value to press amount [0, 1] relative to rest.
 * rest=-1 (trigger): raw -1 → 0%, raw +1 → 100%
 * rest=0 (stick):    raw 0 → 0%, |raw| → press
 */
export function speedAxisPressAmount(raw: number, rest: number = -1): number {
  const r = Math.max(-1, Math.min(1, rest));
  const v = Math.max(-1, Math.min(1, raw));
  const deflection = Math.abs(v - r);
  const maxDeflection = Math.max(Math.abs(-1 - r), Math.abs(1 - r));
  if (maxDeflection <= 1e-9) return 0;
  return Math.max(0, Math.min(1, deflection / maxDeflection));
}

/**
 * Effective speed **multiplier** (not final transport speed).
 * Exactly two sources (same as Rust `resolve_speed_mult`):
 * - At/below dead zone → `defaultMult` (Main Cameras Speed slider)
 * - Above dead zone → controller press [0, 1] (replaces default, does not multiply)
 * Camera `default_pan_tilt_speed` / `default_zoom_speed` apply only on the backend.
 */
export function effectiveSpeedMultiplier(
  controllerRaw: number,
  deadZone: number,
  defaultMult: number = DEFAULTS.DEFAULT_SPEED_MULTIPLIER,
  rest: number = -1,
): number {
  const press = speedAxisPressAmount(controllerRaw, rest);
  if (press <= deadZone) {
    return Math.max(0.05, Math.min(1, defaultMult));
  }
  return Math.min(1, press);
}

/** Resolve rest then compute effective multiplier. */
export function effectiveSpeedMultiplierForAxis(
  controllerRaw: number,
  deadZone: number,
  axisName: string,
  vendorRest: number | null | undefined,
  defaultMult: number = DEFAULTS.DEFAULT_SPEED_MULTIPLIER,
): number {
  // No speed axis mapped → default mult only (matches Rust empty axis).
  if (!axisName?.trim()) {
    return Math.max(0.05, Math.min(1, defaultMult));
  }
  const rest = resolveAxisRest(axisName, vendorRest);
  return effectiveSpeedMultiplier(controllerRaw, deadZone, defaultMult, rest);
}

export { defaultRestForAxisName, resolveAxisRest };
