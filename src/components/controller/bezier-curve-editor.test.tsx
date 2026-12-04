// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render } from "@testing-library/react";
import type { ComponentProps } from "react";

import type { BezierParams } from "../../lib/constants";
import { BezierCurveEditor } from "./bezier-curve-editor";

const SIZE = 200;
const PADDING = 24;
const AREA = SIZE - PADDING * 2;

const base: BezierParams = { x1: 0.25, y1: 0.25, x2: 0.75, y2: 0.75 };

function clientFor(mathX: number, mathY: number) {
  return {
    pointerId: 1,
    clientX: PADDING + mathX * AREA,
    clientY: PADDING + (1 - mathY) * AREA,
  };
}

function stubSvg(svg: SVGSVGElement) {
  svg.setPointerCapture = vi.fn();
  svg.releasePointerCapture = vi.fn();
  svg.getBoundingClientRect = () =>
    ({
      x: 0,
      y: 0,
      left: 0,
      top: 0,
      right: SIZE,
      bottom: SIZE,
      width: SIZE,
      height: SIZE,
      toJSON() {
        return {};
      },
    }) as DOMRect;
}

function setup(
  overrides: Partial<ComponentProps<typeof BezierCurveEditor>> = {},
) {
  const onChange = vi.fn();
  const value = overrides.value ?? base;
  const view = render(
    <BezierCurveEditor value={value} onChange={onChange} {...overrides} />,
  );
  const svg = view.container.querySelector("svg");
  if (!(svg instanceof SVGSVGElement)) {
    throw new Error("expected an svg");
  }
  stubSvg(svg);
  return { ...view, svg, onChange };
}

function handle(svg: SVGSVGElement, name: "p1" | "p2") {
  const node = svg.querySelector(`[data-handle="${name}"]`);
  if (!node) throw new Error(`missing ${name} handle`);
  return node;
}

afterEach(() => {
  cleanup();
});

describe("BezierCurveEditor drag clamp", () => {
  it("inactive editor ignores pointerdown", () => {
    for (const overrides of [
      { disabled: true },
      { curveType: "Linear" as const },
    ]) {
      const { svg, onChange, unmount } = setup(overrides);
      fireEvent.pointerDown(svg, clientFor(0.5, 0.5));
      fireEvent.pointerMove(svg, clientFor(1, 0));
      expect(onChange).not.toHaveBeenCalled();
      unmount();
    }
  });

  it("dragging p1 past p2 gives onChange with x1 = x2", () => {
    const { svg, onChange } = setup();
    fireEvent.pointerDown(handle(svg, "p1"), clientFor(base.x1, base.y1));
    fireEvent.pointerMove(svg, clientFor(1, 0.5));

    expect(onChange).toHaveBeenCalledWith({
      x1: base.x2,
      y1: 0.5,
      x2: base.x2,
      y2: base.y2,
    });
    const next = onChange.mock.lastCall?.[0] as BezierParams;
    expect(next.x1).toBe(next.x2);
  });

  it("dragging p2 left of p1 gives x2 = x1", () => {
    const { svg, onChange } = setup();
    fireEvent.pointerDown(handle(svg, "p2"), clientFor(base.x2, base.y2));
    fireEvent.pointerMove(svg, clientFor(0, 0.5));

    expect(onChange).toHaveBeenCalledWith({
      x1: base.x1,
      y1: base.y1,
      x2: base.x1,
      y2: 0.5,
    });
    const next = onChange.mock.lastCall?.[0] as BezierParams;
    expect(next.x2).toBe(next.x1);
  });

  it("pointer outside the box clamps to 0/1", () => {
    const { svg, onChange } = setup();

    fireEvent.pointerDown(handle(svg, "p1"), clientFor(base.x1, base.y1));
    fireEvent.pointerMove(svg, { pointerId: 1, clientX: -100, clientY: 1000 });
    expect(onChange).toHaveBeenLastCalledWith({
      x1: 0,
      y1: 0,
      x2: base.x2,
      y2: base.y2,
    });

    fireEvent.pointerUp(svg, { pointerId: 1 });
    onChange.mockClear();

    fireEvent.pointerDown(handle(svg, "p2"), clientFor(base.x2, base.y2));
    fireEvent.pointerMove(svg, { pointerId: 1, clientX: 1000, clientY: -100 });
    expect(onChange).toHaveBeenLastCalledWith({
      x1: base.x1,
      y1: base.y1,
      x2: 1,
      y2: 1,
    });
  });

  it("pointerdown off a handle (no data-handle) gives no onChange", () => {
    const { svg, onChange } = setup();
    const background = svg.querySelector("rect");
    if (!background) throw new Error("expected background rect");
    expect(background.hasAttribute("data-handle")).toBe(false);

    fireEvent.pointerDown(background, clientFor(0.5, 0.5));
    fireEvent.pointerMove(svg, clientFor(0, 1));
    expect(onChange).not.toHaveBeenCalled();
  });

  it("after pointerup no more onChange", () => {
    const { svg, onChange } = setup();
    fireEvent.pointerDown(handle(svg, "p1"), clientFor(base.x1, base.y1));
    fireEvent.pointerMove(svg, clientFor(0.5, 0.5));
    expect(onChange).toHaveBeenCalledTimes(1);

    fireEvent.pointerUp(svg, { pointerId: 1 });
    onChange.mockClear();
    fireEvent.pointerMove(svg, clientFor(0, 1));
    expect(onChange).not.toHaveBeenCalled();
  });
});
