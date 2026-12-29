import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getErrorMessage } from "../../lib/error-message";
import { isUvcProtocol } from "../../lib/video-protocol";

export interface UvcImageProp {
  id: string;
  label: string;
  min: number;
  max: number;
  step: number;
  default: number;
  value: number;
  supports_auto: boolean;
  auto: boolean;
  source: string;
}

interface UvcImageCaps {
  device_name: string;
  props: UvcImageProp[];
}

interface UvcIdentity {
  cameraId: string | null;
  deviceName: string;
  deviceIndex: number;
}

function sameIdentity(a: UvcIdentity, b: UvcIdentity): boolean {
  return (
    a.cameraId === b.cameraId &&
    a.deviceName === b.deviceName &&
    a.deviceIndex === b.deviceIndex
  );
}

export interface UvcImagePanelProps {
  /**
   * Saved camera UUID when editing an existing source. Optional for new drafts —
   * then deviceName/deviceIndex drive the open.
   */
  cameraId?: string | null;
  /** Video protocol of the source being configured (not Main Cameras active). */
  videoProtocol?: string | null;
  deviceName?: string;
  deviceIndex?: number;
  /**
   * When true, only render if protocol is UVC and a device is selected.
   * Returns null when not applicable (no empty placeholder).
   */
  hideWhenInapplicable?: boolean;
}

/** EPIC-007 — exposure / AWB / ProcAmp for the camera being configured. */
export function UvcImagePanel({
  cameraId = null,
  videoProtocol = null,
  deviceName = "",
  deviceIndex = 0,
  hideWhenInapplicable = true,
}: UvcImagePanelProps) {
  const isUvc = isUvcProtocol(videoProtocol);
  const hasDevice = !!(deviceName?.trim() || cameraId);

  const [caps, setCaps] = useState<UvcImageCaps | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  // Caps open the device on a blocking pool, so A→B can resolve B then A.
  // Only the latest probe publishes; a set is dropped if the device changed
  // or a newer write for that prop is already in flight.
  const loadSeq = useRef(0);
  const propSeqRef = useRef<Record<string, number>>({});
  // Last value loaded from or sent to the device, per prop. Blur/pointercancel
  // commit only when the shown value differs from this.
  const committedRef = useRef<Record<string, number>>({});
  // Last value the device confirmed (load or successful set), per prop.
  const confirmedRef = useRef<Record<string, number>>({});
  const identityRef = useRef<UvcIdentity>({ cameraId, deviceName, deviceIndex });
  const loadedFor = useRef<UvcIdentity | null>(null);
  const mountedRef = useRef(true);
  identityRef.current = { cameraId, deviceName, deviceIndex };

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const load = useCallback(async () => {
    const started: UvcIdentity = { cameraId, deviceName, deviceIndex };
    const previous = loadedFor.current;
    loadedFor.current = started;
    if (previous && !sameIdentity(previous, started)) {
      propSeqRef.current = {};
      committedRef.current = {};
      confirmedRef.current = {};
      setCaps(null);
      setBusyId(null);
    }
    if (!isUvc || !hasDevice) {
      loadSeq.current += 1;
      setCaps(null);
      setError(null);
      setBusyId(null);
      setLoading(false);
      return;
    }
    const seq = ++loadSeq.current;
    setLoading(true);
    setError(null);
    const current = () =>
      mountedRef.current &&
      seq === loadSeq.current &&
      sameIdentity(started, identityRef.current);
    try {
      const c = await invoke<UvcImageCaps>("get_uvc_image_caps", {
        cameraId: cameraId || null,
        deviceName: deviceName?.trim() || null,
        deviceIndex: deviceIndex ?? null,
      });
      if (!current()) return;
      setCaps(c);
      committedRef.current = Object.fromEntries(c.props.map((p) => [p.id, p.value]));
      confirmedRef.current = { ...committedRef.current };
    } catch (e) {
      if (!current()) return;
      setCaps(null);
      setError(getErrorMessage(e));
    } finally {
      if (current()) setLoading(false);
    }
  }, [cameraId, deviceName, deviceIndex, isUvc, hasDevice]);

  useEffect(() => {
    void load();
  }, [load]);

  async function setProp(prop: UvcImageProp, value: number, auto?: boolean) {
    if (!isUvc || !hasDevice) return;
    const started: UvcIdentity = { cameraId, deviceName, deviceIndex };
    const seq = (propSeqRef.current[prop.id] ?? 0) + 1;
    propSeqRef.current[prop.id] = seq;
    committedRef.current[prop.id] = value;
    const stillCurrent = () =>
      mountedRef.current &&
      sameIdentity(started, identityRef.current) &&
      propSeqRef.current[prop.id] === seq;
    setBusyId(prop.id);
    setError(null);
    try {
      const updated = await invoke<UvcImageProp>("set_uvc_image_prop", {
        cameraId: cameraId || null,
        deviceName: deviceName?.trim() || null,
        deviceIndex: deviceIndex ?? null,
        propId: prop.id,
        value,
        auto: auto ?? null,
      });
      if (!stillCurrent()) return;
      committedRef.current[updated.id] = updated.value;
      confirmedRef.current[updated.id] = updated.value;
      setCaps((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          props: prev.props.map((p) => (p.id === updated.id ? updated : p)),
        };
      });
    } catch (e) {
      if (!stillCurrent()) return;
      // The failed value never reached the device: fall back so a later blur resends.
      committedRef.current[prop.id] = confirmedRef.current[prop.id];
      const message = getErrorMessage(e);
      await load();
      if (!stillCurrent()) return;
      setError(message);
    } finally {
      if (stillCurrent()) setBusyId(null);
    }
  }

  function commitIfChanged(prop: UvcImageProp, value: number) {
    if (committedRef.current[prop.id] === value) return;
    void setProp(prop, value, false);
  }

  if (hideWhenInapplicable && (!isUvc || !hasDevice)) {
    return null;
  }

  if (!isUvc) {
    return null;
  }

  if (!hasDevice) {
    return (
      <section className="rounded-lg border border-border bg-surface-primary p-4">
        <h2 className="text-sm font-semibold text-content-primary">UVC image</h2>
        <p className="text-xs text-content-secondary mt-1">
          Select a UVC webcam in Video Connection to adjust image controls. Use Test Video for a live preview while calibrating.
        </p>
      </section>
    );
  }

  return (
    <section className="rounded-lg border border-border bg-surface-primary p-4 space-y-3">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h2 className="text-sm font-semibold text-content-primary">UVC image</h2>
          <p className="text-xs text-content-secondary mt-0.5">
            Exposure, white balance, and ProcAmp for this source. Use{" "}
            <span className="text-content-primary">Test Video</span> above for a live preview while calibrating.
          </p>
          <p className="text-[11px] font-mono text-content-secondary/80 mt-1 truncate">
            {caps?.device_name || deviceName || `index ${deviceIndex}`}
          </p>
        </div>
        <button
          type="button"
          onClick={() => void load()}
          disabled={loading}
          className="shrink-0 text-xs px-2.5 py-1 rounded border border-border text-content-secondary hover:border-accent hover:text-accent disabled:opacity-50"
        >
          {loading ? "…" : "Refresh"}
        </button>
      </div>

      {error && <p className="text-xs text-red-400 break-words">{error}</p>}

      {loading && !caps && (
        <p className="text-xs text-content-secondary">Probing device…</p>
      )}

      {caps && caps.props.length === 0 && (
        <p className="text-xs text-content-secondary">
          No image properties exposed on this device (or driver blocked open while streaming).
          Try Test Video stopped, or stop the Main Cameras feed for this device.
        </p>
      )}

      {caps && caps.props.length > 0 && (
        <ul className="space-y-3 max-w-xl">
          {caps.props.map((p) => (
            <li key={p.id} className="space-y-1">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs text-content-primary font-medium">{p.label}</span>
                <span className="text-[10px] font-mono text-content-secondary/70">
                  {p.auto ? "auto" : p.value}
                  {p.id === "white_balance" && !p.auto ? " K" : ""}
                </span>
              </div>
              {p.supports_auto && (
                <label className="flex items-center gap-2 text-[11px] text-content-secondary">
                  <input
                    type="checkbox"
                    checked={p.auto}
                    disabled={busyId === p.id}
                    onChange={(e) => void setProp(p, p.value, e.target.checked)}
                  />
                  Auto
                </label>
              )}
              <input
                type="range"
                min={p.min}
                max={p.max}
                step={p.step || 1}
                value={p.value}
                disabled={p.auto || busyId === p.id}
                onChange={(e) => {
                  const v = Number(e.target.value);
                  setCaps((prev) => {
                    if (!prev) return prev;
                    return {
                      ...prev,
                      props: prev.props.map((x) =>
                        x.id === p.id ? { ...x, value: v } : x,
                      ),
                    };
                  });
                }}
                onPointerUp={(e) => {
                  const v = Number((e.target as HTMLInputElement).value);
                  void setProp(p, v, false);
                }}
                onPointerCancel={(e) => {
                  commitIfChanged(p, Number((e.target as HTMLInputElement).value));
                }}
                onBlur={(e) => {
                  commitIfChanged(p, Number(e.target.value));
                }}
                onKeyUp={(e) => {
                  const key = e.key;
                  const commits =
                    key === "ArrowLeft" ||
                    key === "ArrowRight" ||
                    key === "ArrowUp" ||
                    key === "ArrowDown" ||
                    key === "PageUp" ||
                    key === "PageDown" ||
                    key === "Home" ||
                    key === "End";
                  if (!commits) return;
                  const v = Number((e.target as HTMLInputElement).value);
                  void setProp(p, v, false);
                }}
                className="w-full h-1.5 rounded-full appearance-none bg-border accent-accent disabled:opacity-40"
              />
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
