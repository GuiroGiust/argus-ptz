use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use nokhwa::utils::{
    CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution,
};
use nokhwa::Camera;
use tauri::Emitter;

use crate::events;
use crate::models::{AppError, UvcSettings, VideoSourceConfig};

use super::frame::{FramePacket, PixelFormat, RingBuffer1};
use super::scale::{decode_scale_jpeg, jpeg_quality};
use super::traits::{CaptureMode, VideoSource};

/// Device capture modes MediaFoundation / UVC typically support.
/// Cell CSS sizes (e.g. 448×252) must NOT be sent to the driver — use software scale instead.
const CAPTURE_MODES: &[(u32, u32)] = &[
    (320, 240),
    (640, 360),
    (640, 480),
    (1280, 720),
    (1920, 1080),
];

/// Snap a desired display size to the smallest standard capture mode that covers it
/// (or the largest mode if none is large enough).
fn snap_capture_mode(w: u32, h: u32) -> (u32, u32) {
    let need = (w as u64).saturating_mul(h as u64);
    let mut best = CAPTURE_MODES[0];
    for &(mw, mh) in CAPTURE_MODES {
        let area = (mw as u64).saturating_mul(mh as u64);
        if area >= need {
            return (mw, mh);
        }
        best = (mw, mh);
    }
    best
}

/// Sort key after the preferred/snapped size.
/// Prefer 720p/1080p before 640×* — some PTZ webcams (e.g. OBSBOT Tiny) reject low Closest modes via MF.
fn resilient_fallback_priority(w: u32, h: u32) -> u32 {
    match (w, h) {
        (1280, 720) => 1,
        (1920, 1080) => 2,
        (640, 480) => 3,
        (640, 360) => 4,
        (320, 240) => 5,
        _ => 10 + w / 100,
    }
}

/// Ordered list of (width, height) to try for resilient open (snapped preferred first).
fn open_candidates(prefer_w: u32, prefer_h: u32) -> Vec<(u32, u32)> {
    let snapped = snap_capture_mode(prefer_w, prefer_h);
    let mut candidates: Vec<(u32, u32)> = Vec::with_capacity(CAPTURE_MODES.len() + 1);
    candidates.push(snapped);
    for &m in CAPTURE_MODES {
        if m != snapped {
            candidates.push(m);
        }
    }
    candidates.sort_by_key(|&(w, h)| {
        if (w, h) == snapped {
            0u32
        } else {
            resilient_fallback_priority(w, h)
        }
    });
    candidates
}

/// Last mode that opened per (device, snapped request), in memory only. Lets the
/// next open skip candidates the device already rejected (e.g. OBSBOT 640×360).
type OpenModeMap = HashMap<(String, (u32, u32)), (u32, u32)>;
static OPEN_MODE_CACHE: OnceLock<Mutex<OpenModeMap>> = OnceLock::new();

/// Stable cache key: normalized device name, else the index.
fn open_mode_key(device_name: &str, device_index: u32) -> String {
    let n = super::uvc_resolve::normalize_device_label(device_name).to_lowercase();
    if n.is_empty() {
        format!("#{device_index}")
    } else {
        n
    }
}

fn cached_open_mode(key: &str, prefer_w: u32, prefer_h: u32) -> Option<(u32, u32)> {
    let snapped = snap_capture_mode(prefer_w, prefer_h);
    OPEN_MODE_CACHE
        .get_or_init(Default::default)
        .lock()
        .ok()?
        .get(&(key.to_string(), snapped))
        .copied()
}

fn remember_open_mode(key: &str, prefer_w: u32, prefer_h: u32, mode: (u32, u32)) {
    let snapped = snap_capture_mode(prefer_w, prefer_h);
    if let Ok(mut m) = OPEN_MODE_CACHE.get_or_init(Default::default).lock() {
        m.insert((key.to_string(), snapped), mode);
    }
}

/// `open_candidates` with a previously working mode moved to the front.
fn open_candidates_cached(
    prefer_w: u32,
    prefer_h: u32,
    cached: Option<(u32, u32)>,
) -> Vec<(u32, u32)> {
    let mut c = open_candidates(prefer_w, prefer_h);
    if let Some(m) = cached {
        c.retain(|&x| x != m);
        c.insert(0, m);
    }
    c
}

/// Two 1080p30 streams fit on the GD-NITRO5 hardware decoder. 1080p60 plus
/// another camera does not (`MF_E_HW_MFT_FAILED_START_STREAMING`, 0xC00D3704).
const MULTI_CAM_FPS: u32 = 30;
const PEER_DOWNSHIFT_WAIT: Duration = Duration::from_millis(800);

static UVC_ACTIVE: AtomicU32 = AtomicU32::new(0);
static UVC_FPS_CAP: AtomicU32 = AtomicU32::new(0);
static UVC_STREAMS_ABOVE_30: AtomicU32 = AtomicU32::new(0);

struct UvcSlot {
    fps: u32,
}

impl Drop for UvcSlot {
    fn drop(&mut self) {
        if self.fps > MULTI_CAM_FPS {
            let _ = UVC_STREAMS_ABOVE_30.fetch_sub(1, Ordering::SeqCst);
        }
        let prev = UVC_ACTIVE.fetch_sub(1, Ordering::SeqCst);
        if prev == 1 {
            UVC_FPS_CAP.store(0, Ordering::SeqCst);
            UVC_STREAMS_ABOVE_30.store(0, Ordering::SeqCst);
        }
    }
}

fn acquire_uvc_slot() -> UvcSlot {
    UVC_ACTIVE.fetch_add(1, Ordering::SeqCst);
    UvcSlot { fps: 0 }
}

fn set_slot_fps(slot: &mut UvcSlot, fps: u32) {
    let was_hot = slot.fps > MULTI_CAM_FPS;
    let now_hot = fps > MULTI_CAM_FPS;
    if was_hot && !now_hot {
        let _ = UVC_STREAMS_ABOVE_30.fetch_sub(1, Ordering::SeqCst);
    } else if !was_hot && now_hot {
        UVC_STREAMS_ABOVE_30.fetch_add(1, Ordering::SeqCst);
    }
    slot.fps = fps;
}

fn capped_fps(requested: u32) -> u32 {
    match UVC_FPS_CAP.load(Ordering::SeqCst) {
        0 => requested,
        cap => requested.min(cap),
    }
}

/// How to open this capture given who else is already streaming.
///
/// A lone camera keeps its requested rate (including 60). A second camera
/// publishes a 30 fps cap when anyone is above that, and waits only while a
/// peer is still on the high rate so that peer can release the hardware MFT.
pub(crate) struct OpenPlan {
    pub fps: u32,
    pub publish_cap: bool,
    pub wait_for_peers: bool,
}

pub(crate) fn negotiate_open_fps(
    requested: u32,
    active_including_self: u32,
    streams_above_30: u32,
    current_cap: u32,
) -> OpenPlan {
    if active_including_self <= 1 {
        let fps = if current_cap == 0 {
            requested
        } else {
            requested.min(current_cap)
        };
        return OpenPlan {
            fps,
            publish_cap: false,
            wait_for_peers: false,
        };
    }
    let peer_hot = streams_above_30 > 0;
    let want_hot = requested > MULTI_CAM_FPS;
    if peer_hot || want_hot || current_cap == MULTI_CAM_FPS {
        OpenPlan {
            fps: requested.min(MULTI_CAM_FPS),
            publish_cap: peer_hot || want_hot,
            wait_for_peers: peer_hot,
        }
    } else {
        OpenPlan {
            fps: requested,
            publish_cap: false,
            wait_for_peers: false,
        }
    }
}

/// nokhwa wraps `MF_E_HW_MFT_FAILED_START_STREAMING` (0xC00D3704) as a
/// property or frame error. On the GD-NITRO5 this is a decoder budget miss
/// (1080p60 plus a second camera), not a hard ban on two cameras.
pub(crate) fn is_hardware_mft_exhausted(err: &str) -> bool {
    let l = err.to_ascii_lowercase();
    l.contains("0xc00d3704")
        || l.contains("lack of hardware resources")
        || l.contains("hardware mft failed")
}

/// Shown once in the feed / Test Video status after the 30 fps retry fails.
pub(crate) fn hardware_mft_user_message() -> &'static str {
    "Hardware video ran out of resources (0xC00D3704). A 1080p60 stream can block a second camera; 1080p30 can share. Argus asked other cameras to drop to 30 fps and retried. Set the other camera to 30 fps, or close apps using a webcam, then try again."
}

/// Fatal-capture callback, run on the capture `std::thread`. start_video installs one that
/// checks session ownership and updates backend status; without one (preview) the old
/// direct FE emit is kept.
pub type CaptureFailureSink = Arc<dyn Fn(&str) + Send + Sync>;

fn emit_capture_failure(
    app_handle: &Option<tauri::AppHandle>,
    on_failure: &Option<CaptureFailureSink>,
    running: &AtomicBool,
    camera_id: &str,
    message: &str,
) {
    // A deliberately stopped source (stop()/drop cleared `running`) reports nothing.
    if !running.load(Ordering::SeqCst) {
        return;
    }
    if let Some(sink) = on_failure {
        sink(message);
        return;
    }
    let Some(ah) = app_handle else {
        return;
    };
    let _ = ah.emit(
        events::VIDEO_ERROR,
        events::VideoErrorPayload {
            camera_id: camera_id.to_string(),
            message: message.to_string(),
        },
    );
    let _ = ah.emit(
        events::CAMERA_STATUS_CHANGED,
        events::CameraStatusPayload {
            id: camera_id.to_string(),
            status: "Error".to_string(),
        },
    );
}

#[derive(Debug, Default, Clone, Copy)]
struct OpenTiming {
    source_ms: u64,
    type_ms: u64,
    attempts: u32,
}

/// Walk open candidates until one succeeds. Stops before the next candidate when
/// start is cancelled. Returns attempts and the last error on failure.
fn walk_open_candidates<T>(
    candidates: impl IntoIterator<Item = (u32, u32)>,
    running: &AtomicBool,
    mut try_one: impl FnMut(u32, u32) -> Result<T, String>,
) -> Result<(T, u32, u32, u32), (u32, String)> {
    let mut attempts = 0u32;
    let mut last_err = String::new();
    for (w, h) in candidates {
        if start_cancelled(running) {
            if last_err.is_empty() {
                last_err = "start cancelled".into();
            }
            return Err((attempts, last_err));
        }
        attempts += 1;
        match try_one(w, h) {
            Ok(v) => return Ok((v, w, h, attempts)),
            Err(e) => {
                last_err = e;
                if is_hardware_mft_exhausted(&last_err) {
                    break;
                }
            }
        }
    }
    Err((attempts, last_err))
}

/// Try to open the device at Closest to each candidate size until one works.
fn open_camera_resilient_timed(
    mode_key: &str,
    device_index: u32,
    prefer_w: u32,
    prefer_h: u32,
    fps: u32,
    running: &AtomicBool,
) -> Result<(Camera, u32, u32, OpenTiming), AppError> {
    let candidates =
        open_candidates_cached(prefer_w, prefer_h, cached_open_mode(mode_key, prefer_w, prefer_h));
    let mut timing = OpenTiming::default();

    match walk_open_candidates(candidates, running, |w, h| {
        timing.attempts += 1;
        let camera_format = CameraFormat::new(Resolution::new(w, h), FrameFormat::MJPEG, fps);
        let requested = RequestedFormat::with_formats(
            RequestedFormatType::Closest(camera_format),
            &[FrameFormat::MJPEG],
        );
        let t_source = Instant::now();
        match Camera::new(CameraIndex::Index(device_index), requested) {
            Ok(mut cam) => {
                timing.source_ms += t_source.elapsed().as_millis() as u64;
                let t_type = Instant::now();
                match cam.open_stream() {
                    Ok(()) => {
                        timing.type_ms += t_type.elapsed().as_millis() as u64;
                        // Read back actual negotiated size if available after first frame later;
                        // for now store requested snap as baseline.
                        tracing::info!("UVC open ok device={device_index} requested={w}x{h}@{fps}");
                        remember_open_mode(mode_key, prefer_w, prefer_h, (w, h));
                        Ok(cam)
                    }
                    Err(e) => {
                        timing.type_ms += t_type.elapsed().as_millis() as u64;
                        let last_err = format!("open_stream {w}x{h}: {e}");
                        tracing::debug!("UVC open_stream failed {w}x{h}: {e}");
                        Err(last_err)
                    }
                }
            }
            Err(e) => {
                timing.source_ms += t_source.elapsed().as_millis() as u64;
                let last_err = format!("Camera::new {w}x{h}: {e}");
                tracing::debug!("UVC Camera::new failed {w}x{h}: {e}");
                Err(last_err)
            }
        }
    }) {
        Ok((cam, w, h, _)) => Ok((cam, w, h, timing)),
        Err((_, last_err)) => Err(AppError::VideoError(format!(
            "Failed to open camera index {device_index}: {last_err}"
        ))),
    }
}

fn open_camera_resilient(
    mode_key: &str,
    device_index: u32,
    prefer_w: u32,
    prefer_h: u32,
    fps: u32,
    running: &AtomicBool,
) -> Result<(Camera, u32, u32), AppError> {
    open_camera_resilient_timed(mode_key, device_index, prefer_w, prefer_h, fps, running)
        .map(|(c, w, h, _)| (c, w, h))
}

/// Per-device capture-thread session: `claimed` while a capture thread for the
/// device is alive (including while it is still exiting), plus finished-later
/// `JoinHandle`s whose source was dropped before the thread exited.
#[derive(Default)]
struct DeviceSession {
    claimed: bool,
    handles: Vec<JoinHandle<()>>,
}

static DEVICE_SESSIONS: OnceLock<Mutex<HashMap<String, DeviceSession>>> = OnceLock::new();

fn device_sessions() -> std::sync::MutexGuard<'static, HashMap<String, DeviceSession>> {
    DEVICE_SESSIONS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Join every finished handle in `handles`; unfinished ones stay tracked.
fn reap_finished(handles: &mut Vec<JoinHandle<()>>) {
    let mut i = 0;
    while i < handles.len() {
        if handles[i].is_finished() {
            let _ = handles.swap_remove(i).join();
        } else {
            i += 1;
        }
    }
}

/// Keep `handle` tracked in `pending` unless it already finished (then join it).
/// Never drops an unfinished handle, which would detach the thread.
fn keep_or_join(handle: JoinHandle<()>, pending: &mut Vec<JoinHandle<()>>) {
    if handle.is_finished() {
        let _ = handle.join();
    } else {
        pending.push(handle);
    }
}

/// Held by a capture thread for its whole lifetime; dropping it (normal exit,
/// early return, error or panic) releases the device for the next open.
struct DeviceSessionGuard {
    key: String,
}

impl Drop for DeviceSessionGuard {
    fn drop(&mut self) {
        if let Some(session) = device_sessions().get_mut(&self.key) {
            session.claimed = false;
        }
    }
}

/// Reap finished retained handles, then claim `key` unless a previous capture
/// thread for it is still alive or exiting.
fn claim_device_session(key: &str) -> Result<DeviceSessionGuard, AppError> {
    let mut sessions = device_sessions();
    let session = sessions.entry(key.to_string()).or_default();
    reap_finished(&mut session.handles);
    if session.claimed {
        return Err(AppError::VideoError(format!(
            "UVC device '{key}' is still in use by a previous capture thread that has not exited yet; try again shortly"
        )));
    }
    session.claimed = true;
    Ok(DeviceSessionGuard {
        key: key.to_string(),
    })
}

/// True when start was cancelled (timed out, stopped or dropped) meanwhile.
fn start_cancelled(running: &AtomicBool) -> bool {
    !running.load(Ordering::Acquire)
}

const SLEEP_SLICE: Duration = Duration::from_millis(10);

/// Sleep `total` in ~10 ms slices. Returns early when `running` is cleared or
/// `should_yield()` is true. `true` means the full duration elapsed.
pub(crate) fn sleep_interruptible(
    total: Duration,
    running: &AtomicBool,
    mut should_yield: impl FnMut() -> bool,
) -> bool {
    let deadline = Instant::now() + total;
    loop {
        if !running.load(Ordering::SeqCst) || should_yield() {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        thread::sleep((deadline - now).min(SLEEP_SLICE));
    }
}

/// Track a handle whose source is gone; joined by a later claim once finished.
fn retain_device_handle(key: &str, handle: JoinHandle<()>) {
    if handle.is_finished() {
        let _ = handle.join();
        return;
    }
    device_sessions()
        .entry(key.to_string())
        .or_default()
        .handles
        .push(handle);
}

pub struct UvcVideoSource {
    camera_id: String,
    app_handle: Option<tauri::AppHandle>,
    on_failure: Option<CaptureFailureSink>,
    device_index: u32,
    device_name: String,
    width: u32,
    height: u32,
    fps: u32,
    desired_w: Arc<AtomicU32>,
    desired_h: Arc<AtomicU32>,
    user_desired_w: Arc<AtomicU32>,
    user_desired_h: Arc<AtomicU32>,
    thumbnail_active: Arc<AtomicBool>,
    _mode: CaptureMode,
    running: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    /// Capture handles that outlived a start timeout/error; joined once finished.
    pending_joins: Vec<JoinHandle<()>>,
    /// Session key of the last spawned capture thread.
    session_key: Option<String>,
    ring: Arc<RingBuffer1<FramePacket>>,
    /// Caller already resolved name/index (start_video); skip the next query once.
    pre_resolved: bool,
}

impl UvcVideoSource {
    pub fn new(
        camera_id: String,
        app_handle: Option<tauri::AppHandle>,
        uvc: UvcSettings,
        ring: Arc<RingBuffer1<FramePacket>>,
    ) -> Self {
        Self {
            camera_id,
            app_handle,
            on_failure: None,
            device_index: uvc.device_index,
            device_name: uvc.device_name,
            width: uvc.width,
            height: uvc.height,
            fps: uvc.frame_rate,
            desired_w: Arc::new(AtomicU32::new(uvc.width)),
            desired_h: Arc::new(AtomicU32::new(uvc.height)),
            user_desired_w: Arc::new(AtomicU32::new(uvc.width)),
            user_desired_h: Arc::new(AtomicU32::new(uvc.height)),
            thumbnail_active: Arc::new(AtomicBool::new(false)),
            _mode: CaptureMode::Live,
            running: Arc::new(AtomicBool::new(false)),
            join: None,
            pending_joins: Vec::new(),
            session_key: None,
            ring,
            pre_resolved: false,
        }
    }

    /// `uvc` index/name came from `resolve_uvc_device` just now; the first
    /// `start` reuses them instead of enumerating devices a second time.
    pub fn with_resolved_device(mut self) -> Self {
        self.pre_resolved = true;
        self
    }

    pub fn with_failure_sink(mut self, sink: CaptureFailureSink) -> Self {
        self.on_failure = Some(sink);
        self
    }
}

impl VideoSource for UvcVideoSource {
    fn start(&mut self) -> Result<(), AppError> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        let t_open = Instant::now();

        // Resolve by device_name first (stable); index is only a fallback/hint.
        let (resolved_index, resolved_name) = if std::mem::take(&mut self.pre_resolved) {
            (self.device_index, self.device_name.clone())
        } else {
            super::uvc_resolve::resolve_uvc_device_blocking(&self.device_name, self.device_index)?
        };
        let t_enum_ms = t_open.elapsed().as_millis() as u64;
        self.device_index = resolved_index;
        if self.device_name.trim().is_empty() {
            self.device_name = resolved_name.clone();
        }

        let session_key =
            super::uvc_device_gate::normalize_device_key(&resolved_name, resolved_index);
        reap_finished(&mut self.pending_joins);
        if let Some(prev) = self.join.take() {
            keep_or_join(prev, &mut self.pending_joins);
        }
        // Refuses while a previous capture thread for this device is still exiting.
        let session = claim_device_session(&session_key)?;
        self.session_key = Some(session_key);

        self.running.store(true, Ordering::SeqCst);

        let running = self.running.clone();
        let ring = self.ring.clone();
        let cam_id = self.camera_id.clone();
        let app_handle = self.app_handle.clone();
        let on_failure = self.on_failure.clone();
        let thread_name = format!("uvc-{cam_id}");
        let device_index = resolved_index;
        let device_name = resolved_name;
        let width = self.width;
        let height = self.height;
        let fps = self.fps;
        let desired_w = self.desired_w.clone();
        let desired_h = self.desired_h.clone();
        let thumbnail_active = self.thumbnail_active.clone();
        let device_gate = super::uvc_device_gate::gate_for(&device_name, device_index);
        let mode_key = open_mode_key(&device_name, device_index);

        let (tx, rx) = mpsc::channel();

        let join = thread::Builder::new()
            .name(thread_name.clone())
            .spawn(move || {
                // Released when this thread exits, returns early or panics.
                let _session = session;
                let mut slot = acquire_uvc_slot();
                let active = UVC_ACTIVE.load(Ordering::SeqCst);
                let plan = negotiate_open_fps(
                    fps,
                    active,
                    UVC_STREAMS_ABOVE_30.load(Ordering::SeqCst),
                    UVC_FPS_CAP.load(Ordering::SeqCst),
                );
                if plan.publish_cap {
                    UVC_FPS_CAP.store(MULTI_CAM_FPS, Ordering::SeqCst);
                    tracing::warn!(
                        "[{thread_name}] multi-camera hardware budget: capping UVC capture at {MULTI_CAM_FPS} fps"
                    );
                }
                if plan.wait_for_peers {
                    tracing::info!(
                        "[{thread_name}] waiting for the other camera to reopen at {MULTI_CAM_FPS} fps"
                    );
                    sleep_interruptible(PEER_DOWNSHIFT_WAIT, &running, || false);
                    if start_cancelled(&running) {
                        let _ = tx.send(Err(AppError::VideoError(
                            "UVC start cancelled".into(),
                        )));
                        return;
                    }
                }

                // Open once at a standard mode. Do NOT re-open on every ResizeObserver
                // cell size (e.g. 448×252) — MediaFoundation often fails and leaves the
                // device unusable. Cell sizing is handled via software scale below.
                // May temporarily release for UVC PTZ control (dual-open gate).
                let open_fps = plan.fps;
                let (cam0, open_w, open_h, mut opened_fps, open_timing) =
                    match open_camera_resilient_timed(
                        &mode_key,
                        device_index,
                        width,
                        height,
                        open_fps,
                        &running,
                    ) {
                        Ok((cam, w, h, timing)) => (cam, w, h, open_fps, timing),
                        Err(e) if is_hardware_mft_exhausted(&e.to_string()) => {
                            UVC_FPS_CAP.store(MULTI_CAM_FPS, Ordering::SeqCst);
                            let retry_fps = open_fps.min(MULTI_CAM_FPS);
                            tracing::warn!(
                                "[{thread_name}] open hit 0xC00D3704 at {open_fps} fps ({e}); retrying at {retry_fps} fps"
                            );
                            sleep_interruptible(PEER_DOWNSHIFT_WAIT, &running, || false);
                            if start_cancelled(&running) {
                                let _ = tx.send(Err(AppError::VideoError(
                                    "UVC start cancelled".into(),
                                )));
                                return;
                            }
                            match open_camera_resilient_timed(
                                &mode_key,
                                device_index,
                                width,
                                height,
                                retry_fps,
                                &running,
                            ) {
                                Ok((cam, w, h, timing)) => (cam, w, h, retry_fps, timing),
                                Err(e2) => {
                                    tracing::error!(
                                        "[{thread_name}] {} detail={e2}",
                                        hardware_mft_user_message()
                                    );
                                    let _ = tx.send(Err(AppError::VideoError(
                                        hardware_mft_user_message().to_string(),
                                    )));
                                    return;
                                }
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            return;
                        }
                    };
                if start_cancelled(&running) {
                    // Start timed out / was stopped while opening: close the device
                    // and exit without streaming (guard releases the device key).
                    tracing::info!("[{thread_name}] start cancelled during open; closing device");
                    return;
                }
                set_slot_fps(&mut slot, opened_fps);
                let mut camera: Option<Camera> = Some(cam0);
                device_gate.set_video_holding(true);

                tracing::info!(
                    "[{thread_name}] stream open device='{device_name}' index={device_index} ~{open_w}x{open_h} (profile {width}x{height})"
                );
                let _ = tx.send(Ok(()));

                let mut consecutive_errors = 0u32;
                let mut hw_retried = false;
                let mut downshift_failures = 0u32;
                const MAX_ERRORS: u32 = 30;
                let mut cold_open_logged = false;

                // Capture stays at the mode opened above for the whole session.
                // ResizeObserver / thumbnail desired sizes are applied via software
                // scale only — re-opening the MF device mid-stream breaks many webcams.
                // Exceptions: yield to UVC control, and drop to 30 fps when a second
                // camera needs the hardware MFT budget (B-035).

                while running.load(Ordering::SeqCst) {
                    let cap = UVC_FPS_CAP.load(Ordering::SeqCst);
                    if cap > 0 && opened_fps > cap && !device_gate.should_yield() {
                        tracing::warn!(
                            "[{thread_name}] {opened_fps} fps exceeds the multi-camera hardware budget; reopening at {cap} fps"
                        );
                        camera = None;
                        device_gate.set_video_holding(false);
                        set_slot_fps(&mut slot, 0);
                        match open_camera_resilient(
                            &mode_key,
                            device_index,
                            width,
                            height,
                            cap,
                            &running,
                        ) {
                            Ok((c, ow, oh)) => {
                                camera = Some(c);
                                opened_fps = cap;
                                set_slot_fps(&mut slot, cap);
                                device_gate.set_video_holding(true);
                                consecutive_errors = 0;
                                downshift_failures = 0;
                                hw_retried = false;
                                tracing::info!("[{thread_name}] reopened ~{ow}x{oh}@{cap}");
                            }
                            Err(e) => {
                                downshift_failures += 1;
                                tracing::error!(
                                    "[{thread_name}] reopen at {cap} fps failed ({downshift_failures}): {e}"
                                );
                                if downshift_failures >= 5 {
                                    emit_capture_failure(
                                        &app_handle,
                                        &on_failure,
                                        &running,
                                        &cam_id,
                                        hardware_mft_user_message(),
                                    );
                                    break;
                                }
                                thread::sleep(Duration::from_millis(200));
                            }
                        }
                        continue;
                    }

                    // ── Yield device for IAMCameraControl PTZ ───────────────
                    if device_gate.should_yield() {
                        tracing::debug!("[{thread_name}] yielding UVC device for control");
                        camera = None;
                        device_gate.set_video_holding(false);
                        set_slot_fps(&mut slot, 0);
                        while running.load(Ordering::SeqCst) && device_gate.should_yield() {
                            thread::sleep(Duration::from_millis(10));
                        }
                        if !running.load(Ordering::SeqCst) {
                            break;
                        }
                        let resume_fps = capped_fps(fps);
                        match open_camera_resilient(
                            &mode_key,
                            device_index,
                            width,
                            height,
                            resume_fps,
                            &running,
                        ) {
                            Ok((c, _, _)) => {
                                camera = Some(c);
                                opened_fps = resume_fps;
                                set_slot_fps(&mut slot, resume_fps);
                                device_gate.set_video_holding(true);
                                consecutive_errors = 0;
                                tracing::debug!("[{thread_name}] UVC capture resumed after control yield");
                            }
                            Err(e) => {
                                tracing::error!("[{thread_name}] reopen after yield failed: {e}");
                                thread::sleep(Duration::from_millis(200));
                                while running.load(Ordering::SeqCst) {
                                    if device_gate.should_yield() {
                                        thread::sleep(Duration::from_millis(10));
                                        continue;
                                    }
                                    let resume_fps = capped_fps(fps);
                                    if let Ok((c, _, _)) = open_camera_resilient(
                                        &mode_key,
                                        device_index,
                                        width,
                                        height,
                                        resume_fps,
                                        &running,
                                    ) {
                                        camera = Some(c);
                                        opened_fps = resume_fps;
                                        set_slot_fps(&mut slot, resume_fps);
                                        device_gate.set_video_holding(true);
                                        break;
                                    }
                                    thread::sleep(Duration::from_millis(300));
                                }
                            }
                        }
                        continue;
                    }

                    let frame_result = match camera.as_mut() {
                        None => {
                            // No device — wait for reopen path above.
                            thread::sleep(Duration::from_millis(20));
                            continue;
                        }
                        Some(cam) => cam.frame(),
                    };

                    match frame_result {
                        Ok(buf) => {
                            consecutive_errors = 0;
                            hw_retried = false;
                            let fw = buf.resolution().width();
                            let fh = buf.resolution().height();
                            if !cold_open_logged {
                                cold_open_logged = true;
                                tracing::info!(
                                    target: "argus_ptz_lat",
                                    stage = "cold_open",
                                    camera_id = %cam_id,
                                    device_index,
                                    t_enum_ms,
                                    t_source_ms = open_timing.source_ms,
                                    t_type_ms = open_timing.type_ms,
                                    t_first_frame_ms = t_open.elapsed().as_millis() as u64,
                                    attempts = open_timing.attempts,
                                    open_w,
                                    open_h,
                                    frame_w = fw,
                                    frame_h = fh,
                                    fps = opened_fps,
                                    "UVC cold open phases"
                                );
                            }
                            let dw = desired_w.load(Ordering::Relaxed);
                            let dh = desired_h.load(Ordering::Relaxed);
                            let jpeg = buf.buffer().to_vec();
                            let ts = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis() as u64;

                            // Small cells (≤640×480) still decode-scale when capture is
                            // more than 125% of the request, then re-encode as JPEG
                            // (q70 thumbnail / q90 active, SPEC §8.3) on this capture
                            // thread. Hero steps above that — including maximize
                            // 960×540 / 1280×720 — pass the camera JPEG through (B-034).
                            let quality =
                                jpeg_quality(thumbnail_active.load(Ordering::Relaxed));
                            let packet = match decode_scale_jpeg(&jpeg, fw, fh, dw, dh, quality) {
                                Some((tw, th, small)) => FramePacket {
                                    camera_id: cam_id.clone(),
                                    width: tw,
                                    height: th,
                                    format: PixelFormat::Jpeg,
                                    timestamp_ms: ts,
                                    data: small,
                                },
                                None => FramePacket {
                                    camera_id: cam_id.clone(),
                                    width: fw,
                                    height: fh,
                                    format: PixelFormat::Jpeg,
                                    timestamp_ms: ts,
                                    data: jpeg,
                                },
                            };
                            ring.push(packet);

                            if thumbnail_active.load(Ordering::Relaxed) {
                                sleep_interruptible(
                                    Duration::from_millis(500),
                                    &running,
                                    || device_gate.should_yield(),
                                );
                            }
                        }
                        Err(e) => {
                            let err_s = e.to_string();
                            if is_hardware_mft_exhausted(&err_s) {
                                if !hw_retried {
                                    hw_retried = true;
                                    UVC_FPS_CAP.store(MULTI_CAM_FPS, Ordering::SeqCst);
                                    tracing::warn!(
                                        "[{thread_name}] 0xC00D3704 at {opened_fps} fps — capping other UVC captures at {MULTI_CAM_FPS} fps and retrying once"
                                    );
                                    drop(camera.take());
                                    device_gate.set_video_holding(false);
                                    set_slot_fps(&mut slot, 0);
                                    sleep_interruptible(PEER_DOWNSHIFT_WAIT, &running, || false);
                                    if start_cancelled(&running) {
                                        break;
                                    }
                                    let retry_fps = capped_fps(opened_fps.min(MULTI_CAM_FPS));
                                    match open_camera_resilient(
                                        &mode_key,
                                        device_index,
                                        width,
                                        height,
                                        retry_fps,
                                        &running,
                                    ) {
                                        Ok((c, _, _)) => {
                                            camera = Some(c);
                                            opened_fps = retry_fps;
                                            set_slot_fps(&mut slot, retry_fps);
                                            device_gate.set_video_holding(true);
                                            consecutive_errors = 0;
                                            continue;
                                        }
                                        Err(e2) => {
                                            tracing::error!(
                                                "[{thread_name}] {} detail={e2}",
                                                hardware_mft_user_message()
                                            );
                                        }
                                    }
                                }
                                let message = hardware_mft_user_message();
                                tracing::error!("[{thread_name}] {message} detail={err_s}");
                                emit_capture_failure(&app_handle, &on_failure, &running, &cam_id, message);
                                break;
                            }
                            consecutive_errors += 1;
                            tracing::error!(
                                "[{thread_name}] Frame error #{consecutive_errors}: {err_s}"
                            );
                            if consecutive_errors >= MAX_ERRORS {
                                tracing::error!(
                                    "[{thread_name}] Exiting after {MAX_ERRORS} consecutive errors"
                                );
                                emit_capture_failure(
                                    &app_handle,
                                    &on_failure,
                                    &running,
                                    &cam_id,
                                    &format!("{MAX_ERRORS} consecutive frame errors"),
                                );
                                break;
                            }
                            thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
                device_gate.set_video_holding(false);
            })
            .map_err(|e| {
                self.running.store(false, Ordering::SeqCst);
                AppError::VideoError(format!("Failed to spawn thread: {e}"))
            })?;

        // Multi-cam downshift waits ~800ms, sometimes twice, before the open ack.
        match rx.recv_timeout(Duration::from_secs(8)) {
            Ok(Ok(())) => {
                self.join = Some(join);
                Ok(())
            }
            Ok(Err(e)) => {
                self.running.store(false, Ordering::SeqCst);
                keep_or_join(join, &mut self.pending_joins);
                Err(e)
            }
            Err(_) => {
                self.running.store(false, Ordering::SeqCst);
                keep_or_join(join, &mut self.pending_joins);
                Err(AppError::VideoError(
                    "Timeout waiting for camera to open".into(),
                ))
            }
        }
    }

    fn stop(&mut self) -> Result<(), AppError> {
        self.running.store(false, Ordering::SeqCst);

        if let Some(join) = self.join.take() {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !join.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            if join.is_finished() {
                let _ = join.join();
            } else {
                tracing::warn!(
                    "[uvc-{}] Capture thread did not finish within 3s; keeping its handle tracked",
                    self.camera_id
                );
                // Keep the handle so the thread is never detached; joined later.
                self.join = Some(join);
            }
        }
        reap_finished(&mut self.pending_joins);
        Ok(())
    }

    fn configure(&mut self, _config: VideoSourceConfig) -> Result<(), AppError> {
        Ok(())
    }

    fn set_desired_resolution(&mut self, width: u32, height: u32) -> Result<(), AppError> {
        self.user_desired_w.store(width, Ordering::Relaxed);
        self.user_desired_h.store(height, Ordering::Relaxed);
        if !self.thumbnail_active.load(Ordering::Relaxed) {
            self.desired_w.store(width, Ordering::Relaxed);
            self.desired_h.store(height, Ordering::Relaxed);
        }
        Ok(())
    }

    fn set_mode(&mut self, mode: CaptureMode) -> Result<(), AppError> {
        match mode {
            CaptureMode::Thumbnail => {
                self.thumbnail_active.store(true, Ordering::Relaxed);
                self.desired_w.store(320, Ordering::Relaxed);
                self.desired_h.store(180, Ordering::Relaxed);
            }
            CaptureMode::Live => {
                self.thumbnail_active.store(false, Ordering::Relaxed);
                let w = self.user_desired_w.load(Ordering::Relaxed);
                let h = self.user_desired_h.load(Ordering::Relaxed);
                self.desired_w.store(w, Ordering::Relaxed);
                self.desired_h.store(h, Ordering::Relaxed);
            }
        }
        Ok(())
    }
}

impl Drop for UvcVideoSource {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        let handles = self
            .join
            .take()
            .into_iter()
            .chain(self.pending_joins.drain(..));
        for handle in handles {
            if handle.is_finished() {
                let _ = handle.join();
            } else if let Some(key) = &self.session_key {
                retain_device_handle(key, handle);
            } else {
                // Unreachable: a handle only exists after start set the key.
                // Leak rather than drop, which would detach the thread.
                std::mem::forget(handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_invalid_index_returns_err() {
        let ring = Arc::new(RingBuffer1::new());
        let uvc = UvcSettings {
            device_index: 9999,
            device_name: "___no_such_device___".into(),
            width: 640,
            height: 480,
            frame_rate: 30,
        };
        let mut source = UvcVideoSource::new("test-cam".into(), None, uvc, ring);
        let result = source.start();
        assert!(result.is_err());
    }

    #[test]
    fn stop_idempotent() {
        let ring = Arc::new(RingBuffer1::new());
        let uvc = UvcSettings {
            device_index: 9999,
            device_name: String::new(),
            width: 640,
            height: 480,
            frame_rate: 30,
        };
        let mut source = UvcVideoSource::new("test-cam".into(), None, uvc, ring);
        assert!(source.stop().is_ok());
        assert!(source.stop().is_ok());
    }

    #[test]
    fn snap_never_returns_odd_cell_size() {
        // CSS cell 448×252 must not be requested from the driver.
        assert_ne!(snap_capture_mode(448, 252), (448, 252));
        let (w, h) = snap_capture_mode(448, 252);
        assert!(CAPTURE_MODES.contains(&(w, h)));
        assert!(w * h >= 448 * 252 || (w, h) == *CAPTURE_MODES.last().unwrap());
    }

    #[test]
    fn open_candidates_prefers_hd_before_vga_after_snap() {
        let c = open_candidates(320, 180);
        // First is snapped (covers 320×180).
        assert_eq!(c[0], snap_capture_mode(320, 180));
        // Among fallbacks, 1280×720 must appear before 640×480 (OBSBOT Tiny MF).
        let i720 = c.iter().position(|&m| m == (1280, 720)).expect("720p");
        let i480 = c.iter().position(|&m| m == (640, 480)).expect("480p");
        assert!(i720 < i480, "expected 1280x720 before 640x480 in {c:?}");
    }

    #[test]
    fn open_candidates_keeps_preferred_first() {
        let c = open_candidates(1280, 720);
        assert_eq!(c[0], (1280, 720));
    }

    #[test]
    fn cached_mode_goes_first_without_duplicates() {
        let base = open_candidates(640, 360);
        let c = open_candidates_cached(640, 360, Some((1280, 720)));
        assert_eq!(c[0], (1280, 720));
        assert_eq!(c.len(), base.len());
        assert!(base.iter().all(|m| c.contains(m)));
        assert_eq!(open_candidates_cached(640, 360, None), base);
    }

    #[test]
    fn open_mode_cache_is_per_device_and_request() {
        let obsbot = open_mode_key("Webcam (OBSBOT Tiny 2 COLD-OPEN-test)", 3);
        let other = open_mode_key("", 3);
        assert_eq!(obsbot, "obsbot tiny 2 cold-open-test");
        assert_eq!(other, "#3");
        assert_eq!(cached_open_mode(&obsbot, 640, 360), None);
        remember_open_mode(&obsbot, 640, 360, (1280, 720));
        // Same snapped request (448×252 cell snaps to 640×360) hits the cache.
        assert_eq!(cached_open_mode(&obsbot, 448, 252), Some((1280, 720)));
        // Other request size and other device stay uncached.
        assert_eq!(cached_open_mode(&obsbot, 1920, 1080), None);
        assert_eq!(cached_open_mode(&other, 640, 360), None);
    }

    #[test]
    fn pre_resolved_is_consumed_by_first_start() {
        let ring = Arc::new(RingBuffer1::new());
        let uvc = UvcSettings {
            device_index: 9999,
            device_name: "___no_such_device___".into(),
            width: 640,
            height: 480,
            frame_rate: 30,
        };
        let mut source = UvcVideoSource::new("test-cam".into(), None, uvc, ring).with_resolved_device();
        assert!(source.pre_resolved);
        // No such device: open fails either way, but the flag is spent.
        assert!(source.start().is_err());
        assert!(!source.pre_resolved);
    }

    #[test]
    fn hardware_mft_error_matches_second_camera_log() {
        let observed = "Could not get device property MF_SOURCE_READER_FIRST_VIDEO_STREAM: Hardware MFT failed to start streaming due to lack of hardware resources. (0xC00D3704)";
        assert!(is_hardware_mft_exhausted(observed));
        assert!(is_hardware_mft_exhausted(
            "Could not capture frame: Hardware MFT failed to start streaming due to lack of hardware resources. (0xC00D3704)"
        ));
        assert!(!is_hardware_mft_exhausted("timeout waiting for camera"));
        assert!(hardware_mft_user_message().contains("0xC00D3704"));
        assert!(hardware_mft_user_message().contains("1080p30"));
    }

    #[test]
    fn lone_camera_keeps_60fps() {
        let plan = negotiate_open_fps(60, 1, 0, 0);
        assert_eq!(plan.fps, 60);
        assert!(!plan.publish_cap);
        assert!(!plan.wait_for_peers);
    }

    #[test]
    fn second_stream_waits_while_a_peer_is_above_30() {
        // Preview at 10 fps, OBSBOT already open at 60 (GD-NITRO5 repro).
        let plan = negotiate_open_fps(10, 2, 1, 0);
        assert_eq!(plan.fps, 10);
        assert!(plan.publish_cap);
        assert!(plan.wait_for_peers);
    }

    #[test]
    fn second_60fps_request_opens_at_30_when_peer_is_already_30() {
        let plan = negotiate_open_fps(60, 2, 0, 0);
        assert_eq!(plan.fps, 30);
        assert!(plan.publish_cap);
        assert!(!plan.wait_for_peers);
    }

    #[test]
    fn two_30fps_cameras_are_not_capped_further() {
        let plan = negotiate_open_fps(30, 2, 0, 0);
        assert_eq!(plan.fps, 30);
        assert!(!plan.publish_cap);
        assert!(!plan.wait_for_peers);
    }

    fn wait_until(mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cond() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(cond(), "condition not met within 5s");
    }

    fn session_claimed(key: &str) -> bool {
        device_sessions().get(key).is_some_and(|s| s.claimed)
    }

    fn session_handle_count(key: &str) -> usize {
        device_sessions().get(key).map_or(0, |s| s.handles.len())
    }

    #[test]
    fn exiting_session_blocks_reopen_until_guard_drops() {
        let key = "test-exiting-blocks-reopen";
        let guard = claim_device_session(key).expect("first claim");
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let lingering = thread::spawn(move || {
            let _guard = guard;
            let _ = release_rx.recv();
        });

        let err = claim_device_session(key)
            .err()
            .expect("reopen must be refused");
        assert!(err.to_string().contains("has not exited yet"), "{err}");
        // A different device is unaffected.
        drop(claim_device_session("test-exiting-blocks-reopen-other").expect("other device"));

        release_tx.send(()).unwrap();
        lingering.join().unwrap();
        let guard = claim_device_session(key).expect("reopen after exit");
        drop(guard);
        assert!(!session_claimed(key));
    }

    #[test]
    fn finished_retained_handle_is_joined_on_next_claim() {
        let key = "test-retained-handle-joined";
        let guard = claim_device_session(key).expect("first claim");
        let (release_tx, release_rx) = mpsc::channel::<()>();
        // Thread exits (guard dropped) but stays alive until released, like a
        // capture thread still tearing down the device.
        let lingering = thread::spawn(move || {
            drop(guard);
            let _ = release_rx.recv();
        });
        wait_until(|| !session_claimed(key));
        retain_device_handle(key, lingering);
        assert_eq!(session_handle_count(key), 1);
        release_tx.send(()).unwrap();
        wait_until(|| {
            device_sessions()
                .get(key)
                .is_some_and(|s| s.handles.iter().all(|h| h.is_finished()))
        });

        let guard = claim_device_session(key).expect("reopen after exit");
        assert_eq!(
            session_handle_count(key),
            0,
            "finished handle must be joined"
        );
        drop(guard);
    }

    #[test]
    fn cancelled_start_after_open_releases_device() {
        let key = "test-cancelled-after-open";
        let guard = claim_device_session(key).expect("claim");
        let running = Arc::new(AtomicBool::new(true));
        let thread_running = running.clone();
        let (opened_tx, opened_rx) = mpsc::channel::<()>();
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let capture = thread::spawn(move || {
            let _guard = guard;
            // "device opened"
            opened_tx.send(()).unwrap();
            go_rx.recv().unwrap();
            if start_cancelled(&thread_running) {
                return false; // close device, exit without streaming
            }
            true
        });

        opened_rx.recv().unwrap();
        // Start timed out while the thread was opening.
        running.store(false, Ordering::SeqCst);
        go_tx.send(()).unwrap();
        assert!(!capture.join().unwrap(), "cancelled start must not stream");
        assert!(!session_claimed(key));
        drop(claim_device_session(key).expect("device free after cancelled start"));
    }

    #[test]
    fn panic_in_session_releases_device() {
        let key = "test-panic-releases";
        let guard = claim_device_session(key).expect("claim");
        let panicking = thread::spawn(move || {
            let _guard = guard;
            panic!("capture thread panic");
        });
        assert!(panicking.join().is_err());
        assert!(!session_claimed(key));
        drop(claim_device_session(key).expect("device free after panic"));
    }

    #[test]
    fn keep_or_join_retains_unfinished_handle() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let handle = thread::spawn(move || {
            let _ = release_rx.recv();
        });
        let mut pending = Vec::new();
        keep_or_join(handle, &mut pending);
        assert_eq!(pending.len(), 1, "unfinished handle must stay tracked");

        release_tx.send(()).unwrap();
        wait_until(|| pending[0].is_finished());
        reap_finished(&mut pending);
        assert!(pending.is_empty());

        let finished = thread::spawn(|| {});
        wait_until(|| finished.is_finished());
        keep_or_join(finished, &mut pending);
        assert!(pending.is_empty(), "finished handle is joined, not stored");
    }

    #[test]
    fn source_drop_retains_unfinished_capture_handle() {
        let key = "test-drop-retains-handle";
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let handle = thread::spawn(move || {
            let _ = release_rx.recv();
        });
        let ring = Arc::new(RingBuffer1::new());
        let uvc = UvcSettings {
            device_index: 0,
            device_name: String::new(),
            width: 640,
            height: 480,
            frame_rate: 30,
        };
        let mut source = UvcVideoSource::new("test-cam".into(), None, uvc, ring);
        source.session_key = Some(key.to_string());
        source.pending_joins.push(handle);
        drop(source);
        assert_eq!(
            session_handle_count(key),
            1,
            "drop must not detach the thread"
        );

        release_tx.send(()).unwrap();
        wait_until(|| {
            device_sessions()
                .get(key)
                .is_some_and(|s| s.handles.iter().all(|h| h.is_finished()))
        });
        drop(claim_device_session(key).expect("claim reaps"));
        assert_eq!(session_handle_count(key), 0);
    }

    #[test]
    fn cancelled_start_stops_trying_further_candidates() {
        let running = AtomicBool::new(true);
        let mut tried = Vec::new();
        let result = walk_open_candidates(
            [(1280, 720), (1920, 1080), (640, 480), (640, 360), (320, 240)],
            &running,
            |w, h| {
                tried.push((w, h));
                running.store(false, Ordering::SeqCst);
                Err::<(), _>(format!("fail {w}x{h}"))
            },
        );
        assert!(result.is_err());
        assert_eq!(tried, vec![(1280, 720)], "cancelled start must not try later modes");
        assert_eq!(result.unwrap_err().0, 1);
    }

    #[test]
    fn sleep_interruptible_returns_early_when_running_cleared() {
        let running = Arc::new(AtomicBool::new(true));
        let flag = running.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            flag.store(false, Ordering::SeqCst);
        });
        let start = Instant::now();
        let finished = sleep_interruptible(Duration::from_millis(500), &running, || false);
        assert!(!finished, "cleared running must cut the sleep short");
        assert!(
            start.elapsed() < Duration::from_millis(200),
            "sleep must return well under 500 ms after running is cleared, elapsed={:?}",
            start.elapsed()
        );
    }

    #[test]
    fn sleep_interruptible_returns_early_when_yield_requested() {
        let running = AtomicBool::new(true);
        let yielded = Arc::new(AtomicBool::new(false));
        let flag = yielded.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            flag.store(true, Ordering::SeqCst);
        });
        let start = Instant::now();
        let finished =
            sleep_interruptible(Duration::from_millis(500), &running, || yielded.load(Ordering::SeqCst));
        assert!(!finished, "yield must cut the sleep short");
        assert!(
            start.elapsed() < Duration::from_millis(200),
            "sleep must return well under 500 ms after yield, elapsed={:?}",
            start.elapsed()
        );
    }
}
