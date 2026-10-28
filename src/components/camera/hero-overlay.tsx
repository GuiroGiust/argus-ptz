import type { GridOverlay, MarginOverlay } from "../../stores/ui-store";

interface HeroOverlayProps {
  grid: GridOverlay;
  margin: MarginOverlay;
  videoWidth?: number;
  videoHeight?: number;
}

const LINE_COLOR = "rgba(255,255,255,0.4)";
const LINE_WIDTH = 0.1;

function ThirdsGrid() {
  return (
    <svg viewBox="0 0 100 100" preserveAspectRatio="none" className="absolute inset-0 w-full h-full">
      <line x1="33.33" y1="0" x2="33.33" y2="100" stroke={LINE_COLOR} strokeWidth={LINE_WIDTH} />
      <line x1="66.67" y1="0" x2="66.67" y2="100" stroke={LINE_COLOR} strokeWidth={LINE_WIDTH} />
      <line x1="0" y1="33.33" x2="100" y2="33.33" stroke={LINE_COLOR} strokeWidth={LINE_WIDTH} />
      <line x1="0" y1="66.67" x2="100" y2="66.67" stroke={LINE_COLOR} strokeWidth={LINE_WIDTH} />
    </svg>
  );
}

function PhiGrid() {
  return (
    <svg viewBox="0 0 100 100" preserveAspectRatio="none" className="absolute inset-0 w-full h-full">
      <line x1="38.2" y1="0" x2="38.2" y2="100" stroke={LINE_COLOR} strokeWidth={LINE_WIDTH} />
      <line x1="61.8" y1="0" x2="61.8" y2="100" stroke={LINE_COLOR} strokeWidth={LINE_WIDTH} />
      <line x1="0" y1="38.2" x2="100" y2="38.2" stroke={LINE_COLOR} strokeWidth={LINE_WIDTH} />
      <line x1="0" y1="61.8" x2="100" y2="61.8" stroke={LINE_COLOR} strokeWidth={LINE_WIDTH} />
    </svg>
  );
}

function TriangleGrid() {
  const c = LINE_COLOR;
  const w = LINE_WIDTH;
  return (
    <svg viewBox="0 0 100 100" preserveAspectRatio="none" className="absolute inset-0 w-full h-full">
      <line x1="0" y1="0" x2="100" y2="100" stroke={c} strokeWidth={w} />
      <line x1="100" y1="0" x2="0" y2="100" stroke={c} strokeWidth={w} />
      <line x1="0" y1="0" x2="100" y2="50" stroke={c} strokeWidth={w} />
      <line x1="100" y1="0" x2="0" y2="50" stroke={c} strokeWidth={w} />
      <line x1="0" y1="100" x2="100" y2="50" stroke={c} strokeWidth={w} />
      <line x1="100" y1="100" x2="0" y2="50" stroke={c} strokeWidth={w} />
    </svg>
  );
}

function MarginSafeAreas({ pct }: { pct: number }) {
  const titleSafe = pct / 2;
  return (
    <div className="absolute inset-0">
      {/* Outer darkened band — Action Safe boundary */}
      <div
        className="absolute inset-0 bg-black/30"
        style={{
          clipPath: `polygon(0 0, 100% 0, 100% 100%, 0 100%, 0 0, ${pct}% ${pct}%, ${pct}% ${100 - pct}%, ${100 - pct}% ${100 - pct}%, ${100 - pct}% ${pct}%, ${pct}% ${pct}%)`,
        }}
      />
      {/* Action Safe border */}
      <div
        className="absolute border border-dashed border-white/40"
        style={{
          top: `${pct}%`,
          left: `${pct}%`,
          right: `${pct}%`,
          bottom: `${pct}%`,
        }}
      />
      {/* Title Safe border */}
      <div
        className="absolute border border-dashed border-white/25"
        style={{
          top: `${titleSafe}%`,
          left: `${titleSafe}%`,
          right: `${titleSafe}%`,
          bottom: `${titleSafe}%`,
        }}
      />
      {/* Corner labels — Action Safe */}
      <span
        className="absolute text-[8px] text-white/50 font-medium"
        style={{ top: `calc(${pct}% + 2px)`, left: `calc(${pct}% + 4px)` }}
      >
        Action Safe
      </span>
      {/* Corner labels — Title Safe */}
      <span
        className="absolute text-[8px] text-white/35 font-medium"
        style={{ top: `calc(${titleSafe}% + 2px)`, left: `calc(${titleSafe}% + 4px)` }}
      >
        Title Safe
      </span>
    </div>
  );
}

export function HeroOverlay({ grid, margin, videoWidth, videoHeight }: HeroOverlayProps) {
  const hasGrid = grid !== "none";
  const hasMargin = margin !== "none";

  if (!hasGrid && !hasMargin) return null;
  if (!videoWidth || !videoHeight) return null;

  const ar = videoWidth / videoHeight;

  return (
    <div
      className="absolute inset-0 pointer-events-none z-10 flex items-center justify-center"
      style={{ containerType: 'size' }}
    >
      <div
        className="relative"
        style={{
          width: `min(100cqw, calc(100cqh * ${ar}))`,
          height: `min(100cqh, calc(100cqw / ${ar}))`,
        }}
      >
        {hasGrid && (
          <div className="absolute inset-0">
            {grid === "thirds" && <ThirdsGrid />}
            {grid === "phi" && <PhiGrid />}
            {grid === "triangle" && <TriangleGrid />}
          </div>
        )}
        {hasMargin && <MarginSafeAreas pct={Number(margin)} />}
      </div>
    </div>
  );
}
