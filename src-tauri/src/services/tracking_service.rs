//! Tracking service: latest-frame-only detection, person filter, descriptor-selected model.
//!
//! Does not drive PTZ (US-006-2). Person boxes are published on a channel.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use super::detector::descriptor::{load_shipped_descriptor, resolve_model_path, ModelDescriptor};
use super::detector::ort_detector::OrtDetector;
use super::detector::sidecar_detector::SidecarDetector;
use super::detector::{Detection, Detector, DetectorError, Frame};
use super::tracking_geometry::BoundingBox;

#[derive(Debug, Clone)]
pub struct PersonBoxes {
    pub camera_id: String,
    pub boxes: Vec<BoundingBox>,
    pub detections: Vec<Detection>,
}

struct Pending {
    camera_id: String,
    jpeg: Vec<u8>,
}

struct Shared {
    pending: Mutex<Option<Pending>>,
    cv: Condvar,
    running: AtomicBool,
}

struct Inner {
    resources_dir: PathBuf,
    descriptor_id: String,
    worker: Option<JoinHandle<()>>,
}

pub struct TrackingService {
    inner: Mutex<Inner>,
    shared: Arc<Shared>,
    tx: Sender<PersonBoxes>,
    rx: Mutex<Receiver<PersonBoxes>>,
    last_error: Mutex<Option<String>>,
    enabled: AtomicBool,
}

impl TrackingService {
    pub fn new(resources_dir: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            inner: Mutex::new(Inner {
                resources_dir,
                descriptor_id: "default".into(),
                worker: None,
            }),
            shared: Arc::new(Shared {
                pending: Mutex::new(None),
                cv: Condvar::new(),
                running: AtomicBool::new(false),
            }),
            tx,
            rx: Mutex::new(rx),
            last_error: Mutex::new(None),
            enabled: AtomicBool::new(false),
        }
    }

    pub fn with_default_resources() -> Self {
        Self::new(super::detector::descriptor::shipped_tracking_dir())
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }

    pub fn descriptor_id(&self) -> String {
        self.inner
            .lock()
            .map(|g| g.descriptor_id.clone())
            .unwrap_or_else(|_| "default".into())
    }

    /// Load the runtime/model for `descriptor_id` (`default`, `fallback`, or `{id}.json`).
    pub fn enable(&self, descriptor_id: &str) -> Result<(), DetectorError> {
        self.disable();
        let resources_dir = {
            let mut inner = self
                .inner
                .lock()
                .map_err(|e| DetectorError::Inference(e.to_string()))?;
            inner.descriptor_id = descriptor_id.to_string();
            inner.resources_dir.clone()
        };
        let desc = match load_shipped_descriptor(&resources_dir, descriptor_id) {
            Ok(d) => d,
            Err(e) => {
                self.set_error(e.to_string());
                return Err(e);
            }
        };
        if desc.backend == "onnx" {
            if let Err(e) = resolve_model_path(&desc, &resources_dir) {
                self.set_error(e.to_string());
                return Err(e);
            }
        }
        let detector = match open_detector(desc, &resources_dir) {
            Ok(d) => d,
            Err(e) => {
                self.set_error(e.to_string());
                return Err(e);
            }
        };
        self.start_worker(detector, load_person_ids(&resources_dir, descriptor_id));
        self.enabled.store(true, Ordering::SeqCst);
        self.set_error(String::new());
        if let Ok(mut err) = self.last_error.lock() {
            *err = None;
        }
        Ok(())
    }

    /// Test helper: enable with an already-built detector (no model load).
    #[cfg(test)]
    pub fn enable_with_detector(
        &self,
        detector: Box<dyn Detector>,
        person_ids: Vec<u32>,
    ) -> Result<(), DetectorError> {
        self.disable();
        self.start_worker(detector, person_ids);
        self.enabled.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn disable(&self) {
        self.enabled.store(false, Ordering::SeqCst);
        self.shared.running.store(false, Ordering::SeqCst);
        self.shared.cv.notify_all();
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(handle) = inner.worker.take() {
                let _ = handle.join();
            }
        }
        if let Ok(mut slot) = self.shared.pending.lock() {
            *slot = None;
        }
        while self.try_recv().is_some() {}
    }

    pub fn set_resources_dir(&self, resources_dir: PathBuf) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.resources_dir = resources_dir;
        }
    }

    /// Keep only the newest JPEG. Safe to call from the video path: no decode or inference here.
    pub fn submit_jpeg(&self, camera_id: impl Into<String>, jpeg: Vec<u8>) {
        if !self.enabled.load(Ordering::SeqCst) || jpeg.is_empty() {
            return;
        }
        if let Ok(mut slot) = self.shared.pending.lock() {
            *slot = Some(Pending {
                camera_id: camera_id.into(),
                jpeg,
            });
        }
        self.shared.cv.notify_one();
    }

    /// Test helper: wrap an RGB frame as a pending JPEG job.
    #[cfg(test)]
    pub fn submit_frame(&self, camera_id: impl Into<String>, frame: Frame) {
        match encode_rgb_jpeg(&frame) {
            Ok(jpeg) => self.submit_jpeg(camera_id, jpeg),
            Err(e) => tracing::warn!("tracking frame encode failed: {e}"),
        }
    }

    pub fn try_recv(&self) -> Option<PersonBoxes> {
        self.rx.lock().ok().and_then(|rx| rx.try_recv().ok())
    }

    /// Synchronous path used by tests: run the detector once and filter persons.
    #[cfg(test)]
    pub fn detect_now(
        detector: &mut dyn Detector,
        frame: &Frame,
        person_ids: &[u32],
    ) -> Result<Vec<Detection>, DetectorError> {
        let dets = detector.detect(frame)?;
        Ok(filter_persons(dets, person_ids))
    }

    fn start_worker(&self, mut detector: Box<dyn Detector>, person_ids: Vec<u32>) {
        self.shared.running.store(true, Ordering::SeqCst);
        let shared = Arc::clone(&self.shared);
        let tx = self.tx.clone();
        let handle = thread::spawn(move || {
            while shared.running.load(Ordering::SeqCst) {
                let pending = {
                    let mut slot = match shared.pending.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    while slot.is_none() && shared.running.load(Ordering::SeqCst) {
                        slot = match shared.cv.wait(slot) {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                    }
                    slot.take()
                };
                let Some(pending) = pending else {
                    continue;
                };
                // Inference runs with no lock held.
                match Frame::from_jpeg(&pending.jpeg).and_then(|frame| detector.detect(&frame)) {
                    Ok(dets) => {
                        let detections = filter_persons(dets, &person_ids);
                        let boxes: Vec<_> = detections
                            .iter()
                            .map(|d| d.bbox.to_bounding_box())
                            .collect();
                        let msg = PersonBoxes {
                            camera_id: pending.camera_id,
                            boxes,
                            detections,
                        };
                        tracing::debug!(
                            camera_id = %msg.camera_id,
                            box_count = msg.boxes.len(),
                            detection_count = msg.detections.len(),
                            "tracking person boxes"
                        );
                        let _ = tx.send(msg);
                    }
                    Err(e) => {
                        tracing::warn!("tracking detect failed: {e}");
                    }
                }
            }
        });
        if let Ok(mut inner) = self.inner.lock() {
            inner.worker = Some(handle);
        }
    }

    fn set_error(&self, msg: String) {
        if let Ok(mut err) = self.last_error.lock() {
            *err = if msg.is_empty() { None } else { Some(msg) };
        }
    }
}

impl Drop for TrackingService {
    fn drop(&mut self) {
        self.disable();
    }
}

fn filter_persons(dets: Vec<Detection>, person_ids: &[u32]) -> Vec<Detection> {
    dets.into_iter()
        .filter(|d| person_ids.contains(&d.class_id))
        .collect()
}

fn load_person_ids(resources_dir: &Path, id: &str) -> Vec<u32> {
    load_shipped_descriptor(resources_dir, id)
        .map(|d| d.classes.person_ids)
        .unwrap_or_else(|_| vec![0])
}

fn open_detector(
    desc: ModelDescriptor,
    resources_dir: &Path,
) -> Result<Box<dyn Detector>, DetectorError> {
    if desc.backend == "sidecar" {
        return start_sidecar(desc, resources_dir);
    }
    match OrtDetector::load(desc.clone(), resources_dir) {
        Ok(det) => Ok(Box::new(det)),
        Err(DetectorError::RuntimeMissing(reason)) => {
            tracing::warn!("ONNX Runtime unavailable ({reason}); trying Python sidecar");
            start_sidecar(desc, resources_dir)
        }
        Err(e) => {
            tracing::warn!("OrtDetector load failed ({e}); trying Python sidecar");
            start_sidecar(desc, resources_dir).map_err(|sidecar_err| {
                DetectorError::Inference(format!("{e}; sidecar: {sidecar_err}"))
            })
        }
    }
}

fn start_sidecar(
    desc: ModelDescriptor,
    resources_dir: &Path,
) -> Result<Box<dyn Detector>, DetectorError> {
    let script = resources_dir.join("sidecar_detector.py");
    Ok(Box::new(SidecarDetector::start(
        desc,
        resources_dir,
        &script,
    )?))
}

#[cfg(test)]
fn encode_rgb_jpeg(frame: &Frame) -> Result<Vec<u8>, DetectorError> {
    use image::codecs::jpeg::JpegEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 80)
        .write_image(
            &frame.rgb,
            frame.width,
            frame.height,
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| DetectorError::InvalidFrame(e.to_string()))?;
    Ok(out)
}

/// Resolve the tracking resources directory from a Tauri resource root, then the crate tree.
pub fn resolve_tracking_dir(resource_dir: Option<&Path>) -> PathBuf {
    if let Some(dir) = resource_dir {
        for candidate in [
            dir.join("resources/tracking"),
            dir.join("tracking"),
            dir.to_path_buf(),
        ] {
            if candidate.join("default.json").is_file() {
                return candidate;
            }
        }
    }
    crate::services::detector::descriptor::shipped_tracking_dir()
}

/// Build a detector for tests without touching the runtime.
#[cfg(test)]
pub fn mock_tracking_detector(detections: Vec<Detection>) -> Box<dyn Detector> {
    Box::new(crate::services::detector::MockDetector::new(detections))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::detector::decoders::TensorOut;
    use crate::services::detector::descriptor::parse_descriptor;
    use crate::services::detector::ort_detector::decode_with_descriptor;
    use crate::services::detector::preprocess::{map_box_to_input, preprocess};
    use crate::services::detector::NormalizedBox;

    fn person(x: f32, y: f32, w: f32, h: f32) -> Detection {
        Detection {
            bbox: NormalizedBox { x, y, w, h },
            class_id: 0,
            confidence: 0.9,
        }
    }

    #[test]
    fn mock_detector_feeds_tracking() {
        let expected = vec![person(0.2, 0.3, 0.4, 0.5)];
        let mut detector = crate::services::detector::MockDetector::new(expected.clone());
        let frame = Frame::solid(8, 8, [0, 0, 0]);
        let got = TrackingService::detect_now(&mut detector, &frame, &[0]).unwrap();
        assert_eq!(got, expected);

        let svc = TrackingService::new(PathBuf::from("."));
        svc.enable_with_detector(mock_tracking_detector(expected.clone()), vec![0])
            .unwrap();
        svc.submit_frame("cam-1", frame);
        let mut received = None;
        for _ in 0..50 {
            if let Some(msg) = svc.try_recv() {
                received = Some(msg);
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        let msg = received.expect("tracking worker published boxes");
        assert_eq!(msg.camera_id, "cam-1");
        assert_eq!(msg.detections, expected);
        assert_eq!(msg.boxes, vec![expected[0].bbox.to_bounding_box()]);
        svc.disable();
        assert!(!svc.is_enabled());
    }

    #[test]
    fn swap_model_by_config() {
        let scene = NormalizedBox {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
        };
        let frame = Frame::solid(64, 64, [20, 40, 60]);

        let desc_a = parse_descriptor(
            r#"{
              "id": "a",
              "backend": "onnx",
              "model_path": "models/a.onnx",
              "input": { "width": 32, "height": 32, "resize": "stretch" },
              "decoder": { "kind": "yolo_e2e" },
              "classes": { "person_ids": [0], "keep_ids": [0], "num_classes": 80 },
              "thresholds": { "confidence": 0.5 },
              "execution_provider": ["cpu"]
            }"#,
        )
        .unwrap();
        let desc_b = parse_descriptor(
            r#"{
              "id": "b",
              "backend": "onnx",
              "model_path": "models/b.onnx",
              "input": { "width": 48, "height": 48, "resize": "letterbox", "pad_value": 114 },
              "decoder": { "kind": "detr_set", "box_format": "xyxy_px" },
              "classes": { "person_ids": [0], "keep_ids": [0], "num_classes": 80 },
              "thresholds": { "confidence": 0.5 },
              "execution_provider": ["cpu"]
            }"#,
        )
        .unwrap();

        let meta_a = preprocess(&frame, &desc_a).unwrap().meta;
        let (x1, y1, x2, y2) = map_box_to_input(scene, meta_a);
        let out_a = [TensorOut {
            name: "output".into(),
            shape: vec![1, 1, 6],
            data: vec![x1, y1, x2, y2, 0.9, 0.0],
        }];
        let dets_a = decode_with_descriptor(&desc_a, &frame, &out_a).unwrap();

        let meta_b = preprocess(&frame, &desc_b).unwrap().meta;
        let (x1, y1, x2, y2) = map_box_to_input(scene, meta_b);
        let out_b = [
            TensorOut {
                name: "boxes".into(),
                shape: vec![1, 1, 4],
                data: vec![x1, y1, x2, y2],
            },
            TensorOut {
                name: "scores".into(),
                shape: vec![1, 1],
                data: vec![0.9],
            },
            TensorOut {
                name: "labels".into(),
                shape: vec![1, 1],
                data: vec![0.0],
            },
        ];
        let dets_b = decode_with_descriptor(&desc_b, &frame, &out_b).unwrap();

        assert_eq!(dets_a.len(), 1);
        assert_eq!(dets_b.len(), 1);
        assert!((dets_a[0].bbox.x - scene.x).abs() < 1e-4);
        assert!((dets_b[0].bbox.x - scene.x).abs() < 1e-4);
        assert!((dets_a[0].bbox.x - dets_b[0].bbox.x).abs() < 1e-4);
        assert!((dets_a[0].bbox.y - dets_b[0].bbox.y).abs() < 1e-4);
        assert!((dets_a[0].bbox.w - dets_b[0].bbox.w).abs() < 1e-4);
        assert!((dets_a[0].bbox.h - dets_b[0].bbox.h).abs() < 1e-4);
    }

    #[test]
    fn missing_model_keeps_tracking_off() {
        let svc = TrackingService::with_default_resources();
        let err = svc.enable("default").unwrap_err();
        assert!(
            matches!(err, DetectorError::ModelMissing(_)) || err.to_string().contains("missing"),
            "{err}"
        );
        assert!(!svc.is_enabled());
        assert_eq!(svc.descriptor_id(), "default");
        let err = svc.last_error().unwrap_or_default();
        assert!(err.contains("missing") || err.contains("model"), "{err}");
    }

    #[test]
    fn frame_jpeg_roundtrip_and_checked_rgb() {
        let frame = Frame::from_rgb_checked(2, 1, vec![255, 0, 0, 0, 255, 0]).unwrap();
        assert_eq!(frame.width, 2);
        let jpeg = {
            use image::codecs::jpeg::JpegEncoder;
            use image::{ExtendedColorType, ImageEncoder};
            let mut out = Vec::new();
            JpegEncoder::new_with_quality(&mut out, 90)
                .write_image(&frame.rgb, 2, 1, ExtendedColorType::Rgb8)
                .unwrap();
            out
        };
        let decoded = Frame::from_jpeg(&jpeg).unwrap();
        assert_eq!(decoded.width, 2);
        assert_eq!(decoded.height, 1);
    }
}
