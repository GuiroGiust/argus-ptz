import { useCallback, useMemo, useRef, useState } from "react";
import { clampStickVector, zoomFromNormalizedTrackY } from "../../lib/joystick-math";

interface JoystickPreviewProps {
  pan: number;
  tilt: number;
  onMove: (pan: number, tilt: number) => void;
  onRelease: () => void;
  /**
   * Pan/tilt speed multiplier 0..1 (bowl speed bar).
   * Falls back to `sensitivity` when omitted.
   */
  panTiltSpeed?: number;
  /**
   * Zoom speed multiplier 0..1 (zoom track speed bar).
   * Falls back to `sensitivity` when omitted.
   */
  zoomSpeed?: number;
  /**
   * Mouse/keyboard default speed when controller speed axes are idle.
   * Also drives both bars if panTiltSpeed/zoomSpeed are not set.
   */
  sensitivity?: number;
  onSensitivityChange?: (value: number) => void;
  /** Hide the Speed slider (e.g. live controller-only preview in remap). */
  hideSpeedSlider?: boolean;
  size?: number;
  disabled?: boolean;
  zoom?: number;
  onZoom?: (value: number) => void;
  /** Show zoom track/thumb even without onZoom (read-only live preview). */
  showZoom?: boolean;
}

interface PointerValues {
  pan: number;
  tilt: number;
}

const BOWL_SIZE = 160;
const STICK_RADIUS = 16;
const BOWL_RADIUS = 60;
/** Thumb radii (doubled from prior 3.5 / 4.5). */
const ZOOM_THUMB_R = 7;
const ZOOM_THUMB_R_ACTIVE = 9;
/** Track wide enough for the thumb (+ stroke margin). */
const ZOOM_BAR_WIDTH = Math.ceil(ZOOM_THUMB_R_ACTIVE * 2 + 4);
const ZOOM_SPEED_STROKE = 2.5;
/** Vertical pad so the thumb is not clipped at T/W ends. */
const PAD = ZOOM_THUMB_R_ACTIVE + 2;

export function JoystickPreview({
  pan,
  tilt,
  onMove,
  onRelease,
  panTiltSpeed,
  zoomSpeed,
  sensitivity = 0.5, // DEFAULT_SPEED_MULTIPLIER
  onSensitivityChange,
  hideSpeedSlider = false,
  size = BOWL_SIZE,
  disabled = false,
  zoom = 0,
  onZoom,
  showZoom = true,
}: JoystickPreviewProps) {
  const [dragging, setDragging] = useState(false);
  const [hover, setHover] = useState(false);
  const [zoomDragging, setZoomDragging] = useState(false);
  const [zoomHover, setZoomHover] = useState(false);
  const svgRef = useRef<SVGSVGElement>(null);
  const dragModeRef = useRef<"stick" | "zoom" | null>(null);

  const center = size / 2;
  // Scale bowl to the requested size (previews use size=120; default is 160).
  const bowlRadius = (size / BOWL_SIZE) * BOWL_RADIUS;
  const stickRadius = (size / BOWL_SIZE) * STICK_RADIUS;

  // Clamp multipliers to [0, 1] for bar length (controller axes may be signed).
  const panTiltSpeedVal = Math.max(
    0,
    Math.min(1, Math.abs(panTiltSpeed ?? sensitivity)),
  );
  const zoomSpeedVal = Math.max(0, Math.min(1, Math.abs(zoomSpeed ?? sensitivity)));

  const zoomUi = showZoom || onZoom != null;
  const totalWidth = size + (zoomUi ? ZOOM_BAR_WIDTH + PAD : 0);

  const zoomBarX = size + PAD;
  const zoomBarCenterX = zoomBarX + ZOOM_BAR_WIDTH / 2;
  const zoomBarTop = PAD;
  const zoomBarBottom = size - PAD;
  const zoomBarHalf = (zoomBarBottom - zoomBarTop) / 2;
  const zoomBarMid = (zoomBarTop + zoomBarBottom) / 2;

  const zoomClamped = Math.max(-1, Math.min(1, zoom));
  // Thumb = Zoom *command* (-1 wide … +1 tele). Snaps to mid on release.
  const zoomThumbY = zoomBarMid - zoomClamped * zoomBarHalf;
  // Zoom *speed multiplier* bar length from controller zoom_speed (or sensitivity).
  const zoomTrackInner = zoomBarBottom - zoomBarTop - 4;
  const zoomSpeedLen = zoomSpeedVal * zoomTrackInner;
  const zoomSpeedY1 = zoomBarBottom - 2;
  const zoomSpeedY2 = zoomSpeedY1 - zoomSpeedLen;

  // SVG Y grows downward; map +tilt to visual UP so live values match the stick.
  const stickPosition = useMemo(
    () => ({
      x: center + pan * bowlRadius,
      y: center - tilt * bowlRadius,
    }),
    [center, pan, tilt, bowlRadius],
  );

  const pointerToValues = useCallback(
    (clientX: number, clientY: number): PointerValues => {
      const svg = svgRef.current;
      if (!svg) return { pan: 0, tilt: 0 };
      const rect = svg.getBoundingClientRect();
      const cx = rect.left + rect.width * (center / totalWidth);
      const cy = rect.top + rect.height / 2;
      const dx = (clientX - cx) / bowlRadius;
      // Invert screen Y so dragging up produces +tilt
      const dy = (cy - clientY) / bowlRadius;
      return clampStickVector(dx, dy);
    },
    [bowlRadius, center, totalWidth],
  );

  function clientYToZoom(clientY: number): number {
    const svg = svgRef.current;
    if (!svg) return 0;
    const rect = svg.getBoundingClientRect();
    const svgY = clientY - rect.top;
    const normalized = (svgY - zoomBarMid) / zoomBarHalf;
    return zoomFromNormalizedTrackY(normalized);
  }

  function handlePointerDown(e: React.PointerEvent) {
    if (disabled) return;
    const svg = svgRef.current;
    if (!svg) return;
    const target = e.target as Element;
    const zone = target.closest("[data-zone]")?.getAttribute("data-zone");
    e.preventDefault();
    svg.setPointerCapture(e.pointerId);
    if (zone === "zoom" && onZoom) {
      dragModeRef.current = "zoom";
      setZoomDragging(true);
      const v = clientYToZoom(e.clientY);
      onZoom(v);
    } else {
      dragModeRef.current = "stick";
      setDragging(true);
      const v = pointerToValues(e.clientX, e.clientY);
      onMove(v.pan, v.tilt);
    }
  }

  function handlePointerMove(e: React.PointerEvent) {
    const mode = dragModeRef.current;
    if (!mode || disabled) return;
    if (mode === "zoom" && onZoom) {
      const v = clientYToZoom(e.clientY);
      onZoom(v);
    } else if (mode === "stick") {
      const v = pointerToValues(e.clientX, e.clientY);
      onMove(v.pan, v.tilt);
    }
  }

  function endZoomDrag() {
    setZoomDragging(false);
    // Snap zoom to center and stop PTZ (same lifecycle as stick release).
    onZoom?.(0);
    onRelease();
  }

  function handlePointerUp(e: React.PointerEvent) {
    const mode = dragModeRef.current;
    if (!mode) return;
    const svg = svgRef.current;
    if (svg) svg.releasePointerCapture(e.pointerId);
    dragModeRef.current = null;
    setDragging(false);
    if (mode === "zoom") {
      endZoomDrag();
    } else if (mode === "stick") {
      onRelease();
    }
  }

  // Arrow keys are owned by app-level `useHotkeys` (EPIC-008 hold axes).
  // Local key handlers here caused double-drive and sticky axes when keyup
  // ordering diverged from the global hold loop.

  const active = dragging || hover;
  const zoomActive = zoomDragging || zoomHover;

  return (
    <div className="flex flex-col items-center gap-3 select-none">
      <svg
        ref={svgRef}
        width={totalWidth}
        height={size}
        role="img"
        aria-label={`Joystick control, pan ${pan.toFixed(2)}, tilt ${tilt.toFixed(2)}, zoom ${zoom.toFixed(2)}`}
        className="touch-none outline-none rounded-xl"
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={handlePointerUp}
        onPointerEnter={() => setHover(true)}
        onPointerLeave={() => {
          setHover(false);
          if (dragging) {
            setDragging(false);
            dragModeRef.current = null;
            onRelease();
          }
          if (zoomDragging || dragModeRef.current === "zoom") {
            dragModeRef.current = null;
            endZoomDrag();
          }
        }}
      >
        <title>{disabled ? "Joystick disabled" : "Joystick — drag to pan/tilt"}</title>

        {/* Background */}
        <rect
          x="2"
          y="2"
          width={size - 4}
          height={size - 4}
          rx={size / 4}
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          className={`transition-colors duration-150 ${active ? "text-accent-light" : "text-border"}`}
        />

        {/* Bowl circle */}
        <circle
          cx={center}
          cy={center}
          r={bowlRadius}
          fill="none"
          stroke="currentColor"
          strokeWidth="1"
          strokeDasharray="4 4"
          className={`transition-colors duration-150 ${active ? "text-content-secondary" : "text-border"}`}
        />

        {/* Center dot */}
        <circle
          cx={center}
          cy={center}
          r={4}
          fill="currentColor"
          className="text-content-secondary"
        />

        {/* Crosshairs */}
        <line
          x1={center - bowlRadius}
          y1={center}
          x2={center + bowlRadius}
          y2={center}
          stroke="currentColor"
          strokeWidth="0.5"
          className="text-border"
        />
        <line
          x1={center}
          y1={center - bowlRadius}
          x2={center}
          y2={center + bowlRadius}
          stroke="currentColor"
          strokeWidth="0.5"
          className="text-border"
        />

        {/* Pan/Tilt speed multiplier bar — bottom of bowl toward center */}
        {panTiltSpeedVal > 0.02 && (
          <line
            x1={center}
            y1={center + bowlRadius}
            x2={center}
            y2={center + bowlRadius * (1 - panTiltSpeedVal)}
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            className="text-accent transition-all duration-150"
            opacity={0.7}
          />
        )}

        {/* Stick dot */}
        <circle
          cx={stickPosition.x}
          cy={stickPosition.y}
          r={stickRadius}
          fill="currentColor"
          opacity={disabled ? 0.8 : active ? 0.9 : 0.6}
          className={`transition-colors duration-150 ${active ? "text-accent-light" : "text-accent"}`}
        />
        <circle
          cx={stickPosition.x}
          cy={stickPosition.y}
          r={Math.max(2, stickRadius - 4)}
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          className={`transition-colors duration-150 ${active ? "text-surface-tertiary" : "text-surface-primary"}`}
        />

        {zoomUi && (
          <>
            {/* Zoom track outline */}
            <rect
              x={zoomBarX}
              y={zoomBarTop}
              width={ZOOM_BAR_WIDTH}
              height={zoomBarBottom - zoomBarTop}
              rx={ZOOM_BAR_WIDTH / 2}
              fill="none"
              stroke="currentColor"
              strokeWidth="1"
              className={`transition-colors duration-150 ${
                zoomActive ? "text-content-secondary" : "text-border"
              }`}
            />

            {/* Center tick (zoom command snap target) */}
            <line
              x1={zoomBarX + 2}
              y1={zoomBarMid}
              x2={zoomBarX + ZOOM_BAR_WIDTH - 2}
              y2={zoomBarMid}
              stroke="currentColor"
              strokeWidth="0.5"
              className="text-border"
            />

            {/* Zoom *speed multiplier* from controller zoom_speed (or sensitivity) */}
            {zoomSpeedVal > 0.02 && (
              <line
                x1={zoomBarCenterX}
                y1={zoomSpeedY1}
                x2={zoomBarCenterX}
                y2={zoomSpeedY2}
                stroke="currentColor"
                strokeWidth={ZOOM_SPEED_STROKE}
                strokeLinecap="round"
                className="text-accent transition-all duration-150"
                opacity={0.7}
              />
            )}

            {/* Hit area — only when interactive */}
            {onZoom && !disabled && (
              <rect
                x={zoomBarX}
                y={zoomBarTop}
                width={ZOOM_BAR_WIDTH}
                height={zoomBarBottom - zoomBarTop}
                rx={ZOOM_BAR_WIDTH / 2}
                fill="transparent"
                data-zone="zoom"
                style={{ cursor: "ns-resize" }}
                onPointerEnter={() => setZoomHover(true)}
                onPointerLeave={() => setZoomHover(false)}
              />
            )}

            {/* Thumb = zoom command (read-only when no onZoom) */}
            <circle
              cx={zoomBarCenterX}
              cy={zoomThumbY}
              r={zoomActive ? ZOOM_THUMB_R_ACTIVE : ZOOM_THUMB_R}
              fill="currentColor"
              className={`transition-colors duration-150 ${
                zoomActive ? "text-accent-light" : "text-accent"
              }`}
              opacity={disabled && !onZoom ? 0.75 : 0.95}
              data-zone={onZoom && !disabled ? "zoom" : undefined}
              style={{ cursor: onZoom && !disabled ? "ns-resize" : "default" }}
              onPointerEnter={() => onZoom && setZoomHover(true)}
              onPointerLeave={() => onZoom && setZoomHover(false)}
            />

            <text
              x={zoomBarCenterX}
              y={Math.max(9, zoomBarTop - ZOOM_THUMB_R + 2)}
              textAnchor="middle"
              fill="currentColor"
              fontSize={8}
              className="text-content-secondary/50 pointer-events-none select-none"
            >
              T
            </text>
            <text
              x={zoomBarCenterX}
              y={Math.min(size - 1, zoomBarBottom + ZOOM_THUMB_R)}
              textAnchor="middle"
              fill="currentColor"
              fontSize={8}
              className="text-content-secondary/50 pointer-events-none select-none"
            >
              W
            </text>
          </>
        )}
      </svg>

      {!hideSpeedSlider && onSensitivityChange && (
        <div className="flex items-center gap-2 w-full px-1">
          <div className="flex items-center justify-between gap-2 shrink-0">
            <label htmlFor="joystick-sensitivity" className="text-xs text-content-secondary">
              UI Speed
            </label>
            <span className="text-[10px] font-mono text-content-secondary/80 tabular-nums">
              {sensitivity.toFixed(2)}
            </span>
          </div>
          <input
            id="joystick-sensitivity"
            type="range"
            min="0.1"
            max="1"
            step="0.05"
            value={sensitivity}
            aria-label={`UI speed mult: ${sensitivity.toFixed(2)}. Multiplies camera PT/Z defaults. Controller speed axes override when pressed.`}
            title="UI speed multiplier (persisted). Final send ≈ this × camera default pan/tilt or zoom speed. Spd± / Z.Spd± change camera defaults, not this bar."
            onChange={(e) => onSensitivityChange(parseFloat(e.target.value))}
            className="w-full h-1.5 rounded-full appearance-none cursor-pointer
              bg-border accent-accent
              [&::-webkit-slider-thumb]:appearance-none
              [&::-webkit-slider-thumb]:w-3
              [&::-webkit-slider-thumb]:h-3
              [&::-webkit-slider-thumb]:rounded-full
              [&::-webkit-slider-thumb]:bg-accent
              [&::-webkit-slider-thumb]:shadow"
          />
        </div>
      )}
    </div>
  );
}
