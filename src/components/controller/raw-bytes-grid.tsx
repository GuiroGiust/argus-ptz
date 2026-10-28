import { useMemo } from "react";
import type { ByteDelta } from "../../lib/constants";
import "./raw-bytes-grid.css";

/** Columns per row in the raw bytes table (hex dump). */
export const RAW_BYTES_COLS = 16;
/** Visible rows per page — 4 lines = 64 bytes (aligned to the grid). */
export const RAW_BYTES_ROWS_PER_PAGE = 4;
export const BYTES_PER_PAGE = RAW_BYTES_COLS * RAW_BYTES_ROWS_PER_PAGE;

interface RawBytesGridProps {
  /** Full report buffer (or a slice starting at `startOffset`). */
  bytes: number[];
  deltas: ByteDelta[];
  namedOffsets: Set<number>;
  onCellClick: (offset: number, element: HTMLElement) => void;
  highlightOffset: number | null;
  expandedByteOffset: number | null;
  recentBitChanges: Set<string>;
  onBitClick: (byteOffset: number, bitIndex: number, element: HTMLElement) => void;
  onDismissBitBar: () => void;
  namedBitKeys: Set<string>;
  dpadNibbles?: Map<number, number>;
  pairedOffsets?: Set<number>;
  /**
   * Absolute offset of `bytes[0]` in the full report.
   * When paging, pass the page start so labels/clicks stay absolute.
   */
  startOffset?: number;
  /** Max rows to render (default: all rows in `bytes`). */
  maxRows?: number;
}

function formatHex(v: number): string {
  return v.toString(16).padStart(2, "0").toUpperCase();
}

function isDpadBit(offset: number, bitIdx: number, dpadNibbles: Map<number, number> | undefined): boolean {
  if (!dpadNibbles) return false;
  const nibbleStart = dpadNibbles.get(offset);
  if (nibbleStart === undefined) return false;
  return bitIdx >= nibbleStart && bitIdx < nibbleStart + 4;
}

export function RawBytesGrid({
  bytes,
  deltas,
  namedOffsets,
  onCellClick,
  highlightOffset,
  expandedByteOffset,
  recentBitChanges,
  onBitClick,
  onDismissBitBar,
  namedBitKeys,
  dpadNibbles,
  pairedOffsets,
  startOffset = 0,
  maxRows,
}: RawBytesGridProps) {
  const deltaSet = useMemo(
    () => new Set(deltas.filter((d) => d.is_active).map((d) => d.offset)),
    [deltas],
  );

  const totalRows = Math.ceil(bytes.length / RAW_BYTES_COLS);
  const rowCount =
    maxRows != null ? Math.min(maxRows, totalRows) : totalRows;

  const bitBarInView =
    expandedByteOffset !== null &&
    expandedByteOffset >= startOffset &&
    expandedByteOffset < startOffset + bytes.length;
  const bitBarByte = bitBarInView ? bytes[expandedByteOffset! - startOffset] : null;

  return (
    <div className="bg-surface-secondary rounded-lg border border-border p-3 overflow-x-auto">
      <table className="w-full text-xs font-mono">
        <thead>
          <tr className="text-content-secondary/50">
            <th className="pr-2 py-1 text-left w-10" />
            {Array.from({ length: RAW_BYTES_COLS }, (_, i) => (
              <th key={i} className="px-1 py-1 text-center w-8">
                {i.toString(16).padStart(2, "0").toUpperCase()}
              </th>
            ))}
          </tr>
          {bitBarByte !== null && expandedByteOffset !== null && (
            <tr className="bg-accent/5 border-y border-border/30">
              <td className="pr-2 py-1.5 text-right text-[10px] text-content-secondary/60 whitespace-nowrap select-none">
                0x{expandedByteOffset.toString(16).padStart(2, "0").toUpperCase()}
              </td>
              <td colSpan={RAW_BYTES_COLS} className="px-1 py-1.5">
                <div className="flex items-center gap-1.5">
                  <span className="text-[10px] text-content-secondary/50 font-mono whitespace-nowrap">
                    0x{bitBarByte.toString(16).padStart(2, "0").toUpperCase()}
                  </span>
                  <div className="flex gap-0.5 ml-2">
                    {Array.from({ length: 8 }, (_, bit) => {
                      const bi = 7 - bit;
                      const bitVal = (bitBarByte >> bi) & 1;
                      const key = `${expandedByteOffset}:${bi}`;
                      const isNamed = namedBitKeys.has(key);
                      const isDelta = recentBitChanges.has(key);
                      const isDpad = isDpadBit(expandedByteOffset, bi, dpadNibbles);
                      return (
                        <button
                          key={bi}
                          type="button"
                          onClick={(e) => onBitClick(expandedByteOffset, bi, e.currentTarget)}
                          className={[
                            "w-5 h-5 text-[10px] font-mono rounded cursor-pointer select-none transition-colors",
                            isDelta
                              ? "bg-green-500/40 text-green-100 font-bold animate-pulse-slow shadow-[0_0_6px_rgba(34,197,94,0.5)]"
                              : isDpad
                                ? "bg-purple-500/30 text-purple-200 font-bold"
                                : isNamed
                                  ? "bg-accent/20 text-accent font-bold"
                                  : "bg-surface-tertiary/50 text-content-secondary hover:bg-surface-tertiary",
                          ].join(" ")}
                          title={`Bit ${bi}: ${bitVal}${isDpad ? " (dpad)" : ""}${isDelta ? " (changed)" : ""}`}
                        >
                          {bitVal}
                        </button>
                      );
                    })}
                  </div>
                  <button
                    type="button"
                    onClick={onDismissBitBar}
                    className="ml-auto text-[10px] text-content-secondary/40 hover:text-content-secondary transition-colors px-1"
                    title="Close bit expansion"
                  >
                    ✕
                  </button>
                </div>
              </td>
            </tr>
          )}
        </thead>
        <tbody className="divide-y divide-border-subtle">
          {Array.from({ length: rowCount }, (_, ri) => (
            <tr key={ri}>
              <td className="pr-2 py-0.5 text-right text-content-secondary/40 select-none">
                {(startOffset + ri * RAW_BYTES_COLS).toString(16).padStart(4, "0").toUpperCase()}
              </td>
              {Array.from({ length: RAW_BYTES_COLS }, (_, ci) => {
                const local = ri * RAW_BYTES_COLS + ci;
                if (local >= bytes.length) {
                  return <td key={ci} className="px-1 py-0.5" />;
                }
                const offset = startOffset + local;
                const val = bytes[local];
                const isDelta = deltaSet.has(offset);
                const isNamed = namedOffsets.has(offset);
                const isHighlighted = highlightOffset === offset;
                const isDpad = dpadNibbles?.has(offset) ?? false;
                const isPaired = pairedOffsets?.has(offset) ?? false;
                const isSecondInPair = isPaired && (pairedOffsets?.has(offset - 1) ?? false);

                const baseStyle = isHighlighted
                  ? "ring-2 ring-accent bg-accent/10"
                  : isDelta
                    ? "bg-green-500/15 text-green-300 animate-pulse"
                    : isNamed && isDpad
                      ? "bg-purple-500/15 text-purple-300"
                      : isNamed
                        ? "bg-accent/10 text-accent"
                        : isPaired
                          ? "text-content-primary bg-amber-500/10 border border-amber-500/30 hover:bg-surface-tertiary"
                          : "text-content-primary hover:bg-surface-tertiary";
                const pairBorder =
                  isPaired && !isHighlighted && !isDelta
                    ? isSecondInPair
                      ? " border-l-0"
                      : " border-r-0"
                    : "";
                const pairOverlay =
                  !isHighlighted && !isDelta && isPaired && isNamed
                    ? " border border-amber-500/30" + (isSecondInPair ? " border-l-0" : " border-r-0")
                    : "";
                return (
                  <td
                    key={ci}
                    onClick={(e) => onCellClick(offset, e.currentTarget)}
                    className={`text-center ${(baseStyle + pairBorder + pairOverlay).trim()}`}
                    title={`Byte ${offset}: 0x${formatHex(val)}${isNamed ? (isDpad ? " (dpad)" : " (named)") : ""}${isDelta ? " (changed)" : ""}`}
                  >
                    {formatHex(val)}
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
      <div className="flex items-center gap-4 mt-2 text-[10px] text-content-secondary/50">
        <span className="flex items-center gap-1">
          <span className="inline-block w-2 h-2 rounded bg-green-500/30" /> Delta
        </span>
        <span className="flex items-center gap-1">
          <span className="inline-block w-2 h-2 rounded bg-accent/30" /> Named
        </span>
        <span className="flex items-center gap-1">
          <span className="inline-block w-2 h-2 rounded ring-1 ring-accent bg-accent/10" /> Selected
        </span>
        <span className="flex items-center gap-1">
          <span className="inline-block w-2 h-2 rounded bg-purple-500/30" /> Dpad
        </span>
        {pairedOffsets && pairedOffsets.size > 0 && (
          <span className="flex items-center gap-1">
            <span className="inline-block w-2 h-2 rounded border border-amber-500/50 bg-amber-500/10" /> 16-bit pair
          </span>
        )}
      </div>
    </div>
  );
}
