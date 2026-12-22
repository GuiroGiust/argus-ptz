import { invoke } from "@tauri-apps/api/core";
import type { ControllerInfo } from "./constants";
import { useControllerStore } from "../stores/controller-store";

function markVendorProfile(list: ControllerInfo[], vidPid: string): ControllerInfo[] {
  return list.map((c) => (c.id.startsWith(vidPid) ? { ...c, has_vendor_profile: true } : c));
}

/**
 * Re-list controllers after a vendor profile save. If a controller-list event
 * replaced the store's controllers array while list_controllers was in flight,
 * keep that newer array instead of overwriting it with the stale reply.
 * `shouldApply` lets a caller skip the store write (e.g. after unmount).
 * Rejections propagate to the caller.
 */
export async function refreshControllersAfterSave(
  vidPid: string,
  shouldApply: () => boolean = () => true,
): Promise<void> {
  const before = useControllerStore.getState().controllers;
  const reply = await invoke<ControllerInfo[]>("list_controllers");
  if (!shouldApply()) return;
  const current = useControllerStore.getState().controllers;
  const base = current === before ? reply : current;
  useControllerStore.getState().setControllers(markVendorProfile(base, vidPid));
}
