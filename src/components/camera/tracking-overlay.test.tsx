// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render } from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";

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

    const root = container.firstElementChild as HTMLElement;
    for (const cls of ["pointer-events-none", "absolute", "inset-0", "h-full", "w-full"]) {
      expect(root.classList.contains(cls)).toBe(true);
    }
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

  it("keeps labels at a fixed CSS pixel size regardless of frame size", () => {
    const { container } = render(
      <TrackingOverlay
        enabled={true}
        frameWidth={3840}
        frameHeight={2160}
        minConfidence={0.5}
        boxes={[{ x: 0.1, y: 0.2, w: 0.3, h: 0.4, confidence: 0.87, label: "person" }]}
      />,
    );

    const root = container.firstElementChild as HTMLElement;
    expect(root.classList.contains("pointer-events-none")).toBe(true);
    expect(root.classList.contains("absolute")).toBe(true);
    expect(root.classList.contains("inset-0")).toBe(true);

    const label = Array.from(container.querySelectorAll("span")).find(
      (el) => el.textContent === "person 87%",
    );
    expect(label).toBeDefined();
    expect(label?.tagName.toLowerCase()).not.toBe("text");
    expect(label?.classList.contains("text-[14px]")).toBe(true);
    expect(container.querySelector("text")).toBeNull();

    const svg = container.querySelector("svg");
    expect(svg?.querySelector("text")).toBeNull();
  });

  it("places the label above the box, clamped inside the inner box near the top", () => {
    const html = renderToStaticMarkup(
      <TrackingOverlay
        enabled={true}
        frameWidth={1920}
        frameHeight={1080}
        minConfidence={0.5}
        boxes={[
          { x: 0.1, y: 0.2, w: 0.3, h: 0.4, confidence: 0.87, label: "person" },
          { x: 0.3, y: 0, w: 0.2, h: 0.2, confidence: 0.9, label: "car" },
          { x: 0.5, y: 0.005, w: 0.2, h: 0.2, confidence: 0.8, label: "dog" },
        ]}
      />,
    );

    const root = document.createElement("div");
    root.innerHTML = html;
    const labels = Array.from(root.querySelectorAll("span")) as HTMLElement[];
    const topOf = (el: HTMLElement) =>
      el.getAttribute("style")?.match(/top:([^;]+)/)?.[1] ?? el.style.top;
    expect(labels).toHaveLength(3);
    expect(labels[0].textContent).toBe("person 87%");
    expect(topOf(labels[0])).toBe("max(14px, 20%)");
    expect(labels[0].style.transform).toBe("translateY(-100%)");
    expect(labels[1].textContent).toBe("car 90%");
    expect(topOf(labels[1])).toBe("max(14px, 0%)");
    expect(labels[1].style.transform).toBe("translateY(-100%)");
    expect(labels[2].textContent).toBe("dog 80%");
    expect(topOf(labels[2])).toBe("max(14px, 0.5%)");
    expect(labels[2].style.transform).toBe("translateY(-100%)");
  });

  it("sizes the inner box to the frame aspect ratio", () => {
    const html = renderToStaticMarkup(
      <TrackingOverlay
        enabled={true}
        frameWidth={200}
        frameHeight={100}
        minConfidence={0.5}
        boxes={[{ x: 0.1, y: 0.2, w: 0.3, h: 0.4, confidence: 0.87 }]}
      />,
    );

    const root = document.createElement("div");
    root.innerHTML = html;
    const inner = root.firstElementChild?.firstElementChild as HTMLElement;
    expect(inner.getAttribute("style")).toContain("min(100cqw, calc(100cqh * 2))");
    expect(inner.getAttribute("style")).toContain("min(100cqh, calc(100cqw / 2))");
  });

  it("renders nothing for a zero, negative or non-finite frame size", () => {
    const cases: Array<[number, number]> = [
      [0, 1080],
      [1920, 0],
      [-1920, 1080],
      [NaN, 1080],
      [1920, NaN],
      [Infinity, 1080],
      [1920, -Infinity],
    ];

    for (const [frameWidth, frameHeight] of cases) {
      const { container } = render(
        <TrackingOverlay
          enabled={true}
          frameWidth={frameWidth}
          frameHeight={frameHeight}
          minConfidence={0.5}
          boxes={[{ x: 0, y: 0, w: 0.5, h: 0.5, confidence: 0.9 }]}
        />,
      );
      expect(container.innerHTML).toBe("");
      cleanup();
    }
  });
});
