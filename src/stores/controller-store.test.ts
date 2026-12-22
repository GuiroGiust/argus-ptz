// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => undefined),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));

import type { ControllerInfo, JoystickValues, VendorProfile } from "../lib/constants";
import { useControllerStore } from "./controller-store";

const dto = { code: "ConfigError", message: "missing profile", detail: null };

const pad: ControllerInfo = {
  display_name: "Pad",
  id: "pad-1",
  controller_type: "gamepad",
  available_axes: ["left_x"],
  button_count: 10,
  axes: [],
  has_vendor_profile: true,
  button_byte_offsets: [0],
};

function axis(mapping_type: "axis" | "button" | "dpad", rest?: number): VendorProfile["axes"][string] {
  return {
    offset: 0,
    logical_min: 0,
    logical_max: 255,
    mapping_type,
    inverted: false,
    rest,
  };
}

beforeEach(() => {
  h.invoke.mockReset();
  useControllerStore.setState({
    controllers: [],
    activeControllerId: null,
    activeProfileId: null,
    profiles: [],
    rawReports: {},
    vendorAxisRests: {},
    speedAxisNames: { panTilt: "", zoom: "" },
    buttonMappings: [],
    lastButtons: "",
    lastCommand: "",
    axisValues: {
      pan: 0,
      tilt: 0,
      pan_speed: 0,
      zoom: 0,
      zoom_speed: 0,
      left_x: 0,
      left_y: 0,
      right_x: 0,
      right_y: 0,
      z_axis: 0,
      named_axes: {},
    },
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

describe("controller store", () => {
  it("setActiveProfile invokes set_active_profile and stores the ids", async () => {
    h.invoke.mockResolvedValue(undefined);

    await useControllerStore.getState().setActiveProfile("pad-1", "Default");

    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("set_active_profile", {
      controllerId: "pad-1",
      profileName: "Default",
    });
    const state = useControllerStore.getState();
    expect(state.activeControllerId).toBe("pad-1");
    expect(state.activeProfileId).toBe("Default");
  });

  it("setActiveProfile rejection leaves the active ids unchanged", async () => {
    h.invoke.mockRejectedValue(dto);

    await expect(useControllerStore.getState().setActiveProfile("pad-1", "Missing")).rejects.toBe(dto);

    expect(h.invoke).toHaveBeenCalledWith("set_active_profile", {
      controllerId: "pad-1",
      profileName: "Missing",
    });
    const state = useControllerStore.getState();
    expect(state.activeControllerId).toBeNull();
    expect(state.activeProfileId).toBeNull();
  });

  it("refreshProfiles stores list_controller_profiles", async () => {
    h.invoke.mockResolvedValue(["Default", "Broadcast"]);

    await useControllerStore.getState().refreshProfiles();

    expect(h.invoke).toHaveBeenCalledWith("list_controller_profiles");
    expect(useControllerStore.getState().profiles).toEqual(["Default", "Broadcast"]);
  });

  it("refreshProfiles rejection leaves profiles unchanged", async () => {
    useControllerStore.setState({ profiles: ["Default"] });
    h.invoke.mockRejectedValue(dto);

    await expect(useControllerStore.getState().refreshProfiles()).rejects.toBe(dto);

    expect(h.invoke).toHaveBeenCalledWith("list_controller_profiles");
    expect(useControllerStore.getState().profiles).toEqual(["Default"]);
  });

  it("refreshProfiles drops an older reply that resolves after a newer one", async () => {
    const first = deferred<string[]>();
    const second = deferred<string[]>();
    h.invoke.mockImplementationOnce(() => first.promise).mockImplementationOnce(() => second.promise);

    const p1 = useControllerStore.getState().refreshProfiles();
    const p2 = useControllerStore.getState().refreshProfiles();

    second.resolve(["Default", "Saved"]);
    await p2;
    expect(useControllerStore.getState().profiles).toEqual(["Default", "Saved"]);

    first.resolve(["Default"]);
    await p1;
    expect(useControllerStore.getState().profiles).toEqual(["Default", "Saved"]);
  });

  it("refreshProfiles applies the reply when it is the latest request", async () => {
    useControllerStore.setState({ profiles: ["Old"] });
    const only = deferred<string[]>();
    h.invoke.mockImplementationOnce(() => only.promise);

    const p = useControllerStore.getState().refreshProfiles();
    only.resolve(["Default", "Saved"]);
    await p;

    expect(h.invoke).toHaveBeenCalledWith("list_controller_profiles");
    expect(useControllerStore.getState().profiles).toEqual(["Default", "Saved"]);
  });

  it("refreshProfiles ignores an older rejection after a newer reply", async () => {
    const first = deferred<string[]>();
    const second = deferred<string[]>();
    h.invoke.mockImplementationOnce(() => first.promise).mockImplementationOnce(() => second.promise);

    const p1 = useControllerStore.getState().refreshProfiles();
    const p2 = useControllerStore.getState().refreshProfiles();

    second.resolve(["Default", "Saved"]);
    await p2;

    first.reject(dto);
    await expect(p1).resolves.toBeUndefined();
    expect(useControllerStore.getState().profiles).toEqual(["Default", "Saved"]);
  });

  it("removeController clears active profile state for that controller", () => {
    useControllerStore.setState({
      controllers: [pad, { ...pad, id: "pad-2", display_name: "Other" }],
      activeControllerId: "pad-1",
      activeProfileId: "Default",
      buttonMappings: [{ action: "Zoom In", primary_button: "A", secondary_button: null }],
      lastButtons: "A",
      lastCommand: "Zoom In",
    });

    useControllerStore.getState().removeController("pad-1");

    const state = useControllerStore.getState();
    expect(state.controllers.map((item) => item.id)).toEqual(["pad-2"]);
    expect(state.activeControllerId).toBeNull();
    expect(state.activeProfileId).toBeNull();
    expect(state.buttonMappings).toEqual([]);
    expect(state.lastButtons).toBe("");
    expect(state.lastCommand).toBe("Zoom In");
  });

  it("applyActiveProfileEvent sets the profile and clears it without dropping lastCommand", () => {
    useControllerStore.getState().applyActiveProfileEvent("pad-1", "Default");
    expect(useControllerStore.getState().activeControllerId).toBe("pad-1");
    expect(useControllerStore.getState().activeProfileId).toBe("Default");

    useControllerStore.setState({
      vendorAxisRests: { pan: 0.1 },
      speedAxisNames: { panTilt: "lt", zoom: "rt" },
      buttonMappings: [{ action: "Zoom In", primary_button: "A", secondary_button: null }],
      lastButtons: "A",
      lastCommand: "Zoom In",
    });

    useControllerStore.getState().applyActiveProfileEvent("pad-1", null);

    const state = useControllerStore.getState();
    expect(state.activeProfileId).toBeNull();
    expect(state.vendorAxisRests).toEqual({});
    expect(state.speedAxisNames).toEqual({ panTilt: "", zoom: "" });
    expect(state.buttonMappings).toEqual([]);
    expect(state.lastButtons).toBe("");
    expect(state.lastCommand).toBe("Zoom In");
  });

  it("applyVendorProfileRests keeps finite axis rests", () => {
    const profile: VendorProfile = {
      name: "vendor",
      report_id: 1,
      axes: {
        pan: axis("axis", 0.1),
        trigger: axis("button", 0.5),
        hat: axis("dpad", 0.2),
        loose: axis("axis", Number.NaN),
      },
    };

    useControllerStore.getState().applyVendorProfileRests(profile);
    expect(useControllerStore.getState().vendorAxisRests).toEqual({ pan: 0.1 });

    useControllerStore.getState().applyVendorProfileRests(null);
    expect(useControllerStore.getState().vendorAxisRests).toEqual({});
  });

  it("updateAxisValues merges axes and setLastButtonFeedback keeps an empty command", () => {
    useControllerStore.getState().updateAxisValues({ pan: 0.4, named_axes: { lt: 0.2 } });
    const axes = useControllerStore.getState().axisValues;
    expect(axes.pan).toBe(0.4);
    expect(axes.tilt).toBe(0);
    expect(axes.named_axes).toEqual({ lt: 0.2 });

    useControllerStore.getState().setLastButtonFeedback("L1+X", "Pan Left");
    useControllerStore.getState().setLastButtonFeedback("L1", null);
    const state = useControllerStore.getState();
    expect(state.lastButtons).toBe("L1");
    expect(state.lastCommand).toBe("Pan Left");
  });

  function poll(overrides: Partial<JoystickValues> = {}): JoystickValues {
    return {
      pan: 0,
      tilt: 0,
      pan_speed: 0,
      zoom: 0,
      zoom_speed: 0,
      left_x: 0,
      left_y: 0,
      right_x: 0,
      right_y: 0,
      z_axis: 0,
      named_axes: {},
      ...overrides,
    };
  }

  it("keeps the same axisValues reference when the same payload is applied twice", () => {
    useControllerStore.getState().updateAxisValues(
      poll({ pan: 0.4, tilt: -0.25, zoom: 0.1, named_axes: { lt: 0.1, rt: 0 } }),
    );
    const first = useControllerStore.getState().axisValues;

    useControllerStore.getState().updateAxisValues(
      poll({ pan: 0.4, tilt: -0.25, zoom: 0.1, named_axes: { lt: 0.1, rt: 0 } }),
    );
    const second = useControllerStore.getState().axisValues;

    expect(second).toBe(first);
    expect(second.pan).toBe(0.4);
    expect(second.tilt).toBe(-0.25);
    expect(second.zoom).toBe(0.1);
    expect(second.named_axes).toEqual({ lt: 0.1, rt: 0 });
  });

  it("replaces axisValues when one numeric field changes and keeps equal named_axes", () => {
    useControllerStore.getState().updateAxisValues(poll({ pan: 0.4, named_axes: { lt: 0.1 } }));
    const first = useControllerStore.getState().axisValues;

    useControllerStore.getState().updateAxisValues(poll({ pan: 0.5, named_axes: { lt: 0.1 } }));
    const second = useControllerStore.getState().axisValues;

    expect(second).not.toBe(first);
    expect(second.pan).toBe(0.5);
    expect(second.tilt).toBe(0);
    expect(second.named_axes).toBe(first.named_axes);
  });

  it("keeps axisValues when named_axes goes from empty to empty", () => {
    const before = useControllerStore.getState().axisValues;

    useControllerStore.getState().updateAxisValues({ named_axes: {} });
    useControllerStore.getState().updateAxisValues({ named_axes: {} });

    const after = useControllerStore.getState().axisValues;
    expect(after).toBe(before);
    expect(after.named_axes).toBe(before.named_axes);
    expect(after.named_axes).toEqual({});
  });

  it("replaces axisValues when a named axis value changes", () => {
    useControllerStore.getState().updateAxisValues({ named_axes: { lt: 0.1 } });
    const first = useControllerStore.getState().axisValues;
    expect(first.named_axes).toEqual({ lt: 0.1 });

    useControllerStore.getState().updateAxisValues({ named_axes: { lt: 0.2 } });
    const second = useControllerStore.getState().axisValues;

    expect(second).not.toBe(first);
    expect(second.named_axes).toEqual({ lt: 0.2 });
    expect(second.named_axes).not.toBe(first.named_axes);
    expect(second.pan).toBe(0);
  });

  it("replaces axisValues when named_axes keys differ and ignores key order", () => {
    useControllerStore.getState().updateAxisValues({ named_axes: { lt: 0.1, rt: 0.2 } });
    const first = useControllerStore.getState().axisValues;

    useControllerStore.getState().updateAxisValues({ named_axes: { rt: 0.2, lt: 0.1 } });
    expect(useControllerStore.getState().axisValues).toBe(first);

    useControllerStore.getState().updateAxisValues({ named_axes: { lt: 0.1 } });
    const dropped = useControllerStore.getState().axisValues;
    expect(dropped).not.toBe(first);
    expect(dropped.named_axes).toEqual({ lt: 0.1 });
  });

  it("does not notify subscribers for ten identical axis updates", () => {
    useControllerStore.getState().updateAxisValues(poll({ pan: 0.2, named_axes: { lt: 0.1 } }));
    const held = useControllerStore.getState().axisValues;
    expect(held.pan).toBe(0.2);
    expect(held.named_axes).toEqual({ lt: 0.1 });

    const spy = vi.fn();
    const unsubscribe = useControllerStore.subscribe(spy);
    try {
      for (let i = 0; i < 10; i++) {
        useControllerStore.getState().updateAxisValues(poll({ pan: 0.2, named_axes: { lt: 0.1 } }));
      }
      expect(spy).not.toHaveBeenCalled();
      expect(useControllerStore.getState().axisValues).toBe(held);
    } finally {
      unsubscribe();
    }
  });

  it("updateRawReport stores the payload by controller id", () => {
    const payload = { controller_id: "pad-1", report_id: 1, bytes: [9], deltas: [] };

    useControllerStore.getState().updateRawReport(payload);

    expect(useControllerStore.getState().rawReports["pad-1"]).toEqual(payload);
  });
});
