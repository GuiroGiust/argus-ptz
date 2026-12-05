import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getErrorMessage } from "../../lib/error-message";
import type { UvcSettings, VideoConnectionSettings } from "../../lib/constants";
import type { WebcamDeviceInfo } from "../../lib/frame-packet";
import {
  isNdiProtocol,
  isUvcProtocol,
  normalizeVideoProtocol,
} from "../../lib/video-protocol";

type ProtocolOption = { value: string; label: string; disabled: boolean };

const PROTOCOL_OPTIONS: ProtocolOption[] = [
  { value: "Uvc", label: "UVC", disabled: false },
  { value: "Ndi", label: "NDI", disabled: false },
  { value: "Rtmp", label: "RTMP (Coming Soon)", disabled: true },
];

const SECONDARY_BUTTON_CLASS =
  "rounded-md px-4 py-1.5 text-sm font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors disabled:opacity-60";

interface VideoConnectionFormProps {
  value: VideoConnectionSettings;
  onChange: (value: VideoConnectionSettings) => void;
  uvc?: UvcSettings;
  onUvcChange?: (uvc: UvcSettings) => void;
  disabled?: boolean;
  onTestConnection?: () => void;
  testResult?: string | null;
}

/**
 * Load `command` now (mount, and again when the protocol effect re-subscribes).
 * The returned `refresh` is the Refresh button. One flight at a time.
 * `cancel` sets `cancelled` so a late response is ignored.
 * A list error sets `setError` and leaves the previous list alone.
 */
function subscribeDeviceList<T>(
  command: string,
  apply: (list: T) => void,
  setError: (message: string | null) => void,
  setInFlight: (inFlight: boolean) => void,
): { refresh: () => void; cancel: () => void } {
  let cancelled = false;
  let inFlight = false;

  const refresh = () => {
    if (cancelled || inFlight) return;
    inFlight = true;
    setInFlight(true);
    invoke<T>(command)
      .then((list) => {
        if (cancelled) return;
        apply(list);
        setError(null);
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        setError(getErrorMessage(error));
      })
      .finally(() => {
        inFlight = false;
        if (!cancelled) setInFlight(false);
      });
  };

  refresh();
  return {
    refresh,
    cancel: () => {
      cancelled = true;
    },
  };
}

export function VideoConnectionForm({
  value,
  onChange,
  uvc,
  onUvcChange,
  disabled,
  onTestConnection,
  testResult,
}: VideoConnectionFormProps) {
  const d = disabled ?? false;
  const isUvc = isUvcProtocol(value.protocol);
  const isNdi = isNdiProtocol(value.protocol);
  const [webcams, setWebcams] = useState<WebcamDeviceInfo[]>([]);
  const [ndiSources, setNdiSources] = useState<string[]>([]);
  const [listError, setListError] = useState<string | null>(null);
  const [listInFlight, setListInFlight] = useState(false);
  const refreshList = useRef<(() => void) | null>(null);

  useEffect(() => {
    if (!isUvc) return;
    return attachDeviceList(
      "list_webcam_devices",
      setWebcams,
      setListError,
      setListInFlight,
      refreshList,
    );
  }, [isUvc]);

  useEffect(() => {
    if (!isNdi) return;
    return attachDeviceList(
      "list_ndi_sources_cmd",
      setNdiSources,
      setListError,
      setListInFlight,
      refreshList,
    );
  }, [isNdi]);

  function selectWebcam(indexStr: string) {
    if (!uvc || !onUvcChange) return;
    const index = Number.parseInt(indexStr, 10);
    const dev = webcams.find((w) => w.index === index);
    if (!dev) return;
    onUvcChange({
      ...uvc,
      device_index: dev.index,
      device_name: dev.name,
    });
    // Keep video.source_name in sync for display / discovery parity
    onChange({
      ...value,
      source_name: dev.name,
    });
  }

  const selectedIndex =
    uvc && webcams.some((w) => w.index === uvc.device_index)
      ? String(uvc.device_index)
      : uvc?.device_name
        ? String(webcams.find((w) => namesLooselyMatch(w.name, uvc.device_name ?? ""))?.index ?? "")
        : "";

  return (
    <div className="space-y-4">
      <h3 className="text-sm font-semibold text-content-primary">Video Connection</h3>

      <Field label="Protocol">
        <select
          value={normalizeVideoProtocol(value.protocol)}
          onChange={(e) =>
            onChange({ ...value, protocol: normalizeVideoProtocol(e.target.value) })
          }
          disabled={d}
          className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60"
        >
          {PROTOCOL_OPTIONS.map((opt) => (
            <option key={opt.value} value={opt.value} disabled={opt.disabled}>
              {opt.label}
            </option>
          ))}
        </select>
      </Field>

      {isUvc && uvc && onUvcChange ? (
        <>
          <Field label="Webcam device">
            <DevicePickerRow
              disabled={d || listInFlight}
              onRefresh={() => refreshList.current?.()}
            >
              <select
                value={selectedIndex}
                onChange={(e) => selectWebcam(e.target.value)}
                disabled={d || webcams.length === 0}
                className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60"
              >
                <option value="">
                  {webcams.length === 0 ? "No webcams found" : "— Select webcam —"}
                </option>
                {webcams.map((w) => (
                  <option key={`${w.index}-${w.name}`} value={String(w.index)}>
                    {w.name} (index {w.index})
                  </option>
                ))}
              </select>
            </DevicePickerRow>
          </Field>
          {uvc.device_name ? (
            <p className="text-[11px] text-content-secondary/70 -mt-2">
              Bound to name: <span className="font-mono text-content-secondary">{uvc.device_name}</span>
              {" "}(index is only a hint; USB order can change)
            </p>
          ) : (
            <p className="text-[11px] text-amber-400/90 -mt-2">
              No device name saved — open may pick the wrong camera after USB replug. Select a webcam above.
            </p>
          )}
          {listError && (
            <p className="text-[11px] text-red-400">{listError}</p>
          )}
          <Field label="Display name (optional)">
            <input
              type="text"
              value={value.source_name}
              onChange={(e) => onChange({ ...value, source_name: e.target.value })}
              disabled={d}
              placeholder="Friendly label in the grid"
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 placeholder:text-content-secondary/50"
            />
          </Field>
        </>
      ) : isNdi ? (
        <>
          <Field label="NDI source">
            <DevicePickerRow
              disabled={d || listInFlight}
              onRefresh={() => refreshList.current?.()}
            >
              <select
                value={
                  ndiSources.includes(value.source_name) ? value.source_name : ""
                }
                onChange={(e) =>
                  onChange({
                    ...value,
                    source_name: e.target.value,
                    url: e.target.value,
                  })
                }
                disabled={d}
                className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60"
              >
                <option value="">
                  {ndiSources.length === 0
                    ? "No sources (enter name below)"
                    : "— Select NDI source —"}
                </option>
                {ndiSources.map((s) => (
                  <option key={s} value={s}>
                    {s}
                  </option>
                ))}
              </select>
            </DevicePickerRow>
          </Field>
          <Field label="Source name (exact NDI name)">
            <input
              type="text"
              value={value.source_name}
              onChange={(e) =>
                onChange({
                  ...value,
                  source_name: e.target.value,
                  url: e.target.value,
                })
              }
              disabled={d}
              placeholder="CAMERA (hostname)"
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 placeholder:text-content-secondary/50 font-mono"
            />
          </Field>
          {listError && <p className="text-[11px] text-red-400">{listError}</p>}
          <p className="text-[11px] text-content-secondary/70">
            Requires NDI Runtime (x64). Discover may take ~1s; type the exact source name if
            the list is empty.
          </p>
        </>
      ) : (
        <>
          <Field label="Source Name">
            <input
              type="text"
              value={value.source_name}
              onChange={(e) => onChange({ ...value, source_name: e.target.value })}
              disabled={d}
              placeholder="Stream source"
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 placeholder:text-content-secondary/50"
            />
          </Field>
          <Field label="URL">
            <input
              type="text"
              value={value.url}
              onChange={(e) => onChange({ ...value, url: e.target.value })}
              disabled={d}
              placeholder="rtmp://192.168.1.100/live/stream"
              className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 placeholder:text-content-secondary/50 font-mono"
            />
          </Field>
        </>
      )}

      {onTestConnection && (
        <div>
          <button
            type="button"
            onClick={onTestConnection}
            disabled={d || !isUvc}
            title={!isUvc ? "Test Video only supports UVC" : undefined}
            className={SECONDARY_BUTTON_CLASS}
          >
            Test Video
          </button>
          {testResult && (
            <p
              className={`text-xs mt-1 ${
                testResult.toLowerCase().includes("fail") ||
                testResult.toLowerCase().includes("error") ||
                testResult.toLowerCase().includes("busy") ||
                testResult.toLowerCase().includes("only support")
                  ? "text-red-400"
                  : testResult.toLowerCase().includes("live") ||
                      testResult.toLowerCase().includes("streaming") ||
                      testResult.toLowerCase().includes("ok")
                    ? "text-green-400"
                    : "text-content-secondary"
              }`}
            >
              {testResult}
            </p>
          )}
        </div>
      )}
    </div>
  );
}

function attachDeviceList<T>(
  command: string,
  apply: (list: T) => void,
  setError: (message: string | null) => void,
  setInFlight: (inFlight: boolean) => void,
  refreshList: { current: (() => void) | null },
): () => void {
  const sub = subscribeDeviceList(command, apply, setError, setInFlight);
  refreshList.current = sub.refresh;
  return () => {
    sub.cancel();
    if (refreshList.current === sub.refresh) refreshList.current = null;
  };
}

function DevicePickerRow({
  disabled,
  onRefresh,
  children,
}: {
  disabled: boolean;
  onRefresh: () => void;
  children: React.ReactNode;
}) {
  return (
    <div className="flex gap-2">
      <div className="min-w-0 flex-1">{children}</div>
      <button
        type="button"
        onClick={onRefresh}
        disabled={disabled}
        className={`${SECONDARY_BUTTON_CLASS} shrink-0`}
      >
        Refresh
      </button>
    </div>
  );
}

function namesLooselyMatch(a: string, b: string): boolean {
  const x = a.trim().toLowerCase();
  const y = b.trim().toLowerCase();
  if (!x || !y) return false;
  return x === y || x.includes(y) || y.includes(x);
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div>
      <label className="block text-xs text-content-secondary mb-1">{label}</label>
      {children}
    </div>
  );
}
