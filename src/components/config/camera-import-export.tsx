import { useEffect, useRef, useState, type ChangeEvent } from "react";

import { useCameraStore } from "../../stores/camera-store";
import { useToastStore } from "../../stores/toast-store";
import { getErrorMessage } from "../../lib/error-message";
import { useTauri } from "../../hooks/use-tauri";

export function CameraImportExport() {
  const { exportCameras, importCameras } = useTauri();
  const [busy, setBusy] = useState(false);
  const mountedRef = useRef(true);
  const busyRef = useRef(false);
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  async function handleExport() {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    try {
      const json = await exportCameras();
      const url = URL.createObjectURL(new Blob([json], { type: "application/json" }));
      try {
        const anchor = document.createElement("a");
        anchor.href = url;
        anchor.download = "argus-cameras.json";
        document.body.appendChild(anchor);
        anchor.click();
        anchor.remove();
      } finally {
        URL.revokeObjectURL(url);
      }
    } catch (err) {
      useToastStore.getState().push(`Export failed: ${getErrorMessage(err)}`, "error");
    } finally {
      busyRef.current = false;
      if (mountedRef.current) setBusy(false);
    }
  }

  async function handleImportChange(e: ChangeEvent<HTMLInputElement>) {
    const input = e.currentTarget;
    const file = input.files?.[0];
    if (!file) {
      input.value = "";
      return;
    }
    if (busyRef.current) {
      input.value = "";
      return;
    }
    busyRef.current = true;
    setBusy(true);
    try {
      const text = await file.text();
      const added = await importCameras(text);
      await useCameraStore.getState().fetchCameras();

      let entries: number | null = null;
      try {
        const parsed: unknown = JSON.parse(text);
        if (Array.isArray(parsed)) entries = parsed.length;
      } catch {
        entries = null;
      }
      const skipped = entries !== null && added < entries ? entries - added : 0;
      const message =
        skipped > 0 ? `Imported ${added} cameras, ${skipped} skipped` : `Imported ${added} cameras`;
      useToastStore.getState().push(message, "success");
    } catch (err) {
      useToastStore.getState().push(`Import failed: ${getErrorMessage(err)}`, "error");
    } finally {
      const current = fileRef.current;
      if (current) current.value = "";
      busyRef.current = false;
      if (mountedRef.current) setBusy(false);
    }
  }

  return (
    <div className="flex items-center gap-2">
      <button
        type="button"
        onClick={handleExport}
        disabled={busy}
        className="rounded-md px-3 py-1.5 text-sm font-medium bg-surface-secondary text-content-primary border border-border hover:border-accent transition-colors disabled:opacity-40"
      >
        Export
      </button>
      <button
        type="button"
        onClick={() => fileRef.current?.click()}
        disabled={busy}
        className="rounded-md px-3 py-1.5 text-sm font-medium bg-surface-secondary text-content-primary border border-border hover:border-accent transition-colors disabled:opacity-40"
      >
        Import
      </button>
      <input
        ref={fileRef}
        type="file"
        accept=".json"
        className="hidden"
        data-testid="camera-import-input"
        onChange={handleImportChange}
      />
    </div>
  );
}
