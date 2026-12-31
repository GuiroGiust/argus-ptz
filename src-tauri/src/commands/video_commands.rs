use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;

use crate::events;
use crate::models::{AppError, AppErrorDto, CameraConnectionStatus};
use crate::services::CameraManager;
use crate::state::{AppState, ReconnectGate};
use crate::video::shared_buffer::{self, post_or_return};
use crate::video::uvc_source::CaptureFailureSink;
use crate::video::{
    list_ndi_sources, CaptureMode, FramePacket, FrameSubscriber, NdiVideoSource, RingBuffer1,
    UvcVideoSource, VideoLease, VideoManager, VideoSession,
};

type CmdResult<T> = Result<T, AppErrorDto>;

#[derive(Debug, Clone, Serialize)]
pub struct WebcamDeviceInfo {
    pub index: u32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolutionInfo {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

fn emit_status(app: &AppHandle, id: &str, status: &str) {
    let _ = app.emit(
        events::CAMERA_STATUS_CHANGED,
        events::CameraStatusPayload {
            id: id.to_string(),
            status: status.to_string(),
        },
    );
}

fn emit_video_error(app: &AppHandle, camera_id: &str, message: String) {
    let _ = app.emit(
        events::VIDEO_ERROR,
        events::VideoErrorPayload {
            camera_id: camera_id.to_string(),
            message,
        },
    );
}

// ── Session ownership (§8.4 recovery). Lock order everywhere: video_manager -> subscribers
// mutex -> camera_manager -> pending_stops (never the reverse). One capture session per
// camera; its pump fans each frame out to N subscribers. A session's identity is its frame
// ring (`latest`, unique per open). A subscriber's identity is its lease.

/// A camera session is committed as live: Streaming + eligible for §8.4 auto-reconnect.
/// Call with the VideoManager write guard still held so a capture failure or soft-stop
/// for this session is ordered after it. Preview never calls this.
pub(crate) fn commit_streaming(
    cm: &RwLock<CameraManager>,
    gate: &ReconnectGate,
    uuid: &uuid::Uuid,
) {
    if let Ok(mut cm) = cm.write() {
        cm.update_camera_status(uuid, CameraConnectionStatus::Streaming);
    }
    gate.set_auto_reconnect(*uuid, true);
}

/// Fatal capture failure reported by the session whose ring is `ring`. Only the CURRENT
/// session may act: a stopped (removed) or replaced (other ring) session is stale and
/// ignored. The dead session is removed (so the next start_video reopens rather than
/// subscribing to it) and status set to Error, both under the vm guard. Returns true when
/// the caller should emit. Preview ids are not UUIDs, so preview never reaches here.
pub(crate) fn apply_capture_failure(
    vm: &RwLock<VideoManager>,
    cm: &RwLock<CameraManager>,
    camera_id: &str,
    ring: &Arc<RingBuffer1<FramePacket>>,
) -> bool {
    let Ok(uuid) = uuid::Uuid::parse_str(camera_id) else {
        return false;
    };
    let Ok(mut vm) = vm.write() else {
        return false;
    };
    let current = vm
        .get_mut(camera_id)
        .is_some_and(|s| Arc::ptr_eq(&s.latest, ring));
    if !current {
        return false;
    }
    let dead = vm.remove(camera_id);
    if let Some(dead) = &dead {
        // Capture thread is the caller. cancel_all stops the pump and every subscriber
        // (main and pop-out) without joining that thread.
        dead.cancel_all();
        forget_camera_requests(camera_id);
    }
    if let Ok(mut cm) = cm.write() {
        cm.update_camera_status(&uuid, CameraConnectionStatus::Error);
    }
    drop(vm);
    drop(dead);
    true
}

/// Current capture session died (`apply_capture_failure` returned true): status is Error
/// and the pre-loss PTZ pose is no longer the head's position. A stale session (returns
/// false) must not wipe the pose of the session that replaced it.
pub(crate) fn on_capture_failure(
    state: &AppState,
    camera_id: &str,
    ring: &Arc<RingBuffer1<FramePacket>>,
) -> bool {
    let failed =
        apply_capture_failure(&state.video_manager, &state.camera_manager, camera_id, ring);
    if failed {
        if let Ok(uuid) = uuid::Uuid::parse_str(camera_id) {
            state.clear_last_pose(&uuid);
        }
    }
    failed
}

/// While `start_video` awaited the UVC resolve (VideoManager guard dropped) the camera was
/// removed or the USER hit Disconnect (`epoch` is the value captured before the await).
/// Status is deliberately not consulted: cameras start Disconnected and start_video's own
/// persist writes a stale snapshot status. `apply_user_disconnect` bumps the epoch under
/// the video guard, so checking under the retaken guard cannot miss it.
pub(crate) fn start_cancelled(cm: &RwLock<CameraManager>, id: &uuid::Uuid, epoch: u64) -> bool {
    let Ok(cm) = cm.read() else {
        return false;
    };
    cm.get_camera(id).is_none() || cm.user_disconnect_epoch(id) != epoch
}

/// `start_video` set Connecting, then UVC resolve failed before a session existed.
/// Leave the manager Error so §8.4 `needs_reconnect` includes this camera on the next
/// pass. Connecting is not retried. A camera the user disconnected (or removed) during the
/// resolve stays as is. Returns true when Error was written and the caller should emit.
pub(crate) fn record_uvc_resolve_failure(
    cm: &RwLock<CameraManager>,
    id: &uuid::Uuid,
    epoch: u64,
) -> bool {
    if start_cancelled(cm, id, epoch) {
        return false;
    }
    if let Ok(mut cm) = cm.write() {
        cm.update_camera_status(id, CameraConnectionStatus::Error);
    }
    true
}

/// Soft-stop grace expired: remove the session only if `lease` is still the closing lease
/// and nobody subscribed during the grace, then demote a CURRENT Streaming to Connected.
/// A user Disconnect, a capture failure (session already gone), or a newer subscriber
/// leaves the session alone. Returns true when the caller should emit.
pub(crate) fn finish_soft_stop(
    vm: &RwLock<VideoManager>,
    cm: &RwLock<CameraManager>,
    camera_id: &str,
    lease: &VideoLease,
) -> bool {
    let Ok(mut vm) = vm.write() else {
        return false;
    };
    let owned = vm
        .get_mut(camera_id)
        .is_some_and(|s| s.subscriber_count() == 0 && s.closing_lease_is(lease));
    if !owned {
        return false;
    }
    let _busy = VideoBusyGuard::acquire(camera_id);
    let taken = vm.remove(camera_id);
    if let Some(session) = &taken {
        session.cancel_all();
        forget_camera_requests(camera_id);
    }
    drop(vm);
    stop_taken_session(taken);
    let Ok(uuid) = uuid::Uuid::parse_str(camera_id) else {
        return false;
    };
    let Ok(mut cm) = cm.write() else {
        return false;
    };
    match cm.get_camera(&uuid).map(|c| c.status.clone()) {
        Some(CameraConnectionStatus::Streaming) => {
            cm.update_camera_status(&uuid, CameraConnectionStatus::Connected);
            true
        }
        _ => false,
    }
}

/// Failure sink for a start_video UVC session; runs on the capture std::thread.
fn capture_failure_sink(
    app: &AppHandle,
    camera_id: &str,
    ring: &Arc<RingBuffer1<FramePacket>>,
) -> CaptureFailureSink {
    let app = app.clone();
    let camera_id = camera_id.to_string();
    let ring = ring.clone();
    Arc::new(move |message: &str| {
        let state = app.state::<AppState>();
        if on_capture_failure(&state, &camera_id, &ring) {
            tracing::warn!(camera_id = %camera_id, %message, "capture failure: session dropped, status Error");
            emit_video_error(&app, &camera_id, message.to_string());
            emit_status(&app, &camera_id, "Error");
        } else {
            tracing::debug!(camera_id = %camera_id, "capture failure from stale session ignored");
        }
    })
}

/// Snapshot live subscribers without holding the lock across IPC or COM.
fn live_subscribers(subscribers: &Mutex<Vec<FrameSubscriber>>) -> Vec<FrameSubscriber> {
    let guard = subscribers.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .iter()
        .filter(|sub| !sub.cancel.load(Ordering::Relaxed))
        .cloned()
        .collect()
}

fn take_matching_frame(ring: &RingBuffer1<FramePacket>, camera_id: &str) -> Option<FramePacket> {
    let packet = ring.take()?;
    if packet.camera_id != camera_id {
        tracing::warn!(
            expected = %camera_id,
            got = %packet.camera_id,
            "dropping frame with mismatched camera_id"
        );
        return None;
    }
    Some(packet)
}

/// Deliver one AFPk frame. SharedBuffer on Windows when the runtime allows it;
/// otherwise the same bytes on `on_frame`. `false` means the Channel closed.
async fn send_frame(
    app: &AppHandle,
    window_label: &str,
    on_frame: &Channel<Vec<u8>>,
    wire: Vec<u8>,
    camera_id: &str,
    seq: u64,
) -> bool {
    if !shared_buffer::should_attempt_now() {
        return on_frame.send(wire).is_ok();
    }
    let app = app.clone();
    let window_label = window_label.to_string();
    let camera_id = camera_id.to_string();
    match tokio::task::spawn_blocking(move || {
        post_or_return(&app, wire, &window_label, &camera_id, seq)
    })
    .await
    {
        Ok(None) => true,
        Ok(Some(wire)) => on_frame.send(wire).is_ok(),
        Err(e) => {
            tracing::warn!("shared buffer task failed: {e}");
            true
        }
    }
}

/// One pump tick: take the latest frame and fan it out. Encode once; each extra
/// subscriber gets a clone of that wire buffer (the pop-out is one clone, not a
/// second capture). A mismatched camera id is dropped. A subscriber whose cancel
/// is set gets nothing; a failed send sets it. The pump never removes a subscriber:
/// only stop_video, a window close, or cancel_all do, so its lease stays stoppable.
/// Tests drive this Channel-only tick; the live pump uses `pump_once_live`.
#[cfg(test)]
pub(crate) fn pump_once(
    ring: &RingBuffer1<FramePacket>,
    subscribers: &Mutex<Vec<FrameSubscriber>>,
    camera_id: &str,
) {
    let Some(packet) = take_matching_frame(ring, camera_id) else {
        return;
    };
    dispatch_wire(subscribers, packet.to_binary_wire());
}

async fn pump_once_live(
    app: &AppHandle,
    ring: &RingBuffer1<FramePacket>,
    subscribers: &Mutex<Vec<FrameSubscriber>>,
    camera_id: &str,
    seq: u64,
) {
    let Some(packet) = take_matching_frame(ring, camera_id) else {
        return;
    };
    // Copy the JPEG into the tracking slot only. Decode/inference stay on the tracking thread.
    let tracking = &app.state::<AppState>().tracking_service;
    if tracking.is_enabled() {
        tracking.submit_jpeg(camera_id, packet.data.clone());
    }
    dispatch_wire_live(app, subscribers, packet.to_binary_wire(), camera_id, seq).await;
}

#[cfg(test)]
fn dispatch_wire(subscribers: &Mutex<Vec<FrameSubscriber>>, mut wire: Vec<u8>) {
    let targets = live_subscribers(subscribers);
    if targets.is_empty() {
        return;
    }
    let last = targets.len() - 1;
    for (i, sub) in targets.iter().enumerate() {
        let payload = if i == last {
            std::mem::take(&mut wire)
        } else {
            wire.clone()
        };
        if sub.channel.send(payload).is_err() {
            sub.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Fan-out with SharedBuffer when available. Subscriber lock is released before
/// any COM post. Each viewer is posted to its owner window (`main` / `popout`).
async fn dispatch_wire_live(
    app: &AppHandle,
    subscribers: &Mutex<Vec<FrameSubscriber>>,
    mut wire: Vec<u8>,
    camera_id: &str,
    seq: u64,
) {
    let targets = live_subscribers(subscribers);
    if targets.is_empty() {
        return;
    }
    let last = targets.len() - 1;
    for (i, sub) in targets.iter().enumerate() {
        let payload = if i == last {
            std::mem::take(&mut wire)
        } else {
            wire.clone()
        };
        if !send_frame(app, &sub.owner, &sub.channel, payload, camera_id, seq).await {
            sub.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// One pump per session, not per subscriber. Exits when `pump_cancel` is set
/// (disconnect, capture failure, or the last viewer's soft-stop).
fn spawn_session_pump(
    app: AppHandle,
    ring: Arc<RingBuffer1<FramePacket>>,
    pump_cancel: Arc<AtomicBool>,
    subscribers: Arc<Mutex<Vec<FrameSubscriber>>>,
    camera_id: String,
) {
    tokio::spawn(async move {
        let mut seq = 0u64;
        loop {
            // ~120 Hz poll — low enough for CPU, fast enough for <200 ms switch paint.
            tokio::time::sleep(Duration::from_millis(4)).await;
            if pump_cancel.load(Ordering::Relaxed) {
                break;
            }
            seq = seq.wrapping_add(1);
            pump_once_live(&app, &ring, &subscribers, &camera_id, seq).await;
        }
        tracing::debug!(camera_id = %camera_id, "video session pump exit");
    });
}

/// Subscribe `on_frame` to a session that is already open. Does not cancel other
/// viewers and does not reopen the device. Spawns the pump only for the first viewer.
// ── Per-lease quality (samwise video #6). Main window and pop-out share one session;
// each subscriber lease keeps its own requested resolution/mode and the session serves
// the aggregate: max width, max height, and Live if any active lease wants Live.
// Requests live in a side table (not on VideoSession) keyed by camera id and tagged with
// a Weak to the session ring, so a replaced session never inherits stale requests.

#[derive(Default)]
struct LeaseRequest {
    desired: Option<(u32, u32)>,
    mode: Option<CaptureMode>,
}

struct SessionRequests {
    ring: Weak<RingBuffer1<FramePacket>>,
    leases: HashMap<String, LeaseRequest>,
}

/// Effective (resolution, mode) over all stored requests.
type EffectiveQuality = (Option<(u32, u32)>, Option<CaptureMode>);

/// Key for requests made without a lease while several subscribers are active.
const SHARED_REQUEST_KEY: &str = "";

fn lease_requests() -> &'static Mutex<HashMap<String, SessionRequests>> {
    static REQUESTS: OnceLock<Mutex<HashMap<String, SessionRequests>>> = OnceLock::new();
    REQUESTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn same_session(stored: &Weak<RingBuffer1<FramePacket>>, session: &VideoSession) -> bool {
    stored
        .upgrade()
        .is_some_and(|ring| Arc::ptr_eq(&ring, &session.latest))
}

fn lease_key(lease: &VideoLease) -> String {
    serde_json::to_value(lease)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn active_lease_keys(session: &VideoSession) -> Vec<String> {
    session
        .subscribers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|s| lease_key(&s.lease))
        .collect()
}

/// Which request key a resolution/mode call belongs to. An explicit lease id wins when it
/// is an active subscriber; a lease id that is not active (stale or departed) yields None
/// so the request is ignored. When omitted, the sole active subscriber owns it, and with
/// several subscribers it goes to the shared fallback key.
fn target_request_key(active: &[String], lease_id: Option<&str>) -> Option<String> {
    if let Some(id) = lease_id {
        return active.iter().any(|k| k == id).then(|| id.to_string());
    }
    Some(match active {
        [only] => only.clone(),
        _ => SHARED_REQUEST_KEY.to_string(),
    })
}

/// Pure aggregation.
fn aggregate_requests(leases: &HashMap<String, LeaseRequest>) -> EffectiveQuality {
    let mut res: Option<(u32, u32)> = None;
    let mut mode: Option<CaptureMode> = None;
    for req in leases.values() {
        if let Some((w, h)) = req.desired {
            res = Some(match res {
                Some((cw, ch)) => (cw.max(w), ch.max(h)),
                None => (w, h),
            });
        }
        match req.mode {
            Some(CaptureMode::Live) => mode = Some(CaptureMode::Live),
            Some(CaptureMode::Thumbnail) if mode.is_none() => mode = Some(CaptureMode::Thumbnail),
            _ => {}
        }
    }
    (res, mode)
}

/// Drop requests of departed leases and compute the aggregate. Returns None when the
/// camera has no stored requests.
fn prune_and_aggregate(camera_id: &str, session: &VideoSession) -> Option<EffectiveQuality> {
    let mut map = lease_requests().lock().unwrap_or_else(|e| e.into_inner());
    let entry = map.get_mut(camera_id)?;
    if !same_session(&entry.ring, session) {
        map.remove(camera_id);
        return None;
    }
    let active = active_lease_keys(session);
    entry
        .leases
        .retain(|k, _| k == SHARED_REQUEST_KEY || active.contains(k));
    let agg = aggregate_requests(&entry.leases);
    if entry.leases.is_empty() {
        map.remove(camera_id);
    }
    Some(agg)
}

/// Recompute the effective resolution/mode and push it to the source. Caller holds the
/// video_manager lock; the request table lock is released before touching the source.
fn apply_aggregate(camera_id: &str, session: &mut VideoSession) {
    let Some((res, mode)) = prune_and_aggregate(camera_id, session) else {
        return;
    };
    if let Some((w, h)) = res {
        let _ = session.source.set_desired_resolution(w, h);
    }
    if let Some(mode) = mode {
        let _ = session.source.set_mode(mode);
    }
}

/// The camera's request map for this session, reset if it belonged to an older session.
fn requests_entry<'a>(
    map: &'a mut HashMap<String, SessionRequests>,
    camera_id: &str,
    session: &VideoSession,
) -> &'a mut HashMap<String, LeaseRequest> {
    let entry = map
        .entry(camera_id.to_string())
        .or_insert_with(|| SessionRequests {
            ring: Arc::downgrade(&session.latest),
            leases: HashMap::new(),
        });
    if !same_session(&entry.ring, session) {
        entry.ring = Arc::downgrade(&session.latest);
        entry.leases.clear();
    }
    &mut entry.leases
}

fn record_desired(
    camera_id: &str,
    session: &mut VideoSession,
    lease_id: Option<&str>,
    width: u32,
    height: u32,
) {
    {
        let mut map = lease_requests().lock().unwrap_or_else(|e| e.into_inner());
        let Some(key) = target_request_key(&active_lease_keys(session), lease_id) else {
            return;
        };
        requests_entry(&mut map, camera_id, session)
            .entry(key)
            .or_default()
            .desired = Some((width, height));
    }
    apply_aggregate(camera_id, session);
}

fn record_mode(
    camera_id: &str,
    session: &mut VideoSession,
    lease_id: Option<&str>,
    mode: CaptureMode,
) {
    {
        let mut map = lease_requests().lock().unwrap_or_else(|e| e.into_inner());
        let Some(key) = target_request_key(&active_lease_keys(session), lease_id) else {
            return;
        };
        requests_entry(&mut map, camera_id, session)
            .entry(key)
            .or_default()
            .mode = Some(mode);
    }
    apply_aggregate(camera_id, session);
}

fn forget_camera_requests(camera_id: &str) {
    lease_requests()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(camera_id);
}

fn attach_subscriber(
    app: &AppHandle,
    session: &mut VideoSession,
    on_frame: Channel<Vec<u8>>,
    owner: &str,
    camera_id: &str,
) -> VideoLease {
    let (lease, start_pump) = session.subscribe(on_frame, owner);
    apply_aggregate(camera_id, session);
    if start_pump {
        spawn_session_pump(
            app.clone(),
            session.latest.clone(),
            session.pump_cancel.clone(),
            Arc::clone(&session.subscribers),
            camera_id.to_string(),
        );
    }
    lease
}

/// A soft-stop accepted for `lease`; `abort` fires when a start_video supersedes it.
pub(crate) struct PendingStop {
    lease: VideoLease,
    abort: oneshot::Sender<()>,
}

pub(crate) type PendingStops = Mutex<HashMap<String, PendingStop>>;

/// Pending soft-stops: the last subscriber's stop_video arms a grace window, but a
/// new start_video within that window subscribes instead of reopening UVC.
/// Lock order: video_manager -> pending_stops (never the reverse).
fn pending_stops() -> &'static PendingStops {
    static MAP: OnceLock<PendingStops> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Any start_video for the camera supersedes its pending stop (a new subscriber
/// arrived, or the session is new).
fn cancel_pending_stop_in(pending: &PendingStops, camera_id: &str) {
    if let Ok(mut map) = pending.lock() {
        if let Some(p) = map.remove(camera_id) {
            let _ = p.abort.send(());
            tracing::debug!(camera_id, "cancelled pending soft-stop");
        }
    }
}

fn cancel_pending_stop(camera_id: &str) {
    cancel_pending_stop_in(pending_stops(), camera_id);
}

/// Grace expired for `lease`: drop its map entry only if it is still that lease's entry.
fn take_pending_if(pending: &PendingStops, camera_id: &str, lease: &VideoLease) {
    if let Ok(mut map) = pending.lock() {
        if map.get(camera_id).is_some_and(|p| p.lease == *lease) {
            map.remove(camera_id);
        }
    }
}

/// stop_video result (IPC: "scheduled" | "alreadyPending" | "stale").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StopVideoOutcome {
    /// This was the last subscriber: soft-stop armed (session torn down after the grace
    /// unless a start_video subscribes again).
    Scheduled,
    /// Other subscribers remain, so the session stays up, or this lease's soft-stop is
    /// already armed. Nothing else changed.
    AlreadyPending,
    /// Unknown lease, no session, or the session was replaced (disconnect / failure):
    /// nothing changed.
    Stale,
}

pub(crate) enum SoftStopBegin {
    Scheduled(oneshot::Receiver<()>),
    AlreadyPending,
    Stale,
}

/// Release one subscriber. Unknown lease → Stale (or AlreadyPending when that lease
/// already armed the grace). Other viewers still attached → AlreadyPending, no
/// soft-stop. The last viewer → arm the grace. Runs under one vm guard so a
/// subscribe on the same session is ordered before or after.
pub(crate) fn begin_soft_stop(
    vm: &RwLock<VideoManager>,
    pending: &PendingStops,
    camera_id: &str,
    lease: &VideoLease,
) -> SoftStopBegin {
    let Ok(mut vm) = vm.write() else {
        return SoftStopBegin::Stale;
    };
    let Some(session) = vm.get_mut(camera_id) else {
        return SoftStopBegin::Stale;
    };
    let Some(remaining) = session.unsubscribe(lease) else {
        drop(vm);
        let Ok(map) = pending.lock() else {
            return SoftStopBegin::Stale;
        };
        if map.get(camera_id).is_some_and(|p| &p.lease == lease) {
            return SoftStopBegin::AlreadyPending;
        }
        return SoftStopBegin::Stale;
    };
    apply_aggregate(camera_id, session);
    if remaining > 0 {
        return SoftStopBegin::AlreadyPending;
    }
    arm_soft_stop(session, pending, camera_id, lease)
}

/// The last viewer left: remember its lease and register the grace. Caller holds the
/// vm guard (lock order vm -> pending_stops).
fn arm_soft_stop(
    session: &mut VideoSession,
    pending: &PendingStops,
    camera_id: &str,
    lease: &VideoLease,
) -> SoftStopBegin {
    session.arm_closing(lease.clone());
    let Ok(mut map) = pending.lock() else {
        return SoftStopBegin::Stale;
    };
    if map.get(camera_id).is_some_and(|p| &p.lease == lease) {
        return SoftStopBegin::AlreadyPending;
    }
    let (abort, rx) = oneshot::channel::<()>();
    if let Some(old) = map.insert(
        camera_id.to_string(),
        PendingStop {
            lease: lease.clone(),
            abort,
        },
    ) {
        let _ = old.abort.send(());
    }
    SoftStopBegin::Scheduled(rx)
}

/// Window LABEL was destroyed. Its React cleanup never runs, so drop its viewers
/// here; a session it was the last viewer of arms the soft-stop as stop_video would.
pub(crate) fn release_window_subscribers_in(
    vm: &RwLock<VideoManager>,
    pending: &PendingStops,
    label: &str,
) -> Vec<(String, VideoLease, oneshot::Receiver<()>)> {
    let Ok(mut vm) = vm.write() else {
        return Vec::new();
    };
    let mut armed = Vec::new();
    for (camera_id, session) in vm.sessions_mut() {
        let Some(lease) = session.unsubscribe_owner(label) else {
            continue;
        };
        apply_aggregate(camera_id, session);
        if session.subscriber_count() > 0 {
            continue;
        }
        if let SoftStopBegin::Scheduled(rx) = arm_soft_stop(session, pending, camera_id, &lease) {
            armed.push((camera_id.clone(), lease, rx));
        }
    }
    armed
}

pub fn release_window_subscribers(app: &AppHandle, label: &str) {
    let state = app.state::<AppState>();
    for (camera_id, lease, rx) in
        release_window_subscribers_in(&state.video_manager, pending_stops(), label)
    {
        tracing::debug!(camera_id = %camera_id, window = label, "window closed: soft-stop armed");
        spawn_soft_stop_grace(app.clone(), camera_id, lease, rx);
    }
}

fn spawn_soft_stop_grace(
    app: AppHandle,
    camera_id: String,
    lease: VideoLease,
    rx: oneshot::Receiver<()>,
) {
    let app2 = app;
    let cam_id = camera_id;
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = rx => {
                // start_video subscribed or reopened — keep session
                tracing::debug!(camera_id = %cam_id, "soft-stop aborted (subscriber arrived)");
            }
            _ = tokio::time::sleep(STOP_GRACE) => {
                take_pending_if(pending_stops(), &cam_id, &lease);
                let state = app2.state::<AppState>();
                let vm = Arc::clone(&state.video_manager);
                let cm = Arc::clone(&state.camera_manager);
                let cam_for_stop = cam_id.clone();
                let lease_for_stop = lease.clone();
                let finished = tokio::task::spawn_blocking(move || {
                    finish_soft_stop(&vm, &cm, &cam_for_stop, &lease_for_stop)
                })
                .await
                .unwrap_or(false);
                if finished {
                    tracing::debug!(camera_id = %cam_id, lease = ?lease, "soft-stop completed");
                    emit_status(&app2, &cam_id, "Connected");
                }
            }
        }
    });
}

/// Soft-stop grace period for React remount / PiP role switch.
const STOP_GRACE: Duration = Duration::from_millis(350);

/// Config-panel Test Video (US-004-5): short-lived low-res UVC preview.
/// Synthetic session id `"preview"` — never collides with camera UUIDs.
const PREVIEW_SESSION_ID: &str = "preview";
const PREVIEW_MAX_W: u32 = 320;
const PREVIEW_MAX_H: u32 = 180;
const PREVIEW_MAX_FPS: u32 = 10;
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(15);

/// Cancel subscribers and stop capture. Call with no `video_manager` lock held.
pub(crate) fn stop_taken_session(session: Option<VideoSession>) {
    if let Some(mut session) = session {
        session.cancel_all();
        let _ = session.source.stop();
    }
}

async fn stop_taken_session_off_runtime(session: Option<VideoSession>) {
    if session.is_none() {
        return;
    }
    let _ = tokio::task::spawn_blocking(move || stop_taken_session(session)).await;
}

async fn start_session_off_runtime(
    session: VideoSession,
) -> Result<VideoSession, (Option<VideoSession>, AppError)> {
    match tokio::task::spawn_blocking(move || {
        let mut session = session;
        match session.source.start() {
            Ok(()) => Ok(session),
            Err(e) => Err((session, e)),
        }
    })
    .await
    {
        Ok(Ok(session)) => Ok(session),
        Ok(Err((session, e))) => Err((Some(session), e)),
        Err(e) => Err((
            None,
            AppError::VideoError(format!("video open task failed: {e}")),
        )),
    }
}

fn video_session_busy() -> &'static Mutex<HashMap<String, usize>> {
    static MAP: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn video_session_busy_map() -> std::sync::MutexGuard<'static, HashMap<String, usize>> {
    video_session_busy()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn video_session_is_busy(id: &str) -> bool {
    video_session_busy_map().get(id).copied().unwrap_or(0) > 0
}

pub(crate) struct VideoBusyGuard(String);

impl VideoBusyGuard {
    /// Always takes a nested hold. Drop decrements; the id stays busy until the
    /// last holder drops.
    pub(crate) fn acquire(id: &str) -> Self {
        let mut map = video_session_busy_map();
        *map.entry(id.to_string()).or_insert(0) += 1;
        Self(id.to_string())
    }

    /// Succeeds only when no holder currently owns `id`.
    fn try_acquire(id: &str) -> Option<Self> {
        let mut map = video_session_busy_map();
        if map.get(id).copied().unwrap_or(0) != 0 {
            return None;
        }
        map.insert(id.to_string(), 1);
        Some(Self(id.to_string()))
    }
}

impl Drop for VideoBusyGuard {
    fn drop(&mut self) {
        let mut map = video_session_busy_map();
        match map.get_mut(&self.0) {
            Some(count) if *count > 1 => *count -= 1,
            Some(_) => {
                map.remove(&self.0);
            }
            None => {}
        }
    }
}

async fn wait_while_video_session_busy(id: &str) {
    while video_session_is_busy(id) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Same UVC device already opened by another live camera session.
pub(crate) fn uvc_device_in_use_by(
    vm: &VideoManager,
    cameras: &[crate::models::CameraSource],
    device_name: &str,
    device_index: u32,
    skip_id: Option<&uuid::Uuid>,
) -> Option<String> {
    for other in cameras {
        if skip_id.is_some_and(|id| other.id == *id) {
            continue;
        }
        if !other.video.protocol.eq_ignore_ascii_case("uvc") {
            continue;
        }
        if !vm.contains(&other.id.to_string()) {
            continue;
        }
        let same_name = !device_name.trim().is_empty()
            && !other.uvc.device_name.trim().is_empty()
            && crate::video::uvc_resolve::normalize_device_label(device_name).eq_ignore_ascii_case(
                &crate::video::uvc_resolve::normalize_device_label(&other.uvc.device_name),
            );
        let same_index = device_name.trim().is_empty() && other.uvc.device_index == device_index;
        if same_name || same_index {
            return Some(other.source_name.clone());
        }
    }
    None
}

fn preview_active_token() -> &'static AtomicU64 {
    static TOKEN: AtomicU64 = AtomicU64::new(0);
    &TOKEN
}

fn preview_next_token() -> &'static AtomicU64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    &NEXT
}

pub(crate) fn mint_preview_token(active: &AtomicU64, next: &AtomicU64) -> u64 {
    let token = next.fetch_add(1, Ordering::SeqCst);
    active.store(token, Ordering::SeqCst);
    token
}

/// `None` stops the active preview (legacy FE). `Some(token)` stops only when it
/// still matches the active preview generation.
pub(crate) fn preview_stop_matches(active: &AtomicU64, token: Option<u64>) -> bool {
    match token {
        None => true,
        Some(wanted) => active.load(Ordering::SeqCst) == wanted,
    }
}

pub(crate) fn take_preview_if_token_matches(
    vm: &RwLock<VideoManager>,
    active: &AtomicU64,
    token: Option<u64>,
) -> Option<VideoSession> {
    if !preview_stop_matches(active, token) {
        return None;
    }
    let Ok(mut vm) = vm.write() else {
        return None;
    };
    if !preview_stop_matches(active, token) {
        return None;
    }
    let taken = vm.remove(PREVIEW_SESSION_ID);
    if taken.is_some() {
        active.store(0, Ordering::SeqCst);
    }
    taken
}

/// After a blocking open, insert only when the camera was not disconnected and no
/// session appeared. Returns the unused session when the caller must stop it.
#[cfg(test)]
pub(crate) fn commit_opened_session(
    vm: &RwLock<VideoManager>,
    cm: &RwLock<CameraManager>,
    camera_id: &str,
    uuid: &uuid::Uuid,
    epoch: u64,
    session: VideoSession,
) -> Result<(), VideoSession> {
    let Ok(mut vm) = vm.write() else {
        return Err(session);
    };
    if vm.contains(camera_id) || start_cancelled(cm, uuid, epoch) {
        return Err(session);
    }
    vm.insert(camera_id.to_string(), session);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviewForwarderExit {
    Cancelled,
    Timeout,
    ChannelClosed,
}

pub(crate) async fn run_preview_forwarder(
    app: Option<AppHandle>,
    ring: Arc<RingBuffer1<FramePacket>>,
    cancel: Arc<AtomicBool>,
    channel: Channel<Vec<u8>>,
    timeout: Duration,
) -> PreviewForwarderExit {
    let start = std::time::Instant::now();
    let mut seq = 0u64;
    loop {
        tokio::time::sleep(Duration::from_millis(8)).await;
        if cancel.load(Ordering::Relaxed) {
            return PreviewForwarderExit::Cancelled;
        }
        if start.elapsed() > timeout {
            return PreviewForwarderExit::Timeout;
        }
        if let Some(packet) = ring.take() {
            seq = seq.wrapping_add(1);
            let wire = packet.to_binary_wire();
            let camera_id = packet.camera_id.as_str();
            let sent = if let Some(app) = app.as_ref() {
                send_frame(app, "main", &channel, wire, camera_id, seq).await
            } else {
                channel.send(wire).is_ok()
            };
            if !sent {
                return PreviewForwarderExit::ChannelClosed;
            }
        }
    }
}

pub(crate) fn preview_timeout_should_stop_capture(exit: PreviewForwarderExit) -> bool {
    matches!(
        exit,
        PreviewForwarderExit::Timeout | PreviewForwarderExit::ChannelClosed
    )
}

fn mark_start_error(
    app: &AppHandle,
    state: &AppState,
    camera_id: &str,
    uuid: &uuid::Uuid,
    msg: String,
) {
    if let Ok(mut cm) = state.camera_manager.write() {
        cm.update_camera_status(uuid, crate::models::CameraConnectionStatus::Error);
    }
    emit_status(app, camera_id, "Error");
    emit_video_error(app, camera_id, msg);
}

async fn commit_started_video(
    app: &AppHandle,
    state: &AppState,
    camera_id: &str,
    epoch: u64,
    owner: &str,
    session: VideoSession,
    on_frame: Channel<Vec<u8>>,
) -> CmdResult<VideoLease> {
    let uuid = uuid::Uuid::parse_str(camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;
    enum CommitStart {
        Attached(VideoLease),
        Rejected(VideoSession),
        LockFailed(AppErrorDto, VideoSession),
        Missing,
    }
    let outcome = {
        match state.video_manager.write() {
            Err(e) => CommitStart::LockFailed(
                AppErrorDto::from(AppError::Internal(e.to_string())),
                session,
            ),
            Ok(mut vm) => {
                if vm.contains(camera_id) || start_cancelled(&state.camera_manager, &uuid, epoch) {
                    CommitStart::Rejected(session)
                } else {
                    vm.insert(camera_id.to_string(), session);
                    match vm.get_mut(camera_id) {
                        Some(live) => {
                            let lease = attach_subscriber(app, live, on_frame, owner, camera_id);
                            commit_streaming(&state.camera_manager, &state.reconnect_gate, &uuid);
                            CommitStart::Attached(lease)
                        }
                        None => CommitStart::Missing,
                    }
                }
            }
        }
    };
    match outcome {
        CommitStart::Attached(lease) => {
            emit_status(app, camera_id, "Streaming");
            tracing::debug!(camera_id = %camera_id, lease = ?lease, "start_video: opened session");
            Ok(lease)
        }
        CommitStart::Rejected(unused) => {
            stop_taken_session_off_runtime(Some(unused)).await;
            Err(AppErrorDto::from(AppError::VideoError(
                "Camera was disconnected while the video source was opening".into(),
            )))
        }
        CommitStart::LockFailed(err, unused) => {
            stop_taken_session_off_runtime(Some(unused)).await;
            Err(err)
        }
        CommitStart::Missing => Err(AppErrorDto::from(AppError::VideoError(
            "Camera session disappeared after open".into(),
        ))),
    }
}

async fn persist_resolved_uvc(
    camera_manager: &RwLock<CameraManager>,
    camera_id: &uuid::Uuid,
    original: (u32, &str),
    disconnect_epoch: u64,
    device_index: u32,
    device_name: String,
) -> Option<crate::services::PersistReport> {
    let snapshot = {
        let mut cm = camera_manager.write().ok()?;
        let mut current = cm.get_camera(camera_id)?.clone();
        if current.uvc.device_index != original.0
            || current.uvc.device_name != original.1
            || cm.user_disconnect_epoch(camera_id) != disconnect_epoch
        {
            return None;
        }
        current.uvc.device_index = device_index;
        current.uvc.device_name = device_name;
        cm.update_camera_deferred(current).ok()?
    };
    let report = match snapshot.save_blocking().await {
        Ok(report) => report,
        Err(e) => crate::services::PersistReport::Failed { message: e.message },
    };
    Some(report)
}

#[tauri::command]
pub async fn start_video(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    camera_id: String,
    on_frame: Channel<Vec<u8>>,
) -> CmdResult<VideoLease> {
    let owner = webview.label().to_string();
    let uuid = uuid::Uuid::parse_str(&camera_id)
        .map_err(|_| AppErrorDto::from(AppError::Internal(format!("Invalid UUID: {camera_id}"))))?;

    // Resolve camera from CameraManager.
    let camera = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        mgr.get_camera(&uuid)
            .cloned()
            .ok_or_else(|| AppErrorDto::from(AppError::CameraNotFound(camera_id.clone())))?
    };

    let proto = camera.video.protocol.to_ascii_lowercase();
    let is_uvc = proto == "uvc" || proto.is_empty();
    let is_ndi = proto == "ndi";
    if !is_uvc && !is_ndi {
        let msg = format!("Unsupported video protocol: {}", camera.video.protocol);
        emit_status(&app, &camera_id, "Error");
        emit_video_error(&app, &camera_id, msg.clone());
        return Err(AppErrorDto::from(AppError::VideoError(msg)));
    }

    let (cancel, ring, disconnect_epoch, _busy) = loop {
        wait_while_video_session_busy(&camera_id).await;
        let mut vm = state
            .video_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;

        // Cancel a soft-stop from a simultaneous unmount (role switch).
        cancel_pending_stop(&camera_id);

        // ── Fast path: session already running → subscribe (no reopen, no cancel of
        // other viewers). Critical for PiP camera switch <200 ms and for the pop-out:
        // thumbnail → hero and main → pop-out share the open device.
        if let Some(session) = vm.get_mut(&camera_id) {
            let lease = attach_subscriber(&app, session, on_frame, &owner, &camera_id);
            commit_streaming(&state.camera_manager, &state.reconnect_gate, &uuid);
            drop(vm);
            emit_status(&app, &camera_id, "Streaming");
            tracing::debug!(camera_id = %camera_id, lease = ?lease, "start_video: subscribed to existing session");
            return Ok(lease);
        }

        let Some(busy) = VideoBusyGuard::try_acquire(&camera_id) else {
            drop(vm);
            continue;
        };

        // Captured under the guard: a user Disconnect during the resolve await changes it.
        let disconnect_epoch = state
            .camera_manager
            .read()
            .map_or(0, |m| m.user_disconnect_epoch(&uuid));

        // Mark connecting before open (UI: amber / no green yet).
        if let Ok(mut cm) = state.camera_manager.write() {
            cm.update_camera_status(&uuid, crate::models::CameraConnectionStatus::Connecting);
        }
        emit_status(&app, &camera_id, "Connecting");

        let cancel = Arc::new(AtomicBool::new(false));
        let ring: Arc<RingBuffer1<FramePacket>> = Arc::new(RingBuffer1::new());
        drop(vm);
        break (cancel, ring, disconnect_epoch, busy);
    };

    // e2e only (feature e2e-mock-video): a UVC camera whose video.url is http://
    // streams MJPEG over HTTP instead of opening a device.
    #[cfg(feature = "e2e-mock-video")]
    if is_uvc && crate::video::mjpeg_source::is_mock_url(&camera.video.url) {
        let source = crate::video::mjpeg_source::MjpegHttpSource::new(
            camera_id.clone(),
            camera.video.url.trim().to_string(),
            ring.clone(),
        );
        let session = VideoSession::new(Box::new(source), ring.clone(), cancel.clone());
        return match start_session_off_runtime(session).await {
            Ok(session) => {
                commit_started_video(
                    &app,
                    &state,
                    &camera_id,
                    disconnect_epoch,
                    &owner,
                    session,
                    on_frame,
                )
                .await
            }
            Err((failed, e)) => {
                stop_taken_session_off_runtime(failed).await;
                let msg = e.to_string();
                mark_start_error(&app, &state, &camera_id, &uuid, msg);
                Err(AppErrorDto::from(e))
            }
        };
    }

    if is_ndi {
        let ndi_name = if !camera.video.source_name.trim().is_empty() {
            camera.video.source_name.clone()
        } else {
            camera.video.url.clone()
        };
        let source = NdiVideoSource::new(camera_id.clone(), ndi_name, ring.clone())
            .with_failure_sink(capture_failure_sink(&app, &camera_id, &ring));
        let session = VideoSession::new(Box::new(source), ring.clone(), cancel.clone());
        return match start_session_off_runtime(session).await {
            Ok(session) => {
                commit_started_video(
                    &app,
                    &state,
                    &camera_id,
                    disconnect_epoch,
                    &owner,
                    session,
                    on_frame,
                )
                .await
            }
            Err((failed, e)) => {
                stop_taken_session_off_runtime(failed).await;
                let msg = e.to_string();
                mark_start_error(&app, &state, &camera_id, &uuid, msg);
                Err(AppErrorDto::from(e))
            }
        };
    }

    // ── UVC path ──
    // Resolve UVC identity before open: name first, then index.
    // Enumerate can block (Media Foundation); the video-manager lock is already dropped.
    let t_resolve = std::time::Instant::now();
    let (resolved_index, resolved_name) =
        match crate::video::resolve_uvc_device(&camera.uvc.device_name, camera.uvc.device_index)
            .await
        {
            Ok(resolved) => resolved,
            Err(e) => {
                let msg = e.to_string();
                if record_uvc_resolve_failure(&state.camera_manager, &uuid, disconnect_epoch) {
                    emit_status(&app, &camera_id, "Error");
                    emit_video_error(&app, &camera_id, msg);
                }
                return Err(AppErrorDto::from(e));
            }
        };
    tracing::info!(
        target: "argus_ptz_lat",
        stage = "cold_open_resolve",
        camera_id = %camera_id,
        t_resolve_ms = t_resolve.elapsed().as_millis() as u64,
        "UVC resolve before open"
    );

    // Persist resolved name/index so next boot still finds the right device.
    let original_uvc = (camera.uvc.device_index, camera.uvc.device_name.clone());
    let mut camera = camera;
    camera.uvc.device_index = resolved_index;
    camera.uvc.device_name = resolved_name.clone();
    let persist = persist_resolved_uvc(
        &state.camera_manager,
        &uuid,
        (original_uvc.0, original_uvc.1.as_str()),
        disconnect_epoch,
        resolved_index,
        resolved_name.clone(),
    )
    .await;
    if let Some(report) = persist {
        crate::commands::camera_commands::emit_persist_report(&app, &report);
    }

    // Prefer stable name for conflict checks (index can renumber).
    let device_name = camera.uvc.device_name.clone();
    let device_index = camera.uvc.device_index;

    {
        let mut vm = state
            .video_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        cancel_pending_stop(&camera_id);
        if let Some(session) = vm.get_mut(&camera_id) {
            let lease = attach_subscriber(&app, session, on_frame, &owner, &camera_id);
            commit_streaming(&state.camera_manager, &state.reconnect_gate, &uuid);
            drop(vm);
            emit_status(&app, &camera_id, "Streaming");
            tracing::debug!(
                camera_id = %camera_id,
                lease = ?lease,
                "start_video: subscribed after UVC resolve"
            );
            return Ok(lease);
        }
        if start_cancelled(&state.camera_manager, &uuid, disconnect_epoch) {
            return Err(AppErrorDto::from(AppError::VideoError(
                "Camera was disconnected while the webcam was being resolved".into(),
            )));
        }

        let cameras = state
            .camera_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?
            .get_cameras();
        if let Some(in_use) =
            uvc_device_in_use_by(&vm, &cameras, &device_name, device_index, Some(&uuid))
        {
            let msg = format!(
                "UVC device already in use by '{in_use}'. Use a different webcam or free that camera."
            );
            drop(vm);
            mark_start_error(&app, &state, &camera_id, &uuid, msg.clone());
            return Err(AppErrorDto::from(AppError::VideoError(msg)));
        }
    }

    let source = UvcVideoSource::new(
        camera_id.clone(),
        Some(app.clone()),
        camera.uvc,
        ring.clone(),
    )
    .with_resolved_device()
    .with_failure_sink(capture_failure_sink(&app, &camera_id, &ring));

    let session = VideoSession::new(Box::new(source), ring.clone(), cancel.clone());
    match start_session_off_runtime(session).await {
        Ok(session) => {
            commit_started_video(
                &app,
                &state,
                &camera_id,
                disconnect_epoch,
                &owner,
                session,
                on_frame,
            )
            .await
        }
        Err((failed, e)) => {
            stop_taken_session_off_runtime(failed).await;
            let msg = e.to_string();
            mark_start_error(&app, &state, &camera_id, &uuid, msg);
            Err(AppErrorDto::from(e))
        }
    }
}

#[tauri::command]
pub async fn list_ndi_sources_cmd() -> CmdResult<Vec<String>> {
    tokio::task::spawn_blocking(list_ndi_sources)
        .await
        .map_err(|e| AppErrorDto::from(AppError::VideoError(format!("NDI list task failed: {e}"))))?
        .map_err(AppErrorDto::from)
}

/// Feed stop, owned by `lease` (the value the matching start_video returned). The lease
/// is validated before any lifecycle mutation; a stale lease changes nothing. There is no
/// camera-id-only stop: administrative teardown is `disconnect_camera`.
#[tauri::command]
pub async fn stop_video(
    app: AppHandle,
    state: State<'_, AppState>,
    camera_id: String,
    lease: VideoLease,
) -> CmdResult<StopVideoOutcome> {
    let rx = match begin_soft_stop(&state.video_manager, pending_stops(), &camera_id, &lease) {
        SoftStopBegin::Stale => {
            tracing::debug!(camera_id = %camera_id, lease = ?lease, "stop_video: stale lease ignored");
            return Ok(StopVideoOutcome::Stale);
        }
        SoftStopBegin::AlreadyPending => return Ok(StopVideoOutcome::AlreadyPending),
        SoftStopBegin::Scheduled(rx) => rx,
    };
    tracing::debug!(camera_id = %camera_id, lease = ?lease, "stop_video: soft-stop armed");

    spawn_soft_stop_grace(app, camera_id, lease, rx);

    Ok(StopVideoOutcome::Scheduled)
}

#[tauri::command]
pub async fn list_webcam_devices() -> CmdResult<Vec<WebcamDeviceInfo>> {
    let devices = crate::video::list_uvc_devices()
        .await
        .map_err(AppErrorDto::from)?;
    Ok(devices
        .into_iter()
        .map(|(index, name)| WebcamDeviceInfo { index, name })
        .collect())
}

fn webcam_resolution_fallback() -> Vec<ResolutionInfo> {
    vec![
        ResolutionInfo {
            width: 1920,
            height: 1080,
            fps: 30,
        },
        ResolutionInfo {
            width: 1280,
            height: 720,
            fps: 30,
        },
        ResolutionInfo {
            width: 640,
            height: 480,
            fps: 30,
        },
        ResolutionInfo {
            width: 320,
            height: 240,
            fps: 30,
        },
    ]
}

fn enumerate_webcam_formats_blocking(index: u32) -> Option<Vec<(u32, u32, u32)>> {
    let any_fmt = nokhwa::utils::RequestedFormat::with_formats(
        nokhwa::utils::RequestedFormatType::AbsoluteHighestResolution,
        &[nokhwa::utils::FrameFormat::MJPEG],
    );
    let mut cam = match nokhwa::Camera::new(nokhwa::utils::CameraIndex::Index(index), any_fmt) {
        Ok(cam) => cam,
        Err(e) => {
            tracing::warn!(
                "get_webcam_resolutions({index}): cannot open camera: {e}, using fallback"
            );
            return None;
        }
    };
    match cam.compatible_camera_formats() {
        Ok(fmts) => Some(
            fmts.into_iter()
                .map(|fmt| (fmt.width(), fmt.height(), fmt.frame_rate()))
                .collect(),
        ),
        Err(e) => {
            tracing::warn!(
                "get_webcam_resolutions({index}): compatible_camera_formats failed: {e}, using fallback"
            );
            None
        }
    }
}

#[tauri::command]
pub async fn get_webcam_resolutions(index: u32) -> CmdResult<Vec<ResolutionInfo>> {
    let formats = tokio::task::spawn_blocking(move || enumerate_webcam_formats_blocking(index))
        .await
        .map_err(|e| {
            AppErrorDto::from(AppError::VideoError(format!(
                "webcam resolution task failed: {e}"
            )))
        })?;
    let Some(formats) = formats else {
        return Ok(webcam_resolution_fallback());
    };

    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for (width, height, fps) in formats {
        if seen.insert((width, height, fps)) {
            out.push(ResolutionInfo { width, height, fps });
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn set_camera_desired_resolution(
    state: State<'_, AppState>,
    camera_id: String,
    width: u32,
    height: u32,
    lease_id: Option<String>,
) -> CmdResult<()> {
    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;

    if let Some(session) = vm.get_mut(&camera_id) {
        record_desired(&camera_id, session, lease_id.as_deref(), width, height);
    }
    Ok(())
}

#[tauri::command]
pub async fn set_camera_capture_mode(
    state: State<'_, AppState>,
    camera_id: String,
    mode: String,
    lease_id: Option<String>,
) -> CmdResult<()> {
    let mode_enum = match mode.as_str() {
        "Thumbnail" => CaptureMode::Thumbnail,
        _ => CaptureMode::Live,
    };

    let mut vm = state
        .video_manager
        .write()
        .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;

    if let Some(session) = vm.get_mut(&camera_id) {
        record_mode(&camera_id, session, lease_id.as_deref(), mode_enum);
    }
    Ok(())
}

// Tauri command args are the IPC payload keys (UI contract); bundling them would change the invoke shape.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn start_video_preview(
    app: AppHandle,
    state: State<'_, AppState>,
    device_index: u32,
    device_name: Option<String>,
    width: u32,
    height: u32,
    frame_rate: u32,
    on_frame: Channel<Vec<u8>>,
) -> CmdResult<u64> {
    let preview_id = PREVIEW_SESSION_ID.to_string();

    // Always thumbnail-class budget regardless of form 1080p fields.
    let w = width.clamp(160, PREVIEW_MAX_W);
    let h = height.clamp(120, PREVIEW_MAX_H);
    let fps = frame_rate.clamp(1, PREVIEW_MAX_FPS);

    let _busy = loop {
        wait_while_video_session_busy(&preview_id).await;
        if let Some(guard) = VideoBusyGuard::try_acquire(&preview_id) {
            break guard;
        }
    };

    let (resolved_index, resolved_name) =
        crate::video::resolve_uvc_device(&device_name.unwrap_or_default(), device_index)
            .await
            .map_err(AppErrorDto::from)?;

    {
        let vm = state
            .video_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        let cameras = state
            .camera_manager
            .read()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?
            .get_cameras();
        if let Some(in_use) =
            uvc_device_in_use_by(&vm, &cameras, &resolved_name, resolved_index, None)
        {
            let msg = format!(
                "UVC device already in use by '{in_use}'. Use a different webcam or free that camera."
            );
            return Err(AppErrorDto::from(AppError::VideoError(msg)));
        }
    }

    let old = {
        let mut vm = state
            .video_manager
            .write()
            .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
        let old = vm.remove(&preview_id);
        if let Some(session) = &old {
            session.cancel_all();
        }
        cancel_pending_stop(&preview_id);
        old
    };
    stop_taken_session_off_runtime(old).await;

    let cancel = Arc::new(AtomicBool::new(false));
    let ring: Arc<RingBuffer1<FramePacket>> = Arc::new(RingBuffer1::new());
    let uvc_settings = crate::models::UvcSettings {
        device_index: resolved_index,
        device_name: resolved_name,
        width: w,
        height: h,
        frame_rate: fps,
    };
    let source = UvcVideoSource::new(
        preview_id.clone(),
        Some(app.clone()),
        uvc_settings,
        ring.clone(),
    )
    .with_resolved_device();

    let mut session = match start_session_off_runtime(VideoSession::new(
        Box::new(source),
        ring.clone(),
        cancel.clone(),
    ))
    .await
    {
        Ok(session) => session,
        Err((failed, e)) => {
            stop_taken_session_off_runtime(failed).await;
            let msg = e.to_string();
            tracing::warn!(
                device_index = resolved_index,
                "start_video_preview open failed: {msg}"
            );
            return Err(AppErrorDto::from(e));
        }
    };
    // Thumbnail pacing + 320×180 desired (same as grid idle tiles).
    let _ = session.source.set_mode(CaptureMode::Thumbnail);
    let _ = session.source.set_desired_resolution(w, h);

    // Insert and mint before spawning: a closed channel can exit the forwarder
    // immediately, and take_preview must see the session already in the manager.
    let inserted = {
        match state.video_manager.write() {
            Ok(mut vm) => {
                vm.insert(preview_id.clone(), session);
                Ok(mint_preview_token(
                    preview_active_token(),
                    preview_next_token(),
                ))
            }
            Err(e) => Err((
                AppErrorDto::from(AppError::Internal(e.to_string())),
                session,
            )),
        }
    };
    let token = match inserted {
        Ok(token) => token,
        Err((err, unused)) => {
            stop_taken_session_off_runtime(Some(unused)).await;
            return Err(err);
        }
    };

    // Forwarder: exit on cancel, channel close, or 15s timeout. Timeout/channel
    // close also stop capture so the camera thread cannot outlive the forwarder.
    let fwd_ring = ring.clone();
    let fwd_cancel = cancel.clone();
    let fwd_channel = on_frame;
    let fwd_id = preview_id.clone();
    let fwd_app = app.clone();
    tokio::spawn(async move {
        let exit = run_preview_forwarder(
            Some(fwd_app.clone()),
            fwd_ring,
            fwd_cancel,
            fwd_channel,
            PREVIEW_TIMEOUT,
        )
        .await;
        tracing::debug!(preview_id = %fwd_id, ?exit, "video preview forwarder exit");
        if preview_timeout_should_stop_capture(exit) {
            let state = fwd_app.state::<AppState>();
            let taken = take_preview_if_token_matches(
                &state.video_manager,
                preview_active_token(),
                Some(token),
            );
            stop_taken_session_off_runtime(taken).await;
        }
    });

    Ok(token)
}

/// Stop the video preview session (hard stop — settings panel only).
/// `token: None` keeps legacy FE callers stopping the active preview; `Some`
/// stops only when it matches the active preview generation.
#[tauri::command]
pub async fn stop_video_preview(state: State<'_, AppState>, token: Option<u64>) -> CmdResult<()> {
    cancel_pending_stop(PREVIEW_SESSION_ID);
    wait_while_video_session_busy(PREVIEW_SESSION_ID).await;
    let taken = take_preview_if_token_matches(&state.video_manager, preview_active_token(), token);
    stop_taken_session_off_runtime(taken).await;
    Ok(())
}

#[cfg(test)]
mod reconnect_lifecycle_tests {
    use super::*;
    use crate::models::{CameraProtocol, CameraSource};
    use crate::video::traits::VideoSource;
    use std::sync::atomic::AtomicUsize;

    struct MockSource;

    impl VideoSource for MockSource {
        fn start(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn stop(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn configure(&mut self, _config: crate::models::VideoSourceConfig) -> Result<(), AppError> {
            Ok(())
        }
    }

    fn session() -> (VideoSession, Arc<RingBuffer1<FramePacket>>, Arc<AtomicBool>) {
        let ring = Arc::new(RingBuffer1::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let session = VideoSession::new(Box::new(MockSource), ring.clone(), cancel.clone());
        (session, ring, cancel)
    }

    struct CountingSource(Arc<AtomicUsize>);

    impl VideoSource for CountingSource {
        fn start(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn stop(&mut self) -> Result<(), AppError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn configure(&mut self, _config: crate::models::VideoSourceConfig) -> Result<(), AppError> {
            Ok(())
        }
    }

    fn counting_session() -> (VideoSession, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let ring = Arc::new(RingBuffer1::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let session = VideoSession::new(Box::new(CountingSource(count.clone())), ring, cancel);
        (session, count)
    }

    fn is_stale(b: &SoftStopBegin) -> bool {
        matches!(b, SoftStopBegin::Stale)
    }

    fn is_scheduled(b: &SoftStopBegin) -> bool {
        matches!(b, SoftStopBegin::Scheduled(_))
    }

    fn is_already_pending(b: &SoftStopBegin) -> bool {
        matches!(b, SoftStopBegin::AlreadyPending)
    }

    fn silent_channel() -> Channel<Vec<u8>> {
        Channel::new(|_| Ok(()))
    }

    fn hold(session: &mut VideoSession) -> VideoLease {
        session.subscribe(silent_channel(), "main").0
    }

    type Setup = (
        Arc<RwLock<CameraManager>>,
        Arc<RwLock<VideoManager>>,
        Arc<ReconnectGate>,
        uuid::Uuid,
        tempfile::TempDir,
    );

    fn setup(status: CameraConnectionStatus) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());
        let control = crate::models::ControlConnectionSettings {
            protocol: CameraProtocol::ViscaUdp,
            ..Default::default()
        };
        let mut src = CameraSource {
            id: uuid::Uuid::new_v4(),
            source_name: "Cam".into(),
            control,
            ..Default::default()
        };
        // Control-lifecycle fixtures are not UVC video (blank protocol is presence-checked).
        src.video.protocol = "None".into();
        let id = src.id;
        mgr.add_camera(src).unwrap();
        mgr.update_camera_status(&id, status);
        let vm = VideoManager::new();
        let gate = ReconnectGate::default();
        (
            Arc::new(RwLock::new(mgr)),
            Arc::new(RwLock::new(vm)),
            Arc::new(gate),
            id,
            dir,
        )
    }

    fn status(cm: &Arc<RwLock<CameraManager>>, id: &uuid::Uuid) -> String {
        format!("{:?}", cm.read().unwrap().get_camera(id).unwrap().status)
    }

    fn spawn_loop(
        cm: Arc<RwLock<CameraManager>>,
        gate: Arc<ReconnectGate>,
    ) -> (tokio::task::JoinHandle<()>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let probe_calls = calls.clone();
        let handle = tokio::spawn(CameraManager::reconnect_loop(
            cm,
            gate,
            move |_settings| {
                probe_calls.fetch_add(1, Ordering::SeqCst);
                async { Ok::<String, AppError>("ok".to_string()) }
            },
            |_id, _st| {},
        ));
        (handle, calls)
    }

    #[test]
    fn grid_video_arms_recovery() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        assert!(!gate.auto_reconnect(&id));
        let id_str = id.to_string();
        let (s, _ring, _cancel) = session();
        vm.write().unwrap().insert(id_str, s);
        commit_streaming(&cm, &gate, &id);
        assert_eq!(status(&cm, &id), "Streaming");
        assert!(gate.auto_reconnect(&id));
    }

    #[tokio::test(start_paused = true)]
    async fn capture_failure_observed_by_loop() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let id_str = id.to_string();
        let (s, ring, cancel) = session();
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);
        let (handle, calls) = spawn_loop(cm.clone(), gate.clone());
        assert!(apply_capture_failure(&vm, &cm, &id_str, &ring));
        assert_eq!(status(&cm, &id), "Error");
        assert!(!vm.read().unwrap().contains(&id_str));
        assert!(cancel.load(Ordering::SeqCst));
        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(status(&cm, &id), "Connected");
        handle.abort();
    }

    #[test]
    fn stale_capture_failure_ignored() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let id_str = id.to_string();
        let (old, ring_old, _old_cancel) = session();
        vm.write().unwrap().insert(id_str.clone(), old);
        let (new, ring_new, _new_cancel) = session();
        vm.write().unwrap().insert(id_str.clone(), new);
        commit_streaming(&cm, &gate, &id);
        assert!(!apply_capture_failure(&vm, &cm, &id_str, &ring_old));
        assert_eq!(status(&cm, &id), "Streaming");
        assert!(vm.read().unwrap().contains(&id_str));
        vm.write().unwrap().remove(&id_str);
        assert!(!apply_capture_failure(&vm, &cm, &id_str, &ring_new));
        assert_eq!(status(&cm, &id), "Streaming");
    }

    #[tokio::test(start_paused = true)]
    async fn user_disconnect_wins_over_late_callbacks() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let id_str = id.to_string();
        let (s, ring, _cancel) = session();
        let lease = VideoLease::mint();
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);
        if let Some(removed) = vm.write().unwrap().remove(&id_str) {
            removed.cancel_all();
        }
        {
            let mut m = cm.write().unwrap();
            gate.set_auto_reconnect(id, false);
            m.update_camera_status(&id, CameraConnectionStatus::Disconnected);
        }
        assert!(!apply_capture_failure(&vm, &cm, &id_str, &ring));
        assert!(!finish_soft_stop(&vm, &cm, &id_str, &lease));
        assert_eq!(status(&cm, &id), "Disconnected");
        let (handle, calls) = spawn_loop(cm.clone(), gate.clone());
        tokio::time::sleep(Duration::from_millis(15_100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(status(&cm, &id), "Disconnected");
        handle.abort();
    }

    #[test]
    fn soft_stop_spares_session_after_new_subscriber() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut s, _ring, _cancel) = session();
        let old_lease = hold(&mut s);
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);
        assert!(is_scheduled(&begin_soft_stop(
            &vm, &pending, &id_str, &old_lease
        )));
        cancel_pending_stop_in(&pending, &id_str);
        let new_lease = vm
            .write()
            .unwrap()
            .get_mut(&id_str)
            .unwrap()
            .subscribe(silent_channel(), "main")
            .0;
        assert_ne!(new_lease, old_lease);
        assert!(!finish_soft_stop(&vm, &cm, &id_str, &old_lease));
        assert!(vm.read().unwrap().contains(&id_str));
        assert_eq!(status(&cm, &id), "Streaming");
        assert!(is_scheduled(&begin_soft_stop(
            &vm, &pending, &id_str, &new_lease
        )));
        assert!(finish_soft_stop(&vm, &cm, &id_str, &new_lease));
        assert!(!vm.read().unwrap().contains(&id_str));
        assert_eq!(status(&cm, &id), "Connected");
    }

    #[test]
    fn connect_completion_keeps_current_streaming() {
        let (cm, _vm, _gate, id, _dir) = setup(CameraConnectionStatus::Streaming);
        {
            let mut m = cm.write().unwrap();
            m.mark_control_connecting(&id);
        }
        assert_eq!(status(&cm, &id), "Streaming");
        let st = cm.write().unwrap().mark_control_connected(&id);
        assert_eq!(format!("{:?}", st.unwrap()), "Streaming");
        assert_eq!(status(&cm, &id), "Streaming");

        let (cm2, _vm2, _gate2, id2, _dir2) = setup(CameraConnectionStatus::Disconnected);
        cm2.write().unwrap().mark_control_connecting(&id2);
        assert_eq!(status(&cm2, &id2), "Connecting");
        let st2 = cm2.write().unwrap().mark_control_connected(&id2);
        assert_eq!(format!("{:?}", st2.unwrap()), "Connected");
        assert_eq!(status(&cm2, &id2), "Connected");
    }

    #[test]
    fn preview_excluded_from_recovery() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let (s, ring, _cancel) = session();
        vm.write()
            .unwrap()
            .insert(PREVIEW_SESSION_ID.to_string(), s);
        assert!(!apply_capture_failure(&vm, &cm, PREVIEW_SESSION_ID, &ring));
        assert!(vm.read().unwrap().contains(PREVIEW_SESSION_ID));
        assert_eq!(status(&cm, &id), "Disconnected");
        assert!(!gate.auto_reconnect(&id));
    }

    #[test]
    fn stopped_subscriber_cannot_tear_down_remaining() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut s, _ring, _cancel) = session();
        let first = hold(&mut s);
        let second = hold(&mut s);
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);
        assert_ne!(first, second);
        assert!(is_already_pending(&begin_soft_stop(
            &vm, &pending, &id_str, &first
        )));
        assert!(pending.lock().unwrap().is_empty());
        assert!(!finish_soft_stop(&vm, &cm, &id_str, &first));
        {
            let mut v = vm.write().unwrap();
            assert_eq!(
                v.get_mut(&id_str).unwrap().subscriber_leases(),
                vec![second]
            );
        }
        assert_eq!(status(&cm, &id), "Streaming");
    }

    #[test]
    fn old_source_callback_ignored_after_reopen() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let id_str = id.to_string();

        let (s_a, ring_a, _cancel_a) = session();
        vm.write().unwrap().insert(id_str.clone(), s_a);
        commit_streaming(&cm, &gate, &id);

        let (s_b, _ring_b, _cancel_b) = session();
        vm.write().unwrap().insert(id_str.clone(), s_b);

        assert!(!apply_capture_failure(&vm, &cm, &id_str, &ring_a));
        assert_eq!(status(&cm, &id), "Streaming");
        assert!(vm.read().unwrap().contains(&id_str));
    }

    #[test]
    fn matching_lease_stops_once() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut s, count) = counting_session();
        let lease = hold(&mut s);
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);

        let first = begin_soft_stop(&vm, &pending, &id_str, &lease);
        assert!(is_scheduled(&first));
        let _rx = match first {
            SoftStopBegin::Scheduled(rx) => rx,
            _ => unreachable!(),
        };
        assert!(is_already_pending(&begin_soft_stop(
            &vm, &pending, &id_str, &lease
        )));
        take_pending_if(&pending, &id_str, &lease);
        assert!(finish_soft_stop(&vm, &cm, &id_str, &lease));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(status(&cm, &id), "Connected");
        assert!(!vm.read().unwrap().contains(&id_str));
        assert!(!finish_soft_stop(&vm, &cm, &id_str, &lease));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(is_stale(&begin_soft_stop(&vm, &pending, &id_str, &lease)));
    }

    #[test]
    fn deliberate_disconnect_wins_over_armed_stop() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut s, _ring, cancel) = session();
        let lease = hold(&mut s);
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);

        let first = begin_soft_stop(&vm, &pending, &id_str, &lease);
        assert!(is_scheduled(&first));
        let _rx = match first {
            SoftStopBegin::Scheduled(rx) => rx,
            _ => unreachable!(),
        };

        let _ = vm.write().unwrap().remove(&id_str);
        cancel.store(true, Ordering::SeqCst);
        {
            let mut m = cm.write().unwrap();
            gate.set_auto_reconnect(id, false);
            m.update_camera_status(&id, CameraConnectionStatus::Disconnected);
        }

        assert!(!finish_soft_stop(&vm, &cm, &id_str, &lease));
        assert_eq!(status(&cm, &id), "Disconnected");
        assert!(is_stale(&begin_soft_stop(&vm, &pending, &id_str, &lease)));
        assert!(!gate.auto_reconnect(&id));
    }

    #[test]
    fn cancelled_in_flight_start_disposes_only_its_own_lease() {
        let pending: PendingStops = Mutex::new(HashMap::new());

        {
            let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
            let id_str = id.to_string();
            let (mut s, count) = counting_session();
            let lease1 = hold(&mut s);
            vm.write().unwrap().insert(id_str.clone(), s);
            commit_streaming(&cm, &gate, &id);

            let first = begin_soft_stop(&vm, &pending, &id_str, &lease1);
            assert!(is_scheduled(&first));
            let _rx = match first {
                SoftStopBegin::Scheduled(rx) => rx,
                _ => unreachable!(),
            };
            take_pending_if(&pending, &id_str, &lease1);
            assert!(finish_soft_stop(&vm, &cm, &id_str, &lease1));
            assert_eq!(count.load(Ordering::SeqCst), 1);
        }

        {
            let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
            let id_str = id.to_string();
            let (mut s, count) = counting_session();
            let lease1 = hold(&mut s);
            vm.write().unwrap().insert(id_str.clone(), s);
            commit_streaming(&cm, &gate, &id);

            cancel_pending_stop_in(&pending, &id_str);
            let lease2 = vm
                .write()
                .unwrap()
                .get_mut(&id_str)
                .unwrap()
                .subscribe(silent_channel(), "main")
                .0;

            assert!(is_already_pending(&begin_soft_stop(
                &vm, &pending, &id_str, &lease1
            )));
            assert!(!finish_soft_stop(&vm, &cm, &id_str, &lease1));
            assert_eq!(count.load(Ordering::SeqCst), 0);
            {
                let mut v = vm.write().unwrap();
                assert_eq!(
                    v.get_mut(&id_str).unwrap().subscriber_leases(),
                    vec![lease2]
                );
            }
            assert_eq!(status(&cm, &id), "Streaming");
        }
    }

    #[test]
    fn new_subscriber_aborts_armed_stop_of_old_lease() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut s, _ring, _cancel) = session();
        let lease1 = hold(&mut s);
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);

        let first = begin_soft_stop(&vm, &pending, &id_str, &lease1);
        assert!(is_scheduled(&first));
        let mut rx = match first {
            SoftStopBegin::Scheduled(rx) => rx,
            _ => unreachable!(),
        };
        cancel_pending_stop_in(&pending, &id_str);
        let lease2 = vm
            .write()
            .unwrap()
            .get_mut(&id_str)
            .unwrap()
            .subscribe(silent_channel(), "main")
            .0;
        assert!(rx.try_recv().is_ok());
        assert!(pending.lock().unwrap().is_empty());
        assert!(!finish_soft_stop(&vm, &cm, &id_str, &lease1));
        {
            let mut v = vm.write().unwrap();
            assert_eq!(
                v.get_mut(&id_str).unwrap().subscriber_leases(),
                vec![lease2]
            );
        }
    }

    #[test]
    fn lease_serializes_as_opaque_string() {
        let lease = VideoLease::mint();
        let value = serde_json::to_value(&lease).unwrap();
        assert!(value.is_string());
        let round_trip: VideoLease = serde_json::from_value(value).unwrap();
        assert_eq!(round_trip, lease);

        assert_eq!(
            serde_json::to_value(StopVideoOutcome::Scheduled).unwrap(),
            serde_json::json!("scheduled")
        );
        assert_eq!(
            serde_json::to_value(StopVideoOutcome::AlreadyPending).unwrap(),
            serde_json::json!("alreadyPending")
        );
        assert_eq!(
            serde_json::to_value(StopVideoOutcome::Stale).unwrap(),
            serde_json::json!("stale")
        );
    }

    /// Startup: a non-active camera is Disconnected on load and start_video's own persist
    /// writes its stale snapshot status back. That must not cancel the start.
    #[test]
    fn startup_start_of_initial_disconnected_camera_is_not_cancelled() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let epoch = cm.read().unwrap().user_disconnect_epoch(&id);
        cm.write()
            .unwrap()
            .update_camera_status(&id, CameraConnectionStatus::Connecting);

        let snapshot = {
            let mut cam = cm.read().unwrap().get_camera(&id).unwrap().clone();
            cam.status = CameraConnectionStatus::Disconnected;
            cam
        };
        cm.write().unwrap().update_camera(snapshot).unwrap();
        // update_camera preserves the stored runtime status, so the stale snapshot is ignored.
        assert_eq!(status(&cm, &id), "Connecting");

        assert!(!start_cancelled(&cm, &id, epoch));
        let (s, _ring, _cancel) = session();
        vm.write().unwrap().insert(id.to_string(), s);
        commit_streaming(&cm, &gate, &id);
        assert_eq!(status(&cm, &id), "Streaming");
        assert!(vm.read().unwrap().contains(&id.to_string()));
    }

    #[test]
    fn user_disconnect_or_removal_cancels_start_and_resolve_failure_keeps_status() {
        let (cm, _vm, _gate, id, _dir) = setup(CameraConnectionStatus::Connecting);
        let epoch = cm.read().unwrap().user_disconnect_epoch(&id);
        assert!(!start_cancelled(&cm, &id, epoch));

        cm.write().unwrap().mark_user_disconnected(&id);
        assert!(start_cancelled(&cm, &id, epoch));
        assert!(!record_uvc_resolve_failure(&cm, &id, epoch));
        assert_eq!(status(&cm, &id), "Disconnected");

        let fresh = cm.read().unwrap().user_disconnect_epoch(&id);
        assert!(
            !start_cancelled(&cm, &id, fresh),
            "a new start is not blocked"
        );
        assert!(start_cancelled(&cm, &uuid::Uuid::new_v4(), 0));
    }

    #[tokio::test(start_paused = true)]
    async fn uvc_resolve_failure_leaves_error_and_is_reconnect_eligible() {
        let (cm, _vm, gate, id, _dir) = setup(CameraConnectionStatus::Connecting);
        gate.set_auto_reconnect(id, true);

        let (handle, calls) = spawn_loop(cm.clone(), gate.clone());
        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0, "Connecting is not retried");
        assert_eq!(status(&cm, &id), "Connecting");
        handle.abort();

        record_uvc_resolve_failure(&cm, &id, 0);
        assert_eq!(status(&cm, &id), "Error");

        let (handle, calls) = spawn_loop(cm.clone(), gate.clone());
        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "Error is eligible on the next pass"
        );
        assert_eq!(status(&cm, &id), "Connected");
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn capture_failure_uvc_absent_stays_error_until_device_returns() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        {
            let mut cam = cm.read().unwrap().get_camera(&id).unwrap().clone();
            cam.video.protocol = "Uvc".into();
            cam.uvc.device_name = "OBSBOT Tiny 2".into();
            cam.uvc.device_index = 2;
            cam.control.protocol = CameraProtocol::ObsbotOsc;
            cam.control.uvc_device_name = "not-video-identity".into();
            cam.control.uvc_device_index = 9;
            cam.status = CameraConnectionStatus::Disconnected;
            cm.write().unwrap().update_camera(cam).unwrap();
        }
        let id_str = id.to_string();
        let (s, ring, _cancel) = session();
        vm.write().unwrap().insert(id_str.clone(), s);
        commit_streaming(&cm, &gate, &id);
        assert!(apply_capture_failure(&vm, &cm, &id_str, &ring));
        assert_eq!(status(&cm, &id), "Error");
        assert!(gate.auto_reconnect(&id));

        let present = std::sync::Arc::new(AtomicBool::new(false));
        let flag = present.clone();
        let probes = std::sync::Arc::new(AtomicUsize::new(0));
        let checks = std::sync::Arc::new(AtomicUsize::new(0));
        let seen = std::sync::Arc::new(Mutex::new(Vec::<(String, u32)>::new()));
        let changes = std::sync::Arc::new(Mutex::new(Vec::<(uuid::Uuid, String)>::new()));
        let (p, c, sn, ch) = (
            probes.clone(),
            checks.clone(),
            seen.clone(),
            changes.clone(),
        );
        let handle = tokio::spawn(CameraManager::reconnect_loop_with_video(
            cm.clone(),
            gate.clone(),
            move |_| {
                p.fetch_add(1, Ordering::SeqCst);
                async { Ok::<String, AppError>("ok".to_string()) }
            },
            move |name, index| {
                c.fetch_add(1, Ordering::SeqCst);
                sn.lock().unwrap().push((name, index));
                let found = flag.load(Ordering::SeqCst);
                async move { found }
            },
            move |cam_id, st| ch.lock().unwrap().push((cam_id, format!("{st:?}"))),
        ));

        tokio::time::sleep(Duration::from_millis(4_900)).await;
        assert_eq!(probes.load(Ordering::SeqCst), 0, "still the 5s backoff");

        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(probes.load(Ordering::SeqCst), 1, "control probe ran");
        assert_eq!(checks.load(Ordering::SeqCst), 1);
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            [("OBSBOT Tiny 2".to_string(), 2)]
        );
        assert_eq!(status(&cm, &id), "Error");
        assert!(
            changes.lock().unwrap().is_empty(),
            "absent video does not emit Connected"
        );

        present.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(status(&cm, &id), "Connected");
        assert_eq!(
            *changes.lock().unwrap(),
            vec![(id, "Connected".to_string())]
        );

        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(
            probes.load(Ordering::SeqCst),
            2,
            "Connected cam is not re-probed"
        );
        assert_eq!(checks.load(Ordering::SeqCst), 2);
        assert_eq!(changes.lock().unwrap().len(), 1, "Error→Connected once");
        handle.abort();
    }

    fn sample_frame(camera_id: &str) -> FramePacket {
        FramePacket {
            camera_id: camera_id.to_string(),
            width: 4,
            height: 2,
            format: crate::video::frame::PixelFormat::Jpeg,
            timestamp_ms: 7,
            data: vec![9, 8, 7],
        }
    }

    type RecordedFrames = Arc<Mutex<Vec<Vec<u8>>>>;

    fn recording_channel() -> (Channel<Vec<u8>>, RecordedFrames) {
        let got = Arc::new(Mutex::new(Vec::new()));
        let slot = Arc::clone(&got);
        let channel = Channel::new(move |body| {
            let bytes = match body {
                tauri::ipc::InvokeResponseBody::Raw(bytes) => bytes,
                tauri::ipc::InvokeResponseBody::Json(text) => text.into_bytes(),
            };
            slot.lock().expect("frame record").push(bytes);
            Ok(())
        });
        (channel, got)
    }

    #[test]
    fn two_subscribers_both_receive_same_frame() {
        let camera_id = "cam-1";
        let (mut session, ring, _pump) = session();
        let (ch_a, got_a) = recording_channel();
        let (ch_b, got_b) = recording_channel();
        session.subscribe(ch_a, "main");
        session.subscribe(ch_b, "main");
        ring.push(sample_frame(camera_id));
        pump_once(&ring, &session.subscribers, camera_id);
        let a = got_a.lock().unwrap().clone();
        let b = got_b.lock().unwrap().clone();
        assert_eq!(a.len(), 1, "first subscriber got the frame");
        assert_eq!(a, b, "both subscribers got the same wire bytes");
        assert!(
            ring.take().is_none(),
            "the ring hands the frame to one pump"
        );
    }

    #[test]
    fn second_start_video_does_not_cancel_first_subscriber() {
        let (mut session, ring, pump) = session();
        let (ch_a, got_a) = recording_channel();
        let (lease_a, start_pump) = session.subscribe(ch_a, "main");
        let cancel_a = session.subscriber_cancel(&lease_a).unwrap();
        let (ch_b, got_b) = recording_channel();
        let (lease_b, start_again) = session.subscribe(ch_b, "main");
        assert!(start_pump, "the first subscriber starts the single pump");
        assert!(
            !start_again,
            "a second start_video does not spawn another pump"
        );
        assert_ne!(lease_a, lease_b);
        assert!(
            !cancel_a.load(Ordering::SeqCst),
            "the first subscriber stays live"
        );
        assert!(!pump.load(Ordering::SeqCst));
        ring.push(sample_frame("cam-1"));
        pump_once(&ring, &session.subscribers, "cam-1");
        assert_eq!(got_a.lock().unwrap().len(), 1);
        assert_eq!(got_a.lock().unwrap().clone(), *got_b.lock().unwrap());
    }

    #[test]
    fn stop_video_removes_only_its_subscriber_and_keeps_session() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut session, count) = counting_session();
        let (ch_a, got_a) = recording_channel();
        let (ch_b, got_b) = recording_channel();
        let lease_a = session.subscribe(ch_a, "main").0;
        let lease_b = session.subscribe(ch_b, "main").0;
        let cancel_b = session.subscriber_cancel(&lease_b).unwrap();
        let ring = session.latest.clone();
        vm.write().unwrap().insert(id_str.clone(), session);
        commit_streaming(&cm, &gate, &id);

        assert!(is_already_pending(&begin_soft_stop(
            &vm, &pending, &id_str, &lease_a
        )));
        assert!(pending.lock().unwrap().is_empty());
        assert!(vm.read().unwrap().contains(&id_str));
        assert_eq!(count.load(Ordering::SeqCst), 0, "capture stays open");
        assert!(!cancel_b.load(Ordering::SeqCst));
        let subs = {
            let mut v = vm.write().unwrap();
            let session = v.get_mut(&id_str).unwrap();
            assert_eq!(session.subscriber_leases(), vec![lease_b]);
            Arc::clone(&session.subscribers)
        };
        ring.push(sample_frame(&id_str));
        pump_once(&ring, &subs, &id_str);
        assert!(got_a.lock().unwrap().is_empty());
        assert_eq!(got_b.lock().unwrap().len(), 1);
        assert_eq!(status(&cm, &id), "Streaming");
    }

    #[test]
    fn last_subscriber_stop_arms_soft_stop() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut session, count) = counting_session();
        let lease = hold(&mut session);
        vm.write().unwrap().insert(id_str.clone(), session);
        commit_streaming(&cm, &gate, &id);

        let first = begin_soft_stop(&vm, &pending, &id_str, &lease);
        assert!(is_scheduled(&first));
        assert!(
            vm.read().unwrap().contains(&id_str),
            "grace keeps the session"
        );
        assert_eq!(count.load(Ordering::SeqCst), 0);
        {
            let mut v = vm.write().unwrap();
            let session = v.get_mut(&id_str).unwrap();
            assert_eq!(session.subscriber_count(), 0);
            assert!(session.closing_lease_is(&lease));
        }
        take_pending_if(&pending, &id_str, &lease);
        assert!(finish_soft_stop(&vm, &cm, &id_str, &lease));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(!vm.read().unwrap().contains(&id_str));
        assert_eq!(status(&cm, &id), "Connected");
    }

    #[test]
    fn disconnect_cancels_all_subscribers() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::state::AppState {
            camera_manager: Arc::new(RwLock::new(CameraManager::new(dir.path().to_path_buf()))),
            ..crate::state::AppState::default()
        };
        let id = {
            let mut src = CameraSource {
                id: uuid::Uuid::new_v4(),
                source_name: "Cam".into(),
                ..Default::default()
            };
            src.video.protocol = "None".into();
            let id = src.id;
            state
                .camera_manager
                .write()
                .unwrap()
                .add_camera(src)
                .unwrap();
            id
        };
        let (mut session, count) = counting_session();
        let lease_a = hold(&mut session);
        let lease_b = hold(&mut session);
        let cancel_a = session.subscriber_cancel(&lease_a).unwrap();
        let cancel_b = session.subscriber_cancel(&lease_b).unwrap();
        let pump = session.pump_cancel.clone();
        state
            .video_manager
            .write()
            .unwrap()
            .insert(id.to_string(), session);

        crate::commands::camera_commands::apply_user_disconnect(&state, &id.to_string()).unwrap();

        assert!(cancel_a.load(Ordering::SeqCst));
        assert!(cancel_b.load(Ordering::SeqCst));
        assert!(pump.load(Ordering::SeqCst));
        assert!(!state
            .video_manager
            .read()
            .unwrap()
            .contains(&id.to_string()));
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "disconnect stops the capture"
        );
        assert_eq!(status(&state.camera_manager, &id), "Disconnected");
    }

    #[test]
    fn popout_close_releases_only_its_subscribers() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut session, count) = counting_session();
        let main_lease = hold(&mut session);
        let (popout_lease, _) = session.subscribe(silent_channel(), "popout");
        let popout_cancel = session.subscriber_cancel(&popout_lease).unwrap();
        vm.write().unwrap().insert(id_str.clone(), session);
        commit_streaming(&cm, &gate, &id);

        let armed = release_window_subscribers_in(&vm, &pending, "popout");

        assert!(armed.is_empty(), "main still watches: no soft-stop");
        assert!(pending.lock().unwrap().is_empty());
        assert!(popout_cancel.load(Ordering::SeqCst));
        assert_eq!(
            vm.write()
                .unwrap()
                .get_mut(&id_str)
                .unwrap()
                .subscriber_leases(),
            vec![main_lease.clone()]
        );
        assert_eq!(count.load(Ordering::SeqCst), 0, "capture stays open");
        assert!(is_scheduled(&begin_soft_stop(
            &vm,
            &pending,
            &id_str,
            &main_lease
        )));
    }

    #[test]
    fn popout_close_as_last_viewer_arms_soft_stop() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut session, count) = counting_session();
        let (lease, _) = session.subscribe(silent_channel(), "popout");
        vm.write().unwrap().insert(id_str.clone(), session);
        commit_streaming(&cm, &gate, &id);

        let armed = release_window_subscribers_in(&vm, &pending, "popout");

        assert_eq!(armed.len(), 1);
        assert_eq!(armed[0].1, lease);
        take_pending_if(&pending, &id_str, &lease);
        assert!(finish_soft_stop(&vm, &cm, &id_str, &lease));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(!vm.read().unwrap().contains(&id_str));
        assert_eq!(status(&cm, &id), "Connected");
    }

    #[test]
    fn failed_send_keeps_lease_stoppable() {
        let (cm, vm, gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let pending: PendingStops = Mutex::new(HashMap::new());
        let id_str = id.to_string();
        let (mut session, _count) = counting_session();
        let failing: Channel<Vec<u8>> =
            Channel::new(|_| Err(tauri::Error::AssetNotFound("gone".into())));
        let (lease, _) = session.subscribe(failing, "main");
        let ring = session.latest.clone();
        let subs = Arc::clone(&session.subscribers);
        vm.write().unwrap().insert(id_str.clone(), session);
        commit_streaming(&cm, &gate, &id);

        ring.push(sample_frame(&id_str));
        pump_once(&ring, &subs, &id_str);

        assert!(
            is_scheduled(&begin_soft_stop(&vm, &pending, &id_str, &lease)),
            "a failed send must not orphan the session"
        );
    }

    fn preview_counting_session() -> (
        VideoSession,
        Arc<RingBuffer1<FramePacket>>,
        Arc<AtomicUsize>,
    ) {
        let count = Arc::new(AtomicUsize::new(0));
        let ring = Arc::new(RingBuffer1::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let session = VideoSession::new(
            Box::new(CountingSource(count.clone())),
            ring.clone(),
            cancel,
        );
        (session, ring, count)
    }

    #[test]
    fn stale_preview_token_does_not_stop_newer_preview() {
        let vm = RwLock::new(VideoManager::new());
        let active = AtomicU64::new(0);
        let next = AtomicU64::new(1);

        let (first, _, first_stops) = preview_counting_session();
        vm.write()
            .unwrap()
            .insert(PREVIEW_SESSION_ID.to_string(), first);
        let token1 = mint_preview_token(&active, &next);

        let taken_old = vm.write().unwrap().remove(PREVIEW_SESSION_ID);
        stop_taken_session(taken_old);
        assert_eq!(first_stops.load(Ordering::SeqCst), 1);

        let (second, _, second_stops) = preview_counting_session();
        vm.write()
            .unwrap()
            .insert(PREVIEW_SESSION_ID.to_string(), second);
        let token2 = mint_preview_token(&active, &next);
        assert_ne!(token1, token2);

        assert!(take_preview_if_token_matches(&vm, &active, Some(token1)).is_none());
        assert!(vm.read().unwrap().contains(PREVIEW_SESSION_ID));
        assert_eq!(second_stops.load(Ordering::SeqCst), 0);

        let matched = take_preview_if_token_matches(&vm, &active, Some(token2));
        assert!(matched.is_some());
        stop_taken_session(matched);
        assert_eq!(second_stops.load(Ordering::SeqCst), 1);
        assert!(!vm.read().unwrap().contains(PREVIEW_SESSION_ID));

        let (third, _, third_stops) = preview_counting_session();
        vm.write()
            .unwrap()
            .insert(PREVIEW_SESSION_ID.to_string(), third);
        let _token3 = mint_preview_token(&active, &next);
        let fallback = take_preview_if_token_matches(&vm, &active, None);
        assert!(fallback.is_some());
        stop_taken_session(fallback);
        assert_eq!(third_stops.load(Ordering::SeqCst), 1);
        assert!(!vm.read().unwrap().contains(PREVIEW_SESSION_ID));
    }

    #[tokio::test]
    async fn preview_timeout_stops_capture() {
        let vm = RwLock::new(VideoManager::new());
        let active = AtomicU64::new(0);
        let next = AtomicU64::new(1);
        let (session, ring, stops) = preview_counting_session();
        let cancel = session.pump_cancel.clone();
        vm.write()
            .unwrap()
            .insert(PREVIEW_SESSION_ID.to_string(), session);
        let token = mint_preview_token(&active, &next);

        let exit = run_preview_forwarder(
            None,
            ring,
            cancel,
            silent_channel(),
            Duration::from_millis(40),
        )
        .await;
        assert_eq!(exit, PreviewForwarderExit::Timeout);
        assert!(preview_timeout_should_stop_capture(exit));

        let taken = take_preview_if_token_matches(&vm, &active, Some(token));
        assert!(taken.is_some());
        stop_taken_session(taken);
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        assert!(!vm.read().unwrap().contains(PREVIEW_SESSION_ID));
    }

    fn uvc_camera(name: &str, device: &str, index: u32) -> CameraSource {
        let mut src = CameraSource {
            id: uuid::Uuid::new_v4(),
            source_name: name.into(),
            ..Default::default()
        };
        src.video.protocol = "uvc".into();
        src.uvc.device_name = device.into();
        src.uvc.device_index = index;
        src
    }

    #[test]
    fn preview_rejects_uvc_device_already_in_use() {
        let live = uvc_camera("Hero", "OBSBOT Tiny", 0);
        let mut vm = VideoManager::new();
        let (session, _, _) = preview_counting_session();
        vm.insert(live.id.to_string(), session);

        let conflict =
            uvc_device_in_use_by(&vm, std::slice::from_ref(&live), "OBSBOT Tiny", 0, None);
        assert_eq!(conflict.as_deref(), Some("Hero"));

        let free = uvc_device_in_use_by(&vm, &[live], "Other Cam", 1, None);
        assert!(free.is_none());
    }

    struct ProbeOpenSource {
        vm: Arc<RwLock<VideoManager>>,
        unlocked_during_start: Arc<AtomicBool>,
        unlocked_during_stop: Arc<AtomicBool>,
        stops: Arc<AtomicUsize>,
        started: Arc<AtomicBool>,
    }

    impl VideoSource for ProbeOpenSource {
        fn start(&mut self) -> Result<(), AppError> {
            self.unlocked_during_start
                .store(self.vm.try_write().is_ok(), Ordering::SeqCst);
            self.started.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(40));
            Ok(())
        }
        fn stop(&mut self) -> Result<(), AppError> {
            self.unlocked_during_stop
                .store(self.vm.try_write().is_ok(), Ordering::SeqCst);
            self.stops.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn configure(&mut self, _config: crate::models::VideoSourceConfig) -> Result<(), AppError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn start_open_releases_lock_and_honors_disconnect_epoch() {
        let (cm, vm, _gate, id, _dir) = setup(CameraConnectionStatus::Connecting);
        let id_str = id.to_string();
        let epoch = cm.read().unwrap().user_disconnect_epoch(&id);
        let unlocked_start = Arc::new(AtomicBool::new(false));
        let unlocked_stop = Arc::new(AtomicBool::new(false));
        let stops = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(AtomicBool::new(false));
        let ring = Arc::new(RingBuffer1::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let session = VideoSession::new(
            Box::new(ProbeOpenSource {
                vm: Arc::clone(&vm),
                unlocked_during_start: Arc::clone(&unlocked_start),
                unlocked_during_stop: Arc::clone(&unlocked_stop),
                stops: Arc::clone(&stops),
                started: Arc::clone(&started),
            }),
            ring,
            cancel,
        );

        let vm_open = Arc::clone(&vm);
        let opener = tokio::spawn(async move { start_session_off_runtime(session).await });
        let wait_started = Arc::clone(&started);
        tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !wait_started.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        })
        .await
        .unwrap();
        assert!(started.load(Ordering::SeqCst), "open thread entered start");
        cm.write().unwrap().mark_user_disconnected(&id);

        let opened = match opener.await.unwrap() {
            Ok(session) => session,
            Err(_) => panic!("open succeeds"),
        };
        assert!(
            unlocked_start.load(Ordering::SeqCst),
            "blocking open must not hold video_manager write lock"
        );

        match commit_opened_session(&vm_open, &cm, &id_str, &id, epoch, opened) {
            Ok(()) => panic!("disconnected start must not insert"),
            Err(unused) => {
                stop_taken_session(Some(unused));
            }
        }
        assert!(
            unlocked_stop.load(Ordering::SeqCst),
            "stop after cancelled open must not hold video_manager write lock"
        );
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        assert!(!vm.read().unwrap().contains(&id_str));
        assert!(start_cancelled(&cm, &id, epoch));
    }

    #[test]
    fn nested_busy_acquire_does_not_clear_outer_try_acquire() {
        let id = format!("busy-nested-{}", uuid::Uuid::new_v4());
        let outer = VideoBusyGuard::try_acquire(&id).expect("outer try_acquire");
        {
            let _inner = VideoBusyGuard::acquire(&id);
            assert!(video_session_is_busy(&id));
            assert!(
                VideoBusyGuard::try_acquire(&id).is_none(),
                "nested hold keeps the id busy"
            );
        }
        assert!(
            video_session_is_busy(&id),
            "dropping a nested acquire must not clear the outer try_acquire"
        );
        drop(outer);
        assert!(!video_session_is_busy(&id));

        fn early_return(id: &str) -> Result<(), &'static str> {
            let _busy = VideoBusyGuard::acquire(id);
            Err("boom")?;
            Ok(())
        }
        assert!(early_return(&id).is_err());
        assert!(
            !video_session_is_busy(&id),
            "? / early return must release the busy hold on drop"
        );
    }

    // ── Per-lease quality ──
    #[derive(Default)]
    struct RecordedQuality {
        res: Option<(u32, u32)>,
        mode: Option<CaptureMode>,
    }

    struct RecordingSource(Arc<Mutex<RecordedQuality>>);

    impl VideoSource for RecordingSource {
        fn start(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn stop(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn configure(&mut self, _config: crate::models::VideoSourceConfig) -> Result<(), AppError> {
            Ok(())
        }
        fn set_desired_resolution(&mut self, width: u32, height: u32) -> Result<(), AppError> {
            self.0.lock().unwrap().res = Some((width, height));
            Ok(())
        }
        fn set_mode(&mut self, mode: CaptureMode) -> Result<(), AppError> {
            self.0.lock().unwrap().mode = Some(mode);
            Ok(())
        }
    }

    fn recording_session() -> (VideoSession, Arc<Mutex<RecordedQuality>>) {
        let rec = Arc::new(Mutex::new(RecordedQuality::default()));
        let session = VideoSession::new(
            Box::new(RecordingSource(Arc::clone(&rec))),
            Arc::new(RingBuffer1::new()),
            Arc::new(AtomicBool::new(false)),
        );
        (session, rec)
    }

    fn served(rec: &Arc<Mutex<RecordedQuality>>) -> (Option<(u32, u32)>, bool) {
        let g = rec.lock().unwrap();
        (g.res, matches!(g.mode, Some(CaptureMode::Live)))
    }

    fn mode_is_thumbnail(rec: &Arc<Mutex<RecordedQuality>>) -> bool {
        matches!(rec.lock().unwrap().mode, Some(CaptureMode::Thumbnail))
    }

    fn request(
        cam: &str,
        session: &mut VideoSession,
        lease: &VideoLease,
        res: (u32, u32),
        mode: CaptureMode,
    ) {
        let key = lease_key(lease);
        record_desired(cam, session, Some(&key), res.0, res.1);
        record_mode(cam, session, Some(&key), mode);
    }

    #[test]
    fn per_lease_two_subscribers_serve_max_resolution_and_live() {
        let cam = "plq-two-subs";
        let (mut session, rec) = recording_session();
        let (a, _) = session.subscribe(silent_channel(), "main");
        let (b, _) = session.subscribe(silent_channel(), "popout");
        request(cam, &mut session, &a, (640, 360), CaptureMode::Thumbnail);
        request(cam, &mut session, &b, (1280, 720), CaptureMode::Live);
        assert_eq!(served(&rec), (Some((1280, 720)), true));
        forget_camera_requests(cam);
    }

    #[test]
    fn per_lease_release_of_live_subscriber_drops_back() {
        let cam = "plq-release";
        let (mut session, rec) = recording_session();
        let (a, _) = session.subscribe(silent_channel(), "main");
        let (b, _) = session.subscribe(silent_channel(), "popout");
        request(cam, &mut session, &a, (640, 360), CaptureMode::Thumbnail);
        request(cam, &mut session, &b, (1280, 720), CaptureMode::Live);
        assert_eq!(session.unsubscribe(&b), Some(1));
        apply_aggregate(cam, &mut session);
        assert_eq!(served(&rec).0, Some((640, 360)));
        assert!(mode_is_thumbnail(&rec));
        forget_camera_requests(cam);
    }

    #[test]
    fn per_lease_lowering_one_keeps_higher_request_of_other() {
        let cam = "plq-lower";
        let (mut session, rec) = recording_session();
        let (a, _) = session.subscribe(silent_channel(), "main");
        let (b, _) = session.subscribe(silent_channel(), "popout");
        request(cam, &mut session, &a, (1280, 720), CaptureMode::Live);
        request(cam, &mut session, &b, (1920, 1080), CaptureMode::Live);
        let bk = lease_key(&b);
        record_desired(cam, &mut session, Some(&bk), 640, 360);
        assert_eq!(served(&rec).0, Some((1280, 720)));
        forget_camera_requests(cam);
    }

    #[test]
    fn per_lease_omitted_lease_uses_sole_subscriber_and_shared_fallback() {
        let cam = "plq-omitted";
        let (mut session, rec) = recording_session();
        let (a, _) = session.subscribe(silent_channel(), "main");
        // Sole subscriber: omitted lease is attributed to it, so its release drops it.
        record_desired(cam, &mut session, None, 1280, 720);
        record_mode(cam, &mut session, None, CaptureMode::Live);
        assert_eq!(served(&rec), (Some((1280, 720)), true));
        let (b, _) = session.subscribe(silent_channel(), "popout");
        // Two subscribers, omitted lease: shared fallback key, still aggregated.
        record_desired(cam, &mut session, None, 640, 360);
        record_mode(cam, &mut session, None, CaptureMode::Thumbnail);
        assert_eq!(served(&rec), (Some((1280, 720)), true));
        assert_eq!(session.unsubscribe(&a), Some(1));
        apply_aggregate(cam, &mut session);
        // A's own request is gone; the shared fallback (640x360 Thumbnail) remains.
        assert_eq!(served(&rec).0, Some((640, 360)));
        assert!(mode_is_thumbnail(&rec));
        let _ = b;
        forget_camera_requests(cam);
    }

    #[test]
    fn per_lease_replaced_session_does_not_inherit_requests() {
        let cam = "plq-replaced";
        let (mut old, _) = recording_session();
        let (a, _) = old.subscribe(silent_channel(), "main");
        request(cam, &mut old, &a, (1920, 1080), CaptureMode::Live);
        let (mut new, rec) = recording_session();
        let (_b, _) = new.subscribe(silent_channel(), "main");
        apply_aggregate(cam, &mut new);
        assert_eq!(served(&rec), (None, false));
        forget_camera_requests(cam);
    }

    #[test]
    fn per_lease_departed_lease_id_is_ignored() {
        let cam = "plq-departed";
        let (mut session, rec) = recording_session();
        let (a, _) = session.subscribe(silent_channel(), "main");
        let (b, _) = session.subscribe(silent_channel(), "popout");
        request(cam, &mut session, &a, (640, 360), CaptureMode::Thumbnail);
        request(cam, &mut session, &b, (1280, 720), CaptureMode::Live);
        assert_eq!(session.unsubscribe(&b), Some(1));
        apply_aggregate(cam, &mut session);
        // Late updates from the departed lease must not land on the shared key.
        let bk = lease_key(&b);
        record_desired(cam, &mut session, Some(&bk), 1920, 1080);
        record_mode(cam, &mut session, Some(&bk), CaptureMode::Live);
        assert_eq!(served(&rec).0, Some((640, 360)));
        assert!(mode_is_thumbnail(&rec));
        // Unknown lease id with several subscribers is ignored too.
        let (c, _) = session.subscribe(silent_channel(), "popout");
        record_desired(cam, &mut session, Some("vl-unknown"), 3840, 2160);
        record_mode(cam, &mut session, Some("vl-unknown"), CaptureMode::Live);
        assert_eq!(served(&rec).0, Some((640, 360)));
        assert!(mode_is_thumbnail(&rec));
        let _ = c;
        forget_camera_requests(cam);
    }

    // Multi-thread so the test can observe a save that blocks its task.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn uvc_start_save_releases_camera_manager_lock() {
        let (cm, _vm, _gate, id, dir) = setup(CameraConnectionStatus::Disconnected);
        let (started_tx, started_rx) = oneshot::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let entered_tx = Mutex::new(Some(started_tx));
        let release_rx = Mutex::new(release_rx);
        let first = Arc::new(AtomicBool::new(true));
        let written = Arc::new(Mutex::new(Vec::<String>::new()));
        let timed_out = Arc::new(AtomicBool::new(false));
        let timed_out_writer = Arc::clone(&timed_out);
        let first_writer = Arc::clone(&first);
        let written_writer = Arc::clone(&written);
        cm.write().unwrap().set_save_writer(move |path, content| {
            written_writer.lock().unwrap().push(content.to_string());
            if first_writer.swap(false, Ordering::SeqCst) {
                if let Some(tx) = entered_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                if release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .is_err()
                {
                    timed_out_writer.store(true, Ordering::SeqCst);
                }
            }
            crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
        });

        let task = {
            let cm = Arc::clone(&cm);
            tokio::spawn(async move {
                persist_resolved_uvc(&cm, &id, (0, ""), 0, 0, "Resolved One".into()).await
            })
        };

        tokio::time::timeout(Duration::from_secs(5), started_rx)
            .await
            .expect("save did not start")
            .expect("started signal");

        let readable = cm.try_read().is_ok();
        let writable = cm.try_write().is_ok();
        let newer = if writable {
            let mut newer_cam = cm.read().unwrap().get_camera(&id).unwrap().clone();
            newer_cam.uvc.device_name = "Resolved Two".into();
            cm.write().unwrap().update_camera_deferred(newer_cam).ok()
        } else {
            None
        };

        let _ = release_tx.send(());
        let report = task.await.unwrap();

        assert!(
            !timed_out.load(Ordering::SeqCst),
            "save timed out before the test released it"
        );
        assert!(
            readable,
            "camera manager read lock must be free during save"
        );
        assert!(
            writable,
            "camera manager write lock must be free during save"
        );
        assert!(
            matches!(report, Some(crate::services::PersistReport::Saved)),
            "unexpected report: {report:?}"
        );
        assert!(
            written.lock().unwrap()[0].contains("Resolved One"),
            "writer captures resolved snapshot"
        );

        let newer = newer.expect("newer snapshot taken while save was blocked");
        let newer_report = newer.save_blocking().await.unwrap();
        assert!(matches!(
            newer_report,
            crate::services::PersistReport::Saved
        ));
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            loaded.get_camera(&id).unwrap().uvc.device_name,
            "Resolved Two"
        );
    }

    #[tokio::test]
    async fn uvc_start_save_reports_failure_and_skips_missing_camera() {
        let (cm, _vm, _gate, id, _dir) = setup(CameraConnectionStatus::Disconnected);
        let writes = Arc::new(AtomicUsize::new(0));
        let writes_writer = Arc::clone(&writes);
        cm.write().unwrap().set_save_writer(move |_, _| {
            writes_writer.fetch_add(1, Ordering::SeqCst);
            Err("disk full".into())
        });

        let report = persist_resolved_uvc(&cm, &id, (0, ""), 0, 0, "Unwritable".into()).await;
        match report {
            Some(crate::services::PersistReport::Failed { message }) => {
                assert!(message.contains("disk full"), "message: {message}");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
        assert_eq!(
            cm.read().unwrap().get_camera(&id).unwrap().uvc.device_name,
            "Unwritable",
            "in-memory change stands after a failed save"
        );
        assert_eq!(writes.load(Ordering::SeqCst), 1);

        let missing = uuid::Uuid::new_v4();
        assert!(
            persist_resolved_uvc(&cm, &missing, (0, ""), 0, 0, "Missing".into())
                .await
                .is_none()
        );
        assert_eq!(
            writes.load(Ordering::SeqCst),
            1,
            "missing camera must not save"
        );
    }

    #[tokio::test]
    async fn uvc_start_preserves_edits_made_during_slow_device_open() {
        let (cm, _vm, _gate, id, dir) = setup(CameraConnectionStatus::Disconnected);
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let task = {
            let cm = Arc::clone(&cm);
            tokio::spawn(async move {
                let _ = release_rx.await;
                persist_resolved_uvc(&cm, &id, (0, ""), 0, 7, "Resolved Camera".into()).await
            })
        };

        let snapshot = {
            let mut guard = cm.write().unwrap();
            let mut edited = guard.get_camera(&id).unwrap().clone();
            edited.source_name = "Edited Camera".into();
            edited.control.ip_address = "10.9.8.7".into();
            edited.control.port = 5678;
            edited.uvc.width = 1280;
            guard.update_camera_deferred(edited).unwrap()
        };
        snapshot.save_blocking().await.unwrap();

        let _ = release_tx.send(());
        let report = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("persist task timed out")
            .unwrap();
        assert!(
            matches!(report, Some(crate::services::PersistReport::Saved)),
            "unexpected report: {report:?}"
        );

        let check = |camera: &CameraSource| {
            assert_eq!(camera.source_name, "Edited Camera");
            assert_eq!(camera.control.ip_address, "10.9.8.7");
            assert_eq!(camera.control.port, 5678);
            assert_eq!(camera.uvc.width, 1280);
            assert_eq!(camera.uvc.device_index, 7);
            assert_eq!(camera.uvc.device_name, "Resolved Camera");
        };
        let in_memory = cm.read().unwrap().get_camera(&id).unwrap().clone();
        check(&in_memory);
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        check(loaded.get_camera(&id).unwrap());
    }

    #[tokio::test]
    async fn uvc_start_deleted_camera_is_not_recreated() {
        let (cm, _vm, _gate, id, dir) = setup(CameraConnectionStatus::Disconnected);
        let writes = Arc::new(AtomicUsize::new(0));
        let writes_writer = Arc::clone(&writes);
        cm.write().unwrap().set_save_writer(move |path, content| {
            writes_writer.fetch_add(1, Ordering::SeqCst);
            crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
        });
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let task = {
            let cm = Arc::clone(&cm);
            tokio::spawn(async move {
                let _ = release_rx.await;
                persist_resolved_uvc(&cm, &id, (0, ""), 0, 3, "Resolved Camera".into()).await
            })
        };

        let (_, snapshot) = cm.write().unwrap().remove_camera_deferred(&id).unwrap();
        snapshot.save_blocking().await.unwrap();
        let writes_after_delete = writes.load(Ordering::SeqCst);

        let _ = release_tx.send(());
        let report = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("persist task timed out")
            .unwrap();
        assert!(report.is_none());
        assert_eq!(
            writes.load(Ordering::SeqCst),
            writes_after_delete,
            "deleted camera must not trigger another save"
        );
        assert!(cm.read().unwrap().get_camera(&id).is_none());
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert!(loaded.get_camera(&id).is_none());
    }

    #[tokio::test]
    async fn uvc_start_persist_keeps_device_edit_made_during_resolve() {
        let (cm, _vm, _gate, id, dir) = setup(CameraConnectionStatus::Disconnected);
        let writes = Arc::new(AtomicUsize::new(0));
        let writes_writer = Arc::clone(&writes);
        cm.write().unwrap().set_save_writer(move |path, content| {
            writes_writer.fetch_add(1, Ordering::SeqCst);
            crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
        });

        let original = (0u32, "".to_string());
        let epoch = cm.read().unwrap().user_disconnect_epoch(&id);
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let task = {
            let cm = Arc::clone(&cm);
            let original_name = original.1.clone();
            tokio::spawn(async move {
                let _ = release_rx.await;
                persist_resolved_uvc(
                    &cm,
                    &id,
                    (original.0, original_name.as_str()),
                    epoch,
                    7,
                    "Resolved Camera".into(),
                )
                .await
            })
        };

        let snapshot = {
            let mut guard = cm.write().unwrap();
            let mut edited = guard.get_camera(&id).unwrap().clone();
            edited.uvc.device_name = "User Picked Cam".into();
            edited.uvc.device_index = 4;
            guard.update_camera_deferred(edited).unwrap()
        };
        snapshot.save_blocking().await.unwrap();
        let writes_after_user_save = writes.load(Ordering::SeqCst);
        assert_eq!(writes_after_user_save, 1);

        let _ = release_tx.send(());
        let report = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("persist task timed out")
            .unwrap();
        assert!(report.is_none());
        assert_eq!(
            writes.load(Ordering::SeqCst),
            writes_after_user_save,
            "resolve must not write when user changed device"
        );

        let in_memory = cm.read().unwrap().get_camera(&id).unwrap().clone();
        assert_eq!(in_memory.uvc.device_name, "User Picked Cam");
        assert_eq!(in_memory.uvc.device_index, 4);
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            loaded.get_camera(&id).unwrap().uvc.device_name,
            "User Picked Cam"
        );
        assert_eq!(loaded.get_camera(&id).unwrap().uvc.device_index, 4);
    }

    #[tokio::test]
    async fn uvc_start_persist_keeps_name_only_or_index_only_device_edit() {
        let (cm, _vm, _gate, id, dir) = setup(CameraConnectionStatus::Disconnected);
        let writes = Arc::new(AtomicUsize::new(0));
        let writes_writer = Arc::clone(&writes);
        cm.write().unwrap().set_save_writer(move |path, content| {
            writes_writer.fetch_add(1, Ordering::SeqCst);
            crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
        });

        // Name-only edit.
        let epoch = cm.read().unwrap().user_disconnect_epoch(&id);
        let save = {
            let mut guard = cm.write().unwrap();
            let mut edited = guard.get_camera(&id).unwrap().clone();
            edited.uvc.device_name = "User Name Only".into();
            guard.update_camera_deferred(edited).unwrap()
        };
        save.save_blocking().await.unwrap();
        let writes_after = writes.load(Ordering::SeqCst);
        let report =
            persist_resolved_uvc(&cm, &id, (0, ""), epoch, 7, "Resolved Camera".into()).await;
        assert!(report.is_none());
        assert_eq!(writes.load(Ordering::SeqCst), writes_after);
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            loaded.get_camera(&id).unwrap().uvc.device_name,
            "User Name Only"
        );
        assert_eq!(loaded.get_camera(&id).unwrap().uvc.device_index, 0);

        // Index-only edit.
        let (cm2, _vm2, _gate2, id2, dir2) = setup(CameraConnectionStatus::Disconnected);
        let writes2 = Arc::new(AtomicUsize::new(0));
        let writes2_writer = Arc::clone(&writes2);
        cm2.write().unwrap().set_save_writer(move |path, content| {
            writes2_writer.fetch_add(1, Ordering::SeqCst);
            crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
        });
        let epoch2 = cm2.read().unwrap().user_disconnect_epoch(&id2);
        let save2 = {
            let mut guard = cm2.write().unwrap();
            let mut edited = guard.get_camera(&id2).unwrap().clone();
            edited.uvc.device_index = 4;
            guard.update_camera_deferred(edited).unwrap()
        };
        save2.save_blocking().await.unwrap();
        let writes_after2 = writes2.load(Ordering::SeqCst);
        let report2 =
            persist_resolved_uvc(&cm2, &id2, (0, ""), epoch2, 7, "Resolved Camera".into()).await;
        assert!(report2.is_none());
        assert_eq!(writes2.load(Ordering::SeqCst), writes_after2);
        let loaded2 = CameraManager::load(dir2.path().to_path_buf()).unwrap();
        assert_eq!(loaded2.get_camera(&id2).unwrap().uvc.device_name, "");
        assert_eq!(loaded2.get_camera(&id2).unwrap().uvc.device_index, 4);
        let in_memory = cm2.read().unwrap();
        let camera = in_memory.get_camera(&id2).unwrap();
        assert_eq!(camera.uvc.device_name, "");
        assert_eq!(camera.uvc.device_index, 4);
    }

    #[tokio::test]
    async fn uvc_start_persist_skips_after_user_disconnect() {
        let (cm, _vm, _gate, id, dir) = setup(CameraConnectionStatus::Disconnected);
        let writes = Arc::new(AtomicUsize::new(0));
        let writes_writer = Arc::clone(&writes);
        cm.write().unwrap().set_save_writer(move |path, content| {
            writes_writer.fetch_add(1, Ordering::SeqCst);
            crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
        });

        // Establish known on-disk state.
        let save = {
            let mut guard = cm.write().unwrap();
            let cam = guard.get_camera(&id).unwrap().clone();
            guard.update_camera_deferred(cam).unwrap()
        };
        save.save_blocking().await.unwrap();
        let writes_after = writes.load(Ordering::SeqCst);

        let epoch = cm.read().unwrap().user_disconnect_epoch(&id);
        cm.write().unwrap().mark_user_disconnected(&id);
        let report =
            persist_resolved_uvc(&cm, &id, (0, ""), epoch, 7, "Resolved Camera".into()).await;
        assert!(report.is_none());
        assert_eq!(writes.load(Ordering::SeqCst), writes_after);
        let in_memory = cm.read().unwrap().get_camera(&id).unwrap().clone();
        assert_eq!(in_memory.uvc.device_name, "");
        assert_eq!(in_memory.uvc.device_index, 0);
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(loaded.get_camera(&id).unwrap().uvc.device_name, "");
        assert_eq!(loaded.get_camera(&id).unwrap().uvc.device_index, 0);
    }

    #[tokio::test]
    async fn uvc_start_persist_saves_renumbered_same_device() {
        let (cm, _vm, _gate, id, dir) = setup(CameraConnectionStatus::Disconnected);
        let writes = Arc::new(AtomicUsize::new(0));
        let writes_writer = Arc::clone(&writes);
        cm.write().unwrap().set_save_writer(move |path, content| {
            writes_writer.fetch_add(1, Ordering::SeqCst);
            crate::models::persist::write_atomic(path, content).map_err(|e| e.to_string())
        });

        let epoch = cm.read().unwrap().user_disconnect_epoch(&id);
        assert_eq!(status(&cm, &id), "Disconnected");
        let report =
            persist_resolved_uvc(&cm, &id, (0, ""), epoch, 7, "Resolved Camera".into()).await;
        assert!(
            matches!(report, Some(crate::services::PersistReport::Saved)),
            "unexpected report: {report:?}"
        );
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        let in_memory = cm.read().unwrap().get_camera(&id).unwrap().clone();
        assert_eq!(in_memory.uvc.device_name, "Resolved Camera");
        assert_eq!(in_memory.uvc.device_index, 7);
        assert_eq!(format!("{:?}", in_memory.status), "Disconnected");
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        let loaded_cam = loaded.get_camera(&id).unwrap();
        assert_eq!(loaded_cam.uvc.device_name, "Resolved Camera");
        assert_eq!(loaded_cam.uvc.device_index, 7);
    }
}
