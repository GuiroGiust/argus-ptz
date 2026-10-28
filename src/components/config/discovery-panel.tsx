import { useEffect, useState } from "react";
import { useDiscoveryStore } from "../../stores/discovery-store";
import { useDiscoveryEvents } from "../../hooks/use-discovery-events";
import type { CameraProtocol } from "../../lib/constants";

const PROTOCOL_LABELS: Record<CameraProtocol, string> = {
  ViscaUdp: "VISCA UDP",
  ViscaSerial: "Serial",
  ObsbotOsc: "OBSBOT OSC",
  Uvc: "Webcam / UVC",
  Ndi: "NDI",
  Rtmp: "RTMP",
  None: "None",
  Unknown: "Unknown",
};

const PROTOCOL_COLORS: Record<CameraProtocol, string> = {
  ViscaUdp: "bg-blue-500/20 text-blue-300",
  ViscaSerial: "bg-green-500/20 text-green-300",
  ObsbotOsc: "bg-purple-500/20 text-purple-300",
  Uvc: "bg-yellow-500/20 text-yellow-300",
  Ndi: "bg-red-500/20 text-red-300",
  Rtmp: "bg-orange-500/20 text-orange-300",
  None: "bg-content-secondary/20 text-content-secondary",
  Unknown: "bg-content-secondary/20 text-content-secondary",
};

interface DiscoveryPanelProps {
  inline?: boolean;
  onSelectDevice?: (deviceId: string) => void;
}

export function DiscoveryPanel({ inline, onSelectDevice }: DiscoveryPanelProps) {
  const devices = useDiscoveryStore((s) => s.devices);
  const scanning = useDiscoveryStore((s) => s.scanning);
  const error = useDiscoveryStore((s) => s.error);
  const startScan = useDiscoveryStore((s) => s.startScan);
  const stopScan = useDiscoveryStore((s) => s.stopScan);
  const [timeoutMs, setTimeoutMs] = useState<number>(10_000);

  useDiscoveryEvents();

  useEffect(() => {
    return () => {
      useDiscoveryStore.getState().cleanup();
    };
  }, []);

  if (inline) {
    return (
      <div className="space-y-3">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={scanning ? stopScan : () => startScan(timeoutMs)}
              className={`rounded-md px-3 py-1 text-xs font-medium transition-all ${
                scanning
                  ? "bg-red-500 text-white hover:brightness-110"
                  : "bg-accent text-white hover:brightness-110"
              }`}
            >
              {scanning ? "Stop" : "Scan"}
            </button>
            <select
              value={timeoutMs}
              onChange={(e) => setTimeoutMs(Number(e.target.value))}
              disabled={scanning}
              className="rounded-md border border-sidebar-border bg-surface-secondary px-2 py-1 text-xs text-content-primary disabled:opacity-50"
            >
              <option value={5_000}>5s timeout</option>
              <option value={10_000}>10s timeout</option>
              <option value={15_000}>15s timeout</option>
              <option value={20_000}>20s timeout</option>
              <option value={30_000}>30s timeout</option>
              <option value={0}>No timeout</option>
            </select>
          </div>
          {scanning && (
            <span className="inline-flex items-center gap-1 text-xs text-content-secondary">
              <span className="inline-block h-1.5 w-1.5 animate-pulse rounded-full bg-accent" />
              Scanning...
            </span>
          )}
        </div>

        {error && (
          <div className="rounded-md bg-red-500/10 px-3 py-2 text-xs text-red-300">
            {error}
          </div>
        )}

        {devices.length === 0 && !scanning && (
          <p className="text-xs text-content-secondary/60 text-center py-4">
            Click Scan to discover cameras
          </p>
        )}

        {devices.length > 0 && (
          <div className="overflow-hidden rounded-lg border border-sidebar-border max-h-48 overflow-y-auto">
            <table className="w-full text-xs">
              <thead>
                <tr className="border-b border-sidebar-border bg-surface-tertiary/50">
                  <th className="px-2 py-1.5 text-left font-medium text-content-secondary">Name</th>
                  <th className="px-2 py-1.5 text-left font-medium text-content-secondary">Protocol</th>
                </tr>
              </thead>
              <tbody>
                {devices.map((device) => (
                  <tr
                    key={device.id}
                    onClick={() => onSelectDevice?.(device.id)}
                    className={`border-b border-sidebar-border last:border-0 transition-colors ${
                      onSelectDevice
                        ? "cursor-pointer hover:bg-accent/10"
                        : "hover:bg-surface-tertiary/30"
                    }`}
                  >
                    <td className="px-2 py-1.5 text-content-primary">{device.name}</td>
                    <td className="px-2 py-1.5">
                      <span
                        className={`inline-block rounded-full px-2 py-0.5 text-[10px] font-medium ${
                          PROTOCOL_COLORS[device.protocol] ?? PROTOCOL_COLORS.Unknown
                        }`}
                      >
                        {PROTOCOL_LABELS[device.protocol] ?? "Unknown"}
                      </span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="col-span-full mx-auto mt-12 w-full max-w-2xl">
      <div className="mb-6 flex items-center justify-between">
        <div>
          <h2 className="text-xl font-semibold text-content-primary">Device Discovery</h2>
          <p className="mt-1 text-sm text-content-secondary">
            Scan your network and local ports for cameras
          </p>
        </div>
        <div className="flex items-center gap-3">
          <select
            value={timeoutMs}
            onChange={(e) => setTimeoutMs(Number(e.target.value))}
            disabled={scanning}
            className="rounded-md border border-sidebar-border bg-surface-secondary px-2.5 py-1.5 text-sm text-content-primary disabled:opacity-50"
          >
            <option value={5_000}>5s timeout</option>
            <option value={10_000}>10s timeout</option>
            <option value={15_000}>15s timeout</option>
            <option value={20_000}>20s timeout</option>
            <option value={30_000}>30s timeout</option>
            <option value={0}>No timeout</option>
          </select>
          <button
            type="button"
            onClick={scanning ? stopScan : () => startScan(timeoutMs)}
            className={`rounded-lg px-5 py-2.5 text-sm font-medium transition-all shadow-lg ${
              scanning
                ? "bg-red-500 text-white hover:brightness-110 active:brightness-90"
                : "bg-accent text-white hover:brightness-110 active:brightness-90"
            }`}
          >
            {scanning ? "Stop Scan" : "Scan"}
          </button>
        </div>
      </div>

      {error && (
        <div className="mb-4 rounded-lg bg-red-500/10 px-4 py-3 text-sm text-red-300">
          {error}
        </div>
      )}

      {scanning && (
        <div className="mb-4 flex items-center gap-2 text-sm text-content-secondary">
          <span className="inline-block h-2 w-2 animate-pulse rounded-full bg-accent" />
          Scanning for devices...
        </div>
      )}

      {devices.length === 0 && !scanning && (
        <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-sidebar-border py-16 text-center">
          <ScanIcon className="mb-3 h-10 w-10 text-content-secondary/40" />
          <p className="text-content-secondary text-lg">No devices discovered</p>
          <p className="mt-1 text-sm text-content-secondary/60">
            Click "Scan" to search for cameras on your network and local ports
          </p>
        </div>
      )}

      {devices.length > 0 && (
        <div className="overflow-hidden rounded-xl border border-sidebar-border">
          <table className="w-full text-sm">
            <thead>
              <tr className="border-b border-sidebar-border bg-surface-tertiary/50">
                <th className="px-4 py-3 text-left font-medium text-content-secondary">Name</th>
                <th className="px-4 py-3 text-left font-medium text-content-secondary">Protocol</th>
                <th className="px-4 py-3 text-left font-medium text-content-secondary">Address</th>
                <th className="px-4 py-3 text-left font-medium text-content-secondary">Port</th>
              </tr>
            </thead>
            <tbody>
              {devices.map((device) => (
                <tr
                  key={device.id}
                  className="border-b border-sidebar-border last:border-0 hover:bg-surface-tertiary/30 transition-colors"
                >
                  <td className="px-4 py-3 text-content-primary">{device.name}</td>
                  <td className="px-4 py-3">
                    <span
                      className={`inline-block rounded-full px-2.5 py-0.5 text-xs font-medium ${
                        PROTOCOL_COLORS[device.protocol] ?? PROTOCOL_COLORS.Unknown
                      }`}
                    >
                      {PROTOCOL_LABELS[device.protocol] ?? "Unknown"}
                    </span>
                  </td>
                  <td className="px-4 py-3 font-mono text-xs text-content-secondary">
                    {device.address}
                  </td>
                  <td className="px-4 py-3 text-content-secondary">
                    {device.port ?? "-"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

function ScanIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <path d="M3 12a9 9 0 1 0 18 0 9 9 0 0 0-18 0z" />
      <path d="M12 8v4l3 3" />
    </svg>
  );
}
