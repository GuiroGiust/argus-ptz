import { useCallback, useEffect, useMemo, useState } from "react";

import { useTauri } from "../../hooks/use-tauri";
import { useCameraStore } from "../../stores/camera-store";

interface ObsSettings {
  enabled: boolean;
  host: string;
  port: number;
  password: string;
  scene_by_camera: Record<string, string>;
}

const empty: ObsSettings = {
  enabled: false,
  host: "127.0.0.1",
  port: 4455,
  password: "",
  scene_by_camera: {},
};

export function ObsSettingsPanel() {
  const cameras = useCameraStore((s) => s.cameras);
  const { getObsSettings, setObsSettings, testObsConnection, getErrorMessage } = useMemo(
    () => useTauri(),
    [],
  );

  const [settings, setLocal] = useState<ObsSettings>(empty);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    void getObsSettings()
      .then((s) => setLocal({ ...empty, ...s, scene_by_camera: s.scene_by_camera ?? {} }))
      .catch((e) => setError(getErrorMessage(e)));
  }, [getObsSettings, getErrorMessage]);

  const save = useCallback(async () => {
    setSaving(true);
    setError(null);
    setStatus(null);
    try {
      await setObsSettings(settings);
      setStatus("Saved");
    } catch (e) {
      setError(getErrorMessage(e));
    } finally {
      setSaving(false);
    }
  }, [settings, setObsSettings, getErrorMessage]);

  const test = useCallback(async () => {
    setError(null);
    setStatus("Testing…");
    try {
      await setObsSettings(settings);
      const msg = await testObsConnection();
      setStatus(msg);
    } catch (e) {
      setStatus(null);
      setError(getErrorMessage(e));
    }
  }, [settings, setObsSettings, testObsConnection, getErrorMessage]);

  const setScene = (cameraId: string, scene: string) => {
    setLocal((prev) => ({
      ...prev,
      scene_by_camera: { ...prev.scene_by_camera, [cameraId]: scene },
    }));
  };

  return (
    <div className="flex flex-col gap-3 p-4 rounded-lg border border-border bg-surface-secondary/50 w-full">
      <div className="flex items-center justify-between gap-2">
        <h2 className="text-sm font-semibold text-content-primary">OBS</h2>
        <label className="flex items-center gap-2 text-xs text-content-primary">
          <input
            type="checkbox"
            checked={settings.enabled}
            onChange={(e) => setLocal((s) => ({ ...s, enabled: e.target.checked }))}
            className="accent-accent"
            title="Switch OBS program scene on camera select"
          />
          Enabled
        </label>
      </div>

      <div className="grid grid-cols-2 gap-2">
        <label className="text-xs text-content-secondary col-span-1">
          Host
          <input
            value={settings.host}
            onChange={(e) => setLocal((s) => ({ ...s, host: e.target.value }))}
            className="mt-0.5 w-full bg-surface-secondary border border-border rounded px-2 py-1 text-sm text-content-primary font-mono"
          />
        </label>
        <label className="text-xs text-content-secondary">
          Port
          <input
            type="number"
            value={settings.port || ""}
            onChange={(e) =>
              setLocal((s) => ({ ...s, port: parseInt(e.target.value, 10) || 4455 }))
            }
            className="mt-0.5 w-full bg-surface-secondary border border-border rounded px-2 py-1 text-sm text-content-primary font-mono"
          />
        </label>
      </div>

      <label className="text-xs text-content-secondary">
        Password
        <input
          type="password"
          value={settings.password}
          onChange={(e) => setLocal((s) => ({ ...s, password: e.target.value }))}
          className="mt-0.5 w-full bg-surface-secondary border border-border rounded px-2 py-1 text-sm text-content-primary font-mono"
          autoComplete="off"
        />
      </label>

      <div className="border-t border-border pt-2">
        <p className="text-[11px] uppercase tracking-wide text-content-secondary/70 mb-2">
          Scenes
        </p>
        {cameras.length === 0 && (
          <p className="text-[10px] text-content-secondary/60">No cameras</p>
        )}
        <div className="flex flex-col gap-1.5 max-h-48 overflow-y-auto scrollbar-thin">
          {cameras.map((c) => (
            <label key={c.id} className="flex items-center gap-2 text-xs">
              <span className="w-28 truncate text-content-primary" title={c.source_name}>
                {c.source_name}
              </span>
              <input
                value={settings.scene_by_camera[c.id] ?? ""}
                onChange={(e) => setScene(c.id, e.target.value)}
                placeholder="Scene"
                className="flex-1 min-w-0 bg-surface-secondary border border-border rounded px-2 py-1 text-content-primary font-mono"
              />
            </label>
          ))}
        </div>
      </div>

      <div className="flex gap-2">
        <button
          type="button"
          disabled={saving}
          onClick={() => void save()}
          className="text-xs px-3 py-1.5 rounded bg-accent text-white disabled:opacity-50"
        >
          Save
        </button>
        <button
          type="button"
          onClick={() => void test()}
          className="text-xs px-3 py-1.5 rounded border border-border bg-surface-secondary text-content-primary"
        >
          Test connection
        </button>
      </div>

      {status && <p className="text-xs text-green-400">{status}</p>}
      {error && <p className="text-xs text-red-400">{error}</p>}
    </div>
  );
}
