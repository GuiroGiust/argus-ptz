//! Model-agnostic object detector for US-006-1.
//!
//! [`Detector`] and [`Detection`] name no model, runtime, or vendor. Concrete
//! backends live in [`ort_detector`] and [`sidecar_detector`].

pub mod decoders;
pub mod descriptor;
pub mod ort_detector;
pub mod preprocess;
pub mod sidecar_detector;

use crate::services::tracking_geometry::BoundingBox;

/// RGB8 frame presented to a [`Detector`]. Independent of the video IPC packet.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Packed RGB8, length `width * height * 3`.
    pub rgb: Vec<u8>,
}

impl Frame {
    pub fn new(width: u32, height: u32, rgb: Vec<u8>) -> Result<Self, DetectorError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(3))
            .ok_or_else(|| DetectorError::InvalidFrame("frame dimensions overflow".into()))?;
        if width == 0 || height == 0 || rgb.len() != expected {
            return Err(DetectorError::InvalidFrame(format!(
                "expected {expected} RGB bytes for {width}x{height}, got {}",
                rgb.len()
            )));
        }
        Ok(Self { width, height, rgb })
    }

    #[cfg(test)]
    pub fn from_rgb_checked(width: u32, height: u32, rgb: Vec<u8>) -> Result<Self, DetectorError> {
        Self::new(width, height, rgb)
    }

    /// Decode a JPEG camera frame to RGB8. Used when a later story feeds video packets.
    pub fn from_jpeg(jpeg: &[u8]) -> Result<Self, DetectorError> {
        let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
            .map_err(|e| DetectorError::InvalidFrame(format!("jpeg decode failed: {e}")))?;
        let rgb = img.to_rgb8();
        let (width, height) = rgb.dimensions();
        Self::new(width, height, rgb.into_raw())
    }

    pub fn solid(width: u32, height: u32, rgb: [u8; 3]) -> Self {
        let mut data = vec![0u8; (width * height * 3) as usize];
        for px in data.chunks_exact_mut(3) {
            px.copy_from_slice(&rgb);
        }
        Self {
            width,
            height,
            rgb: data,
        }
    }
}

/// Axis-aligned box in normalized frame coordinates (0.0–1.0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalizedBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NormalizedBox {
    pub fn to_bounding_box(self) -> BoundingBox {
        BoundingBox {
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
        }
    }

    pub fn clamp(self) -> Self {
        let x = self.x.clamp(0.0, 1.0);
        let y = self.y.clamp(0.0, 1.0);
        let w = self.w.clamp(0.0, 1.0 - x);
        let h = self.h.clamp(0.0, 1.0 - y);
        Self { x, y, w, h }
    }
}

/// One detected object. Coordinates are normalized to the source frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    pub bbox: NormalizedBox,
    pub class_id: u32,
    pub confidence: f32,
}

#[derive(Debug, thiserror::Error)]
pub enum DetectorError {
    #[error("{0}")]
    InvalidFrame(String),
    #[error("{0}")]
    Descriptor(String),
    #[error("model file missing: {0}")]
    ModelMissing(String),
    #[error("ONNX Runtime library missing or failed to load: {0}")]
    RuntimeMissing(String),
    #[error("{0}")]
    Inference(String),
    #[error("{0}")]
    Sidecar(String),
}

/// Returns person/object boxes for a frame. Implementations must be `Send` so
/// tracking can run off the video/PTZ hot paths.
pub trait Detector: Send {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, DetectorError>;
}

/// Test double that returns a fixed detection list and never loads a model.
#[cfg(test)]
#[derive(Debug, Clone)]
pub struct MockDetector {
    pub detections: Vec<Detection>,
}

#[cfg(test)]
impl MockDetector {
    pub fn new(detections: Vec<Detection>) -> Self {
        Self { detections }
    }
}

#[cfg(test)]
impl Detector for MockDetector {
    fn detect(&mut self, _frame: &Frame) -> Result<Vec<Detection>, DetectorError> {
        Ok(self.detections.clone())
    }
}

/// Compare two detection lists for the first-load GPU vs CPU sanity check.
pub fn detections_match(a: &[Detection], b: &[Detection], tol: f32) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut used = vec![false; b.len()];
    for det in a {
        let mut found = false;
        for (i, other) in b.iter().enumerate() {
            if used[i] || det.class_id != other.class_id {
                continue;
            }
            if (det.confidence - other.confidence).abs() > tol.max(0.05) {
                continue;
            }
            if (det.bbox.x - other.bbox.x).abs() <= tol
                && (det.bbox.y - other.bbox.y).abs() <= tol
                && (det.bbox.w - other.bbox.w).abs() <= tol
                && (det.bbox.h - other.bbox.h).abs() <= tol
            {
                used[i] = true;
                found = true;
                break;
            }
        }
        if !found {
            return false;
        }
    }
    true
}
