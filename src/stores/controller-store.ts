import { create } from "zustand";
import { immer } from "zustand/middleware/immer";
import { invoke } from "@tauri-apps/api/core";

import type {
  ButtonMapping,
  ControllerInfo,
  JoystickValues,
  RawReportPayload,
  VendorProfile,
} from "../lib/constants";
import { createLatestGuard } from "../lib/latest-request";

const profilesRefreshGuard = createLatestGuard();

interface ControllerState {
  controllers: ControllerInfo[];
  activeControllerId: string | null;
  activeProfileId: string | null;
  axisValues: JoystickValues;
  profiles: string[];
  rawReports: Record<string, RawReportPayload>;
  /** Normalized rests from active controller's vendor profile (axis name → rest). */
  vendorAxisRests: Record<string, number>;
  /** Speed axis names from the active Layer-2 profile (for rest lookup). */
  speedAxisNames: { panTilt: string; zoom: string };
  /** Active profile button mappings (for Last Command resolution). */
  buttonMappings: ButtonMapping[];
  /** Last pressed chord (e.g. L1+X), from CONTROLLER_BUTTONS_CHANGED. */
  lastButtons: string;
  /** Last resolved mapping command (sticky), same format as Remap dialog Command. */
  lastCommand: string;
}

interface ControllerActions {
  setControllers: (controllers: ControllerInfo[]) => void;
  setActiveControllerId: (id: string | null) => void;
  setActiveProfile: (controllerId: string, profileName: string) => Promise<void>;
  /** Sync from backend auto-activate / clear (does not call IPC). */
  applyActiveProfileEvent: (controllerId: string, profileName: string | null) => void;
  updateAxisValues: (values: Partial<JoystickValues>) => void;
  removeController: (id: string) => void;
  setProfiles: (profiles: string[]) => void;
  refreshProfiles: () => Promise<void>;
  updateRawReport: (payload: RawReportPayload) => void;
  setVendorAxisRests: (rests: Record<string, number>) => void;
  setSpeedAxisNames: (names: { panTilt: string; zoom: string }) => void;
  applyVendorProfileRests: (profile: VendorProfile | null) => void;
  setButtonMappings: (mappings: ButtonMapping[]) => void;
  setLastButtonFeedback: (buttons: string, command: string | null) => void;
}

type ControllerStore = ControllerState & ControllerActions;

const AXIS_NUMERIC_KEYS = [
  "pan",
  "tilt",
  "pan_speed",
  "zoom",
  "zoom_speed",
  "left_x",
  "left_y",
  "right_x",
  "right_y",
  "z_axis",
] as const satisfies readonly (keyof JoystickValues)[];

/** Same keys and values. Key order does not matter. A new object with the same contents is equal. */
function namedAxesShallowEqual(
  current: Record<string, number> | undefined,
  next: Record<string, number>,
): boolean {
  if (current === next) return true;
  if (current == null) return false;
  const keys = Object.keys(current);
  if (keys.length !== Object.keys(next).length) return false;
  for (const key of keys) {
    if (current[key] !== next[key]) return false;
  }
  return true;
}

export const useControllerStore = create<ControllerStore>()(
  immer((set) => ({
    controllers: [],
    activeControllerId: null,
    activeProfileId: null,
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
    profiles: [],
    rawReports: {},
    vendorAxisRests: {},
    speedAxisNames: { panTilt: "", zoom: "" },
    buttonMappings: [],
    lastButtons: "",
    lastCommand: "",

    setControllers: (controllers) =>
      set((state) => {
        state.controllers = controllers;
      }),

    setActiveControllerId: (id) =>
      set((state) => {
        state.activeControllerId = id;
      }),

    setActiveProfile: async (controllerId, profileName) => {
      await invoke("set_active_profile", { controllerId, profileName });
      set((state) => {
        state.activeProfileId = profileName;
        state.activeControllerId = controllerId;
      });
      // Rests / speed axis names are also refreshed by active-profile-changed event.
    },

    applyActiveProfileEvent: (controllerId, profileName) =>
      set((state) => {
        if (profileName) {
          state.activeProfileId = profileName;
          state.activeControllerId = controllerId;
        } else if (
          state.activeControllerId === controllerId ||
          state.activeControllerId == null
        ) {
          state.activeProfileId = null;
          state.vendorAxisRests = {};
          state.speedAxisNames = { panTilt: "", zoom: "" };
          state.buttonMappings = [];
          state.lastButtons = "";
          // keep lastCommand sticky across disconnect for operator context
        }
      }),

    setVendorAxisRests: (rests) =>
      set((state) => {
        state.vendorAxisRests = rests;
      }),

    setSpeedAxisNames: (names) =>
      set((state) => {
        state.speedAxisNames = names;
      }),

    applyVendorProfileRests: (profile) =>
      set((state) => {
        if (!profile) {
          state.vendorAxisRests = {};
          return;
        }
        const rests: Record<string, number> = {};
        for (const [name, def] of Object.entries(profile.axes ?? {})) {
          if (def.mapping_type === "button" || def.mapping_type === "dpad") continue;
          if (typeof def.rest === "number" && Number.isFinite(def.rest)) {
            rests[name] = def.rest;
          }
        }
        state.vendorAxisRests = rests;
      }),

    // No-op when every provided number matches and named_axes is shallow-equal.
    // Gilrs emits a fresh named_axes object every poll; assigning it churns axisValues at 50 Hz.
    updateAxisValues: (values) =>
      set((state) => {
        const axes = state.axisValues;
        for (const key of AXIS_NUMERIC_KEYS) {
          const next = values[key];
          if (next === undefined || next === axes[key]) continue;
          axes[key] = next;
        }
        const named = values.named_axes;
        if (named !== undefined && !namedAxesShallowEqual(axes.named_axes, named)) {
          axes.named_axes = named;
        }
      }),

    removeController: (id) =>
      set((state) => {
        state.controllers = state.controllers.filter((c) => c.id !== id);
        if (state.activeControllerId === id) {
          state.activeControllerId = null;
          state.activeProfileId = null;
          state.buttonMappings = [];
          state.lastButtons = "";
        }
      }),

    setProfiles: (profiles) =>
      set((state) => {
        state.profiles = profiles;
      }),

    refreshProfiles: async () => {
      const token = profilesRefreshGuard.begin();
      try {
        const profiles: string[] = await invoke("list_controller_profiles");
        if (!profilesRefreshGuard.isCurrent(token)) return;
        set((state) => {
          state.profiles = profiles;
        });
      } catch (error) {
        if (!profilesRefreshGuard.isCurrent(token)) return;
        throw error;
      }
    },

    updateRawReport: (payload) =>
      set((state) => {
        state.rawReports[payload.controller_id] = payload;
      }),

    setButtonMappings: (mappings) =>
      set((state) => {
        state.buttonMappings = mappings;
      }),

    setLastButtonFeedback: (buttons, command) =>
      set((state) => {
        state.lastButtons = buttons;
        if (command) {
          state.lastCommand = command;
        }
      }),
  })),
);
