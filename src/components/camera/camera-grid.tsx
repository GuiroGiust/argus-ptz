import { useEffect, useCallback, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useCameraStore } from "../../stores/camera-store";
import { useUiStore } from "../../stores/ui-store";
import type { GridOverlay, MarginOverlay } from "../../stores/ui-store";
import type { CameraConnectionStatus, CameraSource } from "../../lib/constants";
import { isNdiProtocol, isUvcProtocol, normalizeVideoProtocol } from "../../lib/video-protocol";
import { CameraFeed } from "./camera-feed";
import { ContextMenu, type ContextMenuGroup } from "../ui/context-menu";

export type CameraGridMode = "grid" | "pip" | "list";

interface CameraGridProps {
  mode?: CameraGridMode;
}

interface CameraCellProps {
  camera: CameraSource;
  isActive: boolean;
  onSelect: (cameraId: string) => void;
  fillContainer?: boolean;
  lowResPreview?: boolean;
  /** Grid mode: Live multi-tile at ≤640×360. */
  multiTile?: boolean;
  /** Hero overlay props (only applied to active hero feed). */
  gridOverlay?: GridOverlay;
  marginOverlay?: MarginOverlay;
}

function CameraCell({
  camera,
  isActive,
  onSelect,
  fillContainer,
  lowResPreview,
  multiTile,
  gridOverlay,
  marginOverlay,
}: CameraCellProps) {
  const proto = camera.video.protocol;
  if (isUvcProtocol(proto) || isNdiProtocol(proto)) {
    return (
      <CameraFeed
        cameraId={camera.id}
        label={camera.source_name}
        status={camera.status}
        active={isActive}
        onSelect={onSelect}
        deviceIndex={camera.uvc?.device_index}
        deviceName={
          isNdiProtocol(proto)
            ? camera.video.source_name || camera.video.url || "NDI"
            : camera.uvc?.device_name
        }
        fillContainer={fillContainer}
        lowResPreview={lowResPreview}
        multiTile={multiTile}
        gridOverlay={gridOverlay}
        marginOverlay={marginOverlay}
      />
    );
  }

  return (
    <div
      className={`rounded-lg bg-surface-secondary border border-border flex items-center justify-center ${
        fillContainer ? "h-full w-full" : ""
      }`}
      style={fillContainer ? undefined : { aspectRatio: "16/9" }}
    >
      <div className="text-center p-4">
        <p className="text-content-secondary text-sm font-medium">{camera.source_name}</p>
        <p className="text-content-secondary/60 text-xs mt-1">No video source</p>
        <StatusLine status={camera.status} className="mt-2 justify-center" />
      </div>
    </div>
  );
}

function statusLabel(status: CameraConnectionStatus): string {
  switch (status) {
    case "Streaming":
      return "Live";
    case "Connected":
      return "OK";
    case "Connecting":
      return "…";
    case "Error":
      return "Err";
    case "Disconnected":
    default:
      return "Off";
  }
}

function StatusDot({ status }: { status: CameraConnectionStatus }) {
  const showGreen = status === "Connected" || status === "Streaming";
  const showAmber = status === "Connecting";
  const showRed = status === "Error";
  return (
    <span
      className={[
        "w-1.5 h-1.5 rounded-full shrink-0",
        showGreen ? "bg-green-500" : "",
        showAmber ? "bg-amber-400 animate-pulse" : "",
        showRed ? "bg-red-500" : "",
        !showGreen && !showAmber && !showRed ? "bg-content-secondary/40" : "",
      ]
        .filter(Boolean)
        .join(" ")}
      title={statusLabel(status)}
    />
  );
}

function StatusLine({
  status,
  className = "",
}: {
  status: CameraConnectionStatus;
  className?: string;
}) {
  return (
    <div className={`flex items-center gap-1.5 text-[10px] text-content-secondary/70 ${className}`}>
      <StatusDot status={status} />
      <span>{statusLabel(status)}</span>
    </div>
  );
}

function sortCameras(cameras: CameraSource[]) {
  return [...cameras].sort((a, b) => {
    const byName = a.source_name.localeCompare(b.source_name, undefined, { sensitivity: "base" });
    return byName !== 0 ? byName : a.id.localeCompare(b.id);
  });
}

/** Video protocol / control type, matching the settings camera list's protocol text. */
function cameraProtocolLabel(camera: CameraSource): string {
  const video = normalizeVideoProtocol(camera.video.protocol);
  const control = camera.control.protocol;
  if (!control || control === "None" || control === "Unknown") return video;
  if (control === video) return control;
  return `${video}/${control}`;
}

/**
 * Shared hero for pip and list. Right-click opens the overlay menu.
 * The menu stays inside the section so a fixed popover is not a grid item.
 */
function HeroSection({
  activeCamera,
  onSelect,
}: {
  activeCamera: CameraSource | null;
  onSelect: (id: string) => void;
}) {
  const gridOverlay = useUiStore((s) => s.heroGridOverlay);
  const marginOverlay = useUiStore((s) => s.heroMarginOverlay);
  const setGridOverlay = useUiStore((s) => s.setHeroGridOverlay);
  const setMarginOverlay = useUiStore((s) => s.setHeroMarginOverlay);

  const [ctxMenu, setCtxMenu] = useState<{ x: number; y: number } | null>(null);
  const handleContextMenu = useCallback((e: React.MouseEvent) => {
    e.preventDefault();
    setCtxMenu({ x: e.clientX, y: e.clientY });
  }, []);

  const menuGroups: ContextMenuGroup[] = [
    {
      label: "Grid Overlay",
      items: [
        { label: "None", checked: gridOverlay === "none", onClick: () => setGridOverlay("none") },
        { label: "Rule of Thirds", checked: gridOverlay === "thirds", onClick: () => setGridOverlay("thirds") },
        { label: "Phi Grid", checked: gridOverlay === "phi", onClick: () => setGridOverlay("phi") },
        { label: "Triangle & Diagonal", checked: gridOverlay === "triangle", onClick: () => setGridOverlay("triangle") },
      ],
    },
    {
      label: "Margin Overlay",
      items: [
        { label: "None", checked: marginOverlay === "none", onClick: () => setMarginOverlay("none") },
        { label: "5%", checked: marginOverlay === "5", onClick: () => setMarginOverlay("5") },
        { label: "10%", checked: marginOverlay === "10", onClick: () => setMarginOverlay("10") },
        { label: "15%", checked: marginOverlay === "15", onClick: () => setMarginOverlay("15") },
      ],
    },
  ];

  return (
    <section
      className="relative min-h-0 min-w-0 overflow-hidden rounded-lg h-full"
      onContextMenu={handleContextMenu}
    >
      {activeCamera ? (
        <div className="h-full w-full min-h-0">
          <CameraCell
            key={activeCamera.id}
            camera={activeCamera}
            isActive
            onSelect={onSelect}
            fillContainer
            lowResPreview={false}
            gridOverlay={gridOverlay}
            marginOverlay={marginOverlay}
          />
        </div>
      ) : (
        <div className="flex items-center justify-center h-full text-content-secondary text-sm">
          Select a camera to control
        </div>
      )}
      {ctxMenu && (
        <ContextMenu
          x={ctxMenu.x}
          y={ctxMenu.y}
          groups={menuGroups}
          onClose={() => setCtxMenu(null)}
        />
      )}
    </section>
  );
}

function activeCameraOf(cameras: CameraSource[], activeCameraId: string | null) {
  const sorted = sortCameras(cameras);
  const activeId = activeCameraId ?? sorted[0]?.id ?? null;
  return {
    sorted,
    activeId,
    activeCamera: sorted.find((c) => c.id === activeId) ?? null,
  };
}

/**
 * PiP layout: one session per camera.
 * - Sidebar: low-res feeds for inactive; active = name card (hero owns that stream)
 * - Hero: full Live feed for active
 *
 * Switch uses backend soft-stop + reattach so UVC is not reopened (<200 ms target).
 */
function PipLayout({
  cameras,
  activeCameraId,
  onSelect,
}: {
  cameras: CameraSource[];
  activeCameraId: string | null;
  onSelect: (id: string) => void;
}) {
  const { sorted, activeId, activeCamera } = activeCameraOf(cameras, activeCameraId);

  return (
    <div className="contents">
      <aside className="min-h-0 overflow-y-auto overflow-x-hidden scrollbar-thin pr-0.5 flex flex-col gap-2">
        {sorted.map((cam) => {
          const isActive = cam.id === activeId;
          if (isActive) {
            return (
              <button
                key={cam.id}
                type="button"
                onClick={() => onSelect(cam.id)}
                aria-current="true"
                className="relative overflow-hidden rounded-lg w-full text-left border border-accent ring-1 ring-accent/60 bg-surface-tertiary flex flex-col justify-between min-h-[4.5rem] px-2.5 py-2 shrink-0"
                style={{ aspectRatio: "16/9" }}
              >
                <div className="min-w-0">
                  <p className="text-[9px] font-semibold uppercase tracking-wide text-accent-light mb-0.5">
                    Active camera
                  </p>
                  <p className="text-xs font-medium truncate text-content-primary">
                    {cam.source_name}
                  </p>
                </div>
                <StatusLine status={cam.status} className="mt-1.5" />
              </button>
            );
          }
          return (
            <div
              key={cam.id}
              className="rounded-lg overflow-hidden border border-border hover:border-accent/50 transition-colors shrink-0"
            >
              <CameraCell
                camera={cam}
                isActive={false}
                onSelect={onSelect}
                lowResPreview
              />
            </div>
          );
        })}
      </aside>
      <HeroSection activeCamera={activeCamera} onSelect={onSelect} />
    </div>
  );
}

/**
 * List layout: same hero as pip, plus one compact row per camera.
 * Rows are buttons (click, Enter, Space) like the pip tiles. No thumbnails.
 * h-9 is 36px, inside the 32–40px row budget. The column scrolls.
 */
function ListLayout({
  cameras,
  activeCameraId,
  onSelect,
}: {
  cameras: CameraSource[];
  activeCameraId: string | null;
  onSelect: (id: string) => void;
}) {
  const { sorted, activeId, activeCamera } = activeCameraOf(cameras, activeCameraId);

  return (
    <div className="contents">
      <aside
        data-testid="camera-list"
        aria-label="Cameras"
        className="min-h-0 overflow-y-auto overflow-x-hidden scrollbar-thin flex flex-col gap-1"
        style={{ gridColumn: 1, gridRow: "1 / span 2" }}
      >
        {sorted.map((cam) => {
          const isActive = cam.id === activeId;
          const protocol = cameraProtocolLabel(cam);
          return (
            <button
              key={cam.id}
              type="button"
              data-testid={`camera-list-row-${cam.id}`}
              data-status={cam.status}
              onClick={() => onSelect(cam.id)}
              aria-current={isActive ? "true" : undefined}
              aria-label={`Select ${cam.source_name}`}
              className={`flex h-9 w-full shrink-0 items-center gap-2 rounded-md border px-2 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:ring-inset ${
                isActive
                  ? "border-accent ring-1 ring-accent/60 bg-surface-tertiary"
                  : "border-border bg-surface-secondary hover:border-accent/50"
              }`}
            >
              <StatusDot status={cam.status} />
              <span className="min-w-0 flex-1 truncate text-xs font-medium text-content-primary">
                {cam.source_name}
              </span>
              <span
                className="max-w-[45%] shrink-0 truncate text-[10px] text-content-secondary/70"
                title={protocol}
              >
                {protocol}
              </span>
            </button>
          );
        })}
      </aside>
      <HeroSection activeCamera={activeCamera} onSelect={onSelect} />
    </div>
  );
}

export function CameraGrid({ mode = "grid" }: CameraGridProps) {
  const cameras = useCameraStore((s) => s.cameras);
  const loading = useCameraStore((s) => s.loading);
  const activeCameraId = useCameraStore((s) => s.activeCameraId);
  const selectActiveCamera = useCameraStore((s) => s.selectActiveCamera);
  const fetchCameras = useCameraStore((s) => s.fetchCameras);

  useEffect(() => {
    void fetchCameras();
  }, [fetchCameras]);

  // set_camera_capture_mode no-ops until a video session exists, so a camera
  // that becomes Streaming must re-send its mode (PiP thumbs are 320×180).
  // List has no thumbs: the hero stays Live and every other session is demoted.
  // Key on ids + streaming flags: every status write replaces `cameras`, and
  // depending on that array re-takes the video_manager write lock per camera.
  const captureSyncKey = cameras
    .map((cam) => `${cam.id}:${cam.status === "Streaming" ? "1" : "0"}`)
    .join("|");

  useEffect(() => {
    if (mode === "pip" || mode === "list") {
      if (activeCameraId) {
        invoke("set_camera_capture_mode", {
          cameraId: activeCameraId,
          mode: "Live",
        }).catch(() => {});
      }
      for (const cam of cameras) {
        if (cam.id === activeCameraId) continue;
        invoke("set_camera_capture_mode", {
          cameraId: cam.id,
          mode: "Thumbnail",
        }).catch(() => {});
      }
      return;
    }
    // Grid: all tiles stay Live (full FPS); resolution capped via multiTile display target.
    for (const cam of cameras) {
      invoke("set_camera_capture_mode", {
        cameraId: cam.id,
        mode: "Live",
      }).catch(() => {});
    }
    // cameras is read from this render; captureSyncKey changes only when ids
    // or Streaming flags change, which is when this effect must run.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, activeCameraId, captureSyncKey]);

  if (mode === "pip" || mode === "list") {
    if (cameras.length === 0) {
      return (
        <div className="col-span-2 flex flex-col items-center justify-center text-center gap-2">
          <p className="text-content-secondary text-sm">
            {loading ? "Loading…" : "No cameras"}
          </p>
        </div>
      );
    }
    const Layout = mode === "list" ? ListLayout : PipLayout;
    return (
      <Layout
        cameras={cameras}
        activeCameraId={activeCameraId}
        onSelect={selectActiveCamera}
      />
    );
  }

  if (cameras.length === 0) {
    return (
      <div className="flex flex-col items-center justify-center text-center mt-24">
        <p className="text-content-secondary text-sm">
          {loading ? "Loading…" : "No cameras"}
        </p>
      </div>
    );
  }

  const sorted = sortCameras(cameras);

  return sorted.map((cam) => (
    <CameraCell
      key={cam.id}
      camera={cam}
      isActive={cam.id === activeCameraId}
      onSelect={selectActiveCamera}
      multiTile
    />
  ));
}
