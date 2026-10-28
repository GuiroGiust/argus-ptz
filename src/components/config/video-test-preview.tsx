import { useEffect, useRef } from "react";
import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTauri } from "../../hooks/use-tauri";
import { EVENTS } from "../../lib/constants";
import { PixelFormat, parseBinaryFrame } from "../../lib/frame-packet";
import { registerSharedBufferCamera } from "../../lib/shared-buffer-frames";

/** Config Test Video always uses thumbnail-class budget (US-004-5). */
const PREVIEW_W = 320;
const PREVIEW_H = 180;
const PREVIEW_FPS = 10;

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
  const prevBitmapRef = useRef<ImageBitmap | null>(null);
  const rgbaRef = useRef<ImageData | null>(null);
  const rAFIdRef = useRef(0);
  const firstFrameRef = useRef(false);
  const api = useTauri();
  const onStatusRef = useRef(onStatus);
  onStatusRef.current = onStatus;

  const drawFrame = useRef(() => {
    const c = canvasRef.current;
    if (!c) return;
    const ctx = c.getContext("2d");
    if (!ctx) return;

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
    firstFrameRef.current = false;
    let decodeGen = 0;
    // Same one-in-flight cap as CameraFeed so a shared buffer is not held per queued decode.
    let jpegDecodeBusy = false;
    let unlisten: (() => void) | undefined;
    const channel = new Channel<ArrayBuffer | Uint8Array | number[]>();
    onStatusRef.current?.("Opening device…", "info");

    // Open can succeed while the first samples fail (second-camera 0xC00D3704).
    void listen<{ camera_id: string; message: string }>(EVENTS.VIDEO_ERROR, (e) => {
      if (cancelled || e.payload.camera_id !== "preview") return;
      onStatusRef.current?.(e.payload.message || "Preview failed", "err");
    }).then((u) => {
      if (cancelled) u();
      else unlisten = u;
    });

    const acceptFrame = (raw: unknown): Promise<void> | void => {
      if (cancelled || jpegDecodeBusy) return;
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
          jpegDecodeBusy = true;
          const gen = ++decodeGen;
          try {
            const copy = new Uint8Array(packet.data.byteLength);
            copy.set(packet.data);
            const blob = new Blob([copy], { type: "image/jpeg" });
            return createImageBitmap(blob)
              .then((bm) => {
                if (cancelled || gen !== decodeGen) {
                  bm.close();
                  return;
                }
                if (prevBitmapRef.current) prevBitmapRef.current.close();
                prevBitmapRef.current = bm;
                decodedBitmapRef.current = bm;
                rgbaRef.current = null;
              })
              .catch(() => {})
              .finally(() => {
                jpegDecodeBusy = false;
              });
          } catch (e) {
            jpegDecodeBusy = false;
            console.error("[VideoTestPreview] frame parse failed", e);
            return;
          }
        }

        // Rgba8 from software scale path. Copy before a shared buffer is released.
        const c = canvasRef.current;
        if (!c) return;
        if (c.width !== packet.width || c.height !== packet.height) {
          c.width = packet.width;
          c.height = packet.height;
        }
        const img = new ImageData(packet.width, packet.height);
        img.data.set(packet.data);
        rgbaRef.current = img;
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

    api
      .startVideoPreview(
        deviceIndex,
        PREVIEW_W,
        PREVIEW_H,
        PREVIEW_FPS,
        channel,
        deviceName,
      )
      .then(() => {
        if (!cancelled && !firstFrameRef.current) {
          onStatusRef.current?.("Waiting for frames…", "info");
        }
      })
      .catch((err) => {
        if (cancelled) return;
        const msg =
          err && typeof err === "object" && "message" in err
            ? String((err as { message: string }).message)
            : String(err);
        console.error("[VideoTestPreview]", err);
        onStatusRef.current?.(
          msg.includes("in use") || msg.includes("busy")
            ? `Device busy — stop grid feed or free the camera. (${msg})`
            : `Preview failed: ${msg}`,
          "err",
        );
      });

    return () => {
      cancelled = true;
      unregisterShared();
      unlisten?.();
      decodedBitmapRef.current = null;
      rgbaRef.current = null;
      if (prevBitmapRef.current) {
        prevBitmapRef.current.close();
        prevBitmapRef.current = null;
      }
      api.stopVideoPreview().catch(() => {});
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
