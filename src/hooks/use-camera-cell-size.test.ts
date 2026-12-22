// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clampDims, useCameraCellSize } from "./use-camera-cell-size";

const h = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));

type CellOptions = {
  cameraId?: string;
  isActive?: boolean;
  enabled?: boolean;
  lowResPreview?: boolean;
  multiTile?: boolean;
  leaseId?: string | null;
};

class ResizeObserverStub {
  static instances: ResizeObserverStub[] = [];
  disconnect = vi.fn();
  observe = vi.fn();
  unobserve = vi.fn();

  constructor(private readonly callback: ResizeObserverCallback) {
    ResizeObserverStub.instances.push(this);
  }

  emit(target: Element, width: number, height: number) {
    this.callback(
      [{ target, contentRect: { width, height } } as ResizeObserverEntry],
      this as unknown as ResizeObserver,
    );
  }
}

function renderCell(options: CellOptions = {}) {
  const el = document.createElement("div");
  const ref = { current: el };
  const hook = renderHook(
    (props: CellOptions) =>
      useCameraCellSize(ref, {
        cameraId: props.cameraId ?? "cam-1",
        isActive: props.isActive,
        enabled: props.enabled,
        lowResPreview: props.lowResPreview,
        multiTile: props.multiTile,
        leaseId: props.leaseId,
      }),
    { initialProps: options },
  );
  return { el, ...hook };
}

function advance(ms: number) {
  act(() => {
    vi.advanceTimersByTime(ms);
  });
}

beforeEach(() => {
  ResizeObserverStub.instances = [];
  vi.stubGlobal("ResizeObserver", ResizeObserverStub);
  vi.useFakeTimers();
  h.invoke.mockReset();
  h.invoke.mockImplementation(async () => undefined);
});

afterEach(() => {
  cleanup();
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("clampDims", () => {
  it("returns the 320×180 thumbnail for low-res previews", () => {
    expect(clampDims(1920, 1080, true, true, false)).toEqual([320, 180]);
    expect(clampDims(100, 50, false, true, true)).toEqual([320, 180]);
  });

  it("caps every multi-tile cell at 640×360", () => {
    expect(clampDims(1920, 1080, true, false, true)).toEqual([640, 360]);
    expect(clampDims(100, 50, false, false, true)).toEqual([640, 360]);
  });

  it("clamps a non-active 2000×2000 cell to the 960×540 grid max", () => {
    expect(clampDims(2000, 2000, false, false, false)).toEqual([960, 540]);
  });

  it("clamps an active 2000×2000 cell to 1920×1080", () => {
    expect(clampDims(2000, 2000, true, false, false)).toEqual([1920, 1080]);
  });

  it("lifts a 100×50 cell to the 320×180 grid minimum", () => {
    expect(clampDims(100, 50, false, false, false)).toEqual([320, 180]);
  });

  it("selects the 640×480 display step for a 700×500 cell", () => {
    expect(clampDims(700, 500, false, false, false)).toEqual([640, 480]);
  });

  it("rounds CSS pixels to even before choosing a display step", () => {
    // 641×481 clears the low bit to 640×480 and lands on that step.
    expect(clampDims(641, 481, false, false, false)).toEqual([640, 480]);
    // Math.round(639.5) is 640 (even); Math.round(639.4) is 639, then 638.
    // 638×478 is below the 640×360 step, so the minimum 320×180 remains.
    expect(clampDims(639.5, 479.5, false, false, false)).toEqual([640, 480]);
    expect(clampDims(639.4, 479.4, false, false, false)).toEqual([320, 180]);
  });
});

describe("useCameraCellSize", () => {
  it("invokes set_camera_desired_resolution immediately for a multi-tile cell", () => {
    renderCell({ multiTile: true });

    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("set_camera_desired_resolution", {
      cameraId: "cam-1",
      width: 640,
      height: 360,
    });
  });

  it("debounces multi-tile and low-res resizes by 100ms", () => {
    const multi = renderCell({ multiTile: true });
    const multiObserver = ResizeObserverStub.instances[0];
    expect(h.invoke).toHaveBeenCalledTimes(1);

    act(() => {
      multiObserver.emit(multi.el, 800, 600);
    });
    advance(99);
    expect(h.invoke).toHaveBeenCalledTimes(1);
    advance(1);
    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(h.invoke).toHaveBeenLastCalledWith("set_camera_desired_resolution", {
      cameraId: "cam-1",
      width: 640,
      height: 360,
    });

    cleanup();
    h.invoke.mockClear();
    const lowRes = renderCell({ lowResPreview: true, cameraId: "cam-thumb" });
    const lowResObserver = ResizeObserverStub.instances[1];
    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("set_camera_desired_resolution", {
      cameraId: "cam-thumb",
      width: 320,
      height: 180,
    });

    act(() => {
      lowResObserver.emit(lowRes.el, 800, 600);
    });
    advance(99);
    expect(h.invoke).toHaveBeenCalledTimes(1);
    advance(1);
    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(h.invoke).toHaveBeenLastCalledWith("set_camera_desired_resolution", {
      cameraId: "cam-thumb",
      width: 320,
      height: 180,
    });
  });

  it("debounces a single-tile resize by 300ms", () => {
    const { el } = renderCell();
    const observer = ResizeObserverStub.instances[0];
    expect(h.invoke).not.toHaveBeenCalled();

    act(() => {
      observer.emit(el, 700, 500);
    });
    advance(299);
    expect(h.invoke).not.toHaveBeenCalled();
    advance(1);
    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("set_camera_desired_resolution", {
      cameraId: "cam-1",
      width: 640,
      height: 480,
    });
  });

  it("ignores a 0×0 resize", () => {
    const { el } = renderCell();
    const observer = ResizeObserverStub.instances[0];

    act(() => {
      observer.emit(el, 0, 0);
      observer.emit(el, 0, 180);
      observer.emit(el, 320, 0);
    });
    advance(300);
    expect(h.invoke).not.toHaveBeenCalled();
  });

  it("disconnects the observer on unmount and drops a pending resize", () => {
    const { el, unmount } = renderCell();
    const observer = ResizeObserverStub.instances[0];

    act(() => {
      observer.emit(el, 700, 500);
    });
    unmount();

    expect(observer.disconnect).toHaveBeenCalledTimes(1);
    advance(300);
    expect(h.invoke).not.toHaveBeenCalled();
  });
});

describe("useCameraCellSize per-lease requests", () => {
  const desired = (leaseId?: string) =>
    leaseId
      ? { cameraId: "cam-1", width: 640, height: 360, leaseId }
      : { cameraId: "cam-1", width: 640, height: 360 };

  it("forwards an active leaseId on the immediate multi-tile request", () => {
    renderCell({ multiTile: true, leaseId: "vl-3" });

    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("set_camera_desired_resolution", desired("vl-3"));
  });

  it("holds the request without invoking while the lease is explicitly null", () => {
    renderCell({ multiTile: true, leaseId: null });

    expect(h.invoke).not.toHaveBeenCalled();
  });

  it("still sends without leaseId when the caller does not pass leaseId", () => {
    renderCell({ multiTile: true });

    expect(h.invoke).toHaveBeenCalledWith("set_camera_desired_resolution", desired());
  });

  it("re-sends the last desired resolution when the lease becomes active and when it changes", () => {
    const { rerender } = renderCell({ multiTile: true, leaseId: null });
    expect(h.invoke).not.toHaveBeenCalled();

    rerender({ multiTile: true, leaseId: "vl-5" });
    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenLastCalledWith("set_camera_desired_resolution", desired("vl-5"));

    rerender({ multiTile: true, leaseId: "vl-6" });
    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(h.invoke).toHaveBeenLastCalledWith("set_camera_desired_resolution", desired("vl-6"));

    rerender({ multiTile: true, leaseId: "vl-6" });
    expect(h.invoke).toHaveBeenCalledTimes(2);
  });

  it("re-sends a debounced single-tile resize with the lease once it is active", () => {
    const { el, rerender } = renderCell({ leaseId: null });
    const observer = ResizeObserverStub.instances[0];
    act(() => {
      observer.emit(el, 700, 500);
    });
    advance(300);
    expect(h.invoke).not.toHaveBeenCalled();

    rerender({ leaseId: "vl-9" });
    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenLastCalledWith("set_camera_desired_resolution", {
      cameraId: "cam-1",
      width: 640,
      height: 480,
      leaseId: "vl-9",
    });
  });

  it("uses the latest lease for a resize that was debounced before the lease arrived", () => {
    const { el, rerender } = renderCell({ leaseId: null });
    const observer = ResizeObserverStub.instances[0];
    act(() => {
      observer.emit(el, 700, 500);
    });
    rerender({ leaseId: "vl-2" });
    advance(300);

    expect(h.invoke).toHaveBeenLastCalledWith("set_camera_desired_resolution", {
      cameraId: "cam-1",
      width: 640,
      height: 480,
      leaseId: "vl-2",
    });
  });
});

describe("useCameraCellSize stale request cleanup", () => {
  it("does not re-send the stale multi-tile cap after multiTile turns off before the lease arrives", () => {
    const { rerender } = renderCell({ multiTile: true, leaseId: null });
    expect(h.invoke).not.toHaveBeenCalled();

    rerender({ multiTile: false, leaseId: null });
    rerender({ multiTile: false, leaseId: "vl-7" });

    expect(h.invoke).not.toHaveBeenCalledWith(
      "set_camera_desired_resolution",
      expect.objectContaining({ width: 640, height: 360 }),
    );
    expect(h.invoke).not.toHaveBeenCalled();
  });
});
