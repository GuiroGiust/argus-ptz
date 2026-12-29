// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));

import type { HotkeyChord } from "../lib/hotkeys";
import { defaultHotkeyBindings } from "../lib/hotkeys";
import { HOTKEY_MUTATION_TIMEOUT_MS, useHotkeyStore } from "./hotkey-store";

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

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const staleBindings: Record<string, HotkeyChord> = {
  "Tilt Up": { ctrl: false, alt: true, shift: false, key: "KeyW" },
};

const mutatedBindings: Record<string, HotkeyChord> = {
  "Pan Left": { ctrl: false, alt: false, shift: false, key: "KeyQ" },
};

/** Loads read from the given deferreds in call order; mutations resolve with mutatedBindings. */
function routeInvokes(loads: Deferred<Record<string, HotkeyChord>>[]) {
  let loadIndex = 0;
  h.invoke.mockImplementation(async (cmd: string) => {
    if (cmd === "get_hotkey_bindings") return loads[loadIndex++].promise;
    if (cmd === "set_hotkey_binding") return { bindings: mutatedBindings, replaced_action: null };
    return mutatedBindings;
  });
}

function expectMutated() {
  const s = useHotkeyStore.getState();
  expect(s.bindings).toEqual(mutatedBindings);
  expect(s.loaded).toBe(true);
  expect(s.loading).toBe(false);
  expect(s.error).toBeNull();
}

describe("hotkey store load race", () => {
  it("late_load_reply_does_not_rewind_setBinding", async () => {
    const load = deferred<Record<string, HotkeyChord>>();
    routeInvokes([load]);

    const loading = useHotkeyStore.getState().loadBindings();
    expect(useHotkeyStore.getState().loading).toBe(true);

    await useHotkeyStore.getState().setBinding("Pan Left", chord);
    expectMutated();

    load.resolve(staleBindings);
    await loading;
    expectMutated();
  });

  it("late_load_error_does_not_rewind_setBinding_to_defaults", async () => {
    const load = deferred<Record<string, HotkeyChord>>();
    routeInvokes([load]);

    const loading = useHotkeyStore.getState().loadBindings();
    await useHotkeyStore.getState().setBinding("Pan Left", chord);
    expectMutated();

    load.reject(dto);
    await loading;
    expectMutated();
    expect(useHotkeyStore.getState().bindings).not.toEqual(defaultHotkeyBindings());
  });

  it("late_load_reply_does_not_rewind_clearBinding_or_resetDefaults", async () => {
    for (const mutate of [
      () => useHotkeyStore.getState().clearBinding("Pan Left"),
      () => useHotkeyStore.getState().resetDefaults(),
    ]) {
      useHotkeyStore.setState({ bindings: defaultHotkeyBindings(), loaded: false, loading: false, error: null });
      const load = deferred<Record<string, HotkeyChord>>();
      routeInvokes([load]);

      const loading = useHotkeyStore.getState().loadBindings();
      await mutate();
      expectMutated();

      load.resolve(staleBindings);
      await loading;
      expectMutated();
    }
  });

  it("overlapping_loadBindings_keeps_latest_reply", async () => {
    const first = deferred<Record<string, HotkeyChord>>();
    const second = deferred<Record<string, HotkeyChord>>();
    routeInvokes([first, second]);

    const load1 = useHotkeyStore.getState().loadBindings();
    const load2 = useHotkeyStore.getState().loadBindings();

    second.resolve(mutatedBindings);
    await load2;
    expectMutated();

    first.resolve(staleBindings);
    await load1;
    expectMutated();

    const third = deferred<Record<string, HotkeyChord>>();
    const fourth = deferred<Record<string, HotkeyChord>>();
    routeInvokes([third, fourth]);
    const load3 = useHotkeyStore.getState().loadBindings();
    const load4 = useHotkeyStore.getState().loadBindings();
    fourth.resolve(mutatedBindings);
    await load4;
    third.reject(dto);
    await load3;
    expectMutated();
  });

  it("normal_loadBindings_sets_bindings_loaded_and_clears_loading", async () => {
    h.invoke.mockResolvedValue(loadedBindings);

    await useHotkeyStore.getState().loadBindings();

    const s = useHotkeyStore.getState();
    expect(s.bindings).toEqual(loadedBindings);
    expect(s.loaded).toBe(true);
    expect(s.loading).toBe(false);
    expect(s.error).toBeNull();
  });
});

describe("hotkey store mutation order", () => {
  const panRight: HotkeyChord = { ctrl: false, alt: false, shift: false, key: "KeyD" };

  async function flushMicrotasks() {
    for (let i = 0; i < 5; i++) await Promise.resolve();
  }

  /** Each invoke returns the next deferred, in call order. */
  function queueInvokes(replies: Deferred<unknown>[]) {
    let index = 0;
    h.invoke.mockImplementation(() => replies[index++].promise);
  }

  it("late reply of an earlier clear does not restore a later-cleared binding", async () => {
    useHotkeyStore.setState({ bindings: { "Pan Left": chord, "Pan Right": panRight } });
    const first = deferred<unknown>();
    const second = deferred<unknown>();
    queueInvokes([first, second]);

    const clearLeft = useHotkeyStore.getState().clearBinding("Pan Left");
    const clearRight = useHotkeyStore.getState().clearBinding("Pan Right");

    second.resolve({});
    first.resolve({ "Pan Right": panRight });
    await clearLeft;
    await clearRight;

    expect(useHotkeyStore.getState().bindings).toEqual({});
  });

  it("mutations reach the backend one at a time", async () => {
    const first = deferred<unknown>();
    const second = deferred<unknown>();
    queueInvokes([first, second]);

    const clearLeft = useHotkeyStore.getState().clearBinding("Pan Left");
    const reset = useHotkeyStore.getState().resetDefaults();
    await flushMicrotasks();
    expect(h.invoke).toHaveBeenCalledTimes(1);

    first.resolve({});
    await clearLeft;
    await flushMicrotasks();
    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(h.invoke.mock.calls[1][0]).toBe("reset_hotkey_defaults");

    second.resolve(mutatedBindings);
    await reset;
    expect(useHotkeyStore.getState().bindings).toEqual(mutatedBindings);
  });

  it("a failed mutation does not block the next mutation", async () => {
    const first = deferred<unknown>();
    const second = deferred<unknown>();
    queueInvokes([first, second]);

    const failing = useHotkeyStore.getState().clearBinding("Pan Left");
    const next = useHotkeyStore.getState().setBinding("Pan Left", chord);
    await flushMicrotasks();
    expect(h.invoke).toHaveBeenCalledTimes(1);

    first.reject(dto);
    await expect(failing).rejects.toBe(dto);

    second.resolve({ bindings: mutatedBindings, replaced_action: null });
    await expect(next).resolves.toBeNull();
    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(useHotkeyStore.getState().bindings).toEqual(mutatedBindings);
  });

  it("a later mutation runs after setBinding settles", async () => {
    const first = deferred<unknown>();
    const second = deferred<unknown>();
    queueInvokes([first, second]);

    const set = useHotkeyStore.getState().setBinding("Pan Left", chord);
    const clear = useHotkeyStore.getState().clearBinding("Pan Left");
    await flushMicrotasks();
    expect(h.invoke).toHaveBeenCalledTimes(1);

    first.resolve({ bindings: mutatedBindings, replaced_action: null });
    await set;
    await flushMicrotasks();
    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(h.invoke.mock.calls[1][0]).toBe("clear_hotkey_binding");

    second.resolve({});
    await clear;
    expect(useHotkeyStore.getState().bindings).toEqual({});
  });

  it("a hung mutation times out and the next mutation still runs", async () => {
    vi.useFakeTimers();
    try {
      const hung = deferred<unknown>();
      const second = deferred<unknown>();
      queueInvokes([hung, second]);

      const stuck = useHotkeyStore.getState().clearBinding("Pan Left");
      const stuckResult = stuck.then(
        () => "resolved",
        (error: unknown) => (error instanceof Error ? error.message : String(error)),
      );
      const reset = useHotkeyStore.getState().resetDefaults();
      await flushMicrotasks();
      expect(h.invoke).toHaveBeenCalledTimes(1);

      await vi.advanceTimersByTimeAsync(HOTKEY_MUTATION_TIMEOUT_MS);
      expect(await stuckResult).toMatch(/timed out/);
      await flushMicrotasks();
      expect(h.invoke).toHaveBeenCalledTimes(2);
      expect(h.invoke.mock.calls[1][0]).toBe("reset_hotkey_defaults");

      second.resolve(mutatedBindings);
      await reset;
      expect(useHotkeyStore.getState().bindings).toEqual(mutatedBindings);
    } finally {
      vi.useRealTimers();
    }
  });

  it("a timed-out mutation reloads bindings when its late reply lands", async () => {
    vi.useFakeTimers();
    try {
      useHotkeyStore.setState({ bindings: { "Pan Left": chord } });
      const hung = deferred<unknown>();
      const reload = deferred<unknown>();
      queueInvokes([hung, reload]);

      const stuck = useHotkeyStore.getState().clearBinding("Pan Left");
      const stuckResult = stuck.then(
        () => "resolved",
        (error: unknown) => (error instanceof Error ? error.message : String(error)),
      );
      await vi.advanceTimersByTimeAsync(HOTKEY_MUTATION_TIMEOUT_MS);
      expect(await stuckResult).toMatch(/timed out/);
      expect(useHotkeyStore.getState().bindings).toEqual({ "Pan Left": chord });

      hung.resolve({});
      await flushMicrotasks();
      expect(h.invoke).toHaveBeenCalledTimes(2);
      expect(h.invoke.mock.calls[1][0]).toBe("get_hotkey_bindings");

      reload.resolve({});
      await flushMicrotasks();
      expect(useHotkeyStore.getState().bindings).toEqual({});
    } finally {
      vi.useRealTimers();
    }
  });
});
