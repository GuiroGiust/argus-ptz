use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// Pixel format for frames (internal + binary wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelFormat {
    Rgba8 = 0,
    Jpeg = 1,
}

/// Internal frame packet: captures raw pixel bytes for ring buffer.
#[derive(Debug, Clone)]
pub struct FramePacket {
    pub camera_id: String,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub timestamp_ms: u64,
    pub data: Vec<u8>,
}

/// Packed binary wire format (004-B Option B) — one Channel message = one buffer.
///
/// ```text
/// [0..4]   magic b"AFPk"
/// [4]      version = 1
/// [5]      format  0=RGBA8 1=JPEG
/// [6..8]   flags u16 LE (reserved)
/// [8..10]  width u16 LE
/// [10..12] height u16 LE
/// [12..16] stride u32 LE (0 for JPEG)
/// [16..24] timestamp_ms u64 LE
/// [24..28] id_len u32 LE
/// [28..28+id_len] camera_id UTF-8
/// [28+id_len..] payload
/// ```
pub const FRAME_MAGIC: &[u8; 4] = b"AFPk";
pub const FRAME_WIRE_VERSION: u8 = 1;
pub const FRAME_HEADER_FIXED: usize = 28; // through id_len

/// Wire format for legacy base64 JSON path (kept for tests / optional fallback).
// Spec §5 interim base64 DTO path (SPECIFICATION-TAURI.md "JPEG base64 over Tauri Channel DTO"); kept as fallback, not wired.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize)]
pub struct FramePacketDto {
    pub camera_id: String,
    pub width: u32,
    pub height: u32,
    #[serde(serialize_with = "serialize_format_u8")]
    pub format: PixelFormat,
    pub timestamp_ms: u64,
    pub data_b64: String,
}

// Spec §5 interim base64 DTO path (SPECIFICATION-TAURI.md "JPEG base64 over Tauri Channel DTO"); kept as fallback, not wired.
#[allow(dead_code)]
fn serialize_format_u8<S: serde::Serializer>(f: &PixelFormat, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_u8(*f as u8)
}

impl FramePacket {
    /// Pack for binary Channel (no base64).
    pub fn to_binary_wire(&self) -> Vec<u8> {
        let id_bytes = self.camera_id.as_bytes();
        let id_len = id_bytes.len() as u32;
        let mut out = Vec::with_capacity(FRAME_HEADER_FIXED + id_bytes.len() + self.data.len());
        out.extend_from_slice(FRAME_MAGIC);
        out.push(FRAME_WIRE_VERSION);
        out.push(match self.format {
            PixelFormat::Rgba8 => 0,
            PixelFormat::Jpeg => 1,
        });
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&(self.width.min(u16::MAX as u32) as u16).to_le_bytes());
        out.extend_from_slice(&(self.height.min(u16::MAX as u32) as u16).to_le_bytes());
        let stride = if matches!(self.format, PixelFormat::Rgba8) {
            self.width.saturating_mul(4)
        } else {
            0
        };
        out.extend_from_slice(&stride.to_le_bytes());
        out.extend_from_slice(&self.timestamp_ms.to_le_bytes());
        out.extend_from_slice(&id_len.to_le_bytes());
        out.extend_from_slice(id_bytes);
        out.extend_from_slice(&self.data);
        out
    }

    /// Legacy base64 DTO (tests / debug only).
    #[allow(dead_code)] // spec interim DTO path, see FramePacketDto
    pub fn to_dto(&self) -> FramePacketDto {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&self.data);
        FramePacketDto {
            camera_id: self.camera_id.clone(),
            width: self.width,
            height: self.height,
            format: self.format,
            timestamp_ms: self.timestamp_ms,
            data_b64: b64,
        }
    }
}

/// Lock-free ring buffer of size 1 — always holds at most one value.
pub struct RingBuffer1<T> {
    inner: Mutex<Option<T>>,
}

impl<T> RingBuffer1<T> {
    pub const fn new() -> Self {
        Self {
            inner: Mutex::new(None),
        }
    }

    pub fn push(&self, value: T) {
        let mut guard = self.inner.lock().expect("ring buffer lock");
        *guard = Some(value);
    }

    pub fn take(&self) -> Option<T> {
        self.inner.lock().expect("ring buffer lock").take()
    }

}

impl<T> Default for RingBuffer1<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_overwrites() {
        let buf = RingBuffer1::new();
        buf.push(1);
        buf.push(2);
        assert_eq!(buf.take(), Some(2));
    }

    #[test]
    fn binary_wire_roundtrip_header() {
        let p = FramePacket {
            camera_id: "cam-1".into(),
            width: 640,
            height: 360,
            format: PixelFormat::Jpeg,
            timestamp_ms: 12345,
            data: vec![0xFF, 0xD8, 0xFF],
        };
        let wire = p.to_binary_wire();
        assert_eq!(&wire[0..4], b"AFPk");
        assert_eq!(wire[4], 1);
        assert_eq!(wire[5], 1); // jpeg
        let w = u16::from_le_bytes([wire[8], wire[9]]);
        let h = u16::from_le_bytes([wire[10], wire[11]]);
        assert_eq!(w, 640);
        assert_eq!(h, 360);
        let id_len = u32::from_le_bytes([wire[24], wire[25], wire[26], wire[27]]) as usize;
        assert_eq!(&wire[28..28 + id_len], b"cam-1");
        assert_eq!(&wire[28 + id_len..], &[0xFF, 0xD8, 0xFF]);
    }
}
