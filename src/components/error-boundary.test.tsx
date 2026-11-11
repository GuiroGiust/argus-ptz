// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import { ErrorBoundary } from "./error-boundary";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function Boom(): never {
  throw new Error("render boom");
}

function ThrowNull(): never {
  throw null;
}

describe("ErrorBoundary", () => {
  it("renders healthy children unchanged", () => {
    render(
      <ErrorBoundary>
        <span>healthy child</span>
      </ErrorBoundary>,
    );

    expect(screen.getByText("healthy child")).not.toBeNull();
    expect(screen.queryByRole("button", { name: "Reload" })).toBeNull();
    expect(screen.queryByText("Something went wrong.")).toBeNull();
  });

  it("shows the fallback when a child throws", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});

    render(
      <ErrorBoundary>
        <Boom />
      </ErrorBoundary>,
    );

    expect(screen.getByText("Something went wrong.")).not.toBeNull();
    expect(screen.getByRole("button", { name: "Reload" })).not.toBeNull();
    expect(console.error).toHaveBeenCalled();
    expect(screen.queryByText("render boom")).toBeNull();
  });

  it("reloads when Reload is clicked", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const reload = vi.fn();
    vi.stubGlobal("location", { ...window.location, reload });

    render(
      <ErrorBoundary>
        <Boom />
      </ErrorBoundary>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Reload" }));

    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("shows the fallback when a child throws null", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});

    render(
      <ErrorBoundary>
        <ThrowNull />
      </ErrorBoundary>,
    );

    expect(screen.getByText("Something went wrong.")).not.toBeNull();
    expect(screen.getByRole("button", { name: "Reload" })).not.toBeNull();
    expect(console.error).toHaveBeenCalled();
  });
});
