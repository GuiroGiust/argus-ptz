// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import { zoomFromNormalizedTrackY } from "../../lib/joystick-math";
import { JoystickPreview } from "./joystick-preview";

/** Default bowl in joystick-preview.tsx (size 160). */
const SIZE = 160;
const BOWL_RADIUS = 60;
const CENTER = SIZE / 2;

/** Zoom track geometry in joystick-preview.tsx. */
const ZOOM_THUMB_R_ACTIVE = 9;
const PAD = ZOOM_THUMB_R_ACTIVE + 2;
const ZOOM_BAR_TOP = PAD;
const ZOOM_BAR_BOTTOM = SIZE - PAD;
const ZOOM_BAR_HALF = (ZOOM_BAR_BOTTOM - ZOOM_BAR_TOP) / 2;
const ZOOM_BAR_MID = (ZOOM_BAR_TOP + ZOOM_BAR_BOTTOM) / 2;

function zoomAtClientY(clientY: number): number {
  const normalized = (clientY - ZOOM_BAR_MID) / ZOOM_BAR_HALF;
  return zoomFromNormalizedTrackY(normalized);
}

function renderJoystick(overrides?: { disabled?: boolean; withZoom?: boolean }) {
  const onMove = vi.fn();
  const onRelease = vi.fn();
  const onZoom = vi.fn();
  const withZoom = overrides?.withZoom !== false;

  render(
    <JoystickPreview
      pan={0}
      tilt={0}
      onMove={onMove}
      onRelease={onRelease}
      onZoom={withZoom ? onZoom : undefined}
      disabled={overrides?.disabled}
    />,
  );

  const svg = screen.getByRole("img");
  const width = Number(svg.getAttribute("width"));
  const height = Number(svg.getAttribute("height"));
  svg.setPointerCapture = () => {};
  svg.releasePointerCapture = () => {};
  svg.getBoundingClientRect = () =>
    ({
      x: 0,
      y: 0,
      left: 0,
      top: 0,
      right: width,
      bottom: height,
      width,
      height,
      toJSON() {
        return {};
      },
    }) as DOMRect;

  return { svg, onMove, onRelease, onZoom, width, height };
}

/** React synthesizes onPointerLeave from pointerout, not a native pointerleave. */
function leaveJoystick(svg: Element) {
  fireEvent.pointerOut(svg, { pointerId: 1, relatedTarget: document.body });
}

afterEach(() => {
  cleanup();
});

describe("JoystickPreview pointer lifecycle", () => {
  it("clamps stick drags to the unit circle and maps an upward drag to +tilt", () => {
    const { svg, onMove, onRelease } = renderJoystick({ withZoom: false });
    const cx = CENTER;
    const cy = SIZE / 2;

    fireEvent.pointerDown(svg, {
      pointerId: 1,
      clientX: cx + BOWL_RADIUS * 3,
      clientY: cy - BOWL_RADIUS * 4,
    });

    expect(onMove).toHaveBeenCalledTimes(1);
    const [pan, tilt] = onMove.mock.calls[0];
    expect(Math.hypot(pan, tilt)).toBeCloseTo(1, 5);
    expect(tilt).toBeGreaterThan(0);
    expect(pan).toBeCloseTo(0.6, 5);
    expect(tilt).toBeCloseTo(0.8, 5);

    fireEvent.pointerMove(svg, {
      pointerId: 1,
      clientX: cx,
      clientY: cy - BOWL_RADIUS * 2,
    });

    expect(onMove).toHaveBeenLastCalledWith(0, 1);

    fireEvent.pointerUp(svg, { pointerId: 1 });
    fireEvent.pointerUp(svg, { pointerId: 1 });
    expect(onRelease).toHaveBeenCalledTimes(1);
  });

  it("does not emit move, zoom, or release while disabled", () => {
    const { svg, onMove, onRelease, onZoom } = renderJoystick({ disabled: true });
    const cx = CENTER;
    const cy = SIZE / 2;

    fireEvent.pointerDown(svg, {
      pointerId: 1,
      clientX: cx,
      clientY: cy - BOWL_RADIUS,
    });
    fireEvent.pointerMove(svg, {
      pointerId: 1,
      clientX: cx + BOWL_RADIUS,
      clientY: cy,
    });
    fireEvent.pointerUp(svg, { pointerId: 1 });
    fireEvent.pointerCancel(svg, { pointerId: 1 });
    leaveJoystick(svg);

    expect(onMove).not.toHaveBeenCalled();
    expect(onZoom).not.toHaveBeenCalled();
    expect(onRelease).not.toHaveBeenCalled();
  });

  it("reports zoom from the zoom zone and stops on pointer up", () => {
    const { svg, onMove, onRelease, onZoom } = renderJoystick();
    const zone = svg.querySelector('[data-zone="zoom"]');
    expect(zone).not.toBeNull();

    const clientY = ZOOM_BAR_MID - ZOOM_BAR_HALF * 0.5;
    fireEvent.pointerDown(zone!, {
      pointerId: 1,
      clientX: CENTER,
      clientY,
    });

    expect(onZoom).toHaveBeenCalledTimes(1);
    expect(onZoom).toHaveBeenCalledWith(zoomAtClientY(clientY));
    expect(onZoom.mock.calls[0][0]).toBeCloseTo(0.5, 5);
    expect(onMove).not.toHaveBeenCalled();

    fireEvent.pointerUp(svg, { pointerId: 1, clientY });

    expect(onZoom).toHaveBeenLastCalledWith(0);
    expect(onRelease).toHaveBeenCalledTimes(1);
  });

  it("releases a stick drag on pointercancel", () => {
    const { svg, onMove, onRelease } = renderJoystick({ withZoom: false });
    const cx = CENTER;
    const cy = SIZE / 2;

    fireEvent.pointerDown(svg, {
      pointerId: 1,
      clientX: cx + BOWL_RADIUS,
      clientY: cy,
    });
    expect(onMove).toHaveBeenCalled();

    fireEvent.pointerCancel(svg, { pointerId: 1 });

    expect(onRelease).toHaveBeenCalledTimes(1);
  });

  it("releases a zoom drag on pointercancel", () => {
    const { svg, onRelease, onZoom } = renderJoystick();
    const zone = svg.querySelector('[data-zone="zoom"]')!;
    const clientY = ZOOM_BAR_TOP;

    fireEvent.pointerDown(zone, { pointerId: 1, clientX: CENTER, clientY });
    expect(onZoom).toHaveBeenCalledWith(zoomAtClientY(clientY));
    onZoom.mockClear();

    fireEvent.pointerCancel(svg, { pointerId: 1 });

    expect(onZoom).toHaveBeenCalledWith(0);
    expect(onRelease).toHaveBeenCalledTimes(1);
  });

  it("releases a zoom drag on pointerleave", () => {
    const { svg, onRelease, onZoom } = renderJoystick();
    const zone = svg.querySelector('[data-zone="zoom"]')!;
    const clientY = ZOOM_BAR_BOTTOM;

    fireEvent.pointerDown(zone, { pointerId: 1, clientX: CENTER, clientY });
    expect(onZoom.mock.calls[0][0]).toBeLessThan(0);
    onZoom.mockClear();

    leaveJoystick(svg);

    expect(onZoom).toHaveBeenCalledWith(0);
    expect(onRelease).toHaveBeenCalledTimes(1);
  });
});
