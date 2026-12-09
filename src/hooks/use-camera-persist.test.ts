// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UnlistenFn } from "@tauri-apps/api/event";
import hookSource from "./use-camera-events.ts?raw";
import { EVENTS } from "../lib/constants";
import { useToastStore } from "../stores/toast-store";
import {
  CAMERA_PERSIST_FAILED_TAIL,
  CAMERA_PERSIST_FAILED_TOAST,
  CAMERA_PERSIST_RECOVERED_TOAST,
  useCameraEvents,
} from "./use-camera-events";

type ListenHandler = (event: { payload: unknown }) => void;

const { listenMock } = vi.hoisted(() => ({ listenMock: vi.fn() }));

vi.mock("@tauri-apps/api/event", () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));

/** event name → live listeners (removed when their unlisten runs). */
const listeners = new Map<string, Set<ListenHandler>>();

function installListen() {
  listenMock.mockImplementation((event: string, handler: ListenHandler) => {
    const set = listeners.get(event) ?? new Set<ListenHandler>();
    set.add(handler);
    listeners.set(event, set);
    const unlisten: UnlistenFn = () => {
      set.delete(handler);
    };
    return Promise.resolve(unlisten);
  });
}

function listenerCount(event: string): number {
  return listeners.get(event)?.size ?? 0;
}

function dismissToasts() {
  for (const toast of [...useToastStore.getState().toasts]) {
    useToastStore.getState().dismiss(toast.id);
  }
}

async function emit(event: string, payload: unknown) {
  await act(async () => {
    for (const handler of [...(listeners.get(event) ?? [])]) handler({ payload });
    await Promise.resolve();
  });
}

beforeEach(() => {
  listeners.clear();
  listenMock.mockReset();
  installListen();
  dismissToasts();
});

afterEach(() => {
  cleanup();
  dismissToasts();
  vi.useRealTimers();
});

describe("camera persist toasts", () => {
  it("persist-failed pushes one error toast", async () => {
    renderHook(() => useCameraEvents());
    await emit(EVENTS.CAMERA_PERSIST_FAILED, { message: "Permission denied" });

    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0]?.kind).toBe("error");
    expect(toasts[0]?.message).toBe(
      CAMERA_PERSIST_FAILED_TOAST + "Permission denied" + CAMERA_PERSIST_FAILED_TAIL,
    );
    expect(toasts[0]?.message).toBe(
      "Couldn't save camera settings to disk: Permission denied. Your changes are kept and Argus will retry.",
    );
  });

  it("persist-failed with a missing or blank message says unknown error", async () => {
    renderHook(() => useCameraEvents());
    await emit(EVENTS.CAMERA_PERSIST_FAILED, null);
    await emit(EVENTS.CAMERA_PERSIST_FAILED, { message: "   " });

    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0]?.kind).toBe("error");
    expect(toasts[0]?.message).toBe(
      "Couldn't save camera settings to disk: unknown error. Your changes are kept and Argus will retry.",
    );
  });

  it("recovered pushes info", async () => {
    renderHook(() => useCameraEvents());
    await emit(EVENTS.CAMERA_PERSIST_RECOVERED, null);

    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0]?.kind).toBe("info");
    expect(toasts[0]?.message).toBe(CAMERA_PERSIST_RECOVERED_TOAST);
    expect(toasts[0]?.message).toBe("Argus saved camera settings to disk.");
  });

  it("repeated failures within 1s share one error toast", async () => {
    vi.useFakeTimers();
    renderHook(() => useCameraEvents());
    await emit(EVENTS.CAMERA_PERSIST_FAILED, { message: "read-only" });
    await act(async () => {
      vi.advanceTimersByTime(500);
    });
    await emit(EVENTS.CAMERA_PERSIST_FAILED, { message: "read-only" });

    expect(useToastStore.getState().toasts).toHaveLength(1);
  });

  it("subscribes once per persist event and unlistens on unmount", async () => {
    const { unmount } = renderHook(() => useCameraEvents());
    await act(async () => {
      await Promise.resolve();
    });
    const subscribes = (event: string) =>
      listenMock.mock.calls.filter(([name]) => name === event).length;
    expect(subscribes(EVENTS.CAMERA_PERSIST_FAILED)).toBe(1);
    expect(subscribes(EVENTS.CAMERA_PERSIST_RECOVERED)).toBe(1);
    expect(listenerCount(EVENTS.CAMERA_PERSIST_FAILED)).toBe(1);
    expect(listenerCount(EVENTS.CAMERA_PERSIST_RECOVERED)).toBe(1);

    unmount();
    expect(listenerCount(EVENTS.CAMERA_PERSIST_FAILED)).toBe(0);
    expect(listenerCount(EVENTS.CAMERA_PERSIST_RECOVERED)).toBe(0);
  });

  it("no toast when a persist event arrives after unmount", async () => {
    const { unmount } = renderHook(() => useCameraEvents());
    await act(async () => {
      await Promise.resolve();
    });
    // Keep the handlers so a delivery already in flight can be simulated after unmount.
    const late = [
      ...(listeners.get(EVENTS.CAMERA_PERSIST_FAILED) ?? []),
      ...(listeners.get(EVENTS.CAMERA_PERSIST_RECOVERED) ?? []),
    ];
    expect(late).toHaveLength(2);
    unmount();

    await act(async () => {
      for (const handler of late) handler({ payload: { message: "late" } });
    });
    expect(useToastStore.getState().toasts).toHaveLength(0);
  });

  it("no raw listen", () => {
    expect(hookSource).not.toMatch(/from\s+["']@tauri-apps\/api\/event["']/);
    expect(hookSource).not.toMatch(/\blisten\s*\(/);
    expect(hookSource).toContain("useTauriEvent");
    expect(hookSource).toContain("CAMERA_PERSIST_FAILED");
    expect(hookSource).toContain("CAMERA_PERSIST_RECOVERED");
  });
});
