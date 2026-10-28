/**
 * Idle-rest helpers for vendor axes.
 * Raw HID samples are snapped (drift), then bipolar-normalized to [-1, 1].
 */

/** Mid of range biased high so 0..255 → 0x80 (128), not 127. */
export function rangeMid(lo: number, hi: number): number {
  return lo + Math.ceil((hi - lo) / 2);
}

/** Snap epsilon scales with bit width (~2 for 8-bit, ~512 for 16-bit). */
export function snapEpsilon(bitSize: number, lo: number, hi: number): number {
  const range = Math.max(1, hi - lo);
  if (bitSize <= 8) return 2;
  if (bitSize <= 16) return Math.max(2, Math.round(range / 128));
  return Math.max(2, Math.round(range / 256));
}

/**
 * Snap idle raw toward lo / mid / hi to absorb stick drift (e.g. 0x7F → 0x80).
 */
export function snapIdleRaw(
  raw: number,
  logicalMin: number,
  logicalMax: number,
  bitSize: number = 8,
): number {
  let lo = logicalMin;
  let hi = logicalMax;
  if (lo >= 0 && bitSize > 0) {
    const fullMax = (1 << bitSize) - 1;
    if (hi < 0 || hi < fullMax) hi = fullMax;
  }
  const mid = rangeMid(lo, hi);
  const eps = snapEpsilon(bitSize, lo, hi);
  const rounded = Math.round(raw);
  const candidates = [lo, mid, hi];
  let best = rounded;
  let bestDist = Infinity;
  for (const c of candidates) {
    const d = Math.abs(rounded - c);
    if (d < bestDist) {
      bestDist = d;
      best = c;
    }
  }
  if (bestDist <= eps) return best;
  return rounded;
}

/**
 * Bipolar center-map raw → [-1, 1] (matches HID normalize_hid_value for unsigned axes).
 */
export function normalizeBipolar(
  raw: number,
  logicalMin: number,
  logicalMax: number,
  bitSize: number = 8,
): number {
  let lo = logicalMin;
  let hi = logicalMax;
  if (lo >= 0 && bitSize > 0) {
    const fullMax = (1 << bitSize) - 1;
    if (hi < 0 || hi < fullMax) hi = fullMax;
  }
  const center = (hi + lo) / 2;
  const half = (hi - lo) / 2;
  if (half === 0) return 0;
  return Math.max(-1, Math.min(1, (raw - center) / half));
}

/** Mean of each byte index across report snapshots. */
export function meanByteBaseline(snapshots: number[][]): number[] {
  if (snapshots.length === 0) return [];
  const len = snapshots[0].length;
  const sums = new Array<number>(len).fill(0);
  let n = 0;
  for (const s of snapshots) {
    if (s.length < len) continue;
    for (let i = 0; i < len; i++) sums[i] += s[i] ?? 0;
    n++;
  }
  if (n === 0) return [];
  return sums.map((v) => v / n);
}

/** Read LE raw value at offset from a baseline byte array. */
export function rawAtOffset(
  baseline: number[],
  offset: number,
  bitSize: number = 8,
): number | null {
  if (offset < 0 || offset >= baseline.length) return null;
  if (bitSize > 8) {
    if (offset + 1 >= baseline.length) return null;
    const lo = Math.round(baseline[offset] ?? 0) & 0xff;
    const hi = Math.round(baseline[offset + 1] ?? 0) & 0xff;
    return lo | (hi << 8);
  }
  return Math.round(baseline[offset] ?? 0) & 0xff;
}

/** Idle baseline → normalized rest for one axis. */
export function restFromBaseline(
  baseline: number[],
  offset: number,
  logicalMin: number,
  logicalMax: number,
  bitSize: number = 8,
): number | null {
  const raw = rawAtOffset(baseline, offset, bitSize);
  if (raw == null) return null;
  const snapped = snapIdleRaw(raw, logicalMin, logicalMax, bitSize);
  return normalizeBipolar(snapped, logicalMin, logicalMax, bitSize);
}

const TRIGGER_NAMES = new Set([
  "lt",
  "rt",
  "l2",
  "r2",
  "zl",
  "zr",
  "brake",
  "gas",
  "accelerator",
  "throttle",
  "l2_trigger",
  "r2_trigger",
  "left_trigger",
  "right_trigger",
]);

/** Fallback when vendor rest was never calibrated. */
export function defaultRestForAxisName(name: string): number {
  const key = name.trim().replace(/\s+/g, "_").toLowerCase();
  return TRIGGER_NAMES.has(key) ? -1 : 0;
}

/** Resolve rest: vendor value if finite, else name heuristic. */
export function resolveAxisRest(
  axisName: string,
  vendorRest: number | null | undefined,
): number {
  if (typeof vendorRest === "number" && Number.isFinite(vendorRest)) {
    return Math.max(-1, Math.min(1, vendorRest));
  }
  return defaultRestForAxisName(axisName);
}

/** Look up rest on a vendor profile by axis name (case-insensitive). */
export function vendorRestForAxis(
  axes: Record<string, { rest?: number | null; mapping_type?: string }> | null | undefined,
  axisName: string,
): number | null {
  if (!axes || !axisName) return null;
  if (typeof axes[axisName]?.rest === "number") return axes[axisName].rest as number;
  const want = axisName.trim().replace(/\s+/g, "_").toLowerCase();
  for (const [k, def] of Object.entries(axes)) {
    if (def.mapping_type === "button" || def.mapping_type === "dpad") continue;
    if (k.trim().replace(/\s+/g, "_").toLowerCase() === want && typeof def.rest === "number") {
      return def.rest;
    }
  }
  return null;
}

/** True if any continuous axis mapping is missing rest. */
export function vendorAxesMissingRest(
  axes: Record<string, { mapping_type?: string; rest?: number | null }> | null | undefined,
): boolean {
  if (!axes) return true;
  const continuous = Object.values(axes).filter(
    (d) => (d.mapping_type ?? "axis") === "axis",
  );
  if (continuous.length === 0) return false;
  return continuous.some((d) => typeof d.rest !== "number" || !Number.isFinite(d.rest));
}
