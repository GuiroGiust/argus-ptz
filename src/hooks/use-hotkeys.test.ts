// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { APP_ACTIONS, defaultHotkeyBindings, type HotkeyChord } from "../lib/hotkeys";
import { useHotkeyStore } from "../stores/hotkey-store";
import { useToastStore } from "../stores/toast-store";
import { useUiStore } from "../stores/ui-store";
import { useHotkeys } from "./use-hotkeys";

const h = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));

const PAN_LEFT: { pan: number; tilt: number; zoom: number } = { pan: -1, tilt: 0, zoom: 0 };

function invoked(command: string): unknown[][] {
  return h.invoke.mock.calls.filter((call) => call[0] === command);
}

function dispatchKey(
  type: "keydown" | "keyup",
  code: string,
  init?: KeyboardEventInit,
  target: EventTarget = window,
) {
  const event = new KeyboardEvent(type, {
    bubbles: true,
    cancelable: true,
    ...init,
    code,
  });
  act(() => {
    target.dispatchEvent(event);
  });
}

function advance(ms: number) {
  act(() => {
    vi.advanceTimersByTime(ms);
  });
}

function setVisibility(state: DocumentVisibilityState) {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => state,
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  dismissToasts();
  h.invoke.mockReset();
  h.invoke.mockImplementation(async () => undefined);
  useHotkeyStore.setState({
    bindings: defaultHotkeyBindings(),
    loaded: false,
    loading: false,
    error: null,
    recordingAction: null,
    holdAxes: null,
  });
});

function dismissToasts() {
  for (const toast of [...useToastStore.getState().toasts]) {
    useToastStore.getState().dismiss(toast.id);
  }
}

async function settle() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
}

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  setVisibility("visible");
  dismissToasts();
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe("useHotkeys", () => {
  it("sends set_manual_ptz_axes immediately and every 50ms while a key is held", () => {
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "ArrowLeft");

    expect(invoked("set_manual_ptz_axes")).toEqual([["set_manual_ptz_axes", PAN_LEFT]]);
    expect(useHotkeyStore.getState().holdAxes).toEqual(PAN_LEFT);

    advance(50);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(2);

    advance(50);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(3);

    advance(50);
    expect(invoked("set_manual_ptz_axes")).toEqual([
      ["set_manual_ptz_axes", PAN_LEFT],
      ["set_manual_ptz_axes", PAN_LEFT],
      ["set_manual_ptz_axes", PAN_LEFT],
      ["set_manual_ptz_axes", PAN_LEFT],
    ]);
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(0);
  });

  it("calls clear_manual_ptz_axes once on keyup and stops the hold interval", () => {
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "ArrowLeft");
    advance(150);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(4);

    dispatchKey("keyup", "ArrowLeft");

    expect(invoked("clear_manual_ptz_axes")).toEqual([["clear_manual_ptz_axes"]]);
    expect(useHotkeyStore.getState().holdAxes).toBeNull();

    advance(500);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(4);
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(1);
  });

  it("a hold set that lands after the keyup clear does not leave the override active", async () => {
    let resolveSet!: () => void;
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "set_manual_ptz_axes") {
        await new Promise<void>((resolve) => {
          resolveSet = resolve;
        });
      }
      return undefined;
    });
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "ArrowLeft");
    dispatchKey("keyup", "ArrowLeft");
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(1);

    await act(async () => {
      resolveSet();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(invoked("clear_manual_ptz_axes")).toHaveLength(2);
    const calls = h.invoke.mock.calls;
    expect(calls[calls.length - 1][0]).toBe("clear_manual_ptz_axes");
  });

  it("a normal hold whose set replies before keyup clears once", async () => {
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "ArrowLeft");
    await act(async () => {
      await Promise.resolve();
    });
    dispatchKey("keyup", "ArrowLeft");
    await act(async () => {
      await Promise.resolve();
    });

    expect(invoked("set_manual_ptz_axes")).toHaveLength(1);
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(1);
  });

  it("releases a mid-hold rebind and recording session by physical key code", () => {
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "ArrowLeft");
    expect(invoked("set_manual_ptz_axes")).toEqual([["set_manual_ptz_axes", PAN_LEFT]]);

    const rebound: Record<string, HotkeyChord> = {
      ...defaultHotkeyBindings(),
      "Pan Left": { ctrl: false, alt: false, shift: false, key: "KeyA" },
      "Preset Load 1": { ctrl: false, alt: false, shift: false, key: "ArrowLeft" },
    };
    act(() => {
      useHotkeyStore.setState({
        bindings: rebound,
        recordingAction: "Pan Left",
      });
    });

    advance(50);
    expect(invoked("set_manual_ptz_axes")).toEqual([
      ["set_manual_ptz_axes", PAN_LEFT],
      ["set_manual_ptz_axes", PAN_LEFT],
    ]);
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(0);
    expect(invoked("dispatch_button_action")).toHaveLength(0);

    dispatchKey("keyup", "ArrowLeft");

    expect(invoked("clear_manual_ptz_axes")).toEqual([["clear_manual_ptz_axes"]]);
    expect(invoked("dispatch_button_action")).toHaveLength(0);
    expect(useHotkeyStore.getState().holdAxes).toBeNull();

    advance(200);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(2);
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(1);
  });

  it("still releases the action started by a key after its modifier chord is gone", () => {
    useHotkeyStore.setState({
      bindings: {
        "Tilt Up": { ctrl: false, alt: false, shift: false, key: "ArrowUp" },
        "Zoom In": { ctrl: false, alt: false, shift: true, key: "ArrowUp" },
      },
    });
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "ShiftLeft");
    dispatchKey("keydown", "ArrowUp");

    const zoom = { pan: 0, tilt: 0, zoom: 1 };
    expect(invoked("set_manual_ptz_axes")).toEqual([["set_manual_ptz_axes", zoom]]);

    dispatchKey("keyup", "ShiftLeft");
    advance(50);

    expect(invoked("clear_manual_ptz_axes")).toHaveLength(0);
    expect(invoked("set_manual_ptz_axes")).toEqual([
      ["set_manual_ptz_axes", zoom],
      ["set_manual_ptz_axes", zoom],
    ]);
    expect(useHotkeyStore.getState().holdAxes).toEqual(zoom);

    dispatchKey("keyup", "ArrowUp");

    expect(invoked("clear_manual_ptz_axes")).toEqual([["clear_manual_ptz_axes"]]);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(2);
    expect(useHotkeyStore.getState().holdAxes).toBeNull();
  });

  it("does not re-dispatch hold or discrete actions on e.repeat", () => {
    useHotkeyStore.setState({
      bindings: {
        ...defaultHotkeyBindings(),
        "Preset Load 1": { ctrl: false, alt: false, shift: false, key: "Digit1" },
      },
    });
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "ArrowLeft");
    dispatchKey("keydown", "ArrowLeft", { repeat: true });
    dispatchKey("keydown", "ArrowLeft", { repeat: true });

    expect(invoked("set_manual_ptz_axes")).toEqual([["set_manual_ptz_axes", PAN_LEFT]]);

    advance(50);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(2);

    dispatchKey("keydown", "Digit1");
    dispatchKey("keydown", "Digit1", { repeat: true });
    dispatchKey("keydown", "Digit1", { repeat: true });
    dispatchKey("keyup", "Digit1");

    expect(invoked("dispatch_button_action")).toEqual([
      ["dispatch_button_action", { action: "Preset Load 1" }],
    ]);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(2);
  });

  it("dispatches a discrete action once per keydown", () => {
    useHotkeyStore.setState({
      bindings: {
        "Preset Load 1": { ctrl: false, alt: false, shift: false, key: "Digit1" },
      },
    });
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "Digit1");
    dispatchKey("keyup", "Digit1");

    expect(invoked("dispatch_button_action")).toEqual([
      ["dispatch_button_action", { action: "Preset Load 1" }],
    ]);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(0);
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(0);
    expect(useHotkeyStore.getState().holdAxes).toBeNull();
  });

  it("ignores key events whose target is a text input", () => {
    useHotkeyStore.setState({
      bindings: {
        ...defaultHotkeyBindings(),
        "Preset Load 1": { ctrl: false, alt: false, shift: false, key: "Digit1" },
      },
    });
    renderHook(() => useHotkeys());

    const input = document.createElement("input");
    document.body.appendChild(input);

    let sawInputTarget = false;
    const probe = (event: Event) => {
      if (event.target === input) sawInputTarget = true;
    };
    window.addEventListener("keydown", probe, { capture: true });

    dispatchKey("keydown", "ArrowLeft", undefined, input);
    dispatchKey("keydown", "Digit1", undefined, input);
    dispatchKey("keyup", "ArrowLeft", undefined, input);

    window.removeEventListener("keydown", probe, { capture: true });

    expect(sawInputTarget).toBe(true);
    expect(h.invoke).not.toHaveBeenCalled();
    expect(useHotkeyStore.getState().holdAxes).toBeNull();
  });

  it("releases every hold on window blur", () => {
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "ArrowLeft");
    dispatchKey("keydown", "ArrowUp");
    advance(50);
    expect(useHotkeyStore.getState().holdAxes).toEqual({ pan: -1, tilt: 1, zoom: 0 });

    act(() => {
      window.dispatchEvent(new Event("blur"));
    });

    expect(invoked("clear_manual_ptz_axes")).toEqual([["clear_manual_ptz_axes"]]);
    expect(useHotkeyStore.getState().holdAxes).toBeNull();

    const setsAfterBlur = invoked("set_manual_ptz_axes").length;
    advance(200);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(setsAfterBlur);
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(1);

    dispatchKey("keydown", "ArrowLeft");
    const sets = invoked("set_manual_ptz_axes");
    expect(sets).toHaveLength(setsAfterBlur + 1);
    expect(sets[sets.length - 1]).toEqual(["set_manual_ptz_axes", PAN_LEFT]);
  });

  it("releases every hold when the document becomes hidden", () => {
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "PageUp");
    expect(invoked("set_manual_ptz_axes")).toEqual([
      ["set_manual_ptz_axes", { pan: 0, tilt: 0, zoom: 1 }],
    ]);

    act(() => {
      setVisibility("hidden");
      document.dispatchEvent(new Event("visibilitychange"));
    });

    expect(invoked("clear_manual_ptz_axes")).toEqual([["clear_manual_ptz_axes"]]);
    expect(useHotkeyStore.getState().holdAxes).toBeNull();

    advance(200);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(1);
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(1);

    setVisibility("visible");
    dispatchKey("keydown", "PageUp");
    expect(invoked("set_manual_ptz_axes")).toHaveLength(2);
  });

  it("releases every hold when the hook unmounts", () => {
    const { unmount } = renderHook(() => useHotkeys());

    dispatchKey("keydown", "ArrowRight");
    dispatchKey("keydown", "PageDown");
    advance(50);
    const setsWhileMounted = invoked("set_manual_ptz_axes").length;
    expect(useHotkeyStore.getState().holdAxes).toEqual({ pan: 1, tilt: 0, zoom: -1 });

    unmount();

    expect(invoked("clear_manual_ptz_axes")).toEqual([["clear_manual_ptz_axes"]]);
    expect(useHotkeyStore.getState().holdAxes).toBeNull();

    advance(200);
    expect(invoked("set_manual_ptz_axes")).toHaveLength(setsWhileMounted);
    expect(invoked("clear_manual_ptz_axes")).toHaveLength(1);
  });

  it("a failing discrete action pushes one toast with the dto message", async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "dispatch_button_action") {
        throw { code: "NoActiveCamera", message: "No active camera selected", detail: null };
      }
      return undefined;
    });
    useHotkeyStore.setState({
      bindings: {
        "Preset Load 1": { ctrl: false, alt: false, shift: false, key: "Digit1" },
      },
    });
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "Digit1");
    dispatchKey("keyup", "Digit1");
    dispatchKey("keydown", "Digit1");
    await settle();

    expect(invoked("dispatch_button_action")).toEqual([
      ["dispatch_button_action", { action: "Preset Load 1" }],
      ["dispatch_button_action", { action: "Preset Load 1" }],
    ]);
    expect(useToastStore.getState().toasts).toHaveLength(1);
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      message: "No active camera selected",
      kind: "error",
    });
  });

  it("a successful discrete action pushes none", async () => {
    useHotkeyStore.setState({
      bindings: {
        "Preset Load 1": { ctrl: false, alt: false, shift: false, key: "Digit1" },
      },
    });
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "Digit1");
    await settle();

    expect(invoked("dispatch_button_action")).toEqual([
      ["dispatch_button_action", { action: "Preset Load 1" }],
    ]);
    expect(useToastStore.getState().toasts).toHaveLength(0);
  });

  it("a failing hold axes push does not toast", async () => {
    h.invoke.mockImplementation(async () => {
      throw { code: "NoActiveCamera", message: "No active camera selected", detail: null };
    });
    renderHook(() => useHotkeys());

    dispatchKey("keydown", "ArrowLeft");
    await settle();

    expect(invoked("set_manual_ptz_axes").length).toBeGreaterThan(0);
    expect(useToastStore.getState().toasts).toHaveLength(0);

    advance(50);
    await settle();

    expect(invoked("set_manual_ptz_axes").length).toBeGreaterThan(1);
    expect(invoked("dispatch_button_action")).toHaveLength(0);
    expect(useToastStore.getState().toasts).toHaveLength(0);
  });

  describe("app actions", () => {
    const APP_KEYS = ["F1", "F2", "F3", "F4", "F6", "F7", "F8", "F9", "F10"] as const;

    function bindAppActions() {
      useHotkeyStore.setState({
        bindings: Object.fromEntries(
          APP_ACTIONS.map((action, i) => [
            action,
            { ctrl: false, alt: false, shift: false, key: APP_KEYS[i] },
          ]),
        ),
      });
    }

    beforeEach(() => {
      bindAppActions();
      useUiStore.setState({ layoutMode: "pip", activeNav: "cameras" });
    });

    it("Layout Next cycles grid -> pip -> list -> grid", () => {
      useUiStore.setState({ layoutMode: "grid" });
      renderHook(() => useHotkeys());

      dispatchKey("keydown", "F1");
      expect(useUiStore.getState().layoutMode).toBe("pip");
      dispatchKey("keydown", "F1");
      expect(useUiStore.getState().layoutMode).toBe("list");
      dispatchKey("keydown", "F1");
      expect(useUiStore.getState().layoutMode).toBe("grid");
      expect(h.invoke).not.toHaveBeenCalled();
    });

    it("Layout List sets list", () => {
      renderHook(() => useHotkeys());

      dispatchKey("keydown", "F4");
      expect(useUiStore.getState().layoutMode).toBe("list");
      dispatchKey("keydown", "F3");
      expect(useUiStore.getState().layoutMode).toBe("pip");
      dispatchKey("keydown", "F2");
      expect(useUiStore.getState().layoutMode).toBe("grid");
      expect(h.invoke).not.toHaveBeenCalled();
    });

    it("Go to Settings sets activeNav settings", () => {
      renderHook(() => useHotkeys());

      dispatchKey("keydown", "F7");
      expect(useUiStore.getState().activeNav).toBe("settings");
      dispatchKey("keydown", "F6");
      expect(useUiStore.getState().activeNav).toBe("cameras");
      dispatchKey("keydown", "F8");
      expect(useUiStore.getState().activeNav).toBe("controller");
      dispatchKey("keydown", "F9");
      expect(useUiStore.getState().activeNav).toBe("hotkeys");
      dispatchKey("keydown", "F10");
      expect(useUiStore.getState().activeNav).toBe("advanced");
      expect(h.invoke).not.toHaveBeenCalled();
    });

    it("app actions do not call dispatch_button_action", () => {
      renderHook(() => useHotkeys());

      for (const key of APP_KEYS) {
        dispatchKey("keydown", key);
        dispatchKey("keyup", key);
      }

      expect(invoked("dispatch_button_action")).toHaveLength(0);
      expect(h.invoke).not.toHaveBeenCalled();
      expect(useToastStore.getState().toasts).toHaveLength(0);
    });

    it("app action ignored while recording or typing in an input", () => {
      renderHook(() => useHotkeys());

      act(() => {
        useHotkeyStore.setState({ recordingAction: "Preset Load 1" });
      });
      dispatchKey("keydown", "F7");
      dispatchKey("keydown", "F4");
      expect(useUiStore.getState().activeNav).toBe("cameras");
      expect(useUiStore.getState().layoutMode).toBe("pip");

      act(() => {
        useHotkeyStore.setState({ recordingAction: null });
      });
      const input = document.createElement("input");
      document.body.appendChild(input);
      dispatchKey("keydown", "F7", undefined, input);
      dispatchKey("keydown", "F4", undefined, input);
      expect(useUiStore.getState().activeNav).toBe("cameras");
      expect(useUiStore.getState().layoutMode).toBe("pip");
      expect(h.invoke).not.toHaveBeenCalled();
    });

    it("app actions work regardless of ptz input arming", () => {
      // Arming is enforced only inside Rust dispatch_button_action; app actions never invoke it.
      renderHook(() => useHotkeys());

      dispatchKey("keydown", "F1");
      dispatchKey("keydown", "F7");

      expect(useUiStore.getState().layoutMode).toBe("list");
      expect(useUiStore.getState().activeNav).toBe("settings");
      expect(h.invoke).not.toHaveBeenCalled();
      expect(useToastStore.getState().toasts).toHaveLength(0);
    });
  });
});
