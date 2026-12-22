import { useEffect, useRef, useState } from "react";

import { useCameraStore } from "../../stores/camera-store";

export function CameraDisconnectButton() {
  const activeCamera = useCameraStore((s) =>
    s.cameras.find((c) => c.id === s.activeCameraId),
  );
  const disconnectCamera = useCameraStore((s) => s.disconnectCamera);
  const [busy, setBusy] = useState(false);
  const inFlightRef = useRef(false);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const disabled =
    busy || !activeCamera || activeCamera.status === "Disconnected";

  const handleClick = async () => {
    if (inFlightRef.current || !activeCamera) return;
    inFlightRef.current = true;
    setBusy(true);
    try {
      await disconnectCamera(activeCamera.id);
    } finally {
      inFlightRef.current = false;
      if (mountedRef.current) {
        setBusy(false);
      }
    }
  };

  return (
    <button
      type="button"
      aria-label="Disconnect camera"
      onClick={() => void handleClick()}
      disabled={disabled}
      className="text-[10px] px-1.5 py-0.5 rounded border border-border text-content-secondary hover:text-content-primary disabled:opacity-40 shrink-0"
    >
      Disconnect
    </button>
  );
}
