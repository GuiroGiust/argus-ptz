import type { ReactElement } from "react";

/** Normalised 0..1 of the source frame; x,y = top-left corner, w,h = size. */
export interface TrackingBox {
  x: number;
  y: number;
  w: number;
  h: number;
  confidence: number;
  label?: string;
}

export interface TrackingOverlayProps {
  boxes: readonly TrackingBox[];
  frameWidth: number;
  frameHeight: number;
  minConfidence: number;
  enabled: boolean;
}

export function TrackingOverlay(props: TrackingOverlayProps): ReactElement | null {
  const { boxes, frameWidth, frameHeight, minConfidence, enabled } = props;

  if (!enabled) return null;

  const visible = boxes.filter((box) => box.confidence >= minConfidence);
  if (visible.length === 0) return null;

  return (
    <svg
      className="pointer-events-none absolute inset-0 h-full w-full"
      viewBox={`0 0 ${frameWidth} ${frameHeight}`}
      preserveAspectRatio="xMidYMid meet"
      aria-hidden="true"
    >
      {visible.map((box, index) => {
        const x = box.x * frameWidth;
        const y = box.y * frameHeight;
        const w = box.w * frameWidth;
        const h = box.h * frameHeight;
        const textY = y >= 14 ? y - 4 : y + 14;
        const key = `${index}-${box.x}-${box.y}-${box.w}-${box.h}`;

        return (
          <g key={key}>
            <rect
              x={x}
              y={y}
              width={w}
              height={h}
              fill="none"
              stroke="var(--color-accent, #e27500)"
              strokeWidth={2}
              vectorEffect="non-scaling-stroke"
            />
            {box.label !== undefined && (
              <text
                x={x}
                y={textY}
                fill="var(--color-accent, #e27500)"
                fontSize={14}
              >
                {`${box.label} ${Math.round(box.confidence * 100)}%`}
              </text>
            )}
          </g>
        );
      })}
    </svg>
  );
}
