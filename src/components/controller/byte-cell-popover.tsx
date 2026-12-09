import { useState, useRef, useEffect, useLayoutEffect } from "react";
import { HAT_NAMES } from "../../lib/constants";
import type { MappingType, DpadEncoding } from "../../lib/constants";
import { clampPopoverPosition } from "./popover-clamp";

interface ByteCellPopoverProps {
  offset: number;
  bitIndex?: number;
  currentName: string;
  currentMappingType: MappingType;
  suggestions: string[];
  byteValue: number;
  logicalMin: number;
  logicalMax: number;
  onSave: (name: string, mappingType: MappingType, bitIndex?: number, bitSize?: number, encoding?: DpadEncoding, directionBits?: Record<string, number>, logicalMin?: number, logicalMax?: number) => void;
  onExpandBits?: () => void;
  onClose: () => void;
  anchorRef: HTMLElement | null;
  nibbleValue?: number;
  currentBitSize?: number;
  currentEncoding?: DpadEncoding;
  currentDirectionBits?: Record<string, number>;
  nibbleLogicalMin?: number;
}

import { DpadArrows } from "./dpad-arrows";

export function ByteCellPopover({
  offset,
  bitIndex,
  currentName,
  currentMappingType,
  suggestions,
  byteValue,
  logicalMin,
  logicalMax,
  onSave,
  onExpandBits,
  onClose,
  anchorRef,
  nibbleValue,
  currentBitSize,
  currentEncoding,
  currentDirectionBits,
  nibbleLogicalMin,
}: ByteCellPopoverProps) {
  const isBit = bitIndex != null;
  const bitVal = isBit ? (byteValue >> bitIndex!) & 1 : 0;
  const [name, setName] = useState(currentName || (isBit ? "" : ""));
  const [mappingType, setMappingType] = useState<MappingType>(
    isBit
      ? (currentMappingType === "dpad" ? "dpad" : "button")
      : (currentMappingType || "axis")
  );
  const [encoding, setEncoding] = useState<DpadEncoding>(currentEncoding ?? "hat");
  const [directionBits, setDirectionBits] = useState<Record<string, number>>(currentDirectionBits ?? {});
  const [bitSize, setBitSize] = useState(currentBitSize ?? 8);
  const [dpadOffset, setDpadOffset] = useState(nibbleLogicalMin ?? (isBit ? 0 : logicalMin));
  const [showSuggestions, setShowSuggestions] = useState(false);
  const popoverRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, []);

  useEffect(() => {
    function handleClickOutside(e: MouseEvent) {
      if (popoverRef.current && !popoverRef.current.contains(e.target as Node)) {
        onClose();
      }
    }
    document.addEventListener("mousedown", handleClickOutside);
    return () => document.removeEventListener("mousedown", handleClickOutside);
  }, [onClose]);

  function handleKeyDown(e: React.KeyboardEvent) {
    if (e.key === "Enter") {
      onSave(name, mappingType, bitIndex, bitSize, mappingType === "dpad" ? encoding : undefined, mappingType === "dpad" && encoding === "bitfield" ? directionBits : undefined, mappingType === "dpad" ? dpadOffset : undefined, mappingType === "dpad" ? dpadOffset + 7 : undefined);
    } else if (e.key === "Escape") {
      onClose();
    }
  }

  const usedSuggestions = suggestions.filter((s) => s !== currentName);
  const dpadSuggestions = isBit ? HAT_NAMES : [];

  const [position, setPosition] = useState<{ top: number; left: number }>({ top: 0, left: 0 });

  useLayoutEffect(() => {
    const el = popoverRef.current;
    if (!anchorRef || !el) return;

    function place() {
      const node = popoverRef.current;
      if (!anchorRef || !node) return;
      const anchor = anchorRef.getBoundingClientRect();
      const box = node.getBoundingClientRect();
      const next = clampPopoverPosition(
        anchor,
        { width: box.width || 260, height: box.height || 0 },
        { width: window.innerWidth, height: window.innerHeight },
      );
      setPosition((prev) => (prev.top === next.top && prev.left === next.left ? prev : next));
    }

    place();
    const observer = new ResizeObserver(place);
    observer.observe(el);
    window.addEventListener("resize", place);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", place);
    };
  }, [anchorRef, mappingType, encoding, showSuggestions, isBit, bitSize, name]);

  return (
    <div
      ref={popoverRef}
      className="fixed z-[200] bg-surface-primary border border-border rounded-xl shadow-2xl p-4 w-[260px] max-w-[calc(100vw-1rem)] max-h-[calc(100vh-1rem)] overflow-y-auto"
      style={{ top: position.top, left: position.left }}
      onKeyDown={handleKeyDown}
    >
      <div className="text-xs text-content-secondary mb-2">
        {isBit ? (
          <>
            Byte <span className="font-mono text-content-primary">0x{offset.toString(16).padStart(2, "0").toUpperCase()}</span>
            {" \u00b7 "}bit <span className="font-mono text-content-primary">{bitIndex}</span>
            {" = "}<span className="font-mono text-content-primary">{bitVal}</span>
            {" \u00b7 nibble "}<span className="font-mono text-content-primary">0x{(nibbleValue ?? 0).toString(16).toUpperCase()}</span>
          </>
        ) : (
          <>
            Byte <span className="font-mono text-content-primary">0x{offset.toString(16).padStart(2, "0").toUpperCase()}</span>
            {" \u2014 "}value <span className="font-mono text-content-primary">0x{byteValue.toString(16).padStart(2, "0").toUpperCase()}</span>
          </>
        )}
      </div>
      <div className="text-[10px] text-content-secondary/60 mb-2">
        Observed range: [{logicalMin}, {logicalMax}]
      </div>

      {isBit && mappingType === "dpad" && nibbleValue !== undefined && (
        <DpadArrows nibble={nibbleValue} logicalMin={dpadOffset} logicalMax={dpadOffset + 7} />
      )}
      {isBit && mappingType === "dpad" && (
        <div className="flex items-center gap-3 mb-3 mt-1">
          <span className="text-xs text-content-secondary">Encoding:</span>
          <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
            <input
              type="radio"
              name={`dpad-enc-${offset}`}
              checked={encoding === "hat"}
              onChange={() => setEncoding("hat")}
              className="accent-accent"
            />
            Hat
          </label>
          <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
            <input
              type="radio"
              name={`dpad-enc-${offset}`}
              checked={encoding === "bitfield"}
              onChange={() => setEncoding("bitfield")}
              className="accent-accent"
            />
            Bitfield
          </label>
        </div>
      )}
      {isBit && mappingType === "dpad" && (
        <div className="flex items-center gap-3 mb-3">
          <span className="text-xs text-content-secondary">Offset:</span>
          <input
            type="number"
            value={dpadOffset}
            onChange={(e) => setDpadOffset(Math.max(0, Number(e.target.value) || 0))}
            className="w-16 bg-surface-secondary border border-border rounded px-1.5 py-0.5 text-xs font-mono text-content-primary outline-none focus:border-accent"
          />
          <span className="text-[10px] text-content-secondary/50">
            range [{dpadOffset}, {dpadOffset + 7}]
          </span>
        </div>
      )}
      {isBit && mappingType === "dpad" && encoding === "bitfield" && (
        <div className="grid grid-cols-2 gap-x-4 gap-y-1.5 mb-3">
          {(["dpad_up", "dpad_right", "dpad_down", "dpad_left"] as const).map((dir) => (
            <label
              key={dir}
              className="flex items-center justify-between text-xs text-content-secondary"
            >
              <span className="mr-2">{dir.replace("dpad_", "").charAt(0).toUpperCase() + dir.replace("dpad_", "").slice(1)}</span>
              <input
                type="number"
                min={0}
                max={7}
                value={directionBits[dir] ?? 0}
                onChange={(e) => setDirectionBits((prev) => ({ ...prev, [dir]: Math.min(7, Math.max(0, Number(e.target.value) || 0)) }))}
                className="w-14 bg-surface-secondary border border-border rounded px-1.5 py-0.5 text-xs font-mono text-content-primary outline-none focus:border-accent"
              />
            </label>
          ))}
        </div>
      )}

      <input
        ref={inputRef}
        type="text"
        value={name}
        onChange={(e) => setName(e.target.value)}
        onFocus={() => setShowSuggestions(true)}
        placeholder="Name this byte offset..."
        className="w-full bg-surface-secondary border border-border rounded-md px-2.5 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors placeholder:text-content-secondary/50 mb-2"
      />

      {showSuggestions && (usedSuggestions.length > 0 || (isBit && dpadSuggestions.length > 0)) && (
        <div className="mb-2 max-h-28 overflow-y-auto">
          <div className="text-[10px] text-content-secondary/40 uppercase tracking-wider mb-1">Suggestions</div>
          <div className="flex flex-wrap gap-1">
            {(isBit ? dpadSuggestions : usedSuggestions).map((s) => (
              <button
                key={s}
                type="button"
                onClick={() => { setName(s); setShowSuggestions(false); }}
                className="px-2 py-0.5 text-xs bg-surface-tertiary text-content-secondary hover:bg-accent/20 hover:text-accent rounded transition-colors"
              >
                {s}
              </button>
            ))}
          </div>
        </div>
      )}

      <div className="flex items-center gap-3 mb-3">
        {isBit ? (
          <>
            <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
              <input
                type="radio"
                name={`map-type-${offset}`}
                checked={mappingType === "button"}
                onChange={() => setMappingType("button")}
                className="accent-accent"
              />
              Button
            </label>
            <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
              <input
                type="radio"
                name={`map-type-${offset}`}
                checked={mappingType === "dpad"}
                onChange={() => setMappingType("dpad")}
                className="accent-accent"
              />
              Dpad
            </label>
          </>
        ) : (
          <>
            <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
              <input
                type="radio"
                name={`map-type-${offset}`}
                checked={mappingType === "axis"}
                onChange={() => {
                  setMappingType("axis");
                  setEncoding("hat");
                }}
                className="accent-accent"
              />
              Axis
            </label>
            <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
              <input
                type="radio"
                name={`map-type-${offset}`}
                checked={mappingType === "button"}
                onChange={() => {
                  setMappingType("button");
                  setEncoding("hat");
                }}
                className="accent-accent"
              />
              Button
            </label>
          </>
        )}
      </div>

      {!isBit && mappingType === "axis" && (
        <div className="flex items-center gap-3 mb-3">
          <span className="text-xs text-content-secondary">Bit size:</span>
          <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
            <input
              type="radio"
              name={`bitsize-${offset}`}
              checked={bitSize === 8}
              onChange={() => setBitSize(8)}
              className="accent-accent"
            />
            8-bit
          </label>
          <label className="flex items-center gap-1.5 text-xs text-content-secondary cursor-pointer">
            <input
              type="radio"
              name={`bitsize-${offset}`}
              checked={bitSize === 16}
              onChange={() => setBitSize(16)}
              className="accent-accent"
            />
            16-bit
          </label>
        </div>
      )}

        {!isBit && onExpandBits && (
          <button
            type="button"
            onClick={onExpandBits}
            className="w-full mb-2 rounded-md px-3 py-1.5 text-xs font-medium bg-surface-tertiary text-content-secondary hover:bg-accent/20 hover:text-accent transition-colors border border-border/50"
          >
            Expand Bits
          </button>
        )}

      <div className="flex items-center gap-2">
        <button
          type="button"
          onClick={() => onSave(name, mappingType, bitIndex, bitSize, mappingType === "dpad" ? encoding : undefined, mappingType === "dpad" && encoding === "bitfield" ? directionBits : undefined, mappingType === "dpad" ? dpadOffset : undefined, mappingType === "dpad" ? dpadOffset + 7 : undefined)}
          className="flex-1 rounded-md px-3 py-1.5 text-xs font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
        >
          Save
        </button>
        <button
          type="button"
          onClick={onClose}
          className="flex-1 rounded-md px-3 py-1.5 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
        >
          Cancel
        </button>
      </div>
    </div>
  );
}
