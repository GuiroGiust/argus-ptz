# Implementation Plan — Task B-022-1 (detailed)

## Goal

Live MJPEG frames decode and paint on the canvas when the pipeline is running.

## Root cause (confirmed by code review)

### Rust (`frame.rs`)

```rust
#[derive(Serialize, Deserialize)]
pub enum PixelFormat {
    Rgba8 = 0,
    Jpeg = 1,
}
```

Default serde for unit-like enums serializes as **`"Rgba8"` / `"Jpeg"`** (variant names), **not** integers 0/1.

### TypeScript (`frame-packet.ts` + `camera-feed.tsx`)

```ts
export enum PixelFormat { Rgba8 = 0, Jpeg = 1 }
// ...
if (packet.format === PixelFormat.Jpeg) { /* createImageBitmap */ }
else { /* putImageData RGBA */ }
```

If `dto.format === "Jpeg"` (string), then `"Jpeg" === 1` is **false** → JPEG bytes fed to `putImageData` → blank/corrupt frame, while Channel still receives packets (status may say Streaming).

## Fix options (pick one; A preferred)

### Option A — Serialize format as integer (recommended)

Rust:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")] // optional
#[repr(u32)]
pub enum PixelFormat {
    Rgba8 = 0,
    Jpeg = 1,
}

// Force integer in JSON:
use serde_repr::{Serialize_repr, Deserialize_repr};
// or manual:
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub struct PixelFormatWire(pub u32);
```

Simplest without new crate — change DTO field:

```rust
pub struct FramePacketDto {
    ...
    pub format: u32, // 0 rgba, 1 jpeg
    pub data_b64: String,
}

impl FramePacket {
    pub fn to_dto(&self) -> FramePacketDto {
        FramePacketDto {
            format: self.format as u32,
            data_b64: base64::...encode(&self.data),
            ...
        }
    }
}
```

TS: keep `format: number` and compare to `PixelFormat.Jpeg`.

### Option B — Accept string or number in TS

```ts
function coerceFormat(f: unknown): PixelFormat {
  if (f === 1 || f === "Jpeg" || f === "jpeg") return PixelFormat.Jpeg;
  if (f === 0 || f === "Rgba8" || f === "rgba8") return PixelFormat.Rgba8;
  return PixelFormat.Jpeg; // default capture path
}
```

Use if you want zero Rust churn; less clean long-term.

**Recommend A** for one wire contract.

## `parseFramePacket` hardening

```ts
export function parseFramePacket(dto: FramePacketDto): FramePacket {
  if (!dto?.data_b64) {
    throw new Error("FramePacket missing data_b64");
  }
  const format = coerceFormat(dto.format); // or Number(dto.format)
  let bytes: Uint8Array;
  try {
    const binary = atob(dto.data_b64);
    bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  } catch (e) {
    throw new Error(`base64 decode failed: ${e}`);
  }
  return { ...dto, format, data: bytes };
}
```

## CameraFeed diagnostics

```ts
channel.onmessage = (dto) => {
  try {
    const packet = parseFramePacket(dto);
    if (!loggedFirst) {
      console.info(`[CameraFeed] ${cameraId} first frame ${packet.width}x${packet.height} fmt=${packet.format} bytes=${packet.data.length}`);
      loggedFirst = true;
    }
    // jpeg path...
  } catch (e) {
    console.error(`[CameraFeed] ${cameraId} parse failed`, e);
  }
};

invoke("start_video", ...).catch((err) => {
  console.error(`[CameraFeed] ${cameraId} start_video failed:`, err);
});
```

JPEG `createImageBitmap` reject:

```ts
createImageBitmap(blob).then(...).catch((e) => {
  console.error(`[CameraFeed] JPEG decode failed`, e);
});
```

Optional FPS: count frames over 1s interval into a ref; show only if `import.meta.env.DEV`.

## Interaction with MJPEG payload

nokhwa MJPEG buffer should be a full JPEG bitstream for `createImageBitmap`. If decode still fails after format fix, next investigation is buffer validity (SOI `FF D8`) — add one-time check:

```ts
if (packet.data[0] !== 0xff || packet.data[1] !== 0xd8) {
  console.warn("payload not JPEG SOI");
}
```

## Tests

Rust:

```rust
#[test]
fn dto_format_is_numeric_jpeg() {
    let p = FramePacket { format: PixelFormat::Jpeg, data: vec![0xff, 0xd8], ...};
    let json = serde_json::to_string(&p.to_dto()).unwrap();
    assert!(json.contains("\"format\":1") || json.contains("\"format\": 1"));
}
```

## Verification

1. Save UVC camera (protocol `Uvc`) → Cameras tab.  
2. Expect first-frame log + visible video.  
3. Force bad camera id → start_video error in console.  
4. Regression: idle thumbnail / resize still run.

## Out of scope

- Binary Channel (004-4.6)  
- Discovery mapping (B-021-1)  
- Full status store wiring (004-4.4) except logging
