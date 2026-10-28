import { useRef, useState, useCallback } from "react";
import type { BezierParams, CurveType } from "../../lib/constants";
import { evaluateBezier } from "../../lib/bezier-math";

interface BezierCurveEditorProps {
  value: BezierParams;
  onChange: (params: BezierParams) => void;
  curveType?: CurveType;
  size?: number;
  disabled?: boolean;
  axisLabel?: string;
}

const PADDING = 24;
const HANDLE_RADIUS = 6;
const HIT_RADIUS = 12;
const MIN_SIZE = 120;

export function BezierCurveEditor({
  value,
  onChange,
  curveType = "Bezier",
  size = 200,
  disabled = false,
  axisLabel,
}: BezierCurveEditorProps) {
  const svgRef = useRef<SVGSVGElement>(null);
  const draggingRef = useRef<"p1" | "p2" | null>(null);
  const [hoveredHandle, setHoveredHandle] = useState<"p1" | "p2" | null>(null);
  const [dragging, setDragging] = useState<"p1" | "p2" | null>(null);

  const totalSize = Math.max(size, MIN_SIZE);
  const area = totalSize - PADDING * 2;
  const isActive = curveType === "Bezier" && !disabled;

  const toSvgX = useCallback((mathX: number) => PADDING + mathX * area, [area]);
  const toSvgY = useCallback((mathY: number) => PADDING + (1 - mathY) * area, [area]);

  const handlePointerDown = useCallback((e: React.PointerEvent) => {
    if (!isActive) return;
    const svg = svgRef.current;
    if (!svg) return;
    const target = e.target as Element;
    const handle = target.closest("[data-handle]")?.getAttribute("data-handle");
    if (handle !== "p1" && handle !== "p2") return;
    e.preventDefault();
    svg.setPointerCapture(e.pointerId);
    draggingRef.current = handle;
    setDragging(handle);
  }, [isActive]);

  const handlePointerMove = useCallback((e: React.PointerEvent) => {
    const handle = draggingRef.current;
    if (!handle) return;
    const svg = svgRef.current;
    if (!svg) return;
    const rect = svg.getBoundingClientRect();
    let mathX = (e.clientX - rect.left - PADDING) / area;
    let mathY = 1 - (e.clientY - rect.top - PADDING) / area;
    mathX = Math.max(0, Math.min(1, mathX));
    mathY = Math.max(0, Math.min(1, mathY));

    const next = { ...value };
    if (handle === "p1") {
      next.x1 = Math.min(mathX, next.x2);
      next.y1 = mathY;
    } else {
      next.x2 = Math.max(mathX, next.x1);
      next.y2 = mathY;
    }
    onChange(next);
  }, [value, onChange, area]);

  const handlePointerUp = useCallback((e: React.PointerEvent) => {
    const svg = svgRef.current;
    if (svg && draggingRef.current) {
      svg.releasePointerCapture(e.pointerId);
    }
    draggingRef.current = null;
    setDragging(null);
  }, []);

  const p1x = toSvgX(value.x1);
  const p1y = toSvgY(value.y1);
  const p2x = toSvgX(value.x2);
  const p2y = toSvgY(value.y2);

  const preview = evaluateBezier(0.5, value);
  const previewStr = preview.toFixed(3);

  const gridLines = [0, 0.25, 0.5, 0.75, 1];

  const cursorStyle = isActive ? (dragging ? "grabbing" : "default") : "default";

  return (
    <div className="flex flex-col items-center gap-1 select-none">
      {axisLabel && (
        <span className="text-xs text-content-secondary/60 font-medium self-start ml-1 mb-0.5">{axisLabel}</span>
      )}
      <svg
        ref={svgRef}
        width={totalSize}
        height={totalSize}
        className={`touch-none rounded-lg outline-none ${isActive ? "cursor-default" : "opacity-50"} ${cursorStyle}`}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        style={{ cursor: cursorStyle }}
      >
        <rect width={totalSize} height={totalSize} rx={8} fill="none" className="text-border" stroke="currentColor" strokeWidth="1" />

        {/* Background grid */}
        {gridLines.map((v) => (
          <g key={`grid-v-${v}`}>
            <line
              x1={toSvgX(v)} y1={PADDING}
              x2={toSvgX(v)} y2={PADDING + area}
              stroke="currentColor" strokeWidth="0.5" strokeDasharray="3 3"
              className="text-border/50"
            />
            <text x={toSvgX(v)} y={totalSize - 4} textAnchor="middle" fontSize="9" className="fill-content-secondary/50">
              {v.toFixed(2)}
            </text>
          </g>
        ))}
        {gridLines.map((v) => (
          <g key={`grid-h-${v}`}>
            <line
              x1={PADDING} y1={toSvgY(v)}
              x2={PADDING + area} y2={toSvgY(v)}
              stroke="currentColor" strokeWidth="0.5" strokeDasharray="3 3"
              className="text-border/50"
            />
            <text x={10} y={toSvgY(v) + 3} textAnchor="start" fontSize="9" className="fill-content-secondary/50">
              {v.toFixed(2)}
            </text>
          </g>
        ))}

        {/* Identity line (y=x) */}
        <line
          x1={PADDING} y1={PADDING + area}
          x2={PADDING + area} y2={PADDING}
          stroke="currentColor" strokeWidth="0.5" strokeDasharray="2 4"
          className="text-content-secondary/30"
        />

        {/* Bezier curve path using C command */}
        <path
          d={`M ${PADDING},${PADDING + area} C ${p1x},${p1y} ${p2x},${p2y} ${PADDING + area},${PADDING}`}
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          strokeLinecap="round"
          className={isActive ? "text-accent-light" : "text-content-secondary/50"}
        />

        {/* P1 handle */}
        {isActive && (
          <g
            data-handle="p1"
            style={{ cursor: dragging === "p1" ? "grabbing" : "grab" }}
          >
            <circle
              data-handle="p1"
              cx={p1x} cy={p1y} r={HIT_RADIUS}
              fill="transparent"
              onPointerEnter={() => setHoveredHandle("p1")}
              onPointerLeave={() => setHoveredHandle(null)}
            />
            <circle
              data-handle="p1"
              cx={p1x} cy={p1y} r={HANDLE_RADIUS}
              fill="currentColor"
              className={`transition-colors ${hoveredHandle === "p1" || dragging === "p1" ? "text-accent-light" : "text-content-secondary"}`}
              strokeWidth={2}
              stroke={hoveredHandle === "p1" || dragging === "p1" ? "white" : "transparent"}
            />
          </g>
        )}

        {/* P2 handle (rendered after P1 so it gets pointer priority) */}
        {isActive && (
          <g
            data-handle="p2"
            style={{ cursor: dragging === "p2" ? "grabbing" : "grab" }}
          >
            <circle
              data-handle="p2"
              cx={p2x} cy={p2y} r={HIT_RADIUS}
              fill="transparent"
              onPointerEnter={() => setHoveredHandle("p2")}
              onPointerLeave={() => setHoveredHandle(null)}
            />
            <circle
              data-handle="p2"
              cx={p2x} cy={p2y} r={HANDLE_RADIUS}
              fill="currentColor"
              className={`transition-colors ${hoveredHandle === "p2" || dragging === "p2" ? "text-accent-light" : "text-content-secondary"}`}
              strokeWidth={2}
              stroke={hoveredHandle === "p2" || dragging === "p2" ? "white" : "transparent"}
            />
          </g>
        )}
      </svg>

      {/* Status line */}
      {isActive && (
        <div className="flex items-center gap-2 text-xs text-content-secondary/70">
          <span>P1({value.x1.toFixed(2)},{value.y1.toFixed(2)})</span>
          <span className="opacity-40">|</span>
          <span>P2({value.x2.toFixed(2)},{value.y2.toFixed(2)})</span>
          <span className="opacity-40">|</span>
          <span>0.5 → {previewStr}</span>
        </div>
      )}

      {!isActive && (
        <div className="text-xs text-content-secondary/40 mt-1">
          Select "Bezier" to edit curve
        </div>
      )}
    </div>
  );
}
