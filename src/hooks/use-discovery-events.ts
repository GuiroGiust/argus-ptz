import { useTauriEvent } from "./use-tauri-event";
import { useDiscoveryStore } from "../stores/discovery-store";
import { EVENTS } from "../lib/constants";
import type { DiscoveredDevice } from "../lib/constants";

interface DiscoveredDeviceEvent {
  device: DiscoveredDevice;
}

export function useDiscoveryEvents() {
  const addDevice = useDiscoveryStore((s) => s.addDevice);
  const removeDevice = useDiscoveryStore((s) => s.removeDevice);
  const setScanning = useDiscoveryStore((s) => s.setScanning);

  useTauriEvent<DiscoveredDeviceEvent>(EVENTS.DEVICE_DISCOVERED, (payload) => {
    addDevice(payload.device);
  });

  useTauriEvent<DiscoveredDeviceEvent>(EVENTS.DEVICE_REMOVED, (payload) => {
    removeDevice(payload.device.id);
  });

  useTauriEvent<void>(EVENTS.DISCOVERY_STOPPED, () => {
    setScanning(false);
  });
}
