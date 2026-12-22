// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EVENTS, type ControllerInfo, type VendorProfile } from "../lib/constants";
import { useControllerStore } from "../stores/controller-store";
import { useUiStore } from "../stores/ui-store";
import { useControllerPoll } from "./use-controller-poll";

const LIST_REFRESH_MS = 2500;
const CONTROLLER_ID = "054C:09CC_0";
const PROFILE_NAME = "Broadcast";

const h = vi.hoisted(() => {
  type Handler = (event: { payload: unknown }) => void;
  const handlers = new Map<string, Set<Handler>>();
  const invoke = vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined);
  const listen = vi.fn(async (event: string, handler: Handler) => {
    const set = handlers.get(event) ?? new Set<Handler>();
    handlers.set(event, set);
    set.add(handler);
    return () => {
      set.delete(handler);
    };
  });
  return { handlers, invoke, listen };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: h.listen }));

const pad: ControllerInfo = {
  display_name: "Pad",
  id: CONTROLLER_ID,
  controller_type: "gamepad",
  available_axes: ["left_x"],
  button_count: 10,
  axes: [],
  has_vendor_profile: true,
  button_byte_offsets: [0],
};

const otherPad: ControllerInfo = {
  ...pad,
  id: "054C:05C4_1",
  display_name: "Other",
};

const profileMappings = [{ action: "Zoom In", primary_button: "A", secondary_button: null }];

const loadedProfile = {
  pan_tilt_speed_axis: "lt",
  zoom_speed_axis: "rt",
  mappings: profileMappings,
};

function vendorAxis(
  mapping_type: "axis" | "button" | "dpad",
  rest?: number,
): VendorProfile["axes"][string] {
  return {
    offset: 0,
    logical_min: 0,
    logical_max: 255,
    mapping_type,
    inverted: false,
    rest,
  };
}

const vendorProfile: VendorProfile = {
  name: "dualshock",
  report_id: 1,
  axes: {
    pan: vendorAxis("axis", 0.15),
    trigger: vendorAxis("button", 0.5),
    hat: vendorAxis("dpad", 0.2),
    loose: vendorAxis("axis", Number.NaN),
  },
};

const emptyDerived = {
  controllers: [] as ControllerInfo[],
  activeControllerId: null,
  activeProfileId: null,
  vendorAxisRests: {} as Record<string, number>,
  speedAxisNames: { panTilt: "", zoom: "" },
  buttonMappings: [] as typeof profileMappings,
  lastButtons: "",
  lastCommand: "",
};

function invoked(command: string): unknown[][] {
  return h.invoke.mock.calls.filter((call) => call[0] === command);
}

function resetStores() {
  useControllerStore.setState({ ...emptyDerived });
  useUiStore.setState({ activeNav: "cameras", remapDialogOpen: false });
}

async function flush() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
}

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

async function emit(event: string, payload: unknown) {
  const handlers = [...(h.handlers.get(event) ?? [])];
  if (handlers.length === 0) throw new Error(`no ${event} listener`);
  await act(async () => {
    for (const handler of handlers) handler({ payload });
    await vi.advanceTimersByTimeAsync(0);
  });
}

function defer<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function settle<T>(resolve: (value: T) => void, value: T) {
  await act(async () => {
    resolve(value);
    await vi.advanceTimersByTimeAsync(0);
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  h.handlers.clear();
  h.invoke.mockReset();
  h.invoke.mockImplementation(async () => undefined);
  h.listen.mockClear();
  resetStores();
});

afterEach(() => {
  cleanup();
  h.handlers.clear();
  resetStores();
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe("useControllerPoll", () => {
  it("stores list_controllers when the mount refresh fires", async () => {
    h.invoke.mockImplementation(async (cmd: string) => (cmd === "list_controllers" ? [pad] : undefined));

    renderHook(() => useControllerPoll());
    await flush();

    expect(invoked("list_controllers")).toHaveLength(0);
    expect(useControllerStore.getState().controllers).toEqual([]);

    await advance(LIST_REFRESH_MS - 1);
    expect(invoked("list_controllers")).toHaveLength(0);

    await advance(1);

    expect(invoked("list_controllers")).toEqual([["list_controllers"]]);
    expect(useControllerStore.getState().controllers).toEqual([pad]);
  });

  it("re-invokes list_controllers on the 2500ms refresh and on controller or remap edges, without collapsing them", async () => {
    h.invoke.mockImplementation(async (cmd: string) => (cmd === "list_controllers" ? [pad, otherPad] : undefined));

    renderHook(() => useControllerPoll());
    await flush();

    act(() => {
      useUiStore.getState().setActiveNav("controller");
    });
    await flush();

    expect(invoked("list_controllers")).toEqual([["list_controllers"]]);
    expect(useControllerStore.getState().controllers).toEqual([pad, otherPad]);

    act(() => {
      useUiStore.getState().setActiveNav("controller");
      useUiStore.getState().setActiveNav("settings");
    });
    await flush();
    expect(invoked("list_controllers")).toHaveLength(1);

    act(() => {
      useUiStore.getState().setActiveNav("controller");
    });
    await flush();
    expect(invoked("list_controllers")).toHaveLength(2);

    await advance(LIST_REFRESH_MS);
    expect(invoked("list_controllers")).toHaveLength(3);
    expect(useControllerStore.getState().controllers).toEqual([pad, otherPad]);

    act(() => {
      useUiStore.getState().openRemapDialog();
      useUiStore.getState().openRemapDialog();
    });
    await flush();
    expect(invoked("list_controllers")).toHaveLength(4);

    act(() => {
      useUiStore.getState().closeRemapDialog();
      useUiStore.getState().openRemapDialog();
    });
    await flush();
    expect(invoked("list_controllers")).toHaveLength(5);

    await advance(LIST_REFRESH_MS);
    expect(invoked("list_controllers")).toHaveLength(5);
  });

  it("does not invoke list_controllers after unmount", async () => {
    const { unmount } = renderHook(() => useControllerPoll());
    await flush();

    unmount();

    await advance(LIST_REFRESH_MS * 2);
    act(() => {
      useUiStore.getState().setActiveNav("controller");
      useUiStore.getState().openRemapDialog();
    });
    await flush();

    expect(h.invoke).not.toHaveBeenCalled();
    expect(useControllerStore.getState().controllers).toEqual([]);
  });

  it("loads the controller profile and vendor profile with the profile name and vid:pid", async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "load_controller_profile") return loadedProfile;
      if (cmd === "load_vendor_profile") return vendorProfile;
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: PROFILE_NAME,
    });

    expect(invoked("load_controller_profile")).toEqual([
      ["load_controller_profile", { name: PROFILE_NAME }],
    ]);
    expect(invoked("load_vendor_profile")).toEqual([
      ["load_vendor_profile", { vidPid: "054C:09CC" }],
    ]);

    const state = useControllerStore.getState();
    expect(state.activeControllerId).toBe(CONTROLLER_ID);
    expect(state.activeProfileId).toBe(PROFILE_NAME);
    expect(state.speedAxisNames).toEqual({ panTilt: "lt", zoom: "rt" });
    expect(state.buttonMappings).toEqual(profileMappings);
    expect(state.vendorAxisRests).toEqual({ pan: 0.15 });
  });

  it("passes a controller id without a colon through as the vendor key", async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "load_controller_profile") return { ...loadedProfile, mappings: undefined };
      if (cmd === "load_vendor_profile") return vendorProfile;
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: "gamepad-1",
      profile_name: PROFILE_NAME,
    });

    expect(invoked("load_vendor_profile")).toEqual([
      ["load_vendor_profile", { vidPid: "gamepad-1" }],
    ]);
    expect(useControllerStore.getState().buttonMappings).toEqual([]);
    expect(useControllerStore.getState().speedAxisNames).toEqual({ panTilt: "lt", zoom: "rt" });
  });

  it("invokes profile loads once per active-profile event", async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "load_controller_profile") return loadedProfile;
      if (cmd === "load_vendor_profile") return vendorProfile;
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    const payload = { controller_id: CONTROLLER_ID, profile_name: PROFILE_NAME };
    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, payload);
    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, payload);

    expect(invoked("load_controller_profile")).toHaveLength(2);
    expect(invoked("load_vendor_profile")).toHaveLength(2);
    expect(useControllerStore.getState().activeProfileId).toBe(PROFILE_NAME);
    expect(useControllerStore.getState().vendorAxisRests).toEqual({ pan: 0.15 });
  });

  it("clears derived profile state when profile and vendor loads reject", async () => {
    useControllerStore.setState({
      activeControllerId: CONTROLLER_ID,
      activeProfileId: "Old",
      speedAxisNames: { panTilt: "lx", zoom: "ly" },
      buttonMappings: [{ action: "Pan Left", primary_button: "X", secondary_button: null }],
      vendorAxisRests: { pan: 0.2 },
      lastButtons: "X",
      lastCommand: "Pan Left",
    });
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "load_controller_profile" || cmd === "load_vendor_profile") {
        throw new Error(`${cmd} failed`);
      }
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: PROFILE_NAME,
    });

    expect(invoked("load_controller_profile")).toEqual([
      ["load_controller_profile", { name: PROFILE_NAME }],
    ]);
    expect(invoked("load_vendor_profile")).toEqual([
      ["load_vendor_profile", { vidPid: "054C:09CC" }],
    ]);

    const state = useControllerStore.getState();
    expect(state.activeControllerId).toBe(CONTROLLER_ID);
    expect(state.activeProfileId).toBe(PROFILE_NAME);
    expect(state.speedAxisNames).toEqual({ panTilt: "", zoom: "" });
    expect(state.buttonMappings).toEqual([]);
    expect(state.vendorAxisRests).toEqual({});
    expect(state.lastButtons).toBe("X");
    expect(state.lastCommand).toBe("Pan Left");
  });

  it("keeps the controller profile when only the vendor load rejects", async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "load_controller_profile") return loadedProfile;
      if (cmd === "load_vendor_profile") throw new Error("vendor missing");
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: "054C:09CC99_1",
      profile_name: PROFILE_NAME,
    });

    expect(invoked("load_vendor_profile")).toEqual([
      ["load_vendor_profile", { vidPid: "054C:09CC" }],
    ]);
    const state = useControllerStore.getState();
    expect(state.speedAxisNames).toEqual({ panTilt: "lt", zoom: "rt" });
    expect(state.buttonMappings).toEqual(profileMappings);
    expect(state.vendorAxisRests).toEqual({});
    expect(state.activeProfileId).toBe(PROFILE_NAME);
  });

  it("clears speed axes when the controller profile rejects and still applies a vendor profile", async () => {
    useControllerStore.setState({
      speedAxisNames: { panTilt: "lx", zoom: "ly" },
      buttonMappings: [{ action: "Pan Left", primary_button: "X", secondary_button: null }],
      vendorAxisRests: { zoom: 0.4 },
    });
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "load_controller_profile") throw new Error("profile missing");
      if (cmd === "load_vendor_profile") return vendorProfile;
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: PROFILE_NAME,
    });

    const state = useControllerStore.getState();
    expect(state.speedAxisNames).toEqual({ panTilt: "", zoom: "" });
    expect(state.buttonMappings).toEqual([]);
    expect(state.vendorAxisRests).toEqual({ pan: 0.15 });
    expect(state.activeProfileId).toBe(PROFILE_NAME);
  });

  it("skips profile loads and clears derived state when the active profile is cleared", async () => {
    useControllerStore.setState({
      activeControllerId: CONTROLLER_ID,
      activeProfileId: PROFILE_NAME,
      speedAxisNames: { panTilt: "lt", zoom: "rt" },
      buttonMappings: profileMappings,
      vendorAxisRests: { pan: 0.15 },
      lastButtons: "A",
      lastCommand: "Zoom In",
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: null,
    });

    expect(invoked("load_controller_profile")).toHaveLength(0);
    expect(invoked("load_vendor_profile")).toHaveLength(0);

    const state = useControllerStore.getState();
    expect(state.activeControllerId).toBe(CONTROLLER_ID);
    expect(state.activeProfileId).toBeNull();
    expect(state.speedAxisNames).toEqual({ panTilt: "", zoom: "" });
    expect(state.buttonMappings).toEqual([]);
    expect(state.vendorAxisRests).toEqual({});
    expect(state.lastButtons).toBe("");
    expect(state.lastCommand).toBe("Zoom In");
  });

  it("leaves the active controller's derived state unchanged when another controller's profile is cleared", async () => {
    useControllerStore.setState({
      activeControllerId: CONTROLLER_ID,
      activeProfileId: PROFILE_NAME,
      speedAxisNames: { panTilt: "lt", zoom: "rt" },
      buttonMappings: profileMappings,
      vendorAxisRests: { pan: 0.15 },
      lastButtons: "A",
      lastCommand: "Zoom In",
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: otherPad.id,
      profile_name: null,
    });

    expect(invoked("load_controller_profile")).toHaveLength(0);
    expect(invoked("load_vendor_profile")).toHaveLength(0);

    const state = useControllerStore.getState();
    expect(state.activeControllerId).toBe(CONTROLLER_ID);
    expect(state.activeProfileId).toBe(PROFILE_NAME);
    expect(state.speedAxisNames).toEqual({ panTilt: "lt", zoom: "rt" });
    expect(state.buttonMappings).toEqual(profileMappings);
    expect(state.vendorAxisRests).toEqual({ pan: 0.15 });
    expect(state.lastButtons).toBe("A");
    expect(state.lastCommand).toBe("Zoom In");
  });

  it("does not let a controller profile load overwrite state after the active controller changes", async () => {
    const profileB = {
      pan_tilt_speed_axis: "rx",
      zoom_speed_axis: "ry",
      mappings: [{ action: "Pan Left", primary_button: "X", secondary_button: null }],
    };
    const vendorB: VendorProfile = {
      name: "other",
      report_id: 1,
      axes: { zoom: vendorAxis("axis", 0.4) },
    };
    const bState = {
      activeControllerId: otherPad.id,
      activeProfileId: "ProfileB",
      speedAxisNames: { panTilt: "rx", zoom: "ry" },
      buttonMappings: profileB.mappings,
      vendorAxisRests: { zoom: 0.4 },
    };

    function defer<T>() {
      let resolve!: (value: T) => void;
      const promise = new Promise<T>((res) => {
        resolve = res;
      });
      return { promise, resolve };
    }

    const profileA = defer<typeof loadedProfile>();
    const vendorADuringProfile = defer<VendorProfile>();
    const vendorAAfterSwitch = defer<VendorProfile>();
    let vendorPhase: "with-profile" | "after-switch" = "with-profile";

    h.invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "load_controller_profile") {
        if (args?.name === "ProfileA") {
          return vendorPhase === "with-profile" ? profileA.promise : loadedProfile;
        }
        if (args?.name === "ProfileB") return profileB;
      }
      if (cmd === "load_vendor_profile") {
        if (args?.vidPid === "054C:09CC") {
          return vendorPhase === "with-profile" ? vendorADuringProfile.promise : vendorAAfterSwitch.promise;
        }
        if (args?.vidPid === "054C:05C4") return vendorB;
      }
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: "ProfileA",
    });
    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: otherPad.id,
      profile_name: "ProfileB",
    });

    await act(async () => {
      profileA.resolve(loadedProfile);
      vendorADuringProfile.resolve(vendorProfile);
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(useControllerStore.getState()).toMatchObject(bState);

    vendorPhase = "after-switch";
    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: "ProfileA",
    });
    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: otherPad.id,
      profile_name: "ProfileB",
    });

    await act(async () => {
      vendorAAfterSwitch.resolve(vendorProfile);
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(useControllerStore.getState()).toMatchObject(bState);
  });

  it("keeps the newer profile mappings, speed axes, and rests when an older hydrate resolves later", async () => {
    const mappingsB = [{ action: "Pan Left", primary_button: "X", secondary_button: null }];
    const profileB = {
      pan_tilt_speed_axis: "rx",
      zoom_speed_axis: "ry",
      mappings: mappingsB,
    };
    const vendorB: VendorProfile = {
      name: "latest",
      report_id: 1,
      axes: { zoom: vendorAxis("axis", 0.4) },
    };

    const profileALoad = defer<typeof loadedProfile>();
    const profileBLoad = defer<typeof profileB>();
    const vendorLoads: Array<ReturnType<typeof defer<VendorProfile>>> = [];

    h.invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "load_controller_profile") {
        if (args?.name === "ProfileA") return profileALoad.promise;
        if (args?.name === "ProfileB") return profileBLoad.promise;
      }
      if (cmd === "load_vendor_profile") {
        const load = defer<VendorProfile>();
        vendorLoads.push(load);
        return load.promise;
      }
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: "ProfileA",
    });
    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: "ProfileB",
    });

    await settle(profileBLoad.resolve, profileB);
    expect(vendorLoads).toHaveLength(1);
    await settle(vendorLoads[0].resolve, vendorB);

    const vendorsBeforeLate = vendorLoads.length;
    await settle(profileALoad.resolve, loadedProfile);
    for (const load of vendorLoads.slice(vendorsBeforeLate)) {
      await settle(load.resolve, vendorProfile);
    }

    const state = useControllerStore.getState();
    expect(state.activeControllerId).toBe(CONTROLLER_ID);
    expect(state.activeProfileId).toBe("ProfileB");
    expect(state.speedAxisNames).toEqual({ panTilt: "rx", zoom: "ry" });
    expect(state.buttonMappings).toEqual(mappingsB);
    expect(state.vendorAxisRests).toEqual({ zoom: 0.4 });

    await emit(EVENTS.CONTROLLER_BUTTONS_CHANGED, {
      controller_id: CONTROLLER_ID,
      buttons: ["X"],
    });
    expect(useControllerStore.getState().lastCommand).toBe("Pan Left (X)");
  });

  it("ignores a late profile hydrate after the active profile is cleared", async () => {
    const profileALoad = defer<typeof loadedProfile>();
    const vendorLoads: Array<ReturnType<typeof defer<VendorProfile>>> = [];

    h.invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "load_controller_profile" && args?.name === "ProfileA") return profileALoad.promise;
      if (cmd === "load_vendor_profile") {
        const load = defer<VendorProfile>();
        vendorLoads.push(load);
        return load.promise;
      }
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: "ProfileA",
    });
    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: null,
    });

    expect(useControllerStore.getState()).toMatchObject({
      activeControllerId: CONTROLLER_ID,
      activeProfileId: null,
      speedAxisNames: { panTilt: "", zoom: "" },
      buttonMappings: [],
      vendorAxisRests: {},
    });

    await settle(profileALoad.resolve, loadedProfile);
    for (const load of vendorLoads) {
      await settle(load.resolve, vendorProfile);
    }

    const state = useControllerStore.getState();
    expect(state.activeControllerId).toBe(CONTROLLER_ID);
    expect(state.activeProfileId).toBeNull();
    expect(state.speedAxisNames).toEqual({ panTilt: "", zoom: "" });
    expect(state.buttonMappings).toEqual([]);
    expect(state.vendorAxisRests).toEqual({});

    await emit(EVENTS.CONTROLLER_BUTTONS_CHANGED, {
      controller_id: CONTROLLER_ID,
      buttons: ["A"],
    });
    expect(useControllerStore.getState().buttonMappings).toEqual([]);
    expect(useControllerStore.getState().lastCommand).toBe("");
  });

  it("drops an in-flight vendor profile when a newer profile hydrate finishes first", async () => {
    const mappingsB = [{ action: "Pan Left", primary_button: "X", secondary_button: null }];
    const profileB = {
      pan_tilt_speed_axis: "rx",
      zoom_speed_axis: "ry",
      mappings: mappingsB,
    };
    const vendorB: VendorProfile = {
      name: "latest",
      report_id: 1,
      axes: { zoom: vendorAxis("axis", 0.4) },
    };

    const profileALoad = defer<typeof loadedProfile>();
    const profileBLoad = defer<typeof profileB>();
    const vendorLoads: Array<ReturnType<typeof defer<VendorProfile>>> = [];

    h.invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "load_controller_profile") {
        if (args?.name === "ProfileA") return profileALoad.promise;
        if (args?.name === "ProfileB") return profileBLoad.promise;
      }
      if (cmd === "load_vendor_profile") {
        const load = defer<VendorProfile>();
        vendorLoads.push(load);
        return load.promise;
      }
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: "ProfileA",
    });
    await settle(profileALoad.resolve, loadedProfile);
    expect(vendorLoads).toHaveLength(1);

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: "ProfileB",
    });
    await settle(profileBLoad.resolve, profileB);
    expect(vendorLoads).toHaveLength(2);
    await settle(vendorLoads[1].resolve, vendorB);
    await settle(vendorLoads[0].resolve, vendorProfile);

    const state = useControllerStore.getState();
    expect(state.activeProfileId).toBe("ProfileB");
    expect(state.speedAxisNames).toEqual({ panTilt: "rx", zoom: "ry" });
    expect(state.buttonMappings).toEqual(mappingsB);
    expect(state.vendorAxisRests).toEqual({ zoom: 0.4 });
  });

  it("does not let a rejected older profile load clear a newer profile", async () => {
    const mappingsB = [{ action: "Pan Left", primary_button: "X", secondary_button: null }];
    const profileB = {
      pan_tilt_speed_axis: "rx",
      zoom_speed_axis: "ry",
      mappings: mappingsB,
    };
    const vendorB: VendorProfile = {
      name: "latest",
      report_id: 1,
      axes: { zoom: vendorAxis("axis", 0.4) },
    };
    const profileALoad = defer<typeof loadedProfile>();
    const vendorLoads: Array<ReturnType<typeof defer<VendorProfile>>> = [];

    h.invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "load_controller_profile") {
        if (args?.name === "ProfileA") return profileALoad.promise;
        if (args?.name === "ProfileB") return profileB;
      }
      if (cmd === "load_vendor_profile") {
        const load = defer<VendorProfile>();
        vendorLoads.push(load);
        return load.promise;
      }
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();

    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: "ProfileA",
    });
    await emit(EVENTS.ACTIVE_PROFILE_CHANGED, {
      controller_id: CONTROLLER_ID,
      profile_name: "ProfileB",
    });

    expect(vendorLoads).toHaveLength(1);
    await settle(vendorLoads[0].resolve, vendorB);

    const vendorsBeforeReject = vendorLoads.length;
    await act(async () => {
      profileALoad.reject(new Error("profile missing"));
      await vi.advanceTimersByTimeAsync(0);
    });
    for (const load of vendorLoads.slice(vendorsBeforeReject)) {
      await act(async () => {
        load.reject(new Error("vendor missing"));
        await vi.advanceTimersByTimeAsync(0);
      });
    }

    const state = useControllerStore.getState();
    expect(state.activeProfileId).toBe("ProfileB");
    expect(state.speedAxisNames).toEqual({ panTilt: "rx", zoom: "ry" });
    expect(state.buttonMappings).toEqual(mappingsB);
    expect(state.vendorAxisRests).toEqual({ zoom: 0.4 });
  });

  it("drops a list_controllers reply that resolves after controller-list-changed", async () => {
    const replies: ReturnType<typeof defer<ControllerInfo[]>>[] = [];
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "list_controllers") {
        const d = defer<ControllerInfo[]>();
        replies.push(d);
        return d.promise;
      }
      return Promise.resolve(undefined);
    });

    renderHook(() => useControllerPoll());
    await flush();
    await advance(LIST_REFRESH_MS);

    expect(invoked("list_controllers")).toHaveLength(1);
    expect(replies).toHaveLength(1);

    await emit("controller-list-changed", [pad]);
    await settle(replies[0].resolve, []);

    expect(useControllerStore.getState().controllers).toEqual([pad]);
  });

  it("drops a list_controllers reply that resolves after controller-disconnected", async () => {
    useControllerStore.setState({ controllers: [pad, otherPad] });
    const replies: ReturnType<typeof defer<ControllerInfo[]>>[] = [];
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "list_controllers") {
        const d = defer<ControllerInfo[]>();
        replies.push(d);
        return d.promise;
      }
      return Promise.resolve(undefined);
    });

    renderHook(() => useControllerPoll());
    await flush();
    await advance(LIST_REFRESH_MS);

    expect(invoked("list_controllers")).toHaveLength(1);
    expect(replies).toHaveLength(1);

    await emit("controller-disconnected", pad);
    await settle(replies[0].resolve, [pad, otherPad]);

    expect(useControllerStore.getState().controllers).toEqual([otherPad]);
  });

  it("ignores an older list_controllers reply that resolves after a newer one", async () => {
    const replies: ReturnType<typeof defer<ControllerInfo[]>>[] = [];
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "list_controllers") {
        const d = defer<ControllerInfo[]>();
        replies.push(d);
        return d.promise;
      }
      return Promise.resolve(undefined);
    });

    renderHook(() => useControllerPoll());
    await flush();
    await advance(LIST_REFRESH_MS);

    expect(replies).toHaveLength(1);

    act(() => {
      useUiStore.getState().setActiveNav("controller");
    });
    await flush();

    expect(replies).toHaveLength(2);

    await settle(replies[1].resolve, [pad, otherPad]);
    await settle(replies[0].resolve, []);

    expect(useControllerStore.getState().controllers).toEqual([pad, otherPad]);
  });

  it("ignores a list_controllers reply that resolves after unmount", async () => {
    const replies: ReturnType<typeof defer<ControllerInfo[]>>[] = [];
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "list_controllers") {
        const d = defer<ControllerInfo[]>();
        replies.push(d);
        return d.promise;
      }
      return Promise.resolve(undefined);
    });

    const { unmount } = renderHook(() => useControllerPoll());
    await flush();
    await advance(LIST_REFRESH_MS);

    expect(replies).toHaveLength(1);

    unmount();
    await settle(replies[0].resolve, [pad]);

    expect(useControllerStore.getState().controllers).toEqual([]);
  });

  it("applies list_controllers when no list event arrived in flight", async () => {
    const replies: ReturnType<typeof defer<ControllerInfo[]>>[] = [];
    h.invoke.mockImplementation((cmd: string) => {
      if (cmd === "list_controllers") {
        const d = defer<ControllerInfo[]>();
        replies.push(d);
        return d.promise;
      }
      return Promise.resolve(undefined);
    });

    renderHook(() => useControllerPoll());
    await flush();
    await advance(LIST_REFRESH_MS);

    expect(replies).toHaveLength(1);
    await settle(replies[0].resolve, [pad]);

    expect(useControllerStore.getState().controllers).toEqual([pad]);
  });

  it("leaves the controller list unchanged when list_controllers rejects", async () => {
    useControllerStore.setState({ controllers: [pad] });
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "list_controllers") throw new Error("hid down");
      return undefined;
    });

    renderHook(() => useControllerPoll());
    await flush();
    await advance(LIST_REFRESH_MS);

    expect(invoked("list_controllers")).toEqual([["list_controllers"]]);
    expect(useControllerStore.getState().controllers).toEqual([pad]);
  });
});
