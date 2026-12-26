import { useState, useCallback, useEffect, useRef } from "react";
import { useCameraStore } from "../../stores/camera-store";
import { useToastStore } from "../../stores/toast-store";
import { useDiscoveryStore } from "../../stores/discovery-store";
import { useDiscoveryEvents } from "../../hooks/use-discovery-events";
import { useTauri } from "../../hooks/use-tauri";
import { DiscoveryPanel } from "./discovery-panel";
import { VideoConnectionForm } from "./video-connection-form";
import { ControlConnectionForm } from "./control-connection-form";
import { VideoTestPreview } from "./video-test-preview";
import { UvcImagePanel } from "../uvc/uvc-image-panel";
import { CameraImportExport } from "./camera-import-export";
import type { CameraSource } from "../../lib/constants";
import { DEFAULTS } from "../../lib/constants";
import { isUvcProtocol } from "../../lib/video-protocol";

const NIL_UUID = "00000000-0000-0000-0000-000000000000";

type TimeoutRef = { current: ReturnType<typeof setTimeout> | null };

function clearTrackedTimeout(timer: TimeoutRef) {
  if (timer.current !== null) {
    clearTimeout(timer.current);
    timer.current = null;
  }
}

function scheduleResultClear(timer: TimeoutRef, delayMs: number, clear: () => void) {
  clearTrackedTimeout(timer);
  timer.current = setTimeout(() => {
    timer.current = null;
    clear();
  }, delayMs);
}

function emptyCameraSource(): CameraSource {
  return {
    id: NIL_UUID,
    source_name: "",
    video: { protocol: "Uvc", source_name: "", url: "" },
    control: {
      protocol: "None",
      ip_address: "",
      port: DEFAULTS.VISCA_UDP_PORT,
      serial_port: "",
      default_pan_tilt_speed: DEFAULTS.DEFAULT_PAN_TILT_SPEED,
      default_zoom_speed: DEFAULTS.DEFAULT_ZOOM_SPEED,
      uvc_device_name: "",
      uvc_device_index: 0,
    },
    uvc: {
      device_index: 0,
      device_name: "",
      width: DEFAULTS.UVC_WIDTH,
      height: DEFAULTS.UVC_HEIGHT,
      frame_rate: DEFAULTS.UVC_FRAME_RATE,
    },
    presets: [],
    preset_offset: [0, 0, 0],
    status: "Disconnected",
    is_active: false,
  };
}

/** Build a plain JSON-safe payload for add_camera (avoids IPC/serde edge cases). */
function toAddCameraPayload(s: CameraSource): CameraSource {
  const name = (s.source_name || s.video?.source_name || "Camera").trim() || "Camera";
  const protocol = (s.video?.protocol || "Uvc").trim();
  const controlProtocol = (s.control?.protocol || "None") as CameraSource["control"]["protocol"];
  return {
    id: NIL_UUID,
    source_name: name,
    video: {
      protocol: protocol || "Uvc",
      source_name: (s.video?.source_name || name).trim(),
      url: s.video?.url ?? "",
    },
    control: {
      protocol: controlProtocol,
      ip_address: s.control?.ip_address ?? "",
      port: Math.max(0, Math.min(65535, Math.floor(Number(s.control?.port) || 0))),
      serial_port: s.control?.serial_port ?? "",
      default_pan_tilt_speed: Number(s.control?.default_pan_tilt_speed) || 0.3,
      default_zoom_speed: Number(s.control?.default_zoom_speed) || 0.5,
      uvc_device_name:
        controlProtocol === "Uvc"
          ? (s.uvc?.device_name || s.control?.uvc_device_name || s.video?.source_name || "").trim()
          : (s.control?.uvc_device_name ?? ""),
      uvc_device_index:
        controlProtocol === "Uvc"
          ? Math.max(0, Math.floor(Number(s.uvc?.device_index) || 0))
          : Math.max(0, Math.floor(Number(s.control?.uvc_device_index) || 0)),
    },
    uvc: {
      device_index: Math.max(0, Math.floor(Number(s.uvc?.device_index) || 0)),
      device_name: (s.uvc?.device_name || s.video?.source_name || "").trim(),
      width: Math.max(160, Math.floor(Number(s.uvc?.width) || DEFAULTS.UVC_WIDTH)),
      height: Math.max(120, Math.floor(Number(s.uvc?.height) || DEFAULTS.UVC_HEIGHT)),
      frame_rate: Math.max(1, Math.floor(Number(s.uvc?.frame_rate) || DEFAULTS.UVC_FRAME_RATE)),
    },
    presets: [],
    preset_offset: [0, 0, 0],
    status: "Disconnected",
    is_active: false,
  };
}

export function CameraConfigPanel() {
  const cameras = useCameraStore((s) => s.cameras);
  const fetchCameras = useCameraStore((s) => s.fetchCameras);
  const addCamera = useCameraStore((s) => s.addCamera);
  const updateCamera = useCameraStore((s) => s.updateCamera);
  const removeCamera = useCameraStore((s) => s.removeCamera);
  const activeCameraId = useCameraStore((s) => s.activeCameraId);
  const clearActiveCamera = useCameraStore((s) => s.clearActiveCamera);
  const discoveryDevices = useDiscoveryStore((s) => s.devices);
  const storeError = useCameraStore((s) => s.error);
  const clearStoreError = useCameraStore((s) => s.clearError);
  const api = useTauri();

  useEffect(() => {
    fetchCameras();
  }, [fetchCameras]);

  useDiscoveryEvents();

  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [editSource, setEditSource] = useState<CameraSource>(emptyCameraSource());
  const [isNew, setIsNew] = useState(false);
  const [videoTestResult, setVideoTestResult] = useState<string | null>(null);
  const [controlTestResult, setControlTestResult] = useState<string | null>(null);
  const [videoPreviewActive, setVideoPreviewActive] = useState(false);
  const [saving, setSaving] = useState(false);
  // New/discovered drafts have a null id, so the control form remounts from this
  // counter instead of the camera id. Save keeps the generation (and any draft).
  const [controlFormGen, setControlFormGen] = useState(0);
  // Ref, not state: a second click can run before the disabled button re-renders.
  const savingRef = useRef(false);
  const videoResultTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const controlResultTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  // Bumps on a new control test and whenever the edited camera changes.
  const controlTestGen = useRef(0);
  const mutationGen = useRef(0);

  const selectedCamera = cameras.find((c) => c.id === selectedId) ?? null;

  function releasePreview() {
    if (!videoPreviewActive) return;
    setVideoPreviewActive(false);
    void api.stopVideoPreview().catch(() => {});
  }

  function beginCameraChange() {
    controlTestGen.current += 1;
    clearTrackedTimeout(videoResultTimer);
    clearTrackedTimeout(controlResultTimer);
    setVideoTestResult(null);
    setControlTestResult(null);
    releasePreview();
  }

  function selectCamera(id: string | null) {
    mutationGen.current += 1;
    beginCameraChange();
    setControlFormGen((generation) => generation + 1);
    setSelectedId(id);
    clearStoreError();
    if (id) {
      const cam = cameras.find((c) => c.id === id);
      if (cam) {
        setEditSource(cam);
        setIsNew(false);
      }
    }
  }

  function startNewCamera() {
    mutationGen.current += 1;
    beginCameraChange();
    setControlFormGen((generation) => generation + 1);
    const newCam = emptyCameraSource();
    setEditSource(newCam);
    setIsNew(true);
    setSelectedId(null);
    clearStoreError();
  }

  function applyDiscoveredDevice(deviceId: string) {
    const device = discoveryDevices.find((d) => d.id === deviceId);
    if (!device) return;
    mutationGen.current += 1;
    beginCameraChange();
    setControlFormGen((generation) => generation + 1);
    const newCam = emptyCameraSource();
    newCam.source_name = device.name;

    if (device.protocol === "Uvc") {
      newCam.video.protocol = "Uvc";
      // Discovery name is often "Webcam (Real Name)" — strip wrapper for matching.
      const rawName = device.name.replace(/^Webcam\s*\((.+)\)$/i, "$1").trim() || device.name;
      newCam.video.source_name = rawName;
      newCam.source_name = rawName;
      newCam.control.protocol = "None";
      const idx = parseInt(device.address, 10);
      newCam.uvc.device_index = Number.isFinite(idx) ? idx : 0;
      newCam.uvc.device_name = rawName;
    } else if (device.protocol === "ViscaUdp" || device.protocol === "ObsbotOsc") {
      newCam.control.protocol = device.protocol;
      newCam.control.ip_address = device.address;
      if (device.port) newCam.control.port = device.port;
    } else if (device.protocol === "ViscaSerial") {
      newCam.control.protocol = "ViscaSerial";
      newCam.control.serial_port = device.address;
    }

    setEditSource(newCam);
    setIsNew(true);
    setSelectedId(null);
    clearStoreError();
  }

  async function handleSave() {
    const gen = mutationGen.current;
    if (savingRef.current) return;
    savingRef.current = true;
    setSaving(true);
    try {
      // Fully stop preview capture before add/update — dual MSMF open of the same
      // device has been observed to abort the process on Windows.
      if (videoPreviewActive) {
        setVideoPreviewActive(false);
        try {
          await api.stopVideoPreview();
        } catch {
          /* ignore */
        }
      }

      if (isNew) {
        const payload = toAddCameraPayload(editSource);
        const created = await addCamera(payload);
        const latest = mutationGen.current;
        if (latest !== gen) {
          if (!created) clearStoreError();
        } else if (created) {
          // Plain clone so Zustand/Immer never holds a sealed IPC object.
          const plain = JSON.parse(JSON.stringify(created)) as CameraSource;
          setSelectedId(plain.id);
          setEditSource(plain);
          setIsNew(false);
        }
      } else if (selectedCamera) {
        const toSave =
          editSource.control.protocol === "Uvc"
            ? {
                ...editSource,
                control: {
                  ...editSource.control,
                  uvc_device_name: editSource.uvc.device_name || editSource.control.uvc_device_name || "",
                  uvc_device_index: editSource.uvc.device_index,
                },
              }
            : editSource;
        await updateCamera(toSave);
        const latest = mutationGen.current;
        if (latest !== gen && useCameraStore.getState().error !== null) {
          clearStoreError();
        }
      }
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  }

  async function handleDelete() {
    const gen = mutationGen.current;
    if (!selectedCamera || savingRef.current) return;
    savingRef.current = true;
    setSaving(true);
    beginCameraChange();
    try {
      const removed = await removeCamera(selectedCamera.id);
      const latest = mutationGen.current;
      if (removed) {
        if (latest === gen) {
          setControlFormGen((generation) => generation + 1);
          setSelectedId(null);
          setEditSource(emptyCameraSource());
          setIsNew(true);
        }
      } else if (latest !== gen) {
        clearStoreError();
      }
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  }

  // Leave Settings / unmount → always free the preview device.
  useEffect(() => {
    return () => {
      controlTestGen.current += 1;
      clearTrackedTimeout(videoResultTimer);
      clearTrackedTimeout(controlResultTimer);
      void api.stopVideoPreview().catch(() => {});
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- stop once on unmount only
  }, []);

  const handleVideoTest = useCallback(() => {
    clearTrackedTimeout(videoResultTimer);
    if (!isUvcProtocol(editSource.video.protocol)) {
      setVideoTestResult("Test Video only supports UVC");
      scheduleResultClear(videoResultTimer, 2500, () => setVideoTestResult(null));
      return;
    }
    if (videoPreviewActive) {
      setVideoPreviewActive(false);
      setVideoTestResult("Preview stopped");
      scheduleResultClear(videoResultTimer, 1500, () => setVideoTestResult(null));
      void api.stopVideoPreview().catch(() => {});
    } else {
      setVideoPreviewActive(true);
      setVideoTestResult("Opening preview…");
      // Starting Test Video on the live active camera deactivates it (Guiro: deactivate, not block).
      if (!isNew && selectedId && selectedId === activeCameraId) {
        clearActiveCamera().catch((err: unknown) => {
          useToastStore
            .getState()
            .push(
              `Couldn't deactivate the active camera: ${api.getErrorMessage(err)}`,
              "error",
            );
        });
      }
    }
  }, [editSource.video.protocol, videoPreviewActive, api, isNew, selectedId, activeCameraId, clearActiveCamera]);

  const handlePreviewStatus = useCallback(
    (message: string | null, kind: "ok" | "err" | "info") => {
      if (!message) {
        setVideoTestResult(null);
        return;
      }
      if (kind === "err") {
        setVideoPreviewActive(false);
        setVideoTestResult(message);
        return;
      }
      setVideoTestResult(message);
    },
    [],
  );

  const handleControlTest = useCallback(async () => {
    const gen = ++controlTestGen.current;
    clearTrackedTimeout(controlResultTimer);
    if (editSource.control.protocol === "None") {
      setControlTestResult("No control configured");
      scheduleResultClear(controlResultTimer, 2000, () => setControlTestResult(null));
      return;
    }
    // UVC control + live preview often dual-open fails on Windows.
    if (editSource.control.protocol === "Uvc" && videoPreviewActive) {
      setVideoPreviewActive(false);
      try {
        await api.stopVideoPreview();
      } catch {
        /* ignore */
      }
      if (gen !== controlTestGen.current) return;
    }
    setControlTestResult("Testing...");
    try {
      const control =
        editSource.control.protocol === "Uvc"
          ? {
              ...editSource.control,
              uvc_device_name: editSource.uvc.device_name || editSource.control.uvc_device_name || "",
              uvc_device_index: editSource.uvc.device_index,
            }
          : editSource.control;
      const result = await api.testControlConnection(
        control,
        editSource.control.protocol === "Uvc" ? editSource.uvc : null,
      );
      if (gen !== controlTestGen.current) return;
      setControlTestResult(result);
    } catch (err) {
      if (gen !== controlTestGen.current) return;
      const msg = api.getErrorMessage(err);
      setControlTestResult(`Failed: ${msg}`);
    }
    if (gen !== controlTestGen.current) return;
    scheduleResultClear(controlResultTimer, 5000, () => setControlTestResult(null));
  }, [editSource.control, editSource.uvc, videoPreviewActive, api]);

  const isDirty = isNew || selectedCamera !== null;

  return (
    <div className="flex-1 min-h-0 w-full max-w-5xl mx-auto flex flex-col overflow-hidden">
      <div className="shrink-0 mb-4 flex items-center justify-between gap-3">
        <h1 className="text-lg font-semibold text-content-primary">Settings</h1>
        <CameraImportExport />
      </div>

      {/* Camera Selector */}
      <div className="shrink-0 mb-4 flex items-center gap-3">
        <div className="flex-1 min-w-0">
          <label className="block text-xs text-content-secondary mb-1">Camera</label>
          <div className="flex gap-2">
            <select
              value={selectedId ?? ""}
              onChange={(e) => selectCamera(e.target.value || null)}
              className="flex-1 bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors"
            >
              <option value="">— New / None —</option>
              {cameras.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.source_name} ({c.control.protocol})
                </option>
              ))}
            </select>
            <button
              type="button"
              onClick={startNewCamera}
              className="rounded-md px-4 py-1.5 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
            >
              + New
            </button>
            <button
              type="button"
              onClick={handleDelete}
              disabled={saving || !selectedCamera}
              className="rounded-md px-4 py-1.5 text-sm font-medium bg-surface-secondary text-content-primary border border-border hover:bg-red-500/20 hover:text-red-300 transition-colors disabled:opacity-40"
            >
              Delete
            </button>
          </div>
        </div>
      </div>

      {/* Camera Name */}
      {isDirty && (
        <div className="mb-4">
          <div className="flex items-end gap-3">
            <div className="flex-1 max-w-md">
              <label className="block text-xs text-content-secondary mb-1">Camera Name</label>
              <input
                type="text"
                value={editSource.source_name}
                onChange={(e) => {
                  setEditSource((prev) => ({ ...prev, source_name: e.target.value }));
                  if (storeError) clearStoreError();
                }}
                placeholder="My Camera"
                className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors placeholder:text-content-secondary/50"
              />
            </div>
            <div className="flex items-center gap-2 mb-px">
              {isNew ? (
                <button
                  type="button"
                  onClick={handleSave}
                  disabled={saving || !editSource.source_name.trim()}
                  className="rounded-lg px-5 py-1.5 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all shadow-lg disabled:opacity-40 disabled:cursor-not-allowed"
                >
                  Add Camera
                </button>
              ) : (
                <button
                  type="button"
                  onClick={handleSave}
                  disabled={saving}
                  className="rounded-lg px-5 py-1.5 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all shadow-lg disabled:opacity-40 disabled:cursor-not-allowed"
                >
                  Save Changes
                </button>
              )}
              {selectedCamera && (
                <span className="text-xs text-content-secondary/60 whitespace-nowrap">
                  Status:{" "}
                  <span className={`font-medium ${
                    selectedCamera.status === "Connected" || selectedCamera.status === "Streaming"
                      ? "text-green-400"
                      : selectedCamera.status === "Error"
                      ? "text-red-400"
                      : "text-content-secondary"
                  }`}>
                    {selectedCamera.status}
                  </span>
                </span>
              )}
            </div>
          </div>
          {storeError && (
            <p className="mt-1.5 text-xs text-red-400">{storeError}</p>
          )}
        </div>
      )}

      <div className="flex-1 min-h-0 overflow-y-auto scrollbar-thin pr-0.5">
      {/* 3-Column Layout */}
      <div className="grid grid-cols-1 md:grid-cols-3 gap-6">
        {/* Left: Discovery */}
        <div className="bg-surface-primary border border-border rounded-xl p-4">
          <h3 className="text-sm font-semibold text-content-primary mb-3">Discover</h3>
          <DiscoveryPanel inline onSelectDevice={applyDiscoveredDevice} />
        </div>

        {/* Center: Video */}
        <div className="bg-surface-primary border border-border rounded-xl p-4">
          <VideoConnectionForm
            value={editSource.video}
            onChange={(v) => setEditSource((prev) => ({ ...prev, video: v }))}
            uvc={editSource.uvc}
            onUvcChange={(uvc) => setEditSource((prev) => ({ ...prev, uvc }))}
            onTestConnection={handleVideoTest}
            testResult={videoTestResult}
          />
          <VideoTestPreview
            deviceIndex={editSource.uvc.device_index}
            deviceName={editSource.uvc.device_name}
            width={editSource.uvc.width}
            height={editSource.uvc.height}
            frameRate={editSource.uvc.frame_rate}
            active={videoPreviewActive}
            onStatus={handlePreviewStatus}
          />
        </div>

        {/* Right: Control */}
        <div className="bg-surface-primary border border-border rounded-xl p-4">
          <ControlConnectionForm
            key={controlFormGen}
            value={editSource.control}
            uvc={editSource.uvc}
            onChange={(v) => setEditSource((prev) => ({ ...prev, control: v }))}
            onTestConnection={handleControlTest}
            testResult={controlTestResult}
          />
        </div>
      </div>

      {/* EPIC-007: image controls for the source being edited (not Main Cameras active). */}
      {isDirty && isUvcProtocol(editSource.video.protocol) && (
        <div className="mt-6">
          <UvcImagePanel
            cameraId={isNew ? null : selectedId}
            videoProtocol={editSource.video.protocol}
            deviceName={editSource.uvc.device_name || editSource.video.source_name}
            deviceIndex={editSource.uvc.device_index}
            hideWhenInapplicable
          />
        </div>
      )}
      </div>
    </div>
  );
}
