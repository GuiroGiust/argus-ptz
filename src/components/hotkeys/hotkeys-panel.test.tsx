// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";

import type { HotkeyChord } from "../../lib/hotkeys";
import { defaultHotkeyBindings } from "../../lib/hotkeys";
import { useHotkeyStore } from "../../stores/hotkey-store";
import { HotkeysPanel } from "./hotkeys-panel";

const invoke = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({
  invoke,
}));

const CLEAR_ERROR = {
  code: "ConfigError",
  message: "cannot clear hotkey",
  detail: null,
};

function chordsEqual(a: HotkeyChord, b: HotkeyChord): boolean {
  return a.ctrl === b.ctrl && a.alt === b.alt && a.shift === b.shift && a.key === b.key;
}

/** Stand-in for the Tauri hotkey commands the panel drives through the store. */
async function handleInvoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> {
  if (cmd === "set_hotkey_binding") {
    const { action, chord } = args as { action: string; chord: HotkeyChord };
    const next = { ...useHotkeyStore.getState().bindings };
    let replaced: string | null = null;
    for (const [name, existing] of Object.entries(next)) {
      if (name !== action && chordsEqual(existing, chord)) {
        delete next[name];
        replaced = name;
      }
    }
    next[action] = chord;
    return { bindings: next, replaced_action: replaced };
  }
  if (cmd === "clear_hotkey_binding") {
    const { action } = args as { action: string };
    const next = { ...useHotkeyStore.getState().bindings };
    delete next[action];
    return next;
  }
  if (cmd === "reset_hotkey_defaults") {
    return defaultHotkeyBindings();
  }
  throw new Error(`unexpected invoke ${cmd}`);
}

function resetStore() {
  useHotkeyStore.setState({
    bindings: defaultHotkeyBindings(),
    loaded: false,
    loading: false,
    error: null,
    recordingAction: null,
    holdAxes: null,
  });
}

function actionRow(action: string): HTMLElement {
  const label = screen.getByTitle(action);
  const li = label.closest("li");
  if (!(li instanceof HTMLElement)) throw new Error(`no row for ${action}`);
  return li;
}

function chordText(action: string): string {
  return within(actionRow(action)).getByText(/./, {
    selector: "span.font-mono",
  }).textContent ?? "";
}

function recordButton(action: string): HTMLElement {
  return within(actionRow(action)).getByRole("button", { name: /^(Record|…)$/ });
}

async function flush() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
}

/** Invoke stays pending until `release`, so a second key can land mid-save. */
function deferredInvoke() {
  let release: () => void = () => {};
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { gate, release };
}

function keydown(code: string, init?: KeyboardEventInit) {
  window.dispatchEvent(
    new KeyboardEvent("keydown", {
      bubbles: true,
      cancelable: true,
      ...init,
      code,
    }),
  );
}

async function press(code: string) {
  await act(async () => {
    window.dispatchEvent(
      new KeyboardEvent("keydown", {
        bubbles: true,
        cancelable: true,
        code,
      }),
    );
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
}

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation(handleInvoke);
  resetStore();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("HotkeysPanel", () => {
  it("renders categories and the current bindings", () => {
    render(<HotkeysPanel />);

    expect(screen.getByRole("heading", { name: "Hotkeys" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Continuous PTZ" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Camera selection" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Presets" })).toBeTruthy();
    expect(chordText("Pan Left")).toBe("←");
    expect(chordText("Tilt Up")).toBe("↑");
    expect(chordText("Pan Right")).toBe("→");
    expect(chordText("Zoom In")).toBe("PageUp");
    expect(chordText("Zoom Out")).toBe("PageDown");
    expect(chordText("Focus Near")).toBe("—");
    expect(screen.queryByText("Listening…")).toBeNull();
  });

  it("applies a keydown chord from record mode", async () => {
    render(<HotkeysPanel />);

    fireEvent.click(recordButton("Focus Near"));
    expect(useHotkeyStore.getState().recordingAction).toBe("Focus Near");
    expect(screen.getByText("Listening…")).toBeTruthy();

    await press("ControlLeft");
    await press("KeyQ");

    expect(invoke).toHaveBeenCalledWith("set_hotkey_binding", {
      action: "Focus Near",
      chord: { ctrl: true, alt: false, shift: false, key: "KeyQ" },
    });
    expect(chordText("Focus Near")).toBe("Ctrl+Q");
    expect(screen.getByText("Ctrl+Q → Focus Near")).toBeTruthy();
    expect(useHotkeyStore.getState().recordingAction).toBeNull();
    expect(screen.queryByText("Listening…")).toBeNull();
    expect(recordButton("Focus Near").textContent).toBe("Record");
  });

  it("keeps the old bindings when a chord conflict is dismissed", async () => {
    render(<HotkeysPanel />);
    const before = structuredClone(useHotkeyStore.getState().bindings);

    fireEvent.click(recordButton("Tilt Up"));
    await press("ArrowLeft");

    expect(invoke).not.toHaveBeenCalled();
    expect(screen.getByText("Used by Pan Left")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Replace" })).toBeTruthy();
    expect(useHotkeyStore.getState().recordingAction).toBeNull();
    expect(screen.queryByText("Listening…")).toBeNull();

    fireEvent.click(screen.getByTitle("Dismiss"));

    expect(screen.queryByText("Used by Pan Left")).toBeNull();
    expect(screen.queryByRole("button", { name: "Replace" })).toBeNull();
    expect(useHotkeyStore.getState().bindings).toEqual(before);
    expect(chordText("Tilt Up")).toBe("↑");
    expect(chordText("Pan Left")).toBe("←");
  });

  it("reassigns a conflicting chord when Replace is accepted", async () => {
    render(<HotkeysPanel />);

    fireEvent.click(recordButton("Tilt Up"));
    await press("ArrowLeft");
    fireEvent.click(screen.getByRole("button", { name: "Replace" }));
    await flush();

    expect(invoke).toHaveBeenCalledWith("set_hotkey_binding", {
      action: "Tilt Up",
      chord: { ctrl: false, alt: false, shift: false, key: "ArrowLeft" },
    });
    expect(chordText("Tilt Up")).toBe("←");
    expect(chordText("Pan Left")).toBe("—");
    expect(screen.getByText("← → Tilt Up (was Pan Left)")).toBeTruthy();
    expect(useHotkeyStore.getState().recordingAction).toBeNull();
  });

  it("Escape exits record mode without changing the binding", async () => {
    render(<HotkeysPanel />);
    const before = structuredClone(useHotkeyStore.getState().bindings);

    fireEvent.click(recordButton("Pan Left"));
    await press("Escape");

    expect(invoke).not.toHaveBeenCalled();
    expect(useHotkeyStore.getState().recordingAction).toBeNull();
    expect(useHotkeyStore.getState().bindings).toEqual(before);
    expect(screen.getByText("Record cancelled")).toBeTruthy();
    expect(screen.queryByText("Listening…")).toBeNull();
    expect(chordText("Pan Left")).toBe("←");
    expect(recordButton("Pan Left").textContent).toBe("Record");
  });

  it("Backspace clears the binding and exits record mode", async () => {
    render(<HotkeysPanel />);

    fireEvent.click(recordButton("Pan Left"));
    await press("Backspace");

    expect(invoke).toHaveBeenCalledWith("clear_hotkey_binding", { action: "Pan Left" });
    expect(chordText("Pan Left")).toBe("—");
    expect(screen.getByText("Cleared binding for Pan Left")).toBeTruthy();
    expect(useHotkeyStore.getState().recordingAction).toBeNull();
    expect(screen.queryByText("Listening…")).toBeNull();
    expect(recordButton("Pan Left").textContent).toBe("Record");
  });

  it("exits record mode when clearing a binding fails", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "clear_hotkey_binding") throw CLEAR_ERROR;
      return handleInvoke(cmd);
    });

    render(<HotkeysPanel />);
    fireEvent.click(recordButton("Pan Left"));
    expect(screen.getByText("Listening…")).toBeTruthy();

    await press("Backspace");

    expect(invoke).toHaveBeenCalledWith("clear_hotkey_binding", { action: "Pan Left" });
    expect(screen.getByText(CLEAR_ERROR.message)).toBeTruthy();
    expect(chordText("Pan Left")).toBe("←");
    expect(useHotkeyStore.getState().recordingAction).toBeNull();
    expect(screen.queryByText("Listening…")).toBeNull();
    expect(recordButton("Pan Left").textContent).toBe("Record");
  });

  it("a second chord during an in-flight save does not invoke set_hotkey_binding again", async () => {
    const pending = deferredInvoke();
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "set_hotkey_binding") await pending.gate;
      return handleInvoke(cmd, args);
    });

    render(<HotkeysPanel />);
    fireEvent.click(recordButton("Focus Near"));

    await act(async () => {
      keydown("KeyQ");
      keydown("KeyW");
    });

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("set_hotkey_binding", {
      action: "Focus Near",
      chord: { ctrl: false, alt: false, shift: false, key: "KeyQ" },
    });

    await act(async () => {
      pending.release();
      await pending.gate;
    });
    await flush();

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(chordText("Focus Near")).toBe("Q");
    expect(screen.getByText("Q → Focus Near")).toBeTruthy();
    expect(useHotkeyStore.getState().recordingAction).toBeNull();
    expect(screen.queryByText("Listening…")).toBeNull();
  });

  it("held Backspace (repeat) clears once", async () => {
    const pending = deferredInvoke();
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "clear_hotkey_binding") await pending.gate;
      return handleInvoke(cmd, args);
    });

    render(<HotkeysPanel />);
    fireEvent.click(recordButton("Pan Left"));

    await act(async () => {
      keydown("Backspace");
      keydown("Backspace", { repeat: true });
      keydown("Backspace", { repeat: true });
    });

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("clear_hotkey_binding", { action: "Pan Left" });

    await act(async () => {
      pending.release();
      await pending.gate;
    });
    await flush();

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(chordText("Pan Left")).toBe("—");
    expect(screen.getByText("Cleared binding for Pan Left")).toBeTruthy();
    expect(useHotkeyStore.getState().recordingAction).toBeNull();
    expect(screen.queryByText("Listening…")).toBeNull();
  });

  it("Escape still cancels record mode", async () => {
    render(<HotkeysPanel />);
    const before = structuredClone(useHotkeyStore.getState().bindings);

    fireEvent.click(recordButton("Zoom In"));
    expect(useHotkeyStore.getState().recordingAction).toBe("Zoom In");
    expect(screen.getByText("Listening…")).toBeTruthy();

    await press("ShiftLeft");
    await press("Escape");

    expect(invoke).not.toHaveBeenCalled();
    expect(useHotkeyStore.getState().recordingAction).toBeNull();
    expect(useHotkeyStore.getState().bindings).toEqual(before);
    expect(screen.getByText("Record cancelled")).toBeTruthy();
    expect(screen.queryByText("Listening…")).toBeNull();
    expect(recordButton("Zoom In").textContent).toBe("Record");
    expect(chordText("Zoom In")).toBe("PageUp");
  });

  it("does not reset when the confirm prompt is cancelled", () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    render(<HotkeysPanel />);

    fireEvent.click(screen.getByRole("button", { name: "Reset" }));

    expect(confirm).toHaveBeenCalledWith("Reset all hotkeys to defaults (arrow/PageUp PTZ)?");
    expect(invoke).not.toHaveBeenCalled();
    expect(screen.queryByText("Defaults restored")).toBeNull();
    expect(chordText("Pan Left")).toBe("←");
  });

  it("invokes reset when the confirm prompt is accepted", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
    useHotkeyStore.setState({
      bindings: {
        "Pan Left": { ctrl: true, alt: false, shift: false, key: "KeyZ" },
      },
    });
    render(<HotkeysPanel />);
    expect(chordText("Pan Left")).toBe("Ctrl+Z");
    expect(chordText("Zoom In")).toBe("—");

    fireEvent.click(screen.getByRole("button", { name: "Reset" }));
    await flush();

    expect(confirm).toHaveBeenCalledWith("Reset all hotkeys to defaults (arrow/PageUp PTZ)?");
    expect(invoke).toHaveBeenCalledWith("reset_hotkey_defaults");
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Defaults restored")).toBeTruthy();
    expect(chordText("Pan Left")).toBe("←");
    expect(chordText("Zoom In")).toBe("PageUp");
    expect(chordText("Focus Near")).toBe("—");
  });
});
