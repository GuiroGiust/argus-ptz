// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render } from "@testing-library/react";

import { TrackingOverlay } from "./tracking-overlay";

afterEach(() => {
  cleanup();
});

describe("TrackingOverlay", () => {
  it("renders one rect per box above minConfidence", () => {
    const { container } = render(
      <TrackingOverlay
        enabled={true}
        frameWidth={1920}
        frameHeight={1080}
        minConfidence={0.5}
        boxes={[
          { x: 0.1, y: 0.2, w: 0.3, h: 0.4, confidence: 0.87, label: "person" },
          { x: 0.5, y: 0.1, w: 0.1, h: 0.2, confidence: 0.6 },
          { x: 0, y: 0, w: 0.2, h: 0.2, confidence: 0.9 },
        ]}
      />,
    );

    const svg = container.querySelector("svg");
    expect(svg).not.toBeNull();
    expect(svg?.getAttribute("viewBox")).toBe("0 0 1920 1080");
    expect(svg?.getAttribute("preserveAspectRatio")).toBe("xMidYMid meet");

    const rects = container.querySelectorAll("rect");
    expect(rects).toHaveLength(3);

    const first = rects[0];
    expect(first.getAttribute("x")).toBe("192");
    expect(first.getAttribute("y")).toBe("216");
    expect(first.getAttribute("width")).toBe("576");
    expect(first.getAttribute("height")).toBe("432");

    expect(container.textContent).toContain("person 87%");
  });

  it("hides boxes below minConfidence", () => {
    const { container } = render(
      <TrackingOverlay
        enabled={true}
        frameWidth={100}
        frameHeight={100}
        minConfidence={0.5}
        boxes={[
          { x: 0, y: 0, w: 0.1, h: 0.1, confidence: 0.2 },
          { x: 0.1, y: 0.1, w: 0.1, h: 0.1, confidence: 0.5 },
          { x: 0.2, y: 0.2, w: 0.1, h: 0.1, confidence: 0.8 },
        ]}
      />,
    );

    const rects = container.querySelectorAll("rect");
    expect(rects).toHaveLength(2);

    const xs = Array.from(rects).map((rect) => rect.getAttribute("x"));
    expect(xs).toEqual(["10", "20"]);
  });

  it("renders nothing when disabled", () => {
    const { container } = render(
      <TrackingOverlay
        enabled={false}
        frameWidth={100}
        frameHeight={100}
        minConfidence={0}
        boxes={[{ x: 0, y: 0, w: 1, h: 1, confidence: 1 }]}
      />,
    );

    expect(container.innerHTML).toBe("");
  });

  it("renders nothing for empty boxes", () => {
    const { container } = render(
      <TrackingOverlay
        enabled={true}
        frameWidth={100}
        frameHeight={100}
        minConfidence={0.5}
        boxes={[]}
      />,
    );

    expect(container.innerHTML).toBe("");
  });
});
