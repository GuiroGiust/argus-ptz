import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";

interface UseCameraCellSizeOptions {
  cameraId: string;
  isActive?: boolean;
  enabled?: boolean;
  /**
   * PiP sidebar / idle tiles: cap display target at 320×180.
   */
  lowResPreview?: boolean;
  /**
   * Multi-camera grid (all tiles live): hard-cap at 640×360 for memory/CPU.
   */
  multiTile?: boolean;
}

/** Standard sizes for *display* downscale targets (backend software-scales to these). */
const DISPLAY_STEPS = [
  [320, 180],
  [640, 360],
  [640, 480],
  [960, 540],
  [1280, 720],
  [1920, 1080],
] as const;

function even(n: number): number {
  const v = Math.max(2, Math.round(n));
  return v & ~1;
}

/**
 * Map CSS cell size to a stepped display resolution (US-004-4.2 + multi-cam cap).
 */
export function clampDims(
  cssW: number,
  cssH: number,
  isActive: boolean,
  lowResPreview: boolean,
  multiTile: boolean,
): [number, number] {
  if (lowResPreview) {
    return [320, 180];
  }
  // Multi-tile grid: always request ≤640×360 (Live FPS, lower res).
  if (multiTile) {
    return [640, 360];
  }
  const maxW = isActive ? 1920 : 960;
  const maxH = isActive ? 1080 : 540;
  const minW = 320;
  const minH = 180;

  const cellW = Math.min(maxW, Math.max(minW, even(cssW)));
  const cellH = Math.min(maxH, Math.max(minH, even(cssH)));

  let best: [number, number] = [DISPLAY_STEPS[0][0], DISPLAY_STEPS[0][1]];
  for (const [mw, mh] of DISPLAY_STEPS) {
    if (mw > maxW || mh > maxH) continue;
    if (mw <= cellW && mh <= cellH) {
      best = [mw, mh];
    }
  }
  if (best[0] < minW || best[1] < minH) {
    best = [minW, minH];
  }
  return best;
}

export function useCameraCellSize(
  elementRef: React.RefObject<HTMLElement | null>,
  {
    cameraId,
    isActive = false,
    enabled = true,
    lowResPreview = false,
    multiTile = false,
  }: UseCameraCellSizeOptions,
) {
  const debounceRef = useRef<ReturnType<typeof setTimeout>>(undefined);

  useEffect(() => {
    const el = elementRef.current;
    if (!el || !enabled) return;

    const apply = (width: number, height: number) => {
      if (width === 0 || height === 0) return;
      const [w, h] = clampDims(width, height, isActive, lowResPreview, multiTile);
      if (debounceRef.current !== undefined) clearTimeout(debounceRef.current);
      debounceRef.current = setTimeout(() => {
        invoke("set_camera_desired_resolution", { cameraId, width: w, height: h }).catch(
          () => {},
        );
      }, multiTile || lowResPreview ? 100 : 300);
    };

    // Immediate request for multi-tile so feeds don't open at 1080p first.
    if (multiTile || lowResPreview) {
      const [w, h] = clampDims(640, 360, isActive, lowResPreview, multiTile);
      void invoke("set_camera_desired_resolution", { cameraId, width: w, height: h }).catch(
        () => {},
      );
    }

    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const { width, height } = entry.contentRect;
        apply(width, height);
      }
    });

    observer.observe(el);
    return () => {
      observer.disconnect();
      if (debounceRef.current !== undefined) clearTimeout(debounceRef.current);
    };
  }, [cameraId, isActive, enabled, lowResPreview, multiTile, elementRef]);
}
