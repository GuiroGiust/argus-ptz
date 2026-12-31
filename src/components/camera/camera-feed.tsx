import { useCallback, useEffect, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { useTauriEvent } from "../../hooks/use-tauri-event";
import { PixelFormat, parseBinaryFrame } from "../../lib/frame-packet";
import { jpegBytesForDecode } from "./jpeg-decode";
import { registerSharedBufferCamera } from "../../lib/shared-buffer-frames";
import { EVENTS, type CameraConnectionStatus, type CameraSource } from "../../lib/constants";
import { normalizeVideoProtocol } from "../../lib/video-protocol";
import { useCameraStore } from "../../stores/camera-store";
import { getErrorMessage } from "../../lib/error-message";
import type { GridOverlay, MarginOverlay } from "../../stores/ui-store";
import { useCameraCellSize } from "../../hooks/use-camera-cell-size";
import { HeroOverlay } from "./hero-overlay";
import {
  startVideoSession,
  stopVideoSession,
  type VideoLease,
} from "../../lib/video-lease";

/** Release only this effect's lease. Stale is normal; any rejection is a real fault. */
function releaseLease(cameraId: string, lease: VideoLease): void {
  stopVideoSession(cameraId, lease).catch((err: unknown) => {
    console.error(`[CameraFeed] ${cameraId}: stop_video failed for ${lease}:`, err);
  });
}

/**
 * Stable key of the fields that select a camera's video source (mirrors Rust
 * video_identity_changed). "" when the camera is not in the store.
 */
export function videoIdentityKey(
  camera: Pick<CameraSource, "video" | "uvc"> | undefined,
): string {
  if (!camera) return "";
  return JSON.stringify([
    normalizeVideoProtocol(camera.video?.protocol),
    camera.video?.source_name ?? "",
    camera.video?.url ?? "",
    camera.uvc?.device_index ?? null,
    camera.uvc?.device_name ?? "",
  ]);
}

/** Live stream health for the status dot (not stale persisted store status alone). */
type StreamHealth = "connecting" | "live" | "error" | "stopped";

interface CameraFeedProps {
  cameraId: string;
  label: string;
  status: CameraConnectionStatus;
  active: boolean;
  onSelect: (cameraId: string) => void;
  /** UVC device index (hint) + bound device name */
  deviceIndex?: number;
  deviceName?: string;
  muted?: boolean;
  /**
   * Hero/PiP: fill parent bounds (no forced 16:9 height) so docked controls
   * below the feed cannot be overlapped by a tall aspect-ratio box.
   */
  fillContainer?: boolean;
  /**
   * PiP sidebar: 320×180 + Thumbnail capture. Changing this must NOT restart
   * the UVC session — only mode/resolution (fast path for <200 ms switches).
   */
  lowResPreview?: boolean;
  /**
   * Multi-camera grid: all tiles Live at ≤640×360 for memory/CPU.
   */
  multiTile?: boolean;
  /** Hero camera grid overlay. */
  gridOverlay?: GridOverlay;
  /** Hero camera margin/safe-area overlay. */
  marginOverlay?: MarginOverlay;
}

export function CameraFeed({
  cameraId,
  label,
  status,
  active,
  onSelect,
  deviceIndex: _deviceIndex,
  deviceName: _deviceName,
  fillContainer = false,
  lowResPreview = false,
  multiTile = false,
  gridOverlay = "none",
  marginOverlay = "none",
}: CameraFeedProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const decodedBitmapRef = useRef<ImageBitmap | null>(null);
  const frameDirtyRef = useRef(false); // set when a new bitmap lands; the rAF loop draws only then
  const prevBitmapRef = useRef<ImageBitmap | null>(null);
  const rAFIdRef = useRef(0);
  const decodeGenRef = useRef(0);
  const [health, setHealth] = useState<StreamHealth>("connecting");
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const videoSizeRef = useRef<{ w: number; h: number } | null>(null);
  const [, setVideoTick] = useState(0);
  // Bumped once per backend recovery (Error -> Connected) to rerun the session effect.
  const [sessionEpoch, setSessionEpoch] = useState(0);
  // The mounted session's channel; video-error marks it ended so cleanup skips stop_video.
  const sessionRef = useRef<{ cameraId: string; ended: boolean } | null>(null);
  // True after Error / video-error / failed start_video until a restart, Streaming or Disconnected.
  const recoveryPendingRef = useRef(false);
  // This viewer's lease once start_video resolved; null before that and after cleanup.
  const [leaseId, setLeaseId] = useState<string | null>(null);
  const videoIdentity = useCameraStore((s) =>
    videoIdentityKey(s.cameras.find((c) => c.id === cameraId)),
  );
  // Bumped only when one known video identity is replaced by a different known one.
  // "" means the camera is not in the store yet (e.g. pop-out before cameras load).
  const [identityEpoch, setIdentityEpoch] = useState(0);
  const prevIdentityRef = useRef({ cameraId, key: videoIdentity });
  useEffect(() => {
    const prev = prevIdentityRef.current;
    prevIdentityRef.current = { cameraId, key: videoIdentity };
    if (prev.cameraId !== cameraId) return;
    if (prev.key !== "" && videoIdentity !== "" && prev.key !== videoIdentity) {
      setIdentityEpoch((n) => n + 1);
    }
  }, [cameraId, videoIdentity]);

  useCameraCellSize(containerRef, {
    cameraId,
    isActive: active && !lowResPreview && !multiTile,
    lowResPreview,
    multiTile,
    leaseId,
  });

  const syncCanvasSize = useCallback((w: number, h: number) => {
    const c = canvasRef.current;
    if (c && (c.width !== w || c.height !== h)) {
      c.width = w;
      c.height = h;
    }
    const prev = videoSizeRef.current;
    if (!prev || prev.w !== w || prev.h !== h) {
      videoSizeRef.current = { w, h };
      setVideoTick((t) => t + 1);
    }
  }, []);

  const clearCanvas = useCallback(() => {
    const c = canvasRef.current;
    if (!c) return;
    const ctx = c.getContext("2d");
    if (!ctx) return;
    ctx.fillStyle = "#000";
    ctx.fillRect(0, 0, c.width || 16, c.height || 9);
  }, []);

  const drawFrame = useCallback(() => {
    const c = canvasRef.current;
    const bm = decodedBitmapRef.current;
    if (!c || !bm || !frameDirtyRef.current) return;
    const ctx = c.getContext("2d");
    if (!ctx) return;
    frameDirtyRef.current = false;
    ctx.drawImage(bm, 0, 0);
  }, []);

  useEffect(() => {
    let running = true;
    const loop = () => {
      if (!running) return;
      drawFrame();
      rAFIdRef.current = requestAnimationFrame(loop);
    };
    rAFIdRef.current = requestAnimationFrame(loop);
    return () => {
      running = false;
      cancelAnimationFrame(rAFIdRef.current);
    };
  }, [drawFrame]);

  // Fatal capture (including MF 0xC00D3704) happens after start_video returns Ok.
  useTauriEvent<{ camera_id: string; message: string }>(
    EVENTS.VIDEO_ERROR,
    (payload) => {
      if (payload.camera_id !== cameraId) return;
      // Backend already removed this session (VIDEO_ERROR precedes status Error).
      const session = sessionRef.current;
      if (!session || session.cameraId !== cameraId) return;
      session.ended = true;
      recoveryPendingRef.current = true;
      setHealth("error");
      setErrorMsg(payload.message || "Camera stream failed");
    },
    [],
    Boolean(cameraId),
  );

  // ── Session lifecycle: start once per cameraId + video identity (do NOT depend on lowResPreview) ──
  useEffect(() => {
    if (!cameraId) return;

    let cancelled = false;
    setLeaseId(null);
    const session = { cameraId, ended: false };
    sessionRef.current = session;
    recoveryPendingRef.current = false;
    // Packed binary frames (004-B Option B) — not base64 JSON.
    const channel = new Channel<ArrayBuffer | Uint8Array | number[]>();
    let frameCount = 0;
    // One JPEG decode at a time. createImageBitmap holds renderer memory until
    // it settles; queueing every frame is what climbs private bytes.
    let jpegDecodeBusy = false;
    decodeGenRef.current = 0;
    setHealth("connecting");
    setErrorMsg(null);

    // Newest frame that arrived while the window was hidden; decoded on visible.
    let hiddenFrame: Uint8Array<ArrayBuffer> | null = null;

    const decodeJpeg = (bytes: Uint8Array<ArrayBuffer>): Promise<void> | void => {
      if (jpegDecodeBusy) return;
      if (document.hidden) {
        // Own the bytes so a shared buffer is released now; keep only the newest.
        hiddenFrame = bytes.slice();
        return;
      }
      jpegDecodeBusy = true;
      const gen = ++decodeGenRef.current;
      try {
        const blob = new Blob([bytes], { type: "image/jpeg" });
        return createImageBitmap(blob)
          .then((bm) => {
            // Drop stale async decodes — prevents ImageBitmap leak under load.
            if (cancelled || session.ended || gen !== decodeGenRef.current) {
              bm.close();
              return;
            }
            syncCanvasSize(bm.width, bm.height);
            if (prevBitmapRef.current) prevBitmapRef.current.close();
            prevBitmapRef.current = bm;
            decodedBitmapRef.current = bm;
            frameDirtyRef.current = true;
          })
          .catch(() => {})
          .finally(() => {
            jpegDecodeBusy = false;
          });
      } catch {
        jpegDecodeBusy = false;
      }
    };

    const onVisibilityChange = () => {
      if (document.hidden || !hiddenFrame) return;
      const bytes = hiddenFrame;
      hiddenFrame = null;
      void decodeJpeg(bytes);
    };
    document.addEventListener("visibilitychange", onVisibilityChange);

    // Returned promise settles when the JPEG decode settles so SharedBuffer
    // `releaseBuffer` runs after that, not before. Channel delivery ignores it.
    // A sync return (dropped / hidden) releases a shared buffer immediately.
    const acceptFrame = (raw: unknown): Promise<void> | void => {
      if (cancelled || session.ended || jpegDecodeBusy) return;

      const packet = parseBinaryFrame(raw);
      if (!packet || packet.data.length === 0) return;
      if (packet.camera_id && packet.camera_id !== cameraId) return;

      if (frameCount === 0) {
        performance.mark(`cold_open:first_msg:${cameraId}`);
        setHealth("live");
      }
      frameCount++;

      // Every source sends JPEG (frame.rs Rgba8 has no producer); ignore anything else.
      if (packet.format !== PixelFormat.Jpeg) return;
      return decodeJpeg(jpegBytesForDecode(raw, packet.data));
    };

    channel.onmessage = (raw) => {
      void acceptFrame(raw);
    };
    // Register before start_video so the first shared-buffer frame has a handler.
    const unregisterShared = registerSharedBufferCamera(cameraId, (raw) =>
      acceptFrame(raw),
    );

    // The lease this effect's start returned; cleanup releases only this one.
    let lease: VideoLease | null = null;
    startVideoSession(cameraId, channel)
      .then((owned) => {
        if (cancelled) {
          // Cleanup ran before start resolved: dispose the eventual lease exactly once.
          if (!session.ended) releaseLease(cameraId, owned);
          return;
        }
        lease = owned;
        setLeaseId(owned);
        if (frameCount === 0) {
          setHealth("connecting");
        }
      })
      .catch((err) => {
        if (cancelled) return;
        recoveryPendingRef.current = true;
        const msg = getErrorMessage(err);
        console.error(`[CameraFeed] ${cameraId}:`, err);
        setHealth("error");
        setErrorMsg(msg);
        clearCanvas();
      });

    return () => {
      cancelled = true;
      unregisterShared();
      setLeaseId(null);
      decodeGenRef.current += 1;
      document.removeEventListener("visibilitychange", onVisibilityChange);
      hiddenFrame = null;
      frameDirtyRef.current = false;
      decodedBitmapRef.current = null;
      if (prevBitmapRef.current) {
        prevBitmapRef.current.close();
        prevBitmapRef.current = null;
      }
      setHealth("stopped");
      if (sessionRef.current === session) sessionRef.current = null;
      // Ended (video-error): backend already dropped it. Rejected start: no lease, no stop.
      if (!session.ended && lease !== null) releaseLease(cameraId, lease);
    };
  }, [cameraId, sessionEpoch, syncCanvasSize, clearCanvas, identityEpoch]);

  // ── Recovery: restart the session once when the backend reports Error -> Connected ──
  useEffect(() => {
    if (!cameraId) return;
    switch (status) {
      case "Error":
        recoveryPendingRef.current = true;
        return;
      case "Streaming":
      case "Disconnected":
        recoveryPendingRef.current = false;
        return;
      case "Connected":
        if (!recoveryPendingRef.current) return;
        recoveryPendingRef.current = false;
        setSessionEpoch((n) => n + 1);
        return;
      case "Connecting":
        return;
      default: {
        const _exhaustive: never = status;
        return _exhaustive;
      }
    }
  }, [cameraId, status]);

  // ── Mode only: Live ↔ Thumbnail without tearing down the session ──
  useEffect(() => {
    // Wait for this viewer's lease so the mode is recorded for it, not the shared fallback.
    if (!cameraId || !leaseId) return;
    // multiTile stays Live (full rate); only PiP sidebar / idle thumbs use Thumbnail.
    const mode = lowResPreview && !multiTile ? "Thumbnail" : "Live";
    invoke("set_camera_capture_mode", { cameraId, mode, leaseId }).catch(() => {});
  }, [cameraId, lowResPreview, multiTile, leaseId]);

  const showGreen = health === "live" && status !== "Error";
  const showRed = health === "error" || status === "Error";
  const showAmber = health === "connecting" && !showRed;

  return (
    <div
      ref={containerRef}
      className={`relative overflow-hidden rounded-lg bg-black ${active ? "ring-2 ring-accent" : ""} ${
        fillContainer ? "h-full w-full min-h-0" : ""
      }`}
      style={fillContainer ? undefined : { aspectRatio: "16/9" }}
    >
      <canvas ref={canvasRef} className="w-full h-full object-contain" />
      <HeroOverlay
        grid={gridOverlay}
        margin={marginOverlay}
        videoWidth={videoSizeRef.current?.w}
        videoHeight={videoSizeRef.current?.h}
      />
      {health === "error" && (
        <div className="absolute inset-0 flex flex-col items-center justify-center p-3 pointer-events-none">
          <p className="text-red-400 text-xs font-medium text-center">No signal</p>
          {errorMsg && (
            <p className="text-content-secondary/70 text-[10px] text-center mt-1 line-clamp-3">
              {errorMsg}
            </p>
          )}
        </div>
      )}
      {health === "connecting" && (
        <div className="absolute inset-0 flex items-center justify-center pointer-events-none">
          <p className="text-content-secondary/60 text-xs">…</p>
        </div>
      )}
      <button
        type="button"
        onClick={() => onSelect(cameraId)}
        aria-label={`Select ${label}`}
        className="absolute inset-0 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:ring-inset"
      />
      <div className="absolute bottom-0 left-0 right-0 p-2 flex items-center gap-2 pointer-events-none">
        <span className="text-xs font-medium text-white drop-shadow-md truncate">
          {active && fillContainer ? (
            <span className="text-accent-light mr-1.5">●</span>
          ) : null}
          {label}
        </span>
        {showGreen && (
          <span
            className="w-2 h-2 rounded-full bg-green-500 shrink-0"
            title="Live"
          />
        )}
        {showAmber && (
          <span
            className="w-2 h-2 rounded-full bg-amber-400 shrink-0 animate-pulse"
            title="…"
          />
        )}
        {showRed && (
          <span className="w-2 h-2 rounded-full bg-red-500 shrink-0" title="Err" />
        )}
      </div>
    </div>
  );
}
