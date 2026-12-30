import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { useTauri } from "../../hooks/use-tauri";
import { useCameraStore } from "../../stores/camera-store";

interface ObsSettings {
  enabled: boolean;
  host: string;
  port: number;
  password: string;
  scene_by_camera: Record<string, string>;
  controller_select_switches_obs_scene: boolean;
}

/** Port stays a string so an emptied field is not snapped back to 4455 mid-edit. */
interface ObsDraft {
  enabled: boolean;
  host: string;
  port: string;
  password: string;
  scene_by_camera: Record<string, string>;
  controller_select_switches_obs_scene: boolean;
}

const empty: ObsDraft = {
  enabled: false,
  host: "127.0.0.1",
  port: "4455",
  password: "",
  scene_by_camera: {},
  controller_select_switches_obs_scene: false,
};

const PORT_ERROR = "Port must be an integer from 1 to 65535";

function draftFromSettings(s: ObsSettings): ObsDraft {
  return {
    enabled: s.enabled,
    host: s.host,
    port: String(s.port),
    password: s.password,
    scene_by_camera: s.scene_by_camera ?? {},
    controller_select_switches_obs_scene: s.controller_select_switches_obs_scene ?? false,
  };
}

function draftToSettings(
  draft: ObsDraft,
): { ok: true; settings: ObsSettings } | { ok: false; error: string } {
  const text = draft.port.trim();
  if (!/^[0-9]+$/.test(text)) {
    return { ok: false, error: PORT_ERROR };
  }
  const port = Number(text);
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    return { ok: false, error: PORT_ERROR };
  }
  return {
    ok: true,
    settings: {
      enabled: draft.enabled,
      host: draft.host,
      port,
      password: draft.password,
      scene_by_camera: draft.scene_by_camera,
      controller_select_switches_obs_scene: draft.controller_select_switches_obs_scene,
    },
  };
}

export function ObsSettingsPanel() {
  const cameras = useCameraStore((s) => s.cameras);
  const { getObsSettings, setObsSettings, testObsConnection, getErrorMessage } = useMemo(
    () => useTauri(),
    [],
  );

  const [draft, setDraft] = useState<ObsDraft>(empty);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** Save or Test is writing settings; both write, so only one runs at a time. */
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  /** True once the user edits, so a late get_obs_settings cannot replace the draft. */
  const dirtyRef = useRef(false);
  /** Bumped on every edit, so a save can tell whether the draft changed under it. */
  const editGenRef = useRef(0);

  const edit = (recipe: (current: ObsDraft) => ObsDraft) => {
    dirtyRef.current = true;
    editGenRef.current += 1;
    setDraft(recipe);
  };

  const begin = () => {
    if (busyRef.current) return false;
    busyRef.current = true;
    setBusy(true);
    return true;
  };

  const end = () => {
    busyRef.current = false;
    setBusy(false);
  };

  useEffect(() => {
    let cancelled = false;
    void getObsSettings()
      .then((s) => {
        if (cancelled || dirtyRef.current) return;
        setDraft(draftFromSettings(s));
      })
      .catch((e) => {
        if (!cancelled) setError(getErrorMessage(e));
      });
    return () => {
      cancelled = true;
    };
  }, [getObsSettings, getErrorMessage]);

  const save = useCallback(async () => {
    const parsed = draftToSettings(draft);
    if (!parsed.ok) {
      setStatus(null);
      setError(parsed.error);
      return;
    }
    if (!begin()) return;
    const startedGen = editGenRef.current;
    setError(null);
    setStatus(null);
    try {
      await setObsSettings(parsed.settings);
      if (editGenRef.current === startedGen) setStatus("Saved");
    } catch (e) {
      setError(getErrorMessage(e));
    } finally {
      end();
    }
  }, [draft, setObsSettings, getErrorMessage]);

  const test = useCallback(async () => {
    const parsed = draftToSettings(draft);
    if (!parsed.ok) {
      setStatus(null);
      setError(parsed.error);
      return;
    }
    if (!begin()) return;
    const startedGen = editGenRef.current;
    setError(null);
    setStatus("Testing…");
    try {
      // Test writes the draft first (same side effect as Save), then probes OBS.
      await setObsSettings(parsed.settings);
      const msg = await testObsConnection();
      // The draft changed since the test started: it was not what got saved.
      setStatus(editGenRef.current === startedGen ? `Saved. ${msg}` : null);
    } catch (e) {
      setStatus(null);
      setError(getErrorMessage(e));
    } finally {
      end();
    }
  }, [draft, setObsSettings, testObsConnection, getErrorMessage]);

  const setScene = (cameraId: string, scene: string) => {
    edit((prev) => ({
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
            checked={draft.enabled}
            onChange={(e) => edit((s) => ({ ...s, enabled: e.target.checked }))}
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
            value={draft.host}
            onChange={(e) => edit((s) => ({ ...s, host: e.target.value }))}
            className="mt-0.5 w-full bg-surface-secondary border border-border rounded px-2 py-1 text-sm text-content-primary font-mono"
          />
        </label>
        <label className="text-xs text-content-secondary">
          Port
          <input
            type="number"
            value={draft.port}
            onChange={(e) => edit((s) => ({ ...s, port: e.target.value }))}
            className="mt-0.5 w-full bg-surface-secondary border border-border rounded px-2 py-1 text-sm text-content-primary font-mono"
          />
        </label>
      </div>

      <label className="text-xs text-content-secondary">
        Password
        <input
          type="password"
          value={draft.password}
          onChange={(e) => edit((s) => ({ ...s, password: e.target.value }))}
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
                value={draft.scene_by_camera[c.id] ?? ""}
                onChange={(e) => setScene(c.id, e.target.value)}
                placeholder="Scene"
                className="flex-1 min-w-0 bg-surface-secondary border border-border rounded px-2 py-1 text-content-primary font-mono"
              />
            </label>
          ))}
        </div>
      </div>

      <label className="flex items-start gap-2 text-xs text-content-primary">
        <input
          type="checkbox"
          checked={draft.controller_select_switches_obs_scene}
          onChange={(e) =>
            edit((s) => ({ ...s, controller_select_switches_obs_scene: e.target.checked }))
          }
          className="accent-accent mt-0.5"
        />
        <span>
          Switch OBS scene when the controller selects a camera
          <span className="block text-[10px] text-content-secondary/70">
            Needs a scene set for that camera above.
          </span>
        </span>
      </label>

      <div className="flex gap-2">
        <button
          type="button"
          disabled={busy}
          onClick={() => void save()}
          className="text-xs px-3 py-1.5 rounded bg-accent text-white disabled:opacity-50"
        >
          Save
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => void test()}
          className="text-xs px-3 py-1.5 rounded border border-border bg-surface-secondary text-content-primary disabled:opacity-50"
        >
          Test connection
        </button>
      </div>

      {status && <p className="text-xs text-green-400">{status}</p>}
      {error && <p className="text-xs text-red-400">{error}</p>}
    </div>
  );
}
