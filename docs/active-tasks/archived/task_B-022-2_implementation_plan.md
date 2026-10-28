# Implementation Plan — Task B-022-2

## Goal

Every UVC camera config mounts `CameraFeed` and reaches `start_video`.

## SSOT

```ts
// src/lib/video-protocol.ts
export type VideoProtocol = "Uvc" | "Ndi" | "Rtmp";

export function normalizeVideoProtocol(p: string): string {
  switch (p.trim().toLowerCase()) {
    case "uvc": return "Uvc";
    case "ndi": return "Ndi";
    case "rtmp": return "Rtmp";
    default: return p;
  }
}

export function isUvcProtocol(p: string): boolean {
  return p.trim().toLowerCase() === "uvc" || p.trim() === "";
}
```

## Call sites

| Location | Change |
|----------|--------|
| `video-connection-form.tsx` | option values `Uvc`/`Ndi`/`Rtmp` |
| `handleSave` / store write | `video.protocol = normalizeVideoProtocol(...)` |
| `camera-grid.tsx` | `isUvcProtocol(camera.video.protocol)` instead of `=== "Uvc"` |
| `emptyCameraSource` | already `"Uvc"` — keep |

## Grid

```tsx
if (isUvcProtocol(camera.video.protocol)) {
  return <CameraFeed ... />;
}
```

## Verification

1. Create camera, select UVC in dropdown, save, open Cameras → feed mounts (invoke start_video in network/Tauri log).  
2. Manually edit saved JSON protocol to `"UVC"` → still mounts after load+normalize.  
3. Combined with B-022-1 → visible video.
