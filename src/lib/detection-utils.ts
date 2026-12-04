export function trackSustainedDeltas(
  deltaCounts: Map<number, number>,
  currentBytes: number[],
  previousBytes: number[],
  mappedOffsets: Set<number>,
  reportLength: number,
  threshold: number,
): { bestOffset: number; bestDelta: number; sustainedOffset: number } {
  let bestByte = -1;
  let bestDelta = 0;

  for (let i = 0; i < currentBytes.length; i++) {
    if (mappedOffsets.has(i)) continue;
    if (i >= reportLength) break;

    const delta = Math.abs(currentBytes[i] - (previousBytes[i] ?? 0));
    if (delta > bestDelta) {
      bestDelta = delta;
      bestByte = i;
    }
  }

  if (bestByte >= 0 && bestDelta > 0) {
    const count = (deltaCounts.get(bestByte) ?? 0) + 1;
    deltaCounts.set(bestByte, count);
    // Only the byte that just moved can be sustaining. An earlier byte that
    // already reached the threshold must not keep the result stuck on it.
    if (count >= threshold) {
      return { bestOffset: bestByte, bestDelta, sustainedOffset: bestByte };
    }
  }

  return { bestOffset: bestByte, bestDelta, sustainedOffset: -1 };
}

export function findChangedNibble(
  currentByte: number,
  previousByte: number,
): { nibbleStart: number; nibbleValue: number } | null {
  for (let b = 0; b <= 4; b++) {
    const nibble = (currentByte >> b) & 0x0F;
    const prevNibble = (previousByte >> b) & 0x0F;
    if (nibble !== prevNibble) {
      return { nibbleStart: b, nibbleValue: nibble };
    }
  }
  return null;
}

export function findChangedBits(
  currentByte: number,
  previousByte: number,
): number[] {
  const xored = currentByte ^ previousByte;
  const bits: number[] = [];
  for (let b = 0; b < 8; b++) {
    if ((xored >> b) & 1) bits.push(b);
  }
  return bits;
}

export function isBitSet(byteVal: number, bitIndex: number): boolean {
  return ((byteVal >> bitIndex) & 1) === 1;
}

export interface ByteRange {
  offset: number;
  min: number;
  max: number;
  spread: number;
}

export interface AxisDetectionResult {
  bestOffset: number;
  bestSpread: number;
  isSixteenBit: boolean;
  lowByteRange: ByteRange;
  highByteRange?: ByteRange;
}

/**
 * Analyze collected snapshots to find the byte with the largest value range.
 * Either adjacent unmapped byte that clears `sixteenBitRatio` is the other
 * half of a 16-bit axis. HID reports are little-endian, and the axis wizard
 * reads `bytes[offset] | (bytes[offset + 1] << 8)`, so the lower address is
 * the low byte and `bestOffset` is that address.
 */
export function findAxisByRange(
  snapshots: number[][],
  mappedOffsets: Set<number>,
  reportLength: number,
  sixteenBitRatio = 0.25,
): AxisDetectionResult | null {
  if (snapshots.length < 3) return null;

  const maxOffset = Math.min(reportLength, snapshots[0].length);

  const byteRanges: ByteRange[] = [];
  for (let i = 0; i < maxOffset; i++) {
    if (mappedOffsets.has(i)) continue;
    let min = Infinity;
    let max = -Infinity;
    for (const s of snapshots) {
      const v = s[i] ?? 0;
      if (v < min) min = v;
      if (v > max) max = v;
    }
    byteRanges.push({ offset: i, min, max, spread: max - min });
  }

  if (byteRanges.length === 0) return null;

  // Equal spreads keep the earlier address, matching the previous stable sort.
  let best = byteRanges[0];
  for (let i = 1; i < byteRanges.length; i++) {
    if (byteRanges[i].spread > best.spread) best = byteRanges[i];
  }
  if (best.spread < 3) return null;

  const byOffset = new Map(byteRanges.map((range) => [range.offset, range]));
  const minSpread = best.spread * sixteenBitRatio;
  const following = byOffset.get(best.offset + 1);
  const preceding = byOffset.get(best.offset - 1);

  // Prefer the following byte on a tie: the widest byte is usually the low byte.
  let partner: ByteRange | undefined;
  if (following && following.spread >= minSpread) partner = following;
  if (
    preceding &&
    preceding.spread >= minSpread &&
    (!partner || preceding.spread > partner.spread)
  ) {
    partner = preceding;
  }

  if (partner) {
    const low = partner.offset < best.offset ? partner : best;
    const high = low === partner ? best : partner;
    return {
      bestOffset: low.offset,
      bestSpread: best.spread,
      isSixteenBit: true,
      lowByteRange: low,
      highByteRange: high,
    };
  }

  return {
    bestOffset: best.offset,
    bestSpread: best.spread,
    isSixteenBit: false,
    lowByteRange: best,
  };
}

export interface DpadNibbleResult {
  byteOffset: number;
  nibbleBit: number;
  distinctValues: number[];
  directionCount: number;
}

/**
 * For each byte offset, compute which bit positions (0–7) changed (toggled
 * 0↔1) at least once across all snapshots.
 */
function bitsThatChanged(
  snapshots: number[][],
  maxOffset: number,
): Set<string> {
  const toggled = new Set<string>();
  if (snapshots.length < 2) return toggled;

  for (let i = 1; i < snapshots.length; i++) {
    const prev = snapshots[i - 1];
    const curr = snapshots[i];
    for (let o = 0; o < maxOffset; o++) {
      const xor = (prev[o] ?? 0) ^ (curr[o] ?? 0);
      for (let b = 0; b < 8; b++) {
        if ((xor >> b) & 1) toggled.add(`${o}:${b}`);
      }
    }
  }

  return toggled;
}

/**
 * Find the 4-consecutive-bit window with hat-switch behavior:
 * across all snapshots we count which individual bits toggled,
 * then look for 4 consecutive bits where ALL 4 toggled.
 * If none have all 4, fall back to the most bits toggled.
 * Among ties, prefer more distinct nibble values.
 */
export function findDpadByNibbleVariation(
  snapshots: number[][],
  reportLength: number,
  noisyBits: Set<string>,
): DpadNibbleResult | null {
  if (snapshots.length < 3) return null;

  const maxOffset = Math.min(reportLength, snapshots[0].length);
  const toggled = bitsThatChanged(snapshots, maxOffset);

  let best: DpadNibbleResult | null = null;
  let bestChanged = 0;
  let bestDistinct = 0;

  for (let offset = 0; offset < maxOffset; offset++) {
    for (let startBit = 0; startBit <= 4; startBit++) {
      // Skip if any bit in this 4-bit window is noisy
      let hasNoise = false;
      for (let b = startBit; b < startBit + 4; b++) {
        if (noisyBits.has(`${offset}:${b}`)) { hasNoise = true; break; }
      }
      if (hasNoise) continue;

      // Count how many of the 4 bits toggled
      let changedCount = 0;
      for (let b = startBit; b < startBit + 4; b++) {
        if (toggled.has(`${offset}:${b}`)) changedCount++;
      }
      if (changedCount === 0) continue;

      // Count distinct nibble values
      const distinct = new Set<number>();
      for (const s of snapshots) {
        const v = (s[offset] >> startBit) & 0x0F;
        distinct.add(v);
      }

      // Prefer: 4 toggled bits > 3 > 2 > 1, then most distinct values
      if (
        changedCount > bestChanged ||
        (changedCount === bestChanged && distinct.size > bestDistinct)
      ) {
        bestChanged = changedCount;
        bestDistinct = distinct.size;
        best = {
          byteOffset: offset,
          nibbleBit: startBit,
          distinctValues: [...distinct].sort((a, b) => a - b),
          directionCount: distinct.size,
        };
      }
    }
  }

  return best;
}
