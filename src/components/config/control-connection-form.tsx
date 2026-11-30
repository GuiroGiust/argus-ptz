import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getErrorMessage } from "../../lib/error-message";
import type { CameraProtocol, ControlConnectionSettings, UvcSettings } from "../../lib/constants";
import { DEFAULTS } from "../../lib/constants";

const CONTROL_PROTOCOLS: { value: CameraProtocol; label: string }[] = [
  { value: "ViscaUdp", label: "VISCA UDP" },
  { value: "ViscaSerial", label: "VISCA Serial" },
  { value: "ObsbotOsc", label: "OBSBOT OSC" },
  { value: "Uvc", label: "UVC (USB PTZ)" },
  { value: "Ndi", label: "NDI PTZ" },
  { value: "None", label: "None (video only)" },
];

interface SerialPortDto {
  name: string;
  port_type: string;
}

interface ControlConnectionFormProps {
  value: ControlConnectionSettings;
  onChange: (value: ControlConnectionSettings) => void;
  /** Sibling video UVC identity — shown when control protocol is UVC. */
  uvc?: UvcSettings;
  disabled?: boolean;
  onTestConnection?: () => void;
  testResult?: string | null;
}

const PORT_ERROR = "Port must be 1-65535";

/** Empty commits 0 (protocol default). 1–65535 commits. Anything else stays in the draft. */
function parsePortDraft(raw: string): { ok: true; port: number } | { ok: false } {
  const text = raw.trim();
  if (text === "") return { ok: true, port: 0 };
  if (!/^[0-9]+$/.test(text)) return { ok: false };
  const port = Number(text);
  if (!Number.isInteger(port) || port < 1 || port > 65535) return { ok: false };
  return { ok: true, port };
}

function portFieldText(port: number): string {
  return port > 0 ? String(port) : "";
}

/** Resync when the incoming control source changes, not only when port changes. */
function controlSourceKey(value: ControlConnectionSettings): string {
  return [
    value.protocol,
    value.ip_address,
    String(value.port),
    value.serial_port,
    String(value.default_pan_tilt_speed),
    String(value.default_zoom_speed),
    value.uvc_device_name ?? "",
    String(value.uvc_device_index ?? ""),
  ].join("\0");
}

export function ControlConnectionForm({
  value,
  onChange,
  uvc,
  disabled,
  onTestConnection,
  testResult,
}: ControlConnectionFormProps) {
  const d = disabled ?? false;
  const isSerial = value.protocol === "ViscaSerial";
  const isNone = value.protocol === "None";
  const isUvc = value.protocol === "Uvc";
  const isNdi = value.protocol === "Ndi";
  const isNetwork = !isNone && !isSerial && !isUvc && !isNdi;

  const [serialPorts, setSerialPorts] = useState<SerialPortDto[]>([]);
  const [portsLoading, setPortsLoading] = useState(false);
  const [portsError, setPortsError] = useState<string | null>(null);
  // String draft so 70000 / -5 never become a non-u16 on the camera.
  const [portText, setPortText] = useState(() => portFieldText(value.port));
  const [portError, setPortError] = useState<string | null>(null);

  const refreshSerialPorts = useCallback(async () => {
    setPortsLoading(true);
    setPortsError(null);
    try {
      const list = await invoke<SerialPortDto[]>("list_serial_ports");
      setSerialPorts(list ?? []);
    } catch (e) {
      setSerialPorts([]);
      setPortsError(getErrorMessage(e));
    } finally {
      setPortsLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!isSerial) return;
    void refreshSerialPorts();
  }, [isSerial, refreshSerialPorts]);

  const sourceKey = controlSourceKey(value);
  const prevSourceKeyRef = useRef(sourceKey);

  useEffect(() => {
    const prevKey = prevSourceKeyRef.current;
    prevSourceKeyRef.current = sourceKey;
    // Same control snapshot (including a parent re-render with a new object).
    // Keep a dirty draft. A camera switch with the same port still changes
    // other fields, so the draft is replaced.
    if (prevKey === sourceKey) return;
    setPortText((current) => {
      const parsed = parsePortDraft(current);
      if (parsed.ok && parsed.port === value.port) return current;
      return portFieldText(value.port);
    });
    setPortError(null);
  }, [sourceKey, value.port]);

  function update(changes: Partial<ControlConnectionSettings>) {
    onChange({ ...value, ...changes });
  }

  function onPortInput(raw: string) {
    setPortText(raw);
    const parsed = parsePortDraft(raw);
    if (!parsed.ok) {
      setPortError(PORT_ERROR);
      return;
    }
    setPortError(null);
    update({ port: parsed.port });
  }

  const uvcLabel =
    uvc?.device_name?.trim() ||
    value.uvc_device_name?.trim() ||
    (uvc ? `Index ${uvc.device_index}` : "Set device in Video column");

  const portInList = serialPorts.some((p) => p.name === value.serial_port);

  return (
    <div className="space-y-4">
      <h3 className="text-sm font-semibold text-content-primary">Control Connection</h3>

      <Field label="Protocol">
        <select
          value={value.protocol}
          onChange={(e) => update({ protocol: e.target.value as CameraProtocol })}
          disabled={d}
          className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60"
        >
          {CONTROL_PROTOCOLS.map((p) => (
            <option key={p.value} value={p.value}>{p.label}</option>
          ))}
        </select>
      </Field>

      {isUvc && (
        <div className="rounded-md border border-border bg-surface-secondary/50 px-3 py-2 space-y-1">
          <p className="text-xs text-content-secondary">
            Uses the <span className="text-content-primary font-medium">Video UVC</span> device
            for USB pan/tilt/zoom (IAMCameraControl).
          </p>
          <p className="text-xs font-mono text-content-primary truncate" title={uvcLabel}>
            Device: {uvcLabel}
          </p>
          <p className="text-[11px] text-content-secondary/80">
            Tip: stop live preview before Test if the device is busy. Most laptop webcams have no PTZ.
          </p>
        </div>
      )}

      {isNdi && (
        <div className="space-y-2">
          <Field label="NDI source name">
            <input
              type="text"
              value={value.ip_address}
              onChange={(e) => update({ ip_address: e.target.value })}
              disabled={d}
              placeholder="Same as Video NDI source name"
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 placeholder:text-content-secondary/50 font-mono"
            />
          </Field>
          <p className="text-[11px] text-content-secondary/70">
            Prefer matching Video protocol NDI + this name so PTZ reuses the live receiver.
            Only works if the source advertises NDI PTZ.
          </p>
        </div>
      )}

      {!isNone && !isUvc && !isNdi && (isSerial ? (
        <div className="space-y-2">
          <div className="flex items-end gap-2">
            <div className="flex-1 min-w-0">
              <Field label="Serial port (COM)">
                <select
                  value={portInList ? value.serial_port : ""}
                  onChange={(e) => update({ serial_port: e.target.value })}
                  disabled={d || portsLoading}
                  className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 font-mono"
                >
                  <option value="">
                    {portsLoading
                      ? "Scanning ports…"
                      : serialPorts.length === 0
                        ? "No ports found — type below"
                        : "— Select COM port —"}
                  </option>
                  {serialPorts.map((p) => (
                    <option key={p.name} value={p.name}>
                      {p.name}
                      {p.port_type ? ` · ${p.port_type}` : ""}
                    </option>
                  ))}
                </select>
              </Field>
            </div>
            <button
              type="button"
              onClick={() => void refreshSerialPorts()}
              disabled={d || portsLoading}
              className="shrink-0 mb-0 rounded-md px-3 py-1.5 text-xs font-medium border border-border text-content-secondary hover:border-accent hover:text-accent transition-colors disabled:opacity-50"
              title="Refresh COM port list"
            >
              {portsLoading ? "…" : "Refresh"}
            </button>
          </div>

          <Field label="Port name (manual)">
            <input
              type="text"
              value={value.serial_port}
              onChange={(e) => update({ serial_port: e.target.value })}
              disabled={d}
              placeholder="COM3"
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 placeholder:text-content-secondary/50 font-mono"
            />
          </Field>

          {value.serial_port && !portInList && serialPorts.length > 0 && (
            <p className="text-[11px] text-amber-400/90">
              “{value.serial_port}” is not in the current list (unplugged or renamed). It is still
              saved — plug in the adapter or Refresh.
            </p>
          )}
          {portsError && (
            <p className="text-[11px] text-red-400">{portsError}</p>
          )}
          {!portsError && !portsLoading && serialPorts.length === 0 && (
            <p className="text-[11px] text-content-secondary/70">
              No serial ports detected. Connect a USB–serial adapter and click Refresh.
            </p>
          )}
        </div>
      ) : isNetwork ? (
        <>
          <Field label="IP Address">
            <input
              type="text"
              value={value.ip_address}
              onChange={(e) => update({ ip_address: e.target.value })}
              disabled={d}
              placeholder="192.168.1.100"
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 placeholder:text-content-secondary/50 font-mono"
            />
          </Field>

          <Field label="Port">
            <input
              type="number"
              aria-label="Port"
              value={portText}
              onChange={(e) => onPortInput(e.target.value)}
              disabled={d}
              placeholder={String(
                value.protocol === "ObsbotOsc" ? DEFAULTS.OBSBOT_OSC_PORT : DEFAULTS.VISCA_UDP_PORT
              )}
              min={1}
              max={65535}
              aria-invalid={portError ? true : undefined}
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 placeholder:text-content-secondary/50 font-mono"
            />
            {portError && (
              <p className="text-[11px] text-red-400 mt-1">{portError}</p>
            )}
          </Field>
        </>
      ) : null)}

      {!isNone && (
        <>
          <Field label="Default Pan/Tilt Speed">
            <input
              type="range"
              min={0.01}
              max={1.0}
              step={0.01}
              value={value.default_pan_tilt_speed}
              onChange={(e) => update({ default_pan_tilt_speed: parseFloat(e.target.value) })}
              disabled={d}
              className="w-full h-1.5 rounded-full appearance-none bg-border accent-accent disabled:opacity-60"
            />
            <span className="text-xs font-mono text-content-secondary tabular-nums">
              {value.default_pan_tilt_speed.toFixed(2)}
            </span>
          </Field>

          <Field label="Default Zoom Speed">
            <input
              type="range"
              min={0.01}
              max={1.0}
              step={0.01}
              value={value.default_zoom_speed}
              onChange={(e) => update({ default_zoom_speed: parseFloat(e.target.value) })}
              disabled={d}
              className="w-full h-1.5 rounded-full appearance-none bg-border accent-accent disabled:opacity-60"
            />
            <span className="text-xs font-mono text-content-secondary tabular-nums">
              {value.default_zoom_speed.toFixed(2)}
            </span>
          </Field>
        </>
      )}

      {onTestConnection && (
        <div>
          <button
            type="button"
            onClick={onTestConnection}
            disabled={d || isNone}
            className="rounded-md px-4 py-1.5 text-sm font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors disabled:opacity-60"
          >
            {isNone ? "No Control" : "Test Connection"}
          </button>
          {testResult && (
            <p className={`text-xs mt-1 ${testResult.startsWith("OK") ? "text-green-400" : "text-red-400"}`}>
              {testResult}
            </p>
          )}
        </div>
      )}
    </div>
  );
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div>
      <label className="block text-xs text-content-secondary mb-1">{label}</label>
      {children}
    </div>
  );
}
