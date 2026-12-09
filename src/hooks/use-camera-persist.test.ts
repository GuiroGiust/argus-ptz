// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import hookSource from "./use-camera-events.ts?raw";
import { EVENTS } from "../lib/constants";
import { useToastStore } from "../stores/toast-store";
import {
  CAMERA_PERSIST_FAILED_TAIL,
  CAMERA_PERSIST_FAILED_TOAST,
  CAMERA_PERSIST_RECOVERED_TOAST,
  useCameraEvents,
} from "./use-camera-events";

const registered = vi.hoisted(() => ({
  handlers: new Map<string, (payload: unknown) => void>(),
}));

vi.mock("./use-tauri-event", () => ({
  useTauriEvent: (event: string, handler: (payload: unknown) => void) => {
    registered.handlers.set(event, handler);
  },
}));

function dismissToasts() {
  for (const toast of [...useToastStore.getState().toasts]) {
    useToastStore.getState().dismiss(toast.id);
  }
}

function fire(event: string, payload: unknown) {
  const handler = registered.handlers.get(event);
  if (!handler) throw new Error(`no handler for ${event}`);
  act(() => {
    handler(payload);
  });
}

beforeEach(() => {
  registered.handlers.clear();
  dismissToasts();
});

afterEach(() => {
  cleanup();
  dismissToasts();
});

describe("camera persist toasts", () => {
  it("persist-failed pushes one error toast", () => {
    renderHook(() => useCameraEvents());
    fire(EVENTS.CAMERA_PERSIST_FAILED, { message: "Permission denied" });

    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0]?.kind).toBe("error");
    expect(toasts[0]?.message).toBe(
      `${CAMERA_PERSIST_FAILED_TOAST}Permission denied${CAMERA_PERSIST_FAILED_TAIL}`,
    );
    expect(toasts[0]?.message).toBe(
      "Couldn't save camera settings to disk: Permission denied. Your changes are kept and Argus will retry.",
    );
  });

  it("recovered pushes info", () => {
    renderHook(() => useCameraEvents());
    fire(EVENTS.CAMERA_PERSIST_RECOVERED, null);

    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0]?.kind).toBe("info");
    expect(toasts[0]?.message).toBe(CAMERA_PERSIST_RECOVERED_TOAST);
    expect(toasts[0]?.message).toBe("Argus saved camera settings to disk.");
  });

  it("no raw listen", () => {
    expect(hookSource).not.toMatch(/from\s+["']@tauri-apps\/api\/event["']/);
    expect(hookSource).not.toMatch(/\blisten\s*\(/);
    expect(hookSource).toContain("useTauriEvent");
    expect(hookSource).toContain("CAMERA_PERSIST_FAILED");
    expect(hookSource).toContain("CAMERA_PERSIST_RECOVERED");
  });
});
