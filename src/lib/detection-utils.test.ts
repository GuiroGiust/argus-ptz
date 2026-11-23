import { describe, expect, it } from "vitest";
import {
  findAxisByRange,
  findChangedBits,
  findChangedNibble,
  findDpadByNibbleVariation,
  isBitSet,
  trackSustainedDeltas,
} from "./detection-utils";

/** Columns are per-byte sample series; each row is one HID report. */
function reportsFromBytes(columns: number[][]): number[][] {
  const rows = columns[0]?.length ?? 0;
  return Array.from({ length: rows }, (_, row) => columns.map((column) => column[row] ?? 0));
}

describe("trackSustainedDeltas", () => {
  it("counts only the unmapped byte with the largest delta", () => {
    const counts = new Map<number, number>();
    const result = trackSustainedDeltas(counts, [9, 100, 30], [0, 0, 10], new Set([1]), 8, 3);

    expect(result).toEqual({ bestOffset: 2, bestDelta: 20, sustainedOffset: -1 });
    expect(counts).toEqual(new Map([[2, 1]]));
  });

  it("keeps the earlier byte when two deltas tie", () => {
    const counts = new Map<number, number>();
    const result = trackSustainedDeltas(counts, [40, 40], [0, 0], new Set(), 8, 2);

    expect(result).toEqual({ bestOffset: 0, bestDelta: 40, sustainedOffset: -1 });
    expect(counts).toEqual(new Map([[0, 1]]));
  });

  it("ignores bytes at or past reportLength and treats a short previous report as zeros", () => {
    const counts = new Map<number, number>();
    const result = trackSustainedDeltas(counts, [5, 80], [], new Set(), 1, 2);

    expect(result).toEqual({ bestOffset: 0, bestDelta: 5, sustainedOffset: -1 });
    expect(counts).toEqual(new Map([[0, 1]]));
  });

  it("does not count a still report", () => {
    const counts = new Map<number, number>([[1, 1]]);
    const result = trackSustainedDeltas(counts, [9, 4], [9, 4], new Set(), 8, 2);

    expect(result).toEqual({ bestOffset: -1, bestDelta: 0, sustainedOffset: -1 });
    expect(counts).toEqual(new Map([[1, 1]]));
  });

  it("returns the offset once its count reaches the threshold", () => {
    const counts = new Map<number, number>();
    const mapped = new Set<number>();
    const still = trackSustainedDeltas(counts, [0, 20], [0, 0], mapped, 8, 2);
    const hit = trackSustainedDeltas(counts, [0, 50], [0, 20], mapped, 8, 2);

    expect(still.sustainedOffset).toBe(-1);
    expect(hit).toEqual({ bestOffset: 1, bestDelta: 30, sustainedOffset: 1 });
    expect(counts.get(1)).toBe(2);
  });

  it("follows the byte that is still moving once its own count reaches the threshold", () => {
    const counts = new Map<number, number>();
    const mapped = new Set<number>();

    const first = trackSustainedDeltas(counts, [30, 0], [0, 0], mapped, 8, 2);
    const held = trackSustainedDeltas(counts, [60, 0], [30, 0], mapped, 8, 2);
    expect(first.sustainedOffset).toBe(-1);
    expect(held).toEqual({ bestOffset: 0, bestDelta: 30, sustainedOffset: 0 });

    // Byte 0 has already sustained. The later byte is the one moving, so the
    // result must follow it instead of staying on the earlier offset.
    const moving = trackSustainedDeltas(counts, [60, 40], [60, 0], mapped, 8, 2);
    expect(moving).toEqual({ bestOffset: 1, bestDelta: 40, sustainedOffset: -1 });

    const later = trackSustainedDeltas(counts, [60, 90], [60, 40], mapped, 8, 2);
    expect(later).toEqual({ bestOffset: 1, bestDelta: 50, sustainedOffset: 1 });
    expect(counts).toEqual(new Map([[0, 2], [1, 2]]));
  });
});

describe("findChangedNibble", () => {
  it("returns null when the byte is unchanged", () => {
    expect(findChangedNibble(0x3c, 0x3c)).toBeNull();
  });

  it("returns the lowest 4-bit window that differs", () => {
    expect(findChangedNibble(0x0f, 0x00)).toEqual({ nibbleStart: 0, nibbleValue: 0x0f });
    expect(findChangedNibble(0x10, 0x00)).toEqual({ nibbleStart: 1, nibbleValue: 0x08 });
    expect(findChangedNibble(0x80, 0x00)).toEqual({ nibbleStart: 4, nibbleValue: 0x08 });
  });
});

describe("findChangedBits", () => {
  it("lists changed bit indexes from low to high", () => {
    expect(findChangedBits(0x00, 0x00)).toEqual([]);
    expect(findChangedBits(0x01, 0x00)).toEqual([0]);
    expect(findChangedBits(0xa0, 0x00)).toEqual([5, 7]);
    expect(findChangedBits(0xf0, 0x0f)).toEqual([0, 1, 2, 3, 4, 5, 6, 7]);
  });
});

describe("isBitSet", () => {
  it("tests one bit in the byte", () => {
    expect(isBitSet(0b00000101, 0)).toBe(true);
    expect(isBitSet(0b00000101, 1)).toBe(false);
    expect(isBitSet(0b10000000, 7)).toBe(true);
    expect(isBitSet(0x00, 3)).toBe(false);
  });
});

describe("findAxisByRange", () => {
  it("returns null without three snapshots, without spread, or when every byte is mapped", () => {
    const two = reportsFromBytes([[0, 255]]);
    expect(findAxisByRange(two, new Set(), 8)).toBeNull();
    expect(findAxisByRange([], new Set(), 8)).toBeNull();

    const quiet = reportsFromBytes([[0, 1, 2, 1]]);
    expect(findAxisByRange(quiet, new Set(), 8)).toBeNull();

    const mapped = reportsFromBytes([[0, 255, 0, 255]]);
    expect(findAxisByRange(mapped, new Set([0]), 8)).toBeNull();
  });

  it("picks the widest unmapped byte inside reportLength", () => {
    const snapshots = reportsFromBytes([
      [10, 40, 15, 30],
      [0, 255, 0, 255],
      [0, 0, 0, 0],
    ]);

    expect(findAxisByRange(snapshots, new Set([1]), 2)).toEqual({
      bestOffset: 0,
      bestSpread: 30,
      isSixteenBit: false,
      lowByteRange: { offset: 0, min: 10, max: 40, spread: 30 },
    });
    expect(findAxisByRange(snapshots, new Set([1]), 1)?.bestOffset).toBe(0);
    expect(findAxisByRange(reportsFromBytes([[7, 7, 7, 7], [0, 100, 0, 100]]), new Set(), 1)).toBeNull();
  });

  it("marks an adjacent runner-up as 16-bit when it clears sixteenBitRatio", () => {
    const snapshots = reportsFromBytes([
      [0, 100, 0, 100],
      [0, 25, 0, 25],
    ]);

    expect(findAxisByRange(snapshots, new Set(), 8)).toEqual({
      bestOffset: 0,
      bestSpread: 100,
      isSixteenBit: true,
      lowByteRange: { offset: 0, min: 0, max: 100, spread: 100 },
      highByteRange: { offset: 1, min: 0, max: 25, spread: 25 },
    });

    const belowDefault = findAxisByRange(snapshots, new Set(), 8, 0.26);
    expect(belowDefault?.isSixteenBit).toBe(false);
    expect(belowDefault?.highByteRange).toBeUndefined();

    const lowerRatio = reportsFromBytes([
      [0, 100, 0, 100],
      [0, 20, 0, 20],
    ]);
    expect(findAxisByRange(lowerRatio, new Set(), 8)?.isSixteenBit).toBe(false);
    expect(findAxisByRange(lowerRatio, new Set(), 8, 0.2)?.isSixteenBit).toBe(true);
  });

  it("stays 8-bit when the next byte is under the ratio", () => {
    const snapshots = reportsFromBytes([
      [0, 100, 0, 100],
      [0, 10, 0, 10],
      [0, 40, 0, 40],
    ]);
    const result = findAxisByRange(snapshots, new Set(), 8);

    expect(result?.isSixteenBit).toBe(false);
    expect(result?.bestOffset).toBe(0);
    expect(result?.bestSpread).toBe(100);
  });

  it("applies sixteenBitRatio to the byte after bestOffset", () => {
    // Byte 2 outranks byte 1, but only the following byte is adjacent.
    const followed = reportsFromBytes([
      [0, 100, 0, 100],
      [0, 30, 0, 30],
      [0, 80, 0, 80],
    ]);
    expect(findAxisByRange(followed, new Set(), 8)).toEqual({
      bestOffset: 0,
      bestSpread: 100,
      isSixteenBit: true,
      lowByteRange: { offset: 0, min: 0, max: 100, spread: 100 },
      highByteRange: { offset: 1, min: 0, max: 30, spread: 30 },
    });

    // The widest byte is the higher address. Label the pair by address and
    // point bestOffset at the low byte, matching the wizard's little-endian read.
    const preceded = reportsFromBytes([
      [0, 40, 0, 40],
      [0, 100, 0, 100],
      [0, 5, 0, 5],
    ]);
    expect(findAxisByRange(preceded, new Set(), 8)).toEqual({
      bestOffset: 0,
      bestSpread: 100,
      isSixteenBit: true,
      lowByteRange: { offset: 0, min: 0, max: 40, spread: 40 },
      highByteRange: { offset: 1, min: 0, max: 100, spread: 100 },
    });
  });
});

describe("findDpadByNibbleVariation", () => {
  it("returns null when fewer than three reports or nothing varies", () => {
    const hat = [0, 1, 2, 4, 8].map((value) => value << 2);
    expect(findDpadByNibbleVariation(reportsFromBytes([hat.slice(0, 2)]), 8, new Set())).toBeNull();

    const still = reportsFromBytes([[0x11, 0x11, 0x11]]);
    expect(findDpadByNibbleVariation(still, 8, new Set())).toBeNull();

    const onlyNoise = reportsFromBytes([[0x00, 0x01, 0x00, 0x01]]);
    expect(findDpadByNibbleVariation(onlyNoise, 8, new Set(["0:0"]))).toBeNull();
  });

  it("selects the 4-bit hat window and skips windows that contain noisy bits", () => {
    const hat = [0, 1, 2, 4, 8].map((value) => value << 2);
    const clean = reportsFromBytes([hat]);

    expect(findDpadByNibbleVariation(clean, 8, new Set())).toEqual({
      byteOffset: 0,
      nibbleBit: 2,
      distinctValues: [0, 1, 2, 4, 8],
      directionCount: 5,
    });

    const noisyHat = reportsFromBytes([
      hat,
      [0x00, 0x0f, 0x00, 0x0f, 0x00],
    ]);
    expect(findDpadByNibbleVariation(noisyHat, 8, new Set(["1:0", "1:1", "1:2", "1:3"]))).toEqual({
      byteOffset: 0,
      nibbleBit: 2,
      distinctValues: [0, 1, 2, 4, 8],
      directionCount: 5,
    });
    expect(findDpadByNibbleVariation(noisyHat, 1, new Set())).toMatchObject({
      byteOffset: 0,
      nibbleBit: 2,
    });
  });

  it("breaks ties by distinct nibble values, then by the earlier window", () => {
    // Byte 0 toggles two bits through two values; byte 1 toggles two bits through three.
    const snapshots = [
      [0b00, 0b00],
      [0b11, 0b01],
      [0b00, 0b10],
      [0b11, 0b00],
    ];

    expect(findDpadByNibbleVariation(snapshots, 2, new Set())).toEqual({
      byteOffset: 1,
      nibbleBit: 0,
      distinctValues: [0, 1, 2],
      directionCount: 3,
    });

    const tied = [
      [0b01, 0b01],
      [0b00, 0b00],
      [0b01, 0b01],
    ];
    expect(findDpadByNibbleVariation(tied, 8, new Set())).toEqual({
      byteOffset: 0,
      nibbleBit: 0,
      distinctValues: [0, 1],
      directionCount: 2,
    });
  });
});
