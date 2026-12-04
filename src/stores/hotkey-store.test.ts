// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));

import type { HotkeyChord } from "../lib/hotkeys";
import { defaultHotkeyBindings } from "../lib/hotkeys";
import { useHotkeyStore } from "./hotkey-store";

const chord: HotkeyChord = { ctrl: true, alt: false, shift: false, key: "KeyA" };

const loadedBindings: Record<string, HotkeyChord> = {
  "Pan Left": chord,
  "Zoom In": { ctrl: false, alt: false, shift: true, key: "Equal" },
};

const dto = { code: "ConfigError", message: "cannot read hotkeys", detail: null };

beforeEach(() => {
  h.invoke.mockReset();
  useHotkeyStore.setState({
    bindings: defaultHotkeyBindings(),
    loaded: false,
    loading: false,
    error: null,
    recordingAction: null,
    holdAxes: null,
  });
});

describe("hotkey store errors", () => {
  it("load stores the returned bindings", async () => {
    h.invoke.mockResolvedValue(loadedBindings);

    await useHotkeyStore.getState().loadBindings();

    expect(h.invoke).toHaveBeenCalledWith("get_hotkey_bindings");
    expect(useHotkeyStore.getState().bindings).toEqual(loadedBindings);
    expect(useHotkeyStore.getState().loaded).toBe(true);
    expect(useHotkeyStore.getState().loading).toBe(false);
    expect(useHotkeyStore.getState().error).toBeNull();
  });

  it("load rejection stores the dto message", async () => {
    h.invoke.mockRejectedValue(dto);

    await useHotkeyStore.getState().loadBindings();

    expect(useHotkeyStore.getState().error).toBe(dto.message);
    expect(useHotkeyStore.getState().error).not.toBe("[object Object]");
    expect(useHotkeyStore.getState().loaded).toBe(true);
    expect(useHotkeyStore.getState().loading).toBe(false);
    expect(useHotkeyStore.getState().bindings).toEqual(defaultHotkeyBindings());
  });

  it("setBinding rethrows the invoke rejection", async () => {
    h.invoke.mockRejectedValue(dto);

    await expect(useHotkeyStore.getState().setBinding("Pan Left", chord)).rejects.toBe(dto);
    expect(h.invoke).toHaveBeenCalledWith("set_hotkey_binding", {
      action: "Pan Left",
      chord,
    });
  });

  it("clearBinding rethrows the invoke rejection", async () => {
    h.invoke.mockRejectedValue(dto);

    await expect(useHotkeyStore.getState().clearBinding("Pan Left")).rejects.toBe(dto);
    expect(h.invoke).toHaveBeenCalledWith("clear_hotkey_binding", { action: "Pan Left" });
  });

  it("resetDefaults rethrows the invoke rejection", async () => {
    h.invoke.mockRejectedValue(dto);

    await expect(useHotkeyStore.getState().resetDefaults()).rejects.toBe(dto);
    expect(h.invoke).toHaveBeenCalledWith("reset_hotkey_defaults");
  });
});
