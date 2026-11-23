import { useCallback, useEffect, useState } from "react";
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

  const load = useCallback(async () => {
    if (!isUvc || !hasDevice) {
      setCaps(null);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const c = await invoke<UvcImageCaps>("get_uvc_image_caps", {
        cameraId: cameraId || null,
        deviceName: deviceName?.trim() || null,
        deviceIndex: deviceIndex ?? null,
      });
      setCaps(c);
    } catch (e) {
      setCaps(null);
      setError(getErrorMessage(e));
    } finally {
      setLoading(false);
    }
  }, [cameraId, deviceName, deviceIndex, isUvc, hasDevice]);

  useEffect(() => {
    void load();
  }, [load]);

  async function setProp(prop: UvcImageProp, value: number, auto?: boolean) {
    if (!isUvc || !hasDevice) return;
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
      setCaps((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          props: prev.props.map((p) => (p.id === updated.id ? updated : p)),
        };
      });
    } catch (e) {
      const message = getErrorMessage(e);
      await load();
      setError(message);
    } finally {
      setBusyId(null);
    }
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
