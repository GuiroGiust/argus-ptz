//! Tracking service: latest-frame-only detection, person filter, descriptor-selected model.
//!
//! Does not drive PTZ (US-006-2). Person boxes are kept latest-only per camera.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use super::detector::descriptor::{load_shipped_descriptor, resolve_model_path, ModelDescriptor};
use super::detector::ort_detector::OrtDetector;
use super::detector::sidecar_detector::{SidecarDetector, SidecarKill};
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
    generation: u64,
}

struct StoredBoxes {
    generation: u64,
    msg: PersonBoxes,
}

struct Shared {
    pending: Mutex<Option<Pending>>,
    cv: Condvar,
}

struct Inner {
    resources_dir: PathBuf,
    descriptor_id: String,
    provider: String,
    generation: u64,
    enabled: bool,
    worker_generation: u64,
    worker: Option<JoinHandle<()>>,
    worker_running: Option<Arc<AtomicBool>>,
    sidecar_kill: Option<SidecarKill>,
}

pub struct TrackingService {
    /// Guards generation, enabled, and the worker handle together.
    inner: Mutex<Inner>,
    /// Lock-free mirror of `Inner.enabled`. Updated only while holding `inner`.
    enabled_fast: AtomicBool,
    shared: Arc<Shared>,
    latest: Arc<Mutex<HashMap<String, StoredBoxes>>>,
    last_error: Mutex<Option<String>>,
    workers_alive: Arc<AtomicUsize>,
    #[cfg(test)]
    inner_locks: AtomicUsize,
}

impl TrackingService {
    pub fn new(resources_dir: PathBuf) -> Self {
        Self {
            enabled_fast: AtomicBool::new(false),
            inner: Mutex::new(Inner {
                resources_dir,
                descriptor_id: "default".into(),
                provider: String::new(),
                generation: 0,
                enabled: false,
                worker_generation: 0,
                worker: None,
                worker_running: None,
                sidecar_kill: None,
            }),
            shared: Arc::new(Shared {
                pending: Mutex::new(None),
                cv: Condvar::new(),
            }),
            latest: Arc::new(Mutex::new(HashMap::new())),
            last_error: Mutex::new(None),
            workers_alive: Arc::new(AtomicUsize::new(0)),
            #[cfg(test)]
            inner_locks: AtomicUsize::new(0),
        }
    }

    pub fn with_default_resources() -> Self {
        Self::new(super::detector::descriptor::shipped_tracking_dir())
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled_fast.load(Ordering::Acquire)
    }

    fn lock_inner(&self) -> std::sync::LockResult<std::sync::MutexGuard<'_, Inner>> {
        #[cfg(test)]
        self.inner_locks.fetch_add(1, Ordering::SeqCst);
        self.inner.lock()
    }

    fn set_enabled_locked(&self, inner: &mut Inner, enabled: bool) {
        inner.enabled = enabled;
        self.enabled_fast.store(enabled, Ordering::Release);
    }

    #[cfg(test)]
    pub fn inner_lock_count(&self) -> usize {
        self.inner_locks.load(Ordering::SeqCst)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }

    pub fn descriptor_id(&self) -> String {
        self.lock_inner()
            .map(|g| g.descriptor_id.clone())
            .unwrap_or_else(|_| "default".into())
    }

    #[cfg(test)]
    pub fn provider(&self) -> String {
        self.lock_inner()
            .map(|g| g.provider.clone())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn workers_alive(&self) -> usize {
        self.workers_alive.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn worker_present(&self) -> bool {
        self.lock_inner()
            .map(|g| g.worker.is_some())
            .unwrap_or(false)
    }

    /// Load the runtime/model for `descriptor_id` (`default`, `fallback`, or `{id}.json`).
    /// Returns the chosen provider/backend name.
    pub fn enable(&self, descriptor_id: &str) -> Result<String, DetectorError> {
        let gen = self.claim_generation()?;
        let resources_dir = {
            let mut inner = self
                .lock_inner()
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
        // Load with no lifecycle lock held so disable can cancel this generation.
        let (detector, kill) = match open_detector(desc, &resources_dir) {
            Ok(pair) => pair,
            Err(e) => {
                self.set_error(e.to_string());
                return Err(e);
            }
        };
        self.finish_enable(
            gen,
            detector,
            kill,
            load_person_ids(&resources_dir, descriptor_id),
        )
    }

    /// Test helper: enable with an already-built detector (no model load).
    #[cfg(test)]
    pub fn enable_with_detector(
        &self,
        detector: Box<dyn Detector>,
        person_ids: Vec<u32>,
    ) -> Result<String, DetectorError> {
        let gen = self.claim_generation()?;
        self.finish_enable(gen, detector, None, person_ids)
    }

    /// Test helper: run `loader` unlocked, then install only if this generation is still current.
    #[cfg(test)]
    pub fn enable_with_loader<F>(&self, loader: F) -> Result<String, DetectorError>
    where
        F: FnOnce() -> Box<dyn Detector>,
    {
        let gen = self.claim_generation()?;
        let detector = loader();
        self.finish_enable(gen, detector, None, vec![0])
    }

    pub fn disable(&self) {
        let (handle, kill, disabled_gen) = match self.lock_inner() {
            Ok(mut inner) => {
                let disabled_gen = inner.worker_generation;
                inner.generation = inner.generation.wrapping_add(1);
                self.set_enabled_locked(&mut inner, false);
                inner.worker_generation = 0;
                inner.provider.clear();
                if let Some(flag) = inner.worker_running.take() {
                    self.stop_worker_signal(&flag);
                }
                (inner.worker.take(), inner.sidecar_kill.take(), disabled_gen)
            }
            Err(_) => (None, None, 0),
        };
        // Join outside the lifecycle lock so window close cannot deadlock on the worker.
        if let Some(kill) = kill {
            kill.kill();
        }
        if let Some(handle) = handle {
            let _ = handle.join();
        }
        // A newer enable may have published while this join was in flight.
        self.clear_generation_state(disabled_gen);
    }

    pub fn set_resources_dir(&self, resources_dir: PathBuf) {
        if let Ok(mut inner) = self.lock_inner() {
            inner.resources_dir = resources_dir;
        }
    }

    /// Keep only the newest JPEG. Safe to call from the video path: no decode or inference here.
    pub fn submit_jpeg(&self, camera_id: impl Into<String>, jpeg: Vec<u8>) {
        // Tracking-off path: no lifecycle lock and the caller does not need to clone.
        if !self.enabled_fast.load(Ordering::Acquire) || jpeg.is_empty() {
            return;
        }
        let generation = match self.lock_inner() {
            Ok(inner) if inner.enabled => inner.worker_generation,
            _ => return,
        };
        if generation == 0 {
            return;
        }
        if let Ok(mut slot) = self.shared.pending.lock() {
            *slot = Some(Pending {
                camera_id: camera_id.into(),
                jpeg,
                generation,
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

    /// Take the latest person boxes for one camera, if any.
    #[cfg(test)]
    pub fn try_recv(&self) -> Option<PersonBoxes> {
        let mut map = self.latest.lock().ok()?;
        let key = map.keys().next()?.clone();
        map.remove(&key).map(|stored| stored.msg)
    }

    #[cfg(test)]
    pub fn latest_for(&self, camera_id: &str) -> Option<PersonBoxes> {
        self.latest
            .lock()
            .ok()?
            .get(camera_id)
            .map(|stored| stored.msg.clone())
    }

    fn clear_generation_state(&self, generation: u64) {
        if generation == 0 {
            return;
        }
        if let Ok(mut slot) = self.shared.pending.lock() {
            if slot
                .as_ref()
                .is_some_and(|pending| pending.generation == generation)
            {
                *slot = None;
            }
        }
        if let Ok(mut map) = self.latest.lock() {
            map.retain(|_, stored| {
                if stored.generation == generation {
                    tracing::debug!(
                        camera_id = %stored.msg.camera_id,
                        box_count = stored.msg.boxes.len(),
                        "dropping tracking results for disabled generation"
                    );
                    false
                } else {
                    true
                }
            });
        }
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

    /// Clear this worker's flag while holding the pending lock so it cannot miss the wakeup.
    fn stop_worker_signal(&self, flag: &AtomicBool) {
        if let Ok(mut slot) = self.shared.pending.lock() {
            flag.store(false, Ordering::SeqCst);
            *slot = None;
            self.shared.cv.notify_all();
        } else {
            flag.store(false, Ordering::SeqCst);
            self.shared.cv.notify_all();
        }
    }

    fn claim_generation(&self) -> Result<u64, DetectorError> {
        let mut inner = self
            .lock_inner()
            .map_err(|e| DetectorError::Inference(e.to_string()))?;
        inner.generation = inner.generation.wrapping_add(1);
        Ok(inner.generation)
    }

    fn finish_enable(
        &self,
        gen: u64,
        detector: Box<dyn Detector>,
        kill: Option<SidecarKill>,
        person_ids: Vec<u32>,
    ) -> Result<String, DetectorError> {
        let stale = {
            let inner = self
                .lock_inner()
                .map_err(|e| DetectorError::Inference(e.to_string()))?;
            inner.generation != gen
        };
        if stale {
            return self.cancel_enable(detector, kill);
        }

        // Stop the previous worker under the lock, then join outside it.
        let (old_handle, old_kill) = {
            let mut inner = self
                .lock_inner()
                .map_err(|e| DetectorError::Inference(e.to_string()))?;
            if inner.generation != gen {
                drop(inner);
                return self.cancel_enable(detector, kill);
            }
            self.set_enabled_locked(&mut inner, false);
            inner.worker_generation = 0;
            if let Some(flag) = inner.worker_running.take() {
                self.stop_worker_signal(&flag);
            }
            (inner.worker.take(), inner.sidecar_kill.take())
        };
        if let Some(old_kill) = old_kill {
            old_kill.kill();
        }
        if let Some(old_handle) = old_handle {
            let _ = old_handle.join();
        }

        let mut inner = self
            .lock_inner()
            .map_err(|e| DetectorError::Inference(e.to_string()))?;
        if inner.generation != gen {
            drop(inner);
            return self.cancel_enable(detector, kill);
        }
        let provider = detector.provider_name().to_string();
        let (handle, flag) = self.spawn_worker(detector, person_ids, gen);
        inner.worker = Some(handle);
        inner.worker_running = Some(flag);
        inner.worker_generation = gen;
        inner.sidecar_kill = kill;
        inner.provider = provider.clone();
        self.set_enabled_locked(&mut inner, true);
        drop(inner);
        if let Ok(mut err) = self.last_error.lock() {
            *err = None;
        }
        tracing::info!(provider = %provider, "tracking enabled");
        Ok(provider)
    }

    fn cancel_enable(
        &self,
        detector: Box<dyn Detector>,
        kill: Option<SidecarKill>,
    ) -> Result<String, DetectorError> {
        drop(detector);
        if let Some(kill) = kill {
            kill.kill();
        }
        let err = DetectorError::Inference("tracking enable cancelled".into());
        self.set_error(err.to_string());
        Err(err)
    }

    fn spawn_worker(
        &self,
        mut detector: Box<dyn Detector>,
        person_ids: Vec<u32>,
        generation: u64,
    ) -> (JoinHandle<()>, Arc<AtomicBool>) {
        let flag = Arc::new(AtomicBool::new(true));
        if let Ok(mut slot) = self.shared.pending.lock() {
            *slot = None;
        }
        let shared = Arc::clone(&self.shared);
        let latest = Arc::clone(&self.latest);
        let alive = Arc::clone(&self.workers_alive);
        let running = Arc::clone(&flag);
        alive.fetch_add(1, Ordering::SeqCst);
        let handle = thread::spawn(move || {
            while running.load(Ordering::SeqCst) {
                let pending = {
                    let mut slot = match shared.pending.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    while slot.is_none() && running.load(Ordering::SeqCst) {
                        slot = match shared.cv.wait(slot) {
                            Ok(g) => g,
                            Err(_) => {
                                alive.fetch_sub(1, Ordering::SeqCst);
                                return;
                            }
                        };
                    }
                    slot.take()
                };
                let Some(pending) = pending else {
                    continue;
                };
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
                        if let Ok(mut map) = latest.lock() {
                            map.insert(msg.camera_id.clone(), StoredBoxes { generation, msg });
                        }
                    }
                    Err(e) => {
                        tracing::warn!("tracking detect failed: {e}");
                    }
                }
            }
            alive.fetch_sub(1, Ordering::SeqCst);
        });
        (handle, flag)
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
) -> Result<(Box<dyn Detector>, Option<SidecarKill>), DetectorError> {
    if desc.backend == "sidecar" {
        return start_sidecar(desc, resources_dir);
    }
    match OrtDetector::load(desc.clone(), resources_dir) {
        Ok(det) => Ok((Box::new(det), None)),
        Err(e) => {
            log_sidecar_fallback_once(&e.to_string());
            start_sidecar(desc, resources_dir).map_err(|sidecar_err| {
                DetectorError::Inference(format!("{e}; sidecar: {sidecar_err}"))
            })
        }
    }
}

fn log_sidecar_fallback_once(reason: &str) {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if !LOGGED.swap(true, Ordering::SeqCst) {
        tracing::warn!("OrtDetector load failed ({reason}); trying Python sidecar");
    }
}

fn start_sidecar(
    desc: ModelDescriptor,
    resources_dir: &Path,
) -> Result<(Box<dyn Detector>, Option<SidecarKill>), DetectorError> {
    let script = resources_dir.join("sidecar_detector.py");
    let detector = SidecarDetector::start(desc, resources_dir, &script)?;
    let kill = detector.kill_handle();
    Ok((Box::new(detector), Some(kill)))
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
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    fn wait_latest(svc: &TrackingService, camera_id: &str) {
        for _ in 0..80 {
            if svc.latest_for(camera_id).is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("no latest boxes for {camera_id}");
    }

    fn person(x: f32, y: f32, w: f32, h: f32) -> Detection {
        Detection {
            bbox: NormalizedBox { x, y, w, h },
            class_id: 0,
            confidence: 0.9,
        }
    }

    struct DropFlag {
        dropped: Arc<AtomicBool>,
    }

    impl Detector for DropFlag {
        fn detect(&mut self, _frame: &Frame) -> Result<Vec<Detection>, DetectorError> {
            Ok(Vec::new())
        }
        fn provider_name(&self) -> &str {
            "test"
        }
    }

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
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
        let provider = svc
            .enable_with_detector(mock_tracking_detector(expected.clone()), vec![0])
            .unwrap();
        assert_eq!(provider, "mock");
        assert_eq!(svc.provider(), "mock");
        svc.submit_frame("cam-1", frame);
        let mut received = None;
        for _ in 0..50 {
            if let Some(msg) = svc.try_recv() {
                received = Some(msg);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let msg = received.expect("tracking worker published boxes");
        assert_eq!(msg.camera_id, "cam-1");
        assert_eq!(msg.detections, expected);
        assert_eq!(msg.boxes, vec![expected[0].bbox.to_bounding_box()]);
        svc.disable();
        assert!(!svc.is_enabled());
    }

    #[test]
    fn person_boxes_are_latest_only_per_camera() {
        let svc = TrackingService::new(PathBuf::from("."));
        svc.enable_with_detector(
            mock_tracking_detector(vec![person(0.1, 0.1, 0.2, 0.2)]),
            vec![0],
        )
        .unwrap();
        let frame = Frame::solid(8, 8, [1, 2, 3]);
        svc.submit_frame("cam-a", frame.clone());
        wait_latest(&svc, "cam-a");
        svc.submit_frame("cam-b", frame.clone());
        wait_latest(&svc, "cam-b");
        for _ in 0..6 {
            svc.submit_frame("cam-a", frame.clone());
        }
        wait_latest(&svc, "cam-a");
        assert!(svc.latest_for("cam-a").is_some());
        assert!(svc.latest_for("cam-b").is_some());
        let first = svc.try_recv().unwrap();
        let second = svc.try_recv().unwrap();
        assert_ne!(first.camera_id, second.camera_id);
        assert!(svc.try_recv().is_none());
        svc.disable();
    }

    #[test]
    fn disable_during_load_leaves_model_unloaded() {
        let svc = Arc::new(TrackingService::new(PathBuf::from(".")));
        let dropped = Arc::new(AtomicBool::new(false));
        let dropped_loader = Arc::clone(&dropped);
        let svc_loader = Arc::clone(&svc);
        let handle = thread::spawn(move || {
            svc_loader.enable_with_loader(|| {
                thread::sleep(Duration::from_millis(200));
                Box::new(DropFlag {
                    dropped: dropped_loader,
                })
            })
        });
        thread::sleep(Duration::from_millis(40));
        svc.disable();
        let result = handle.join().unwrap();
        assert!(result.is_err(), "cancelled enable must not succeed");
        assert!(!svc.is_enabled());
        assert!(
            dropped.load(Ordering::SeqCst),
            "cancelled load must drop the detector"
        );
        assert_eq!(svc.workers_alive(), 0);
    }

    #[test]
    fn concurrent_enables_start_one_worker() {
        let svc = Arc::new(TrackingService::new(PathBuf::from(".")));
        let mut joins = Vec::new();
        for _ in 0..2 {
            let svc = Arc::clone(&svc);
            joins.push(thread::spawn(move || {
                svc.enable_with_loader(|| {
                    thread::sleep(Duration::from_millis(80));
                    Box::new(crate::services::detector::MockDetector::new(Vec::new()))
                })
            }));
        }
        let results: Vec<_> = joins.into_iter().map(|j| j.join().unwrap()).collect();
        assert!(results.iter().any(|r| r.is_ok()));
        assert_eq!(svc.workers_alive(), 1);
        assert!(svc.is_enabled());
        svc.disable();
        assert_eq!(svc.workers_alive(), 0);
    }

    fn run_with_timeout(label: &str, body: impl FnOnce() + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            body();
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|_| panic!("{label} hung"));
    }

    fn assert_enabled_matches_worker(svc: &TrackingService) {
        let enabled = svc.is_enabled();
        assert_eq!(
            enabled,
            svc.worker_present(),
            "enabled must match worker presence"
        );
        if enabled {
            assert_eq!(svc.workers_alive(), 1);
        } else {
            assert_eq!(svc.workers_alive(), 0);
        }
    }

    #[test]
    fn concurrent_enables_stress_keeps_one_worker() {
        run_with_timeout("concurrent enables x200", || {
            let svc = Arc::new(TrackingService::new(PathBuf::from(".")));
            for _ in 0..200 {
                let mut joins = Vec::new();
                for _ in 0..2 {
                    let svc = Arc::clone(&svc);
                    joins.push(thread::spawn(move || {
                        let _ = svc.enable_with_loader(|| {
                            Box::new(crate::services::detector::MockDetector::new(Vec::new()))
                        });
                    }));
                }
                for join in joins {
                    join.join().unwrap();
                }
                assert!(svc.is_enabled());
                assert_enabled_matches_worker(&svc);
            }
            svc.disable();
            assert_enabled_matches_worker(&svc);
        });
    }

    #[test]
    fn enable_disable_race_stress_keeps_invariant() {
        run_with_timeout("enable racing disable x200", || {
            let svc = Arc::new(TrackingService::new(PathBuf::from(".")));
            for _ in 0..200 {
                let enable_svc = Arc::clone(&svc);
                let disable_svc = Arc::clone(&svc);
                let enable = thread::spawn(move || {
                    let _ = enable_svc.enable_with_loader(|| {
                        Box::new(crate::services::detector::MockDetector::new(Vec::new()))
                    });
                });
                let disable = thread::spawn(move || disable_svc.disable());
                enable.join().unwrap();
                disable.join().unwrap();
                assert_enabled_matches_worker(&svc);
            }
            svc.disable();
            assert_enabled_matches_worker(&svc);
        });
    }

    #[test]
    fn tracking_off_path_does_not_lock_inner() {
        let svc = TrackingService::new(PathBuf::from("."));
        let before = svc.inner_lock_count();
        assert!(!svc.is_enabled());
        svc.submit_jpeg("cam-1", vec![1, 2, 3, 4]);
        assert_eq!(
            svc.inner_lock_count(),
            before,
            "tracking-off submit must not lock inner"
        );
    }

    struct GateDetect {
        entered: Arc<AtomicBool>,
        release: Arc<AtomicBool>,
    }

    impl Detector for GateDetect {
        fn detect(&mut self, _frame: &Frame) -> Result<Vec<Detection>, DetectorError> {
            self.entered.store(true, Ordering::SeqCst);
            while !self.release.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
            Ok(Vec::new())
        }
        fn provider_name(&self) -> &str {
            "gate"
        }
    }

    #[test]
    fn delayed_disable_keeps_newer_enable_results() {
        let svc = Arc::new(TrackingService::new(PathBuf::from(".")));
        let entered = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        svc.enable_with_detector(
            Box::new(GateDetect {
                entered: Arc::clone(&entered),
                release: Arc::clone(&release),
            }),
            vec![0],
        )
        .unwrap();
        svc.submit_frame("cam-old", Frame::solid(8, 8, [1, 2, 3]));
        for _ in 0..80 {
            if entered.load(Ordering::SeqCst) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            entered.load(Ordering::SeqCst),
            "worker should be inside detect"
        );

        let disable_svc = Arc::clone(&svc);
        let disable = thread::spawn(move || disable_svc.disable());
        for _ in 0..80 {
            if !svc.is_enabled() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(
            !svc.is_enabled(),
            "disable should clear enabled before join finishes"
        );

        let expected = vec![person(0.2, 0.3, 0.4, 0.5)];
        svc.enable_with_detector(mock_tracking_detector(expected.clone()), vec![0])
            .unwrap();
        svc.submit_frame("cam-new", Frame::solid(8, 8, [4, 5, 6]));
        wait_latest(&svc, "cam-new");

        release.store(true, Ordering::SeqCst);
        disable.join().unwrap();

        assert!(svc.is_enabled());
        let kept = svc
            .latest_for("cam-new")
            .expect("delayed disable must keep the newer enable's results");
        assert_eq!(kept.detections, expected);
        svc.disable();
    }

    #[test]
    fn disable_frees_model() {
        let dropped = Arc::new(AtomicBool::new(false));
        let svc = TrackingService::new(PathBuf::from("."));
        svc.enable_with_detector(
            Box::new(DropFlag {
                dropped: Arc::clone(&dropped),
            }),
            vec![0],
        )
        .unwrap();
        assert!(!dropped.load(Ordering::SeqCst));
        svc.disable();
        assert!(dropped.load(Ordering::SeqCst));
        assert!(!svc.is_enabled());
        assert_eq!(svc.workers_alive(), 0);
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
