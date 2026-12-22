import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTauriEvent } from "./use-tauri-event";
import { useControllerStore } from "../stores/controller-store";
import { useUiStore } from "../stores/ui-store";
import type { ControllerInfo, ControllerProfile, VendorProfile } from "../lib/constants";
import {
  formatPressedButtons,
  normalizeControlName,
  resolveButtonCommand,
} from "../lib/control-names";
import { getErrorMessage } from "../lib/error-message";
import { createLatestGuard } from "../lib/latest-request";
import { EVENTS } from "../lib/constants";

function extractVidPid(controllerId: string): string {
  const parts = controllerId.split(":");
  if (parts.length >= 2) return `${parts[0]}:${parts[1].substring(0, 4)}`;
  return controllerId;
}

/** Derived rests/axes/mappings are global. With no active controller, keep applying them. */
function isDerivedStateTarget(controllerId: string): boolean {
  const activeId = useControllerStore.getState().activeControllerId;
  return !activeId || activeId === controllerId;
}

/** Latest hydrate per controller. A newer active-profile event, including clear, wins. */
const hydrateGenerationByController = new Map<string, number>();

function beginHydrate(controllerId: string): number {
  const generation = (hydrateGenerationByController.get(controllerId) ?? 0) + 1;
  hydrateGenerationByController.set(controllerId, generation);
  return generation;
}

function isCurrentHydrate(controllerId: string, generation: number): boolean {
  return (
    hydrateGenerationByController.get(controllerId) === generation &&
    isDerivedStateTarget(controllerId)
  );
}

async function hydrateVendorAndSpeedAxes(controllerId: string, profileName: string | null) {
  const generation = beginHydrate(controllerId);
  const { applyVendorProfileRests, setSpeedAxisNames, setButtonMappings } =
    useControllerStore.getState();
  if (!profileName) {
    applyVendorProfileRests(null);
    setSpeedAxisNames({ panTilt: "", zoom: "" });
    setButtonMappings([]);
    return;
  }
  try {
    const cp = await invoke<ControllerProfile>("load_controller_profile", { name: profileName });
    if (!isCurrentHydrate(controllerId, generation)) return;
    setSpeedAxisNames({
      panTilt: cp.pan_tilt_speed_axis ?? "",
      zoom: cp.zoom_speed_axis ?? "",
    });
    setButtonMappings(cp.mappings ?? []);
  } catch {
    if (!isCurrentHydrate(controllerId, generation)) return;
    setSpeedAxisNames({ panTilt: "", zoom: "" });
    setButtonMappings([]);
  }
  try {
    const vidPid = extractVidPid(controllerId);
    const vp = await invoke<VendorProfile>("load_vendor_profile", { vidPid });
    if (!isCurrentHydrate(controllerId, generation)) return;
    applyVendorProfileRests(vp);
  } catch {
    if (!isCurrentHydrate(controllerId, generation)) return;
    applyVendorProfileRests(null);
  }
}

interface AxisPayload {
  controller_id: string;
  pan: number;
  tilt: number;
  zoom: number;
  pan_speed: number;
  zoom_speed: number;
  left_x: number;
  left_y: number;
  right_x: number;
  right_y: number;
  z_axis: number;
  named_axes?: Record<string, number>;
}

/**
 * Fetch controller list only when needed:
 * - user opens Controller nav, or
 * - a few seconds after paint (gives HID time to finish without racing first paint)
 */
function scheduleControllerList(fetch: () => void): () => void {
  let cancelled = false;
  const timers: number[] = [];

  const run = () => {
    if (!cancelled) fetch();
  };

  // Primary: when user navigates to controller section (immediate need).
  const unsub = useUiStore.subscribe((state, prev) => {
    if (state.activeNav === "controller" && prev.activeNav !== "controller") {
      run();
    }
    if (state.remapDialogOpen && !prev.remapDialogOpen) {
      run();
    }
  });

  // Secondary: delayed refresh so cameras view still gets controller status eventually.
  timers.push(
    window.setTimeout(run, 2500),
  );

  return () => {
    cancelled = true;
    unsub();
    for (const id of timers) window.clearTimeout(id);
  };
}

interface ActiveProfilePayload {
  controller_id: string;
  profile_name: string | null;
}

export function useControllerPoll() {
  const setControllers = useControllerStore((s) => s.setControllers);
  const removeController = useControllerStore((s) => s.removeController);
  const updateAxisValues = useControllerStore((s) => s.updateAxisValues);
  const applyActiveProfileEvent = useControllerStore((s) => s.applyActiveProfileEvent);
  const listGuardRef = useRef<ReturnType<typeof createLatestGuard> | null>(null);
  listGuardRef.current ??= createLatestGuard();
  const listGuard = listGuardRef.current;

  useEffect(() => {
    const fetchControllers = () => {
      const token = listGuard.begin();
      invoke<ControllerInfo[]>("list_controllers")
        .then((list) => {
          if (listGuard.isCurrent(token)) {
            setControllers(list);
          }
        })
        .catch((err) => {
          if (listGuard.isCurrent(token)) {
            console.warn("[useControllerPoll] list_controllers failed", getErrorMessage(err));
          }
        });
    };

    const stop = scheduleControllerList(fetchControllers);
    return () => {
      listGuard.invalidate();
      stop();
    };
  }, [listGuard, setControllers]);

  useTauriEvent<ControllerInfo[]>("controller-list-changed", (payload) => {
    listGuard.invalidate();
    setControllers(payload);
  });

  useTauriEvent<ControllerInfo>("controller-disconnected", (payload) => {
    listGuard.invalidate();
    removeController(payload.id);
  });

  // Backend auto-activate on connect/restart (and clear on disconnect).
  useTauriEvent<ActiveProfilePayload>("active-profile-changed", (payload) => {
    applyActiveProfileEvent(payload.controller_id, payload.profile_name);
    const activeId = useControllerStore.getState().activeControllerId;
    if (activeId && payload.controller_id !== activeId) return;
    void hydrateVendorAndSpeedAxes(payload.controller_id, payload.profile_name);
  });

  useTauriEvent<AxisPayload>("controller-axis-changed", (payload) => {
    const activeId = useControllerStore.getState().activeControllerId;
    if (activeId && payload.controller_id !== activeId) return;
    updateAxisValues({
      pan: payload.pan,
      tilt: payload.tilt,
      zoom: payload.zoom,
      pan_speed: payload.pan_speed,
      zoom_speed: payload.zoom_speed,
      left_x: payload.left_x,
      left_y: payload.left_y,
      right_x: payload.right_x,
      right_y: payload.right_y,
      z_axis: payload.z_axis,
      named_axes: payload.named_axes ?? {},
    });
  });

  // Last Button / Last Command — same resolution as Controller Remap (global, not only when dialog open).
  useTauriEvent<{ controller_id: string; buttons: string[] }>(
    EVENTS.CONTROLLER_BUTTONS_CHANGED,
    (payload) => {
      const store = useControllerStore.getState();
      const activeId = store.activeControllerId;
      if (activeId && payload.controller_id !== activeId) return;

      const display = (payload.buttons ?? [])
        .map(normalizeControlName)
        .filter(Boolean);
      const chord = formatPressedButtons(display);
      const resolved = resolveButtonCommand(display, store.buttonMappings);
      const command = resolved ? `${resolved.action} (${resolved.chord})` : null;
      store.setLastButtonFeedback(chord, command);
    },
  );
}
