interface AxisValueIndicatorProps {
  value: number;
  label: string;
}

const BAR_WIDTH = 72;
const BAR_HEIGHT = 4;

export function AxisValueIndicator({ value, label }: AxisValueIndicatorProps) {
  const clamped = Math.max(-1, Math.min(1, value));
  const center = BAR_WIDTH / 2;

  const fillWidth = Math.abs(clamped) * center;
  const fillX = clamped >= 0 ? center : center - fillWidth;

  const dotX = center + clamped * center;

  const isActive = clamped !== 0;

  return (
    <div className="flex items-center gap-1.5 shrink-0" title={`${label}: ${clamped.toFixed(3)}`}>
      <svg width={BAR_WIDTH} height={16} className="overflow-visible">
        <line
          x1={4} y1={8}
          x2={BAR_WIDTH - 4} y2={8}
          stroke="currentColor"
          strokeWidth={BAR_HEIGHT}
          strokeLinecap="round"
          className="text-border/60"
        />

        {isActive && (
          <line
            x1={center} y1={8}
            x2={fillX} y2={8}
            stroke="currentColor"
            strokeWidth={BAR_HEIGHT}
            strokeLinecap="round"
            className={clamped > 0 ? "text-accent" : "text-content-secondary"}
          />
        )}

        <circle
          cx={dotX}
          cy={8}
          r={4}
          fill="currentColor"
          className={`transition-colors ${isActive ? "text-accent-light" : "text-content-secondary/40"}`}
          stroke="currentColor"
          strokeWidth={1.5}
        />
      </svg>

      <span className={`text-xs font-mono w-10 text-right tabular-nums ${isActive ? "text-content-primary" : "text-content-secondary/40"}`}>
        {clamped >= 0 ? "+" : ""}{clamped.toFixed(2)}
      </span>
    </div>
  );
}
