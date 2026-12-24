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
  if (!Number.isFinite(frameWidth) || !Number.isFinite(frameHeight) || frameWidth <= 0 || frameHeight <= 0) return null;

  const visible = boxes.filter((box) => box.confidence >= minConfidence);
  if (visible.length === 0) return null;

  const ar = frameWidth / frameHeight;
  const labelColor = "var(--color-accent, #e27500)";

  return (
    <div
      className="pointer-events-none absolute inset-0 h-full w-full flex items-center justify-center"
      style={{ containerType: "size" }}
      aria-hidden="true"
    >
      <div
        className="relative"
        style={{
          width: `min(100cqw, calc(100cqh * ${ar}))`,
          height: `min(100cqh, calc(100cqw / ${ar}))`,
        }}
      >
        <svg
          className="absolute inset-0 h-full w-full"
          viewBox={`0 0 ${frameWidth} ${frameHeight}`}
          preserveAspectRatio="xMidYMid meet"
        >
          {visible.map((box, index) => {
            const x = box.x * frameWidth;
            const y = box.y * frameHeight;
            const w = box.w * frameWidth;
            const h = box.h * frameHeight;
            const key = `${index}-${box.x}-${box.y}-${box.w}-${box.h}`;

            return (
              <rect
                key={key}
                x={x}
                y={y}
                width={w}
                height={h}
                fill="none"
                stroke={labelColor}
                strokeWidth={2}
                vectorEffect="non-scaling-stroke"
              />
            );
          })}
        </svg>
        {visible.map((box, index) => {
          if (box.label === undefined) return null;
          const key = `${index}-${box.x}-${box.y}-${box.w}-${box.h}-label`;

          return (
            <span
              key={key}
              className="absolute whitespace-nowrap text-[14px] leading-none"
              style={{
                color: labelColor,
                left: `${box.x * 100}%`,
                top: `max(14px, ${box.y * 100}%)`,
                transform: "translateY(-100%)",
              }}
            >
              {`${box.label} ${Math.round(box.confidence * 100)}%`}
            </span>
          );
        })}
      </div>
    </div>
  );
}
