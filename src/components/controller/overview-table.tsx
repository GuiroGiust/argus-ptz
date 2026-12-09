import type { ByteDelta, MappingType, DpadEncoding } from "../../lib/constants";

interface NamedAxisEntry {
  offset: number;
  bitIndex?: number;
  name: string;
  value: number;
  logicalMin: number;
  logicalMax: number;
  mappingType: MappingType;
  inverted: boolean;
  bitSize?: number;
  encoding?: DpadEncoding;
  directionBits?: Record<string, number>;
}

interface OverviewTableProps {
  namedAxes: Record<number, { name: string; logicalMin: number; logicalMax: number; mappingType: MappingType; inverted: boolean; bitIndex?: number; bitSize?: number; encoding?: DpadEncoding; directionBits?: Record<string, number> }>;
  namedBits: Record<string, { name: string; inverted: boolean }>;
  bytes: number[];
  deltas: ByteDelta[];
  onRemove: (offset: number, bitIndex?: number) => void;
  onSelect: (offset: number, bitIndex?: number) => void;
  onToggleInvert: (offset: number, bitIndex?: number) => void;
}

export function OverviewTable({ namedAxes, namedBits, bytes, deltas, onRemove, onSelect, onToggleInvert }: OverviewTableProps) {
  const deltaSet = new Set(deltas.filter((d) => d.is_active).map((d) => d.offset));

  const byteEntries: NamedAxisEntry[] = Object.entries(namedAxes)
    .map(([offsetStr, def]) => {
      const offset = Number(offsetStr);
      const bitSize = def.bitSize ?? 8;
      const value = (() => {
        const raw = bitSize > 8
          ? (bytes[offset] ?? 0) | ((bytes[offset + 1] ?? 0) << 8)
          : (bytes[offset] ?? 0);
        if (def.logicalMin < 0) {
          return bitSize > 8 ? ((raw << 16) >> 16) : ((raw << 24) >> 24);
        }
        return raw;
      })();
      return {
        offset,
        name: def.name,
        value,
        logicalMin: def.logicalMin,
        logicalMax: def.logicalMax,
        mappingType: def.mappingType,
        inverted: def.inverted,
        bitIndex: def.bitIndex,
        bitSize,
        encoding: def.encoding,
        directionBits: def.directionBits,
      };
    });

  const bitEntries: NamedAxisEntry[] = Object.entries(namedBits)
    .map(([key, def]) => {
      const [offsetStr, bitIdx] = key.split(":");
      const offset = Number(offsetStr);
      const bit = Number(bitIdx);
      const byteVal = bytes[offset] ?? 0;
      const bitVal = (byteVal >> bit) & 1;
      return {
        offset,
        bitIndex: bit,
        name: def.name,
        value: bitVal,
        logicalMin: 0,
        logicalMax: 1,
        mappingType: "button",
        inverted: def.inverted,
      };
    });

  const entries = [...byteEntries, ...bitEntries].sort((a, b) => {
    if (a.offset !== b.offset) return a.offset - b.offset;
    return (a.bitIndex ?? 0) - (b.bitIndex ?? 0);
  });

  const totalBytes = bytes.length;
  const namedCount = entries.length;

  if (entries.length === 0) {
    return (
      <div className="text-sm text-content-secondary/60 text-center py-6">
        No byte offsets named yet. Click a cell in the grid above to name it.
      </div>
    );
  }

  return (
    <div className="bg-surface-secondary rounded-lg border border-border overflow-x-auto">
      <table className="w-full text-xs">
        <thead>
          <tr className="bg-surface-secondary text-content-secondary uppercase tracking-wider">
            <th className="text-left px-3 py-2 font-medium">Name</th>
            <th className="text-left px-3 py-2 font-medium">Type</th>
            <th className="text-left px-3 py-2 font-medium">Offset</th>
            <th className="text-left px-3 py-2 font-medium">Value</th>
            <th className="text-left px-3 py-2 font-medium">Range</th>
            <th className="text-left px-3 py-2 font-medium">Live</th>
            <th className="text-center px-2 py-2 font-medium">Inv</th>
            <th className="w-10" />
          </tr>
        </thead>
        <tbody className="divide-y divide-border/50">
          {entries.map((e) => {
            const isBit = e.bitIndex != null;
            const isDpad = e.mappingType === "dpad";
            const isBitfieldDpad = isDpad && e.encoding === "bitfield";
            const nibble = isDpad && !isBitfieldDpad && e.bitIndex != null ? (e.value >> e.bitIndex) & 0x0F : -1;
            const dpadDir = (() => {
              if (nibble < e.logicalMin || nibble > e.logicalMax) return null;
              const adj = nibble - e.logicalMin;
              return adj >= 0 && adj < 8 ? ["N", "NE", "E", "SE", "S", "SW", "W", "NW"][adj] : "-";
            })();
            const effectiveMax = e.logicalMin >= 0 && e.bitSize && e.bitSize >= 16
              ? Math.max(e.logicalMax, Math.pow(2, e.bitSize) - 1)
              : e.logicalMax;
            const range = Math.max(1, effectiveMax - e.logicalMin);
            const normalized = Math.max(0, Math.min(1, (e.value - e.logicalMin) / range));
            const isActive = deltaSet.has(e.offset);

            return (
              <tr
                key={isBit ? `${e.offset}:${e.bitIndex}` : e.offset}
                onClick={() => onSelect(e.offset, e.bitIndex)}
                className="hover:bg-surface-tertiary/40 transition-colors cursor-pointer"
              >
                <td className="px-3 py-2 font-mono text-accent">{e.name}</td>
                <td className="px-3 py-2 text-xs text-content-secondary/60">
                  {isBitfieldDpad
                    ? <><span className="text-accent">bitfield</span></>
                    : e.mappingType === "dpad"
                      ? `dpad${e.bitIndex != null ? ` bits ${e.bitIndex}-${e.bitIndex + 3}` : ""}`
                      : isBit ? `bit${e.bitIndex}`
                      : e.bitSize && e.bitSize > 8
                        ? <><span className="text-accent">16bit</span> <span className="text-content-secondary/40">{e.mappingType}</span></>
                        : e.mappingType}
                </td>
                <td className="px-3 py-2 font-mono text-content-secondary">
                  0x{e.offset.toString(16).padStart(2, "0").toUpperCase()}
                  {!isDpad && isBit && <span className="text-content-secondary/40">.{e.bitIndex}</span>}
                </td>
                <td className="px-3 py-2 font-mono text-content-primary">
                  {isBitfieldDpad && e.directionBits
                    ? (["dpad_up", "dpad_right", "dpad_down", "dpad_left"] as const).map((dir) => {
                        const bit = e.directionBits![dir];
                        const active = bit != null && ((bytes[e.offset] ?? 0) >> bit) & 1;
                        const label = dir.replace("dpad_", "").charAt(0).toUpperCase();
                        return (
                          <span key={dir} className={`mr-1.5 ${active ? "text-green-400" : "text-content-secondary/40"}`}>
                            {label}:{active ? "1" : "0"}
                          </span>
                        );
                      })
                    : isDpad
                      ? (dpadDir ?? "-")
                      : isBit
                        ? (e.value ? "1" : "0")
                        : e.bitSize && e.bitSize > 8
                          ? `0x${e.value.toString(16).padStart(4, "0").toUpperCase()}`
                          : `0x${e.value.toString(16).padStart(2, "0").toUpperCase()}`}
                  <span className={`ml-1 ${isActive ? "text-green-400" : "invisible"}`}>●</span>
                </td>
                <td className="px-3 py-2 font-mono text-content-secondary text-[10px]">
                  {e.mappingType === "axis" ? "[-1,1]" : `[${e.logicalMin},${e.logicalMax}]`}
                </td>
                <td className="px-3 py-2">
                  {isBitfieldDpad && e.directionBits ? (
                    <div className="flex items-center gap-1">
                      {(["dpad_up", "dpad_right", "dpad_down", "dpad_left"] as const).map((dir) => {
                        const bit = e.directionBits![dir];
                        const active = bit != null && ((bytes[e.offset] ?? 0) >> bit) & 1;
                        const label = dir.replace("dpad_", "").charAt(0).toUpperCase();
                        return (
                          <span
                            key={dir}
                            className={[
                              "inline-block w-5 h-5 text-[9px] font-mono text-center leading-5 rounded",
                              active ? "bg-green-500/20 text-green-300" : "bg-surface-tertiary text-content-secondary/40",
                            ].join(" ")}
                          >
                            {label}
                          </span>
                        );
                      })}
                    </div>
                  ) : isDpad ? (
                    (() => {
                      const idle = nibble < e.logicalMin || nibble > e.logicalMax;
                      const adjusted = idle ? 0 : nibble - e.logicalMin;
                      const ad: [boolean, boolean, boolean, boolean] = [false, false, false, false];
                      if (!idle) {
                        ad[0] = adjusted === 0 || adjusted === 1 || adjusted === 7;
                        ad[1] = adjusted >= 1 && adjusted <= 3;
                        ad[2] = adjusted >= 3 && adjusted <= 5;
                        ad[3] = adjusted >= 5 && adjusted <= 7;
                      }
                      const arrows = ["M8 2L3 10h10z", "M14 8L6 3v10z", "M8 14L3 6h10z", "M2 8L10 3v10z"];
                      return (
                        <div className="flex items-center gap-0.5">
                          {arrows.map((d, i) => (
                            <svg key={i} viewBox="0 0 16 16" className="w-3 h-3">
                              <path
                                d={d}
                                fill={ad[i] ? "#22c55e" : "#4b5563"}
                                className={ad[i] ? "drop-shadow-[0_0_4px_rgba(34,197,94,0.6)]" : ""}
                              />
                            </svg>
                          ))}
                        </div>
                      );
                    })()
                  ) : isBit ? (
                    (() => {
                      const active = e.inverted ? !e.value : e.value;
                      return (
                        <span className={[
                          "inline-block px-1.5 py-0.5 text-[10px] font-mono rounded",
                          active ? "bg-green-500/20 text-green-300" : "bg-surface-tertiary text-content-secondary/50",
                        ].join(" ")}>
                          {active ? "ON" : "OFF"}
                        </span>
                      );
                    })()
                  ) : (
                    <div className="w-20 h-2 bg-surface-tertiary rounded-full overflow-hidden">
                      <div
                        className="h-full bg-accent rounded-full transition-all duration-100"
                        style={{ width: `${(e.inverted ? 1 - normalized : normalized) * 100}%` }}
                      />
                    </div>
                  )}
                </td>
                <td className="px-3 py-2 text-center">
                  <input
                    type="checkbox"
                    checked={e.inverted}
                    onChange={(ev) => { ev.stopPropagation(); onToggleInvert(e.offset, e.bitIndex); }}
                    onClick={(ev) => ev.stopPropagation()}
                    className="accent-accent cursor-pointer"
                    title={e.mappingType === "dpad" ? "Invert dpad direction" : isBit ? "Invert button state" : "Invert axis value"}
                  />
                </td>
                <td className="px-3 py-2">
                  <button
                    type="button"
                    onClick={(ev) => { ev.stopPropagation(); onRemove(e.offset, e.bitIndex); }}
                    className="text-content-secondary/40 hover:text-red-400 transition-colors"
                    title="Remove mapping"
                  >
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" className="h-3.5 w-3.5">
                      <path d="M7 7l10 10M17 7l-10 10" />
                    </svg>
                  </button>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      <div className="px-3 py-1.5 text-[10px] text-content-secondary/40 border-t border-border/50">
        {namedCount} named / {totalBytes} total bytes
      </div>
    </div>
  );
}
