import { useEffect, useRef } from "react";
import { Channel } from "@tauri-apps/api/core";
import { useTauriEvent } from "../../hooks/use-tauri-event";
import { useTauri } from "../../hooks/use-tauri";
import { getErrorMessage } from "../../lib/error-message";
import { EVENTS } from "../../lib/constants";
import { PixelFormat, parseBinaryFrame } from "../../lib/frame-packet";
import { jpegBytesForDecode } from "../camera/jpeg-decode";
import { registerSharedBufferCamera } from "../../lib/shared-buffer-frames";

/** Config Test Video always uses thumbnail-class budget (US-004-5). */
const PREVIEW_W = 320;
const PREVIEW_H = 180;
const PREVIEW_FPS = 10;

// Serializes preview start/stop across effect runs so a late start from an
// older run cannot overlap a newer run's backend session.
let previewQueue: Promise<void> = Promise.resolve();

interface VideoTestPreviewProps {
  deviceIndex: number;
  deviceName?: string;
  /** Form values — clamped down for the preview open. */
  width: number;
  height: number;
  frameRate: number;
  active: boolean;
  onStatus?: (message: string | null, kind: "ok" | "err" | "info") => void;
}

export function VideoTestPreview({
  deviceIndex,
  deviceName,
  width: _width,
  height: _height,
  frameRate: _frameRate,
  active,
  onStatus,
}: VideoTestPreviewProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const decodedBitmapRef = useRef<ImageBitmap | null>(null);
  const frameDirtyRef = useRef(false);
  const prevBitmapRef = useRef<ImageBitmap | null>(null);
  const rgbaRef = useRef<ImageData | null>(null);
  const rAFIdRef = useRef(0);
  const firstFrameRef = useRef(false);
  const api = useTauri();
  const onStatusRef = useRef(onStatus);
  onStatusRef.current = onStatus;

  useTauriEvent<{ camera_id: string; message: string }>(
    EVENTS.VIDEO_ERROR,
    (payload) => {
      if (payload.camera_id !== "preview") return;
      onStatusRef.current?.(payload.message || "Preview failed", "err");
    },
    [],
    active,
  );

  const drawFrame = useRef(() => {
    const c = canvasRef.current;
    if (!c) return;
    const ctx = c.getContext("2d");
    if (!ctx) return;
    if (!frameDirtyRef.current) return;
    frameDirtyRef.current = false;

    const bm = decodedBitmapRef.current;
    if (bm) {
      if (c.width !== bm.width || c.height !== bm.height) {
        c.width = bm.width;
        c.height = bm.height;
      }
      ctx.drawImage(bm, 0, 0);
      return;
    }
    const rgba = rgbaRef.current;
    if (rgba) {
      if (c.width !== rgba.width || c.height !== rgba.height) {
        c.width = rgba.width;
        c.height = rgba.height;
      }
      ctx.putImageData(rgba, 0, 0);
    }
  });

  // rAF draw loop
  useEffect(() => {
    let running = true;
    const loop = () => {
      if (!running) return;
      drawFrame.current();
      rAFIdRef.current = requestAnimationFrame(loop);
    };
    rAFIdRef.current = requestAnimationFrame(loop);
    return () => {
      running = false;
      cancelAnimationFrame(rAFIdRef.current);
    };
  }, []);

  // Start/stop preview — do not depend on `api` identity (useTauri returns new object each render).
  useEffect(() => {
    if (!active) return;

    let cancelled = false;
    let startOk = false;
    let turnReleased = false;
    firstFrameRef.current = false;
    let decodeGen = 0;
    let jpegDecodeBusy = false;
    // Newest frame that arrived while the window was hidden; decoded on visible.
    let hiddenFrame: Uint8Array<ArrayBuffer> | null = null;

    const decodeJpeg = (bytes: Uint8Array<ArrayBuffer>): Promise<void> | void => {
      if (jpegDecodeBusy) return;
      if (document.hidden) {
        hiddenFrame = bytes.slice();
        return;
      }
      jpegDecodeBusy = true;
      const gen = ++decodeGen;
      try {
        const blob = new Blob([bytes], { type: "image/jpeg" });
        return createImageBitmap(blob)
          .then((bm) => {
            const c = canvasRef.current;
            if (cancelled || gen !== decodeGen || !c || !c.getContext("2d")) {
              bm.close();
              return;
            }
            if (prevBitmapRef.current) prevBitmapRef.current.close();
            prevBitmapRef.current = bm;
            decodedBitmapRef.current = bm;
            frameDirtyRef.current = true;
            rgbaRef.current = null;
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

    const channel = new Channel<ArrayBuffer | Uint8Array | number[]>();
    onStatusRef.current?.("Opening device…", "info");

    let releaseTurn!: () => void;
    const turnDone = new Promise<void>((res) => {
      releaseTurn = res;
    });
    const previousTurn = previewQueue;
    previewQueue = previousTurn.catch(() => {}).then(() => turnDone);

    function finishTurn() {
      if (turnReleased) return;
      turnReleased = true;
      releaseTurn();
    }

    function stopPreview(): Promise<void> {
      return api.stopVideoPreview().catch((err) => {
        console.error(
          "[VideoTestPreview] stop failed",
          getErrorMessage(err),
        );
      });
    }

    const acceptFrame = (raw: unknown): Promise<void> | void => {
      if (cancelled) return;
      try {
        const packet = parseBinaryFrame(raw);
        if (!packet || packet.data.length === 0) return;

        if (!firstFrameRef.current) {
          firstFrameRef.current = true;
          onStatusRef.current?.(
            `Live preview ${packet.width}×${packet.height} (stop or leave Settings to end)`,
            "ok",
          );
        }

        if (packet.format === PixelFormat.Jpeg) {
          return decodeJpeg(jpegBytesForDecode(raw, packet.data));
        }

        // Rgba8 from software scale path. ImageData.set copies before release.
        const c = canvasRef.current;
        if (!c) return;
        if (c.width !== packet.width || c.height !== packet.height) {
          c.width = packet.width;
          c.height = packet.height;
        }
        const img = new ImageData(packet.width, packet.height);
        img.data.set(packet.data);
        rgbaRef.current = img;
        frameDirtyRef.current = true;
        decodedBitmapRef.current = null;
      } catch (e) {
        console.error("[VideoTestPreview] frame parse failed", e);
      }
    };

    channel.onmessage = (raw) => {
      void acceptFrame(raw);
    };
    const unregisterShared = registerSharedBufferCamera("preview", (raw) =>
      acceptFrame(raw),
    );

    void previousTurn.catch(() => {}).then(() => {
      if (cancelled) {
        finishTurn();
        return;
      }
      return api
        .startVideoPreview(
          deviceIndex,
          PREVIEW_W,
          PREVIEW_H,
          PREVIEW_FPS,
          channel,
          deviceName,
        )
        .then(() => {
          startOk = true;
          if (cancelled) {
            void stopPreview().finally(finishTurn);
            return;
          }
          if (!firstFrameRef.current) {
            onStatusRef.current?.("Waiting for frames…", "info");
          }
        })
        .catch((err) => {
          if (cancelled) {
            finishTurn();
            return;
          }
          const msg = getErrorMessage(err);
          console.error("[VideoTestPreview]", err);
          onStatusRef.current?.(
            msg.includes("in use") || msg.includes("busy")
              ? `Device busy — stop grid feed or free the camera. (${msg})`
              : `Preview failed: ${msg}`,
            "err",
          );
          finishTurn();
        });
    });

    return () => {
      cancelled = true;
      unregisterShared();
      document.removeEventListener("visibilitychange", onVisibilityChange);
      hiddenFrame = null;
      frameDirtyRef.current = false;
      decodedBitmapRef.current = null;
      rgbaRef.current = null;
      if (prevBitmapRef.current) {
        prevBitmapRef.current.close();
        prevBitmapRef.current = null;
      }
      // Waiting/in-flight runs release themselves; a successful live start
      // releases only after its stop settles.
      if (startOk) {
        void stopPreview().finally(finishTurn);
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- api methods are stable invoke wrappers
  }, [active, deviceIndex, deviceName]);

  if (!active) return null;

  return (
    <div className="mt-3 space-y-1">
      <p className="text-[10px] text-content-secondary/70">
        Preview {PREVIEW_W}×{PREVIEW_H} @ ≤{PREVIEW_FPS} FPS (draft device settings)
      </p>
      <div className="rounded-md overflow-hidden border border-border bg-black inline-block max-w-full">
        <canvas
          ref={canvasRef}
          className="w-full max-w-[320px] h-auto object-contain block"
          style={{ aspectRatio: "16/9", minHeight: 100 }}
        />
      </div>
    </div>
  );
}
