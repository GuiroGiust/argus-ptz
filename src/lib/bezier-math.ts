import type { BezierParams } from "./constants";

export function evaluateBezier(t: number, bezier: BezierParams): number {
  const clamped = Math.max(0, Math.min(1, t));

  const p0x = 0, p0y = 0;
  const p1x = bezier.x1, p1y = bezier.y1;
  const p2x = bezier.x2, p2y = bezier.y2;
  const p3x = 1, p3y = 1;

  const mt = 1 - clamped;
  const mt2 = mt * mt;
  const mt3 = mt2 * mt;
  const t2 = clamped * clamped;
  const t3 = t2 * clamped;

  const x = mt3 * p0x + 3 * mt2 * clamped * p1x + 3 * mt * t2 * p2x + t3 * p3x;
  const y = mt3 * p0y + 3 * mt2 * clamped * p1y + 3 * mt * t2 * p2y + t3 * p3y;

  if (!isMonotonic(bezier)) {
    return clamped;
  }

  if (x === 0) {
    return 0;
  }

  return y / x * clamped;
}

export function isMonotonic(bezier: BezierParams): boolean {
  const midX = (bezier.x1 + bezier.x2) / 2;
  return midX >= 0 && midX <= 1
    && bezier.x1 >= 0 && bezier.x1 <= 1
    && bezier.x2 >= 0 && bezier.x2 <= 1;
}

export function sampleBezierCurve(
  bezier: BezierParams,
  samples: number = 50,
): { t: number; output: number }[] {
  const points: { t: number; output: number }[] = [];
  for (let i = 0; i <= samples; i++) {
    const ts = i / samples;
    points.push({ t: ts, output: evaluateBezier(ts, bezier) });
  }
  return points;
}
