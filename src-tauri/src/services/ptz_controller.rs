use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

use crate::models::{
    BezierParams, CameraConnectionStatus, CameraProtocol, CameraSource, ControllerProfile,
    CurveType, JoystickValues, VendorProfile,
};
use crate::services::camera_manager::CameraManager;
use crate::services::latency_window::LatencyWindow;
use crate::state::AppState;
use crate::transports::{CameraTransport, TransportFactory, TransportResult};

type JoinHandle = tauri::async_runtime::JoinHandle<()>;

const PTZ_LOOP_INTERVAL: Duration = Duration::from_millis(50);
/// Consecutive failed send ticks before the live control link is treated as dead.
///
/// 10 × [`PTZ_LOOP_INTERVAL`] (50 ms) ≈ 0.5 s while the stick is moving. Idle stops
/// are debounced (0.8 s, then 0.3 s), so a dead link at rest takes longer. Tunable:
/// the loop and the tests both read this const.
const PTZ_SEND_FAIL_LIMIT: u32 = 10;
/// First-failure log window. Same 5 s per camera as [`warn_transport_create_fail`].
const SEND_FAIL_WARN_INTERVAL: Duration = Duration::from_secs(5);
/// Log rolling dispatch p50/p95 every N sends (~5 s of continuous driving).
const DISPATCH_LOG_EVERY: u64 = 100;

/// Tick start (input snapshot) → transport send returned. Pure in-loop bookkeeping, no locks.
fn record_dispatch(window: &mut LatencyWindow, tick_start: Instant) {
    record_dispatch_elapsed(window, tick_start.elapsed());
}

fn record_dispatch_elapsed(window: &mut LatencyWindow, elapsed: Duration) {
    window.record(elapsed);
    if window.total() % DISPATCH_LOG_EVERY != 0 {
        return;
    }
    if let Some(s) = window.summary() {
        tracing::info!(
            target: "argus_ptz_lat",
            stage = "dispatch",
            n = s.n,
            p50_ms = s.p50_ms,
            p95_ms = s.p95_ms,
            max_ms = s.max_ms,
            total = window.total(),
            "PTZ input->send latency"
        );
    }
}

fn process_axis(
    raw: f64,
    invert: bool,
    dead_zone: f64,
    curve: CurveType,
    bezier: &BezierParams,
) -> f64 {
    let value = if invert { -raw } else { raw };
    if value.abs() < dead_zone {
        0.0
    } else {
        crate::services::curve_engine::apply_curve(value, curve, bezier.clone())
    }
}

/// Controller tilt -> PTZ command tilt. Input already follows the tilt sign contract (stick up = +,
/// see `input_service::tilt_from_source`); `invert_tilt` flips it exactly once.
pub(crate) fn controller_tilt(joystick_tilt: f64, profile: &ControllerProfile) -> f64 {
    process_axis(
        joystick_tilt,
        profile.invert_tilt,
        profile.tilt_dead_zone,
        profile.tilt_curve,
        &profile.tilt_bezier,
    )
}


fn is_trigger_axis_name(name: &str) -> bool {
    matches!(
        name.trim().replace(' ', "_").to_ascii_lowercase().as_str(),
        "lt" | "rt"
            | "l2"
            | "r2"
            | "zl"
            | "zr"
            | "brake"
            | "gas"
            | "accelerator"
            | "throttle"
            | "l2_trigger"
            | "r2_trigger"
            | "left_trigger"
            | "right_trigger"
    )
}

/// Fallback rest when vendor calibration is missing: triggers −1, sticks 0.
fn default_rest_for_axis_name(name: &str) -> f64 {
    if is_trigger_axis_name(name) {
        -1.0
    } else {
        0.0
    }
}

/// Map bipolar axis value to press amount [0, 1] relative to calibrated rest.
#[inline]
fn speed_axis_press_amount(raw: f64, rest: f64) -> f64 {
    let r = rest.clamp(-1.0, 1.0);
    let v = raw.clamp(-1.0, 1.0);
    let deflection = (v - r).abs();
    let max_deflection = (-1.0 - r).abs().max((1.0 - r).abs());
    if max_deflection <= f64::EPSILON {
        return 0.0;
    }
    (deflection / max_deflection).clamp(0.0, 1.0)
}

fn lookup_rest(rests: &HashMap<String, f64>, axis_name: &str) -> f64 {
    if axis_name.is_empty() {
        return 0.0;
    }
    if let Some(r) = rests.get(axis_name) {
        return *r;
    }
    let want = axis_name.trim().replace(' ', "_").to_ascii_lowercase();
    for (k, v) in rests {
        if k.trim().replace(' ', "_").to_ascii_lowercase() == want {
            return *v;
        }
    }
    default_rest_for_axis_name(axis_name)
}

/// Speed mult for pan/tilt or zoom — **exactly two sources**:
/// 1. `default_mult` — Main Cameras Speed slider (or 0.5 fallback)
/// 2. Controller speed axis — only when press is **above** dead zone (replaces default, does not multiply)
///
/// When the controller speed axis is in use and press is above the dead zone, the returned
/// mult is the clamped curve of press. Otherwise it is `default_mult`.
///
/// Then scaled by camera config only: `mult * camera_default_speed`.
fn resolve_speed_mult(
    speed_axis: &str,
    raw: f64,
    rests: &HashMap<String, f64>,
    dead_zone: f64,
    default_mult: f64,
    curve: CurveType,
    bezier: &BezierParams,
) -> f64 {
    let default_mult = default_mult.clamp(0.05, 1.0);
    if speed_axis.is_empty() {
        return default_mult;
    }
    let rest = lookup_rest(rests, speed_axis);
    let press = speed_axis_press_amount(raw, rest);
    if press <= dead_zone {
        default_mult
    } else {
        crate::services::curve_engine::apply_curve(press, curve, bezier.clone()).clamp(0.0, 1.0)
    }
}

fn derive_speed(
    profile: &ControllerProfile,
    joystick: &JoystickValues,
    camera_default_speed: f64,
    rests: &HashMap<String, f64>,
    ui_default_mult: f64,
) -> f64 {
    let mult = resolve_speed_mult(
        &profile.pan_tilt_speed_axis,
        joystick.pan_speed,
        rests,
        profile.pan_tilt_speed_dead_zone,
        ui_default_mult,
        profile.pan_tilt_speed_curve,
        &profile.pan_tilt_speed_bezier,
    );
    (mult * camera_default_speed.clamp(0.0, 1.0)).clamp(0.0, 1.0)
}

fn derive_zoom_speed(
    profile: &ControllerProfile,
    joystick: &JoystickValues,
    camera_default_speed: f64,
    rests: &HashMap<String, f64>,
    ui_default_mult: f64,
) -> f64 {
    let mult = resolve_speed_mult(
        &profile.zoom_speed_axis,
        joystick.zoom_speed,
        rests,
        profile.zoom_speed_dead_zone,
        ui_default_mult,
        profile.zoom_speed_curve,
        &profile.zoom_speed_bezier,
    );
    (mult * camera_default_speed.clamp(0.0, 1.0)).clamp(0.0, 1.0)
}

fn vid_pid_from_controller_id(controller_id: &str) -> String {
    let parts: Vec<&str> = controller_id.split(':').collect();
    if parts.len() >= 2 {
        let pid = if parts[1].len() > 4 {
            &parts[1][..4]
        } else {
            parts[1]
        };
        format!("{}:{}", parts[0], pid)
    } else {
        controller_id.to_string()
    }
}

fn vendor_profile_path(app: &AppHandle, vid_pid: &str) -> Option<PathBuf> {
    let mut dir = app.path().app_data_dir().ok()?;
    dir.push("controller-profiles");
    dir.push(format!("{}.json", vid_pid.replace(':', "_")));
    Some(dir)
}

/// Load normalized rests from vendor profile axes that have calibrated `rest`.
fn load_vendor_rests(app: &AppHandle, controller_id: &str) -> HashMap<String, f64> {
    let mut map = HashMap::new();
    let vid_pid = vid_pid_from_controller_id(controller_id);
    let Some(path) = vendor_profile_path(app, &vid_pid) else {
        return map;
    };
    let Ok(json) = fs::read_to_string(&path) else {
        return map;
    };
    let Ok(profile) = serde_json::from_str::<VendorProfile>(&json) else {
        return map;
    };
    for (name, def) in profile.axes {
        if def.mapping_type == "button" || def.mapping_type == "dpad" {
            continue;
        }
        if let Some(r) = def.rest {
            map.insert(name, r.clamp(-1.0, 1.0));
        }
    }
    map
}

/// Cancel flag for one PTZ run.
///
/// Each successful start installs a fresh `Arc`. The previous loop keeps the
/// old one, so a start in the same tick cannot store `true` into a loop that
/// is already supposed to exit.
struct RunToken {
    running: Arc<AtomicBool>,
}

impl RunToken {
    fn armed() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(true)),
        }
    }

    fn idle() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    fn cancel(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

struct PtzLoopGate {
    /// Single-winner claim. Separate from [`RunToken`] so start never
    /// writes `true` into the flag the previous loop is watching.
    claimed: AtomicBool,
    token: RunToken,
    handle: Option<JoinHandle>,
}

pub struct PtzController {
    gate: Mutex<PtzLoopGate>,
}

impl Default for PtzController {
    fn default() -> Self {
        Self {
            gate: Mutex::new(PtzLoopGate {
                claimed: AtomicBool::new(false),
                token: RunToken::idle(),
                handle: None,
            }),
        }
    }
}

impl PtzController {
    pub fn start(&self, app_handle: AppHandle) {
        self.start_with(move |running| run_loop(app_handle, running));
    }

    /// Spawn at most one loop. `spawn_body` receives that run's cancel flag
    /// and returns the future to spawn. Tests pass a fake body so they do not
    /// need an [`AppHandle`].
    pub(crate) fn start_with<Fut, F>(&self, spawn_body: F)
    where
        F: FnOnce(Arc<AtomicBool>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let mut gate = self.gate.lock().unwrap();
        if gate
            .claimed
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let token = RunToken::armed();
        let running = Arc::clone(&token.running);
        let previous = std::mem::replace(&mut gate.token, token);
        // Cooperative exit, no abort: aborting mid-tick could cut a serial
        // `write_all` mid-frame or skip the zoom half of a stop. The old loop
        // checks its token right after its next interval tick and exits.
        previous.cancel();
        gate.handle.take();
        // Spawn while the gate is held so stop cannot miss this handle.
        gate.handle = Some(tauri::async_runtime::spawn(spawn_body(running)));
    }

    pub fn stop(&self) {
        let mut gate = self.gate.lock().unwrap();
        gate.token.cancel();
        gate.claimed.store(false, Ordering::SeqCst);
        gate.handle.take();
    }

    pub fn is_running(&self) -> bool {
        self.gate.lock().unwrap().claimed.load(Ordering::SeqCst)
    }
}

/// If the last sample was still moving, send a relative stop.
///
/// `run_loop` leaves its `while` when the run token is cleared between ticks,
/// after a non-zero pan/tilt/zoom may already be on the wire. A centered sample
/// sends nothing. A transport error is logged and does not panic the task.
async fn send_stop_if_moving(transport: &dyn CameraTransport, last: &JoystickValues) {
    let moving = last.pan != 0.0 || last.tilt != 0.0 || last.zoom != 0.0;
    if !moving {
        return;
    }
    if let Err(e) = transport.send_pan_tilt_relative(0.0, 0.0, 0.0).await {
        tracing::warn!("failed to send pan/tilt stop after PTZ cancel: {e}");
    }
    if let Err(e) = transport.send_zoom_relative(0.0, 0.0).await {
        tracing::warn!("failed to send zoom stop after PTZ cancel: {e}");
    }
}

/// Pan/tilt stop then zoom stop. Errors are ignored so a switch or disarm is
/// never blocked on a transport that already failed.
///
/// Cancel uses [`send_stop_if_moving`] instead: that helper stays quiet when
/// the last sample was already centered and logs cancel-specific errors.
async fn best_effort_stop(transport: &dyn CameraTransport) {
    let _ = transport.send_pan_tilt_relative(0.0, 0.0, 0.0).await;
    let _ = transport.send_zoom_relative(0.0, 0.0).await;
}

/// One stop, then drop. Empty cache is a no-op, so a second call does not
/// send a second stop.
async fn stop_and_clear_cached(cached: &mut Option<(Uuid, Arc<dyn CameraTransport>)>) {
    if let Some((_, transport)) = cached.take() {
        best_effort_stop(transport.as_ref()).await;
    }
}

/// Forget a transport whose sends are failing. Do not send a stop: the link is
/// already dead, and a stop would fail the same way.
fn drop_dead_transport(cached: &mut Option<(Uuid, Arc<dyn CameraTransport>)>) {
    *cached = None;
}

/// What the loop should drive on this tick.
enum TickTarget<'a> {
    /// PTZ input is disarmed (not on Main Cameras, or Remap is open).
    Disarmed,
    /// Armed, but nothing is selected.
    NoCamera,
    Camera(&'a CameraSource),
}

enum SyncFail {
    NoFactory,
    Create(String),
}

enum CacheSync {
    /// Input disarmed. Caller resets the stick sample and skips the send.
    Disarmed,
    /// No transport to drive. `fail` is set when create was attempted and failed.
    Idle { fail: Option<SyncFail> },
    /// `cached` holds the active camera's transport. `created` means this tick built it.
    Ready { created: bool },
}

/// Keep `cached` aligned with the active camera.
///
/// A replaced transport (different id, no camera, video-only protocol, or the
/// disarm transition) gets exactly one [`best_effort_stop`] before it is dropped.
/// The same camera id is left alone, including the recreate after re-arm, because
/// disarm already stopped the transport it dropped.
async fn sync_cached_transport(
    cached: &mut Option<(Uuid, Arc<dyn CameraTransport>)>,
    was_armed: &mut bool,
    target: TickTarget<'_>,
    factory_for: impl FnOnce(&CameraProtocol) -> Option<TransportFactory>,
) -> CacheSync {
    let camera = match target {
        TickTarget::Disarmed => {
            if *was_armed {
                // Best-effort stop on cached transport when leaving Cameras.
                stop_and_clear_cached(cached).await;
                *was_armed = false;
            } else {
                *cached = None;
            }
            return CacheSync::Disarmed;
        }
        TickTarget::NoCamera => {
            *was_armed = true;
            stop_and_clear_cached(cached).await;
            return CacheSync::Idle { fail: None };
        }
        TickTarget::Camera(camera) => {
            *was_armed = true;
            camera
        }
    };

    // Video-only cameras: no transport, quiet skip (do not spam warnings).
    if matches!(camera.control.protocol, CameraProtocol::None) {
        stop_and_clear_cached(cached).await;
        return CacheSync::Idle { fail: None };
    }

    if cached.as_ref().is_some_and(|(id, _)| *id == camera.id) {
        return CacheSync::Ready { created: false };
    }
    // Different camera, or nothing cached. Empty cache does not send a stop.
    stop_and_clear_cached(cached).await;

    let mut control = camera.control.clone().with_uvc_identity(&camera.uvc);
    if control.port == 0 {
        control.port = match control.protocol {
            CameraProtocol::ViscaUdp => 52381,
            CameraProtocol::ObsbotOsc => 16284,
            _ => control.port,
        };
    }

    let Some(factory) = factory_for(&control.protocol) else {
        *cached = None;
        return CacheSync::Idle {
            fail: Some(SyncFail::NoFactory),
        };
    };

    match factory(control).await {
        Ok(transport) => {
            *cached = Some((camera.id, Arc::from(transport)));
            CacheSync::Ready { created: true }
        }
        Err(e) => {
            *cached = None;
            CacheSync::Idle {
                fail: Some(SyncFail::Create(e.to_string())),
            }
        }
    }
}

fn warn_transport_create_fail(
    last_log: &mut Option<(Uuid, Instant)>,
    camera: &CameraSource,
    fail: &SyncFail,
) {
    let should_log = last_log
        .map(|(id, at)| id != camera.id || at.elapsed() >= Duration::from_secs(5))
        .unwrap_or(true);
    if !should_log {
        return;
    }
    match fail {
        SyncFail::NoFactory => {
            tracing::warn!("No transport factory for {:?}", camera.control.protocol);
        }
        SyncFail::Create(e) => {
            tracing::warn!("Failed to create transport for {}: {e}", camera.source_name);
        }
    }
    *last_log = Some((camera.id, Instant::now()));
}

/// What one observed send tick asks the loop to do.
struct SendFailAction {
    /// Drop the cached transport, mark the camera Error, emit, and clear its pose.
    reset: bool,
    /// Log a warn. At most once per [`SEND_FAIL_WARN_INTERVAL`] per camera.
    warn: bool,
}

/// Consecutive send failures for the camera the loop is driving.
///
/// Pure: no [`AppHandle`]. A success, or a change of camera, clears the streak.
/// Hitting [`PTZ_SEND_FAIL_LIMIT`] requests reset once and starts a fresh streak,
/// so the next failure does not reset again.
struct SendFailTracker {
    camera_id: Option<Uuid>,
    consecutive: u32,
    last_warn: Option<(Uuid, Instant)>,
}

impl SendFailTracker {
    fn new() -> Self {
        Self {
            camera_id: None,
            consecutive: 0,
            last_warn: None,
        }
    }

    /// A new transport is a new link: drop the streak, keep the warn window.
    fn clear_streak(&mut self) {
        self.consecutive = 0;
    }

    /// `failed` is true when any send in the tick returned `Err`.
    fn observe(&mut self, camera: Uuid, failed: bool, now: Instant) -> SendFailAction {
        if self.camera_id != Some(camera) {
            self.camera_id = Some(camera);
            self.consecutive = 0;
        }
        if !failed {
            self.consecutive = 0;
            return SendFailAction {
                reset: false,
                warn: false,
            };
        }

        let warn = self.warn_due(camera, now);
        self.consecutive = self.consecutive.saturating_add(1);
        if self.consecutive >= PTZ_SEND_FAIL_LIMIT {
            self.consecutive = 0;
            return SendFailAction { reset: true, warn };
        }
        SendFailAction { reset: false, warn }
    }

    fn warn_due(&mut self, camera: Uuid, now: Instant) -> bool {
        let due = self
            .last_warn
            .map(|(id, at)| {
                id != camera || now.saturating_duration_since(at) >= SEND_FAIL_WARN_INTERVAL
            })
            .unwrap_or(true);
        if due {
            self.last_warn = Some((camera, now));
        }
        due
    }
}

/// Sends this tick actually performed. A skipped idle tick is not a success
/// and not a failure: the streak stays where it is.
enum TickSend {
    Skipped,
    Ok,
    Failed(String),
}

/// First error among the pan/tilt send and the optional zoom send.
fn classify_sends(pan_tilt: TransportResult<()>, zoom: Option<TransportResult<()>>) -> TickSend {
    let mut message = None;
    if let Err(e) = pan_tilt {
        message = Some(e.to_string());
    }
    if let Some(Err(e)) = zoom {
        if message.is_none() {
            message = Some(e.to_string());
        }
    }
    match message {
        Some(err) => TickSend::Failed(err),
        None => TickSend::Ok,
    }
}

/// Flip a live camera (Connected or Streaming) to Error. Any other status stays:
/// a user Disconnect must not become Error, and an Error camera is already
/// being probed, so it needs no second write or event. True when it changed.
fn mark_error_if_live(mgr: &mut CameraManager, id: &Uuid) -> bool {
    let live = mgr.get_camera(id).is_some_and(|c| {
        matches!(
            c.status,
            CameraConnectionStatus::Connected | CameraConnectionStatus::Streaming
        )
    });
    if live {
        mgr.update_camera_status(id, CameraConnectionStatus::Error);
    }
    live
}

/// Spec §8.4: transport failure → mark Error, drop the cached pose, tell the UI.
/// The 5 s reconnect loop probes cameras already in Error. State is written
/// before the event; the manager lock is not held across the emit.
fn mark_control_link_dead(app: &AppHandle, id: Uuid) {
    let changed = {
        let state = app.state::<AppState>();
        let mut mgr = state
            .camera_manager
            .write()
            .unwrap_or_else(|e| e.into_inner());
        mark_error_if_live(&mut mgr, &id)
    };
    app.state::<AppState>().clear_last_pose(&id);
    if changed {
        let _ = app.emit(
            crate::events::CAMERA_STATUS_CHANGED,
            serde_json::json!({
                "id": id.to_string(),
                "status": "Error",
            }),
        );
    }
}

/// Slow ticks must not burst. A UVC call that overruns 50 ms would otherwise
/// fire the missed intervals back-to-back. Same choice as the reconnect loop.
fn ptz_missed_tick_behavior() -> tokio::time::MissedTickBehavior {
    tokio::time::MissedTickBehavior::Delay
}

fn ptz_tick_interval() -> tokio::time::Interval {
    let mut interval = tokio::time::interval(PTZ_LOOP_INTERVAL);
    interval.set_missed_tick_behavior(ptz_missed_tick_behavior());
    interval
}

/// One pan/tilt/zoom sample the UVC loop may put on the wire.
/// `zoom` is `None` when this tick should not touch zoom (idle debounce).
#[derive(Clone, Copy, Debug, PartialEq)]
struct UvcTickCmd {
    pan: f64,
    tilt: f64,
    speed: f64,
    zoom: Option<(f64, f64)>,
    sampled_at: Instant,
}

impl UvcTickCmd {
    fn stop(sampled_at: Instant, zoom: bool) -> Self {
        Self {
            pan: 0.0,
            tilt: 0.0,
            speed: 0.0,
            zoom: zoom.then_some((0.0, 0.0)),
            sampled_at,
        }
    }

    fn is_stop(&self) -> bool {
        self.pan == 0.0 && self.tilt == 0.0 && self.zoom.map(|(z, _)| z == 0.0).unwrap_or(true)
    }
}

enum CoalesceSubmit<T> {
    /// Nothing is in flight. The caller starts `cmd` now.
    Start(T),
    /// A call is in flight. `cmd` replaced whatever was waiting.
    Replaced,
}

/// At most one in-flight UVC send, and one newer command waiting behind it.
struct LatestWins<T> {
    inflight: bool,
    pending: Option<T>,
}

impl<T> LatestWins<T> {
    fn new() -> Self {
        Self {
            inflight: false,
            pending: None,
        }
    }

    fn submit(&mut self, cmd: T) -> CoalesceSubmit<T> {
        if self.inflight {
            self.pending = Some(cmd);
            CoalesceSubmit::Replaced
        } else {
            self.pending = None;
            self.inflight = true;
            CoalesceSubmit::Start(cmd)
        }
    }

    /// The in-flight call finished. Pending stays until [`submit`](Self::submit)
    /// or [`take_pending`](Self::take_pending).
    fn complete(&mut self) {
        self.inflight = false;
    }

    fn take_pending(&mut self) -> Option<T> {
        if self.inflight {
            return None;
        }
        let cmd = self.pending.take()?;
        self.inflight = true;
        Some(cmd)
    }

    /// Stick is idle. A queued move must not run after the in-flight call.
    fn supersede_with_stop(&mut self, stop: T) {
        if self.inflight {
            self.pending = Some(stop);
        }
    }

    fn clear(&mut self) {
        self.inflight = false;
        self.pending = None;
    }

    fn is_inflight(&self) -> bool {
        self.inflight
    }
}

struct UvcSample {
    moving: bool,
    stop_due: bool,
    send_zoom_stop: bool,
    pan: f64,
    tilt: f64,
    speed: f64,
    zoom: f64,
    zoom_speed: f64,
    sampled_at: Instant,
}

/// Latest-wins: start `cmd` only when nothing is in flight. While a call is
/// running, keep only the newest sample. An idle tick turns a queued move into
/// a stop so a released stick does not creep.
fn plan_uvc_command(wins: &mut LatestWins<UvcTickCmd>, sample: UvcSample) -> Option<UvcTickCmd> {
    if sample.moving {
        let cmd = UvcTickCmd {
            pan: sample.pan,
            tilt: sample.tilt,
            speed: sample.speed,
            zoom: Some((sample.zoom, sample.zoom_speed)),
            sampled_at: sample.sampled_at,
        };
        return match wins.submit(cmd) {
            CoalesceSubmit::Start(cmd) => Some(cmd),
            CoalesceSubmit::Replaced => None,
        };
    }
    if sample.stop_due {
        let cmd = UvcTickCmd::stop(sample.sampled_at, sample.send_zoom_stop);
        return match wins.submit(cmd) {
            CoalesceSubmit::Start(cmd) => Some(cmd),
            CoalesceSubmit::Replaced => None,
        };
    }
    wins.supersede_with_stop(UvcTickCmd::stop(sample.sampled_at, true));
    if wins.is_inflight() {
        return None;
    }
    let pending = wins.take_pending()?;
    if pending.is_stop() {
        Some(pending)
    } else {
        Some(UvcTickCmd::stop(sample.sampled_at, true))
    }
}

struct UvcFlight {
    camera_id: Uuid,
    rx: tokio::sync::oneshot::Receiver<(TickSend, Duration)>,
}

struct UvcDrive {
    wins: LatestWins<UvcTickCmd>,
    flight: Option<UvcFlight>,
    /// Camera the pending slot belongs to. A switch drops a queued command
    /// once nothing is in flight, so it cannot run on the next camera.
    bound: Option<Uuid>,
}

impl UvcDrive {
    fn new() -> Self {
        Self {
            wins: LatestWins::new(),
            flight: None,
            bound: None,
        }
    }
}

fn spawn_uvc_send(
    camera_id: Uuid,
    cmd: UvcTickCmd,
    transport: Arc<dyn CameraTransport>,
) -> UvcFlight {
    let (tx, rx) = tokio::sync::oneshot::channel();
    tauri::async_runtime::spawn(async move {
        let pan_tilt = transport
            .send_pan_tilt_relative(cmd.pan, cmd.tilt, cmd.speed)
            .await;
        let zoom = match cmd.zoom {
            Some((z, zs)) => Some(transport.send_zoom_relative(z, zs).await),
            None => None,
        };
        let _ = tx.send((classify_sends(pan_tilt, zoom), cmd.sampled_at.elapsed()));
    });
    UvcFlight { camera_id, rx }
}

/// Harvest a finished UVC send. A different camera (or disarmed input) waits
/// for the in-flight call so the following stop does not race it, then drops
/// any queued command.
async fn drain_uvc_flight(
    drive: &mut UvcDrive,
    active_id: Option<Uuid>,
) -> Option<(TickSend, Duration)> {
    let mut flight = drive.flight.take()?;
    if Some(flight.camera_id) != active_id {
        let _ = flight.rx.await;
        drive.wins.clear();
        return None;
    }
    match flight.rx.try_recv() {
        Ok(done) => {
            drive.wins.complete();
            Some(done)
        }
        Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
            drive.flight = Some(flight);
            None
        }
        Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
            drive.wins.complete();
            Some((
                TickSend::Failed("UVC send task dropped".into()),
                Duration::ZERO,
            ))
        }
    }
}

fn apply_tick_send(
    app: &AppHandle,
    camera: &CameraSource,
    send_fails: &mut SendFailTracker,
    cached_transport: &mut Option<(Uuid, Arc<dyn CameraTransport>)>,
    tick_send: TickSend,
) {
    match tick_send {
        TickSend::Skipped => {}
        other => {
            let failed = matches!(other, TickSend::Failed(_));
            let action = send_fails.observe(camera.id, failed, Instant::now());
            if let TickSend::Failed(err) = other {
                if action.warn {
                    tracing::warn!("PTZ send failed for {}: {err}", camera.source_name);
                }
            }
            if action.reset {
                drop_dead_transport(cached_transport);
                mark_control_link_dead(app, camera.id);
            }
        }
    }
}

async fn run_loop(app_handle: AppHandle, running: Arc<AtomicBool>) {
    let mut interval = ptz_tick_interval();
    let mut cached_transport: Option<(Uuid, Arc<dyn CameraTransport>)> = None;
    let mut uvc_drive = UvcDrive::new();
    let mut last_values = JoystickValues::default();
    let mut last_stop_request = Instant::now();
    let mut stop_cycle_count = 0u32;
    let mut cached_rests: HashMap<String, f64> = HashMap::new();
    let mut cached_rests_for: String = String::new();
    let mut rest_reload_ticks: u32 = 0;
    let mut last_create_fail_log: Option<(Uuid, Instant)> = None;
    let mut was_armed = true;
    let mut dispatch_lat = LatencyWindow::new(200);
    let mut send_fails = SendFailTracker::new();

    tracing::info!("PTZ control loop started");

    while running.load(Ordering::SeqCst) {
        interval.tick().await;
        if !running.load(Ordering::SeqCst) {
            break;
        }
        let tick_start = Instant::now();

        let (joystick, profile, active_camera, manual, ui_speed_scale, armed) = {
            let state = app_handle.state::<AppState>();
            let armed = state.is_ptz_input_armed();
            let js = state
                .joystick_values
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let manual = *state
                .manual_ptz_override
                .read()
                .unwrap_or_else(|e| e.into_inner());
            let ui_speed_scale = state
                .ui_ptz_speed_scale
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clamp(0.05, 1.0);
            // Get the first active profile from the per-controller map.
            // TODO: In the future, we should track which controller is assigned to which camera
            // and look up the profile by controller_id instead of using the first one.
            let prof = state
                .active_profiles
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .next()
                .cloned();
            let camera = state
                .camera_manager
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get_active_camera()
                .cloned();
            (js, prof, camera, manual, ui_speed_scale, armed)
        };

        let active_id = if armed {
            active_camera.as_ref().map(|c| c.id)
        } else {
            None
        };
        // A camera change with nothing in flight drops a command queued for the
        // previous camera. An in-flight call is joined inside `drain_uvc_flight`.
        if uvc_drive.flight.is_none() && uvc_drive.bound != active_id {
            uvc_drive.wins.clear();
        }
        uvc_drive.bound = active_id;
        if let Some((send, elapsed)) = drain_uvc_flight(&mut uvc_drive, active_id).await {
            record_dispatch_elapsed(&mut dispatch_lat, elapsed);
            if let Some(camera) = active_camera.as_ref().filter(|c| active_id == Some(c.id)) {
                if matches!(send, TickSend::Ok) {
                    if let Some((_, ref transport)) = cached_transport {
                        app_handle
                            .state::<AppState>()
                            .record_transport_pose(camera.id, transport.as_ref());
                    }
                }
                apply_tick_send(
                    &app_handle,
                    camera,
                    &mut send_fails,
                    &mut cached_transport,
                    send,
                );
            }
        }

        // Outside Main Cameras (or Remap open): no stick/mouse PTZ. Drop transport so
        // reconnect seeds cleanly; do not send continuous motion.
        let target = if !armed {
            TickTarget::Disarmed
        } else if let Some(camera) = active_camera.as_ref() {
            TickTarget::Camera(camera)
        } else {
            TickTarget::NoCamera
        };
        let outcome =
            sync_cached_transport(&mut cached_transport, &mut was_armed, target, |protocol| {
                app_handle
                    .state::<AppState>()
                    .transport_registry
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_factory(protocol)
            })
            .await;

        let camera = match outcome {
            CacheSync::Disarmed => {
                last_values = JoystickValues::default();
                continue;
            }
            CacheSync::Idle { fail } => {
                if let Some(fail) = fail {
                    if let Some(camera) = active_camera.as_ref() {
                        warn_transport_create_fail(&mut last_create_fail_log, camera, &fail);
                    }
                }
                continue;
            }
            CacheSync::Ready { created } => {
                let Some(camera) = active_camera else {
                    continue;
                };
                if created {
                    // Seed OBSBOT software pose so relative steps continue across recreates.
                    last_create_fail_log = None;
                    send_fails.clear_streak();
                    if let Some((_, ref transport)) = cached_transport {
                        let state = app_handle.state::<AppState>();
                        state.seed_transport_pose(&camera.id, transport.as_ref());
                    }
                }
                camera
            }
        };

        let Some((_, ref transport)) = cached_transport else {
            continue;
        };

        // Re-sync software pose from global last_ptz_pose every tick.
        // Preset recall / one-shot absolute run on ephemeral transports; without this,
        // the cached OBSBOT transport keeps pre-recall yaw/pitch and the next relative
        // move snaps the head back to the old position.
        {
            let state = app_handle.state::<AppState>();
            state.seed_transport_pose(&camera.id, transport.as_ref());
        }

        let profile = profile.unwrap_or_default();
        rest_reload_ticks = rest_reload_ticks.saturating_add(1);
        let need_rest_reload = profile.controller_id != cached_rests_for
            || rest_reload_ticks >= 40 // ~2s: pick up Capture rest / Quick Setup saves
            || (cached_rests.is_empty()
                && !profile.controller_id.is_empty()
                && (!profile.pan_tilt_speed_axis.is_empty() || !profile.zoom_speed_axis.is_empty()));
        if need_rest_reload && !profile.controller_id.is_empty() {
            cached_rests = load_vendor_rests(&app_handle, &profile.controller_id);
            cached_rests_for = profile.controller_id.clone();
            rest_reload_ticks = 0;
        }

        // Camera-configured max/base speeds (Settings). Only other scale is mult below.
        let camera_pt_speed = camera.control.default_pan_tilt_speed as f64;
        let camera_zoom_speed = camera.control.default_zoom_speed as f64;
        // UI Speed slider = default mult; controller speed axes replace it above dead zone.
        let ui_default_mult = ui_speed_scale.clamp(0.05, 1.0);

        // Mouse/keyboard: axes from override; speed same model as controller.
        let (pan, tilt, zoom, speed, zoom_speed) = if let Some(m) = manual {
            let s = (ui_default_mult * camera_pt_speed).clamp(0.0, 1.0);
            let zs = (ui_default_mult * camera_zoom_speed).clamp(0.0, 1.0);
            (
                m.pan.clamp(-1.0, 1.0),
                m.tilt.clamp(-1.0, 1.0),
                m.zoom.clamp(-1.0, 1.0),
                s,
                zs,
            )
        } else {
            let speed = derive_speed(
                &profile,
                &joystick,
                camera_pt_speed,
                &cached_rests,
                ui_default_mult,
            );
            let zoom_speed = derive_zoom_speed(
                &profile,
                &joystick,
                camera_zoom_speed,
                &cached_rests,
                ui_default_mult,
            );
            let pan = process_axis(
                joystick.pan,
                profile.invert_pan,
                profile.pan_dead_zone,
                profile.pan_curve,
                &profile.pan_bezier,
            );
            let tilt = controller_tilt(joystick.tilt, &profile);
            let zoom = process_axis(
                joystick.zoom,
                profile.invert_zoom,
                profile.zoom_dead_zone,
                profile.zoom_curve,
                &profile.zoom_bezier,
            );
            (pan, tilt, zoom, speed, zoom_speed)
        };

        // Keep loop transport aligned with last global pose (mouse one-shots may have
        // advanced it on a different transport instance).
        {
            let state = app_handle.state::<AppState>();
            state.seed_transport_pose(&camera.id, transport.as_ref());
        }

        let moving = pan != 0.0 || tilt != 0.0 || zoom != 0.0;
        // Do NOT record pose while idle — would overwrite progress from mouse one-shots
        // with a stale loop-transport pose (often stuck at 0° for OBSBOT).
        let was_moving =
            last_values.pan != 0.0 || last_values.tilt != 0.0 || last_values.zoom != 0.0;
        let debounce_ms = if stop_cycle_count == 0 { 800 } else { 300 };
        let stop_due = !moving
            && (was_moving || last_stop_request.elapsed() >= Duration::from_millis(debounce_ms));
        let tick_send = if camera.control.protocol == CameraProtocol::Uvc {
            // One in-flight UVC call. A newer stick sample replaces the pending
            // one instead of queueing behind it.
            let arc = Arc::clone(transport);
            if let Some(cmd) = plan_uvc_command(
                &mut uvc_drive.wins,
                UvcSample {
                    moving,
                    stop_due,
                    send_zoom_stop: zoom != last_values.zoom,
                    pan,
                    tilt,
                    speed,
                    zoom,
                    zoom_speed,
                    sampled_at: tick_start,
                },
            ) {
                uvc_drive.flight = Some(spawn_uvc_send(camera.id, cmd, arc));
            }
            if moving {
                stop_cycle_count = 0;
            } else if stop_due {
                last_stop_request = Instant::now();
                stop_cycle_count += 1;
            }
            None
        } else if !moving {
            let send = if stop_due {
                let pan_tilt = transport.send_pan_tilt_relative(0.0, 0.0, 0.0).await;
                let zoom_stop = if zoom != last_values.zoom {
                    Some(transport.send_zoom_relative(0.0, 0.0).await)
                } else {
                    None
                };
                last_stop_request = Instant::now();
                stop_cycle_count += 1;
                record_dispatch(&mut dispatch_lat, tick_start);
                classify_sends(pan_tilt, zoom_stop)
            } else {
                TickSend::Skipped
            };
            Some(send)
        } else {
            let pan_tilt = transport.send_pan_tilt_relative(pan, tilt, speed).await;
            let zoom_send = transport.send_zoom_relative(zoom, zoom_speed).await;
            record_dispatch(&mut dispatch_lat, tick_start);
            stop_cycle_count = 0;
            let tick_send = classify_sends(pan_tilt, Some(zoom_send));
            if matches!(tick_send, TickSend::Ok) {
                let state = app_handle.state::<AppState>();
                state.record_transport_pose(camera.id, transport.as_ref());
            }
            Some(tick_send)
        };

        if let Some(tick_send) = tick_send {
            apply_tick_send(
                &app_handle,
                &camera,
                &mut send_fails,
                &mut cached_transport,
                tick_send,
            );
        }

        last_values = JoystickValues {
            pan,
            tilt,
            pan_speed: speed,
            zoom,
            zoom_speed,
            left_x: joystick.left_x,
            left_y: joystick.left_y,
            right_x: joystick.right_x,
            right_y: joystick.right_y,
            z_axis: joystick.z_axis,
            named_axes: joystick.named_axes.clone(),
        };
    }

    if let Some(flight) = uvc_drive.flight.take() {
        let _ = flight.rx.await;
    }

    if let Some((_, ref transport)) = cached_transport {
        send_stop_if_moving(transport.as_ref(), &last_values).await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Barrier, Mutex};

    use super::*;
    use crate::models::{CameraSource, ControlConnectionSettings};
    use crate::transports::{TransportFactory, TransportResult};

    #[test]
    fn speed_press_from_trigger_rest() {
        assert!((speed_axis_press_amount(-1.0, -1.0) - 0.0).abs() < 1e-9);
        assert!((speed_axis_press_amount(0.0, -1.0) - 0.5).abs() < 1e-9);
        assert!((speed_axis_press_amount(1.0, -1.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn speed_press_from_stick_rest() {
        assert!((speed_axis_press_amount(0.0, 0.0) - 0.0).abs() < 1e-9);
        assert!((speed_axis_press_amount(1.0, 0.0) - 1.0).abs() < 1e-9);
        assert!((speed_axis_press_amount(-1.0, 0.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn speed_mult_default_or_controller_not_both() {
        let rests = HashMap::new();
        // Idle trigger (rest -1, raw -1) → default mult only
        let m = resolve_speed_mult(
            "lt",
            -1.0,
            &rests,
            0.05,
            0.5,
            CurveType::Linear,
            &BezierParams::default(),
        );
        assert!((m - 0.5).abs() < 1e-9);
        let m2 = resolve_speed_mult(
            "lt",
            -1.0,
            &rests,
            0.05,
            0.75,
            CurveType::Linear,
            &BezierParams::default(),
        );
        assert!((m2 - 0.75).abs() < 1e-9);
        // Full press → controller value, not default * press
        let m3 = resolve_speed_mult(
            "lt",
            1.0,
            &rests,
            0.05,
            0.5,
            CurveType::Linear,
            &BezierParams::default(),
        );
        assert!((m3 - 1.0).abs() < 1e-9);
        // Unmapped axis → default only
        let m4 = resolve_speed_mult(
            "",
            1.0,
            &rests,
            0.05,
            0.4,
            CurveType::Linear,
            &BezierParams::default(),
        );
        assert!((m4 - 0.4).abs() < 1e-9);
    }

    #[test]
    fn stick_center_rest_uses_default() {
        let rests = HashMap::new();
        // Stick rest at 0 → press 0 → default
        let m = resolve_speed_mult(
            "left_x",
            0.0,
            &rests,
            0.05,
            0.5,
            CurveType::Linear,
            &BezierParams::default(),
        );
        assert!((m - 0.5).abs() < 1e-9);
    }

    #[test]
    fn default_rest_heuristic() {
        assert!((default_rest_for_axis_name("lt") - (-1.0)).abs() < 1e-9);
        assert!((default_rest_for_axis_name("left_x") - 0.0).abs() < 1e-9);
    }

    fn non_identity_bezier() -> BezierParams {
        BezierParams {
            x1: 0.25,
            y1: 0.05,
            x2: 0.75,
            y2: 0.6,
        }
    }

    fn curve_oracle(press: f64, curve: CurveType, bezier: &BezierParams) -> f64 {
        crate::services::curve_engine::apply_curve(press, curve, bezier.clone()).clamp(0.0, 1.0)
    }

    #[test]
    fn speed_curve_linear_matches_today() {
        let rests = HashMap::new();
        let bezier = BezierParams::default();
        let m0 = resolve_speed_mult(
            "left_x",
            0.0,
            &rests,
            0.0,
            0.4,
            CurveType::Linear,
            &bezier,
        );
        assert!((m0 - 0.4).abs() < 1e-9, "press 0 falls back to default");
        let m_half = resolve_speed_mult(
            "left_x",
            0.5,
            &rests,
            0.0,
            0.4,
            CurveType::Linear,
            &bezier,
        );
        assert!((m_half - 0.5).abs() < 1e-9);
        let m_one = resolve_speed_mult(
            "left_x",
            1.0,
            &rests,
            0.0,
            0.4,
            CurveType::Linear,
            &bezier,
        );
        assert!((m_one - 1.0).abs() < 1e-9);
    }

    #[test]
    fn speed_curve_exponential() {
        let rests = HashMap::new();
        let bezier = BezierParams::default();
        let m0 = resolve_speed_mult(
            "left_x",
            0.0,
            &rests,
            0.0,
            0.4,
            CurveType::Exponential,
            &bezier,
        );
        assert!((m0 - 0.4).abs() < 1e-9, "press 0 falls back to default");

        let expected_half = curve_oracle(0.5, CurveType::Exponential, &bezier);
        assert!((expected_half - 0.5).abs() > 1e-9);
        let m_half = resolve_speed_mult(
            "left_x",
            0.5,
            &rests,
            0.0,
            0.4,
            CurveType::Exponential,
            &bezier,
        );
        assert!((m_half - expected_half).abs() < 1e-9);

        let expected_one = curve_oracle(1.0, CurveType::Exponential, &bezier);
        let m_one = resolve_speed_mult(
            "left_x",
            1.0,
            &rests,
            0.0,
            0.4,
            CurveType::Exponential,
            &bezier,
        );
        assert!((m_one - expected_one).abs() < 1e-9);
    }

    #[test]
    fn speed_curve_bezier() {
        let rests = HashMap::new();
        let bezier = non_identity_bezier();
        let m0 = resolve_speed_mult(
            "left_x",
            0.0,
            &rests,
            0.0,
            0.4,
            CurveType::Bezier,
            &bezier,
        );
        assert!((m0 - 0.4).abs() < 1e-9, "press 0 falls back to default");

        let expected_half = curve_oracle(0.5, CurveType::Bezier, &bezier);
        assert!((expected_half - 0.5).abs() > 1e-9);
        let m_half = resolve_speed_mult(
            "left_x",
            0.5,
            &rests,
            0.0,
            0.4,
            CurveType::Bezier,
            &bezier,
        );
        assert!((m_half - expected_half).abs() < 1e-9);

        let expected_one = curve_oracle(1.0, CurveType::Bezier, &bezier);
        let m_one = resolve_speed_mult(
            "left_x",
            1.0,
            &rests,
            0.0,
            0.4,
            CurveType::Bezier,
            &bezier,
        );
        assert!((m_one - expected_one).abs() < 1e-9);
    }

    #[test]
    fn speed_curve_dead_zone_boundary() {
        let rests = HashMap::new();
        let bezier = non_identity_bezier();
        for curve in [
            CurveType::Linear,
            CurveType::Exponential,
            CurveType::Bezier,
        ] {
            let at_boundary =
                resolve_speed_mult("left_x", 0.05, &rests, 0.05, 0.4, curve, &bezier);
            assert!(
                (at_boundary - 0.4).abs() < 1e-9,
                "curve {curve:?} at dead-zone boundary must fall back to default"
            );

            let expected = curve_oracle(0.5, curve, &bezier);
            let above = resolve_speed_mult("left_x", 0.5, &rests, 0.05, 0.4, curve, &bezier);
            assert!(
                (above - expected).abs() < 1e-9,
                "curve {curve:?} above dead zone uses curve output"
            );
            assert!((above - 0.4).abs() > 1e-9);
        }
    }

    #[test]
    fn speed_curve_output_clamped_to_unit_range() {
        let rests = HashMap::new();
        // y2 outside [0, 1] pushes the unclamped curve above 1; monotonicity only checks x.
        let bezier = BezierParams {
            x1: 0.25,
            y1: 0.0,
            x2: 0.75,
            y2: 3.0,
        };
        let unclamped =
            crate::services::curve_engine::apply_curve(0.5, CurveType::Bezier, bezier.clone());
        assert!(!(0.0..=1.0).contains(&unclamped), "unclamped={unclamped}");
        let expected = unclamped.clamp(0.0, 1.0);

        let m = resolve_speed_mult(
            "left_x",
            0.5,
            &rests,
            0.0,
            0.4,
            CurveType::Bezier,
            &bezier,
        );
        assert!((0.0..=1.0).contains(&m));
        assert!((m - expected).abs() < 1e-9);
    }

    #[test]
    fn derive_speed_uses_pan_tilt_curve() {
        let profile = ControllerProfile {
            pan_tilt_speed_axis: "left_x".to_string(),
            pan_tilt_speed_curve: CurveType::Exponential,
            zoom_speed_axis: "left_x".to_string(),
            zoom_speed_curve: CurveType::Bezier,
            zoom_speed_bezier: non_identity_bezier(),
            ..Default::default()
        };
        let joystick = JoystickValues {
            pan_speed: 0.5,
            zoom_speed: 0.5,
            ..Default::default()
        };
        let rests = HashMap::new();

        let expected = curve_oracle(0.5, CurveType::Exponential, &BezierParams::default());
        let m = derive_speed(&profile, &joystick, 1.0, &rests, 0.4);
        assert!((m - expected).abs() < 1e-9);
    }

    #[test]
    fn derive_zoom_speed_uses_zoom_curve() {
        let bezier = non_identity_bezier();
        let profile = ControllerProfile {
            pan_tilt_speed_axis: "left_x".to_string(),
            pan_tilt_speed_curve: CurveType::Exponential,
            zoom_speed_axis: "left_x".to_string(),
            zoom_speed_curve: CurveType::Bezier,
            zoom_speed_bezier: bezier.clone(),
            ..Default::default()
        };
        let joystick = JoystickValues {
            pan_speed: 0.5,
            zoom_speed: 0.5,
            ..Default::default()
        };
        let rests = HashMap::new();

        let expected = curve_oracle(0.5, CurveType::Bezier, &bezier);
        let m = derive_zoom_speed(&profile, &joystick, 1.0, &rests, 0.4);
        assert!((m - expected).abs() < 1e-9);
    }

    /// Fake loop tick, well under one real tick so exit stays inside `EXIT_WITHIN`.
    const FAKE_TICK: Duration = Duration::from_millis(10);
    const EXIT_WITHIN: Duration = PTZ_LOOP_INTERVAL;

    struct LiveGuard {
        live: Arc<AtomicUsize>,
        on_exit: Option<Arc<AtomicBool>>,
    }

    impl LiveGuard {
        fn enter(live: Arc<AtomicUsize>, on_exit: Option<Arc<AtomicBool>>) -> Self {
            live.fetch_add(1, Ordering::SeqCst);
            Self { live, on_exit }
        }
    }

    impl Drop for LiveGuard {
        fn drop(&mut self) {
            self.live.fetch_sub(1, Ordering::SeqCst);
            if let Some(flag) = &self.on_exit {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    fn start_loop(
        ctl: &PtzController,
        calls: &Arc<AtomicUsize>,
        live: &Arc<AtomicUsize>,
        on_exit: Option<Arc<AtomicBool>>,
    ) {
        let calls = Arc::clone(calls);
        let live = Arc::clone(live);
        ctl.start_with(move |running| {
            calls.fetch_add(1, Ordering::SeqCst);
            async move {
                let _guard = LiveGuard::enter(live, on_exit);
                while running.load(Ordering::SeqCst) {
                    tokio::time::sleep(FAKE_TICK).await;
                }
            }
        });
    }

    async fn wait_live(live: &AtomicUsize, want: usize, bound: Duration) -> bool {
        let start = Instant::now();
        loop {
            if live.load(Ordering::SeqCst) == want {
                return true;
            }
            if start.elapsed() > bound {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    #[tokio::test]
    async fn concurrent_start_runs_exactly_one_loop() {
        let ctl = Arc::new(PtzController::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let live = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(2));
        let mut threads = Vec::new();
        for _ in 0..2 {
            let ctl = Arc::clone(&ctl);
            let calls = Arc::clone(&calls);
            let live = Arc::clone(&live);
            let barrier = Arc::clone(&barrier);
            threads.push(std::thread::spawn(move || {
                barrier.wait();
                start_loop(&ctl, &calls, &live, None);
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }

        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "two concurrent starts must spawn one loop"
        );
        assert!(
            wait_live(&live, 1, Duration::from_millis(500)).await,
            "live={}",
            live.load(Ordering::SeqCst)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(live.load(Ordering::SeqCst), 1);
        ctl.stop();
    }

    #[tokio::test]
    async fn stop_then_start_old_loop_exits_within_one_tick() {
        let ctl = PtzController::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let live = Arc::new(AtomicUsize::new(0));
        let old_exited = Arc::new(AtomicBool::new(false));

        start_loop(&ctl, &calls, &live, Some(Arc::clone(&old_exited)));
        assert!(
            wait_live(&live, 1, Duration::from_millis(500)).await,
            "first loop did not start"
        );

        ctl.stop();
        start_loop(&ctl, &calls, &live, None);

        let start = Instant::now();
        while !old_exited.load(Ordering::SeqCst) && start.elapsed() < EXIT_WITHIN {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert!(
            old_exited.load(Ordering::SeqCst),
            "previous loop still running after one tick ({}ms)",
            start.elapsed().as_millis()
        );
        assert!(
            wait_live(&live, 1, Duration::from_millis(500)).await,
            "expected one live loop, live={}",
            live.load(Ordering::SeqCst)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(live.load(Ordering::SeqCst), 1);
        assert!(ctl.is_running());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        ctl.stop();
    }

    #[tokio::test]
    async fn stop_clears_running_flag_and_loop() {
        let ctl = PtzController::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let live = Arc::new(AtomicUsize::new(0));
        start_loop(&ctl, &calls, &live, None);
        assert!(
            wait_live(&live, 1, Duration::from_millis(500)).await,
            "loop did not start"
        );

        ctl.stop();
        assert!(!ctl.is_running());
        assert!(
            wait_live(&live, 0, EXIT_WITHIN).await,
            "loop still live after stop, live={}",
            live.load(Ordering::SeqCst)
        );
    }

    #[tokio::test]
    async fn second_sequential_start_is_noop() {
        let ctl = PtzController::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let live = Arc::new(AtomicUsize::new(0));
        start_loop(&ctl, &calls, &live, None);
        start_loop(&ctl, &calls, &live, None);

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(
            wait_live(&live, 1, Duration::from_millis(500)).await,
            "live={}",
            live.load(Ordering::SeqCst)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(live.load(Ordering::SeqCst), 1);
        assert!(ctl.is_running());
        ctl.stop();
    }

    /// One recorded transport send. A non-zero axis is a move; a zero axis is the matching
    /// stop (`run_loop` sends pan/tilt `0, 0, 0` and zoom `0, 0`).
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum PtzSend {
        PanTilt { pan: f64, tilt: f64, speed: f64 },
        Zoom { zoom: f64, speed: f64 },
    }

    #[derive(Debug)]
    struct RecordingTransport {
        log: Arc<std::sync::Mutex<Vec<PtzSend>>>,
    }

    #[async_trait::async_trait]
    impl CameraTransport for RecordingTransport {
        async fn send_async(
            &self,
            _cmd: Vec<u8>,
            _delay_ms: u64,
        ) -> crate::transports::TransportResult<()> {
            Ok(())
        }

        async fn send_pan_tilt_relative(
            &self,
            pan: f64,
            tilt: f64,
            speed: f64,
        ) -> crate::transports::TransportResult<()> {
            self.log
                .lock()
                .unwrap()
                .push(PtzSend::PanTilt { pan, tilt, speed });
            Ok(())
        }

        async fn send_zoom_relative(
            &self,
            zoom: f64,
            speed: f64,
        ) -> crate::transports::TransportResult<()> {
            self.log.lock().unwrap().push(PtzSend::Zoom { zoom, speed });
            Ok(())
        }

        async fn send_pan_tilt_absolute(
            &self,
            _pan: f64,
            _tilt: f64,
            _speed: f64,
        ) -> crate::transports::TransportResult<()> {
            Ok(())
        }

        async fn send_zoom_absolute(
            &self,
            _zoom: f64,
            _speed: f64,
        ) -> crate::transports::TransportResult<()> {
            Ok(())
        }

        async fn recall_preset(
            &self,
            _pan: f64,
            _tilt: f64,
            _zoom: f64,
            _focus: f64,
        ) -> crate::transports::TransportResult<()> {
            Ok(())
        }

        async fn send_command(&self, _cmd: Vec<u8>) -> crate::transports::TransportResult<()> {
            Ok(())
        }
    }

    /// `Some` when the log ends with a move that has no later stop on that channel.
    fn open_move(log: &[PtzSend]) -> Option<&'static str> {
        let mut pan_open = false;
        let mut zoom_open = false;
        for cmd in log {
            match *cmd {
                PtzSend::PanTilt { pan, tilt, .. } => pan_open = pan != 0.0 || tilt != 0.0,
                PtzSend::Zoom { zoom, .. } => zoom_open = zoom != 0.0,
            }
        }
        match (pan_open, zoom_open) {
            (false, false) => None,
            (true, false) => Some("pan/tilt"),
            (false, true) => Some("zoom"),
            (true, true) => Some("pan/tilt+zoom"),
        }
    }

    /// Cancel tick `k` in `0..8` is `k` moving dispatches already on the transport,
    /// then `send_stop_if_moving`. That function is the real tail of `run_loop`.
    /// This test does not run `run_loop` (it needs an `AppHandle`) and does not
    /// use a stand-in loop body. The move pair below is only the prior send a
    /// moving tick would have put on the wire. Tick 0 passes a centered sample,
    /// so the function sends nothing. Each tick in `1..8` was still moving, so
    /// the function appends pan/tilt `(0, 0, 0)` and zoom `(0, 0)`.
    #[tokio::test]
    async fn cancel_at_any_tick_pairs_every_move_with_stop() {
        const N: usize = 8;

        for cancel_tick in 0..N {
            let log = Arc::new(std::sync::Mutex::new(Vec::new()));
            let transport = RecordingTransport {
                log: Arc::clone(&log),
            };
            for _ in 0..cancel_tick {
                transport
                    .send_pan_tilt_relative(1.0, 0.0, 0.5)
                    .await
                    .expect("recording pan/tilt");
                transport
                    .send_zoom_relative(0.25, 0.5)
                    .await
                    .expect("recording zoom");
            }
            let last = if cancel_tick == 0 {
                JoystickValues::default()
            } else {
                JoystickValues {
                    pan: 1.0,
                    tilt: 0.0,
                    pan_speed: 0.5,
                    zoom: 0.25,
                    zoom_speed: 0.5,
                    ..JoystickValues::default()
                }
            };
            send_stop_if_moving(&transport, &last).await;
            let sent = log.lock().unwrap().clone();
            if cancel_tick == 0 {
                assert!(
                    sent.is_empty(),
                    "tick 0: centered sample must not send, log={sent:?}"
                );
            } else {
                assert_eq!(
                    sent.get(sent.len().wrapping_sub(2)).copied(),
                    Some(PtzSend::PanTilt {
                        pan: 0.0,
                        tilt: 0.0,
                        speed: 0.0,
                    }),
                    "tick {cancel_tick}: pan/tilt stop"
                );
                assert_eq!(
                    sent.last().copied(),
                    Some(PtzSend::Zoom {
                        zoom: 0.0,
                        speed: 0.0,
                    }),
                    "tick {cancel_tick}: zoom stop"
                );
            }
            let channel = open_move(&sent);
            assert!(
                channel.is_none(),
                "failing tick {cancel_tick}: {channel:?} move has no matching stop before idle; log={sent:?}"
            );
        }
    }

    /// Stop calls on one camera. A stop is the disarm pair: pan/tilt `(0, 0, 0)` and zoom `(0, 0)`.
    #[derive(Debug, Default)]
    struct StopCounts {
        pan_tilt_stops: AtomicUsize,
        zoom_stops: AtomicUsize,
        moves: AtomicUsize,
    }

    #[derive(Debug)]
    struct SwitchTransport {
        counts: Arc<StopCounts>,
    }

    #[async_trait::async_trait]
    impl CameraTransport for SwitchTransport {
        async fn send_async(&self, _cmd: Vec<u8>, _delay_ms: u64) -> TransportResult<()> {
            Ok(())
        }

        async fn send_pan_tilt_relative(
            &self,
            pan: f64,
            tilt: f64,
            speed: f64,
        ) -> TransportResult<()> {
            if pan == 0.0 && tilt == 0.0 && speed == 0.0 {
                self.counts.pan_tilt_stops.fetch_add(1, Ordering::SeqCst);
            } else {
                self.counts.moves.fetch_add(1, Ordering::SeqCst);
            }
            Ok(())
        }

        async fn send_zoom_relative(&self, zoom: f64, speed: f64) -> TransportResult<()> {
            if zoom == 0.0 && speed == 0.0 {
                self.counts.zoom_stops.fetch_add(1, Ordering::SeqCst);
            }
            Ok(())
        }

        async fn send_pan_tilt_absolute(
            &self,
            _pan: f64,
            _tilt: f64,
            _speed: f64,
        ) -> TransportResult<()> {
            Ok(())
        }

        async fn send_zoom_absolute(&self, _zoom: f64, _speed: f64) -> TransportResult<()> {
            Ok(())
        }

        async fn recall_preset(
            &self,
            _pan: f64,
            _tilt: f64,
            _zoom: f64,
            _focus: f64,
        ) -> TransportResult<()> {
            Ok(())
        }

        async fn send_command(&self, _cmd: Vec<u8>) -> TransportResult<()> {
            Ok(())
        }
    }

    struct SwitchRig {
        logs: Arc<Mutex<HashMap<String, Arc<StopCounts>>>>,
        calls: Arc<AtomicUsize>,
        factory: TransportFactory,
        cached: Option<(Uuid, Arc<dyn CameraTransport>)>,
        was_armed: bool,
    }

    impl SwitchRig {
        fn new() -> Self {
            let logs: Arc<Mutex<HashMap<String, Arc<StopCounts>>>> =
                Arc::new(Mutex::new(HashMap::new()));
            let calls = Arc::new(AtomicUsize::new(0));
            let logs_for_factory = Arc::clone(&logs);
            let calls_for_factory = Arc::clone(&calls);
            let factory: TransportFactory = Arc::new(move |settings| {
                calls_for_factory.fetch_add(1, Ordering::SeqCst);
                let key = settings.ip_address.clone();
                let logs = Arc::clone(&logs_for_factory);
                Box::pin(async move {
                    let counts = logs.lock().unwrap().entry(key).or_default().clone();
                    Ok(Box::new(SwitchTransport { counts }) as Box<dyn CameraTransport>)
                })
            });
            Self {
                logs,
                calls,
                factory,
                cached: None,
                was_armed: true,
            }
        }

        fn camera(name: &str, protocol: CameraProtocol) -> CameraSource {
            CameraSource {
                id: Uuid::new_v4(),
                source_name: name.to_string(),
                control: ControlConnectionSettings {
                    protocol,
                    ip_address: name.to_string(),
                    port: 1259,
                    ..ControlConnectionSettings::default()
                },
                ..CameraSource::default()
            }
        }

        async fn apply(&mut self, target: TickTarget<'_>) -> CacheSync {
            let factory = Arc::clone(&self.factory);
            sync_cached_transport(
                &mut self.cached,
                &mut self.was_armed,
                target,
                move |_protocol| Some(factory),
            )
            .await
        }

        async fn move_cached(&self) {
            let (_, transport) = self.cached.as_ref().expect("cached transport");
            transport
                .send_pan_tilt_relative(0.8, 0.1, 0.4)
                .await
                .expect("mid-move pan/tilt");
            transport
                .send_zoom_relative(0.3, 0.4)
                .await
                .expect("mid-move zoom");
        }

        fn counts(&self, name: &str) -> Arc<StopCounts> {
            self.logs
                .lock()
                .unwrap()
                .get(name)
                .unwrap_or_else(|| panic!("factory never built a transport for {name}"))
                .clone()
        }

        fn saw_factory(&self, name: &str) -> bool {
            self.logs.lock().unwrap().contains_key(name)
        }
    }

    fn assert_one_stop(counts: &StopCounts) {
        assert_eq!(
            counts.pan_tilt_stops.load(Ordering::SeqCst),
            1,
            "pan/tilt stop count"
        );
        assert_eq!(
            counts.zoom_stops.load(Ordering::SeqCst),
            1,
            "zoom stop count"
        );
    }

    fn assert_no_stop(counts: &StopCounts) {
        assert_eq!(counts.pan_tilt_stops.load(Ordering::SeqCst), 0);
        assert_eq!(counts.zoom_stops.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn switch_a_to_b_mid_move_stops_only_the_old_transport() {
        let mut rig = SwitchRig::new();
        let a = SwitchRig::camera("cam-a", CameraProtocol::ViscaUdp);
        let b = SwitchRig::camera("cam-b", CameraProtocol::ViscaUdp);

        let created = rig.apply(TickTarget::Camera(&a)).await;
        assert!(matches!(created, CacheSync::Ready { created: true }));
        rig.move_cached().await;
        assert_eq!(rig.counts("cam-a").moves.load(Ordering::SeqCst), 1);
        assert_no_stop(&rig.counts("cam-a"));

        let switched = rig.apply(TickTarget::Camera(&b)).await;
        assert!(matches!(switched, CacheSync::Ready { created: true }));
        assert_eq!(rig.cached.as_ref().map(|(id, _)| *id), Some(b.id));
        assert_one_stop(&rig.counts("cam-a"));
        assert_no_stop(&rig.counts("cam-b"));
        assert_eq!(rig.counts("cam-b").moves.load(Ordering::SeqCst), 0);

        // Same id on the next tick is not a replacement.
        let held = rig.apply(TickTarget::Camera(&b)).await;
        assert!(matches!(held, CacheSync::Ready { created: false }));
        assert_one_stop(&rig.counts("cam-a"));
        assert_no_stop(&rig.counts("cam-b"));
        assert_eq!(rig.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn switch_to_none_protocol_stops_the_old_transport_once() {
        let mut rig = SwitchRig::new();
        let a = SwitchRig::camera("cam-a", CameraProtocol::ViscaUdp);
        let video_only = SwitchRig::camera("cam-video", CameraProtocol::None);

        rig.apply(TickTarget::Camera(&a)).await;
        rig.move_cached().await;

        let cleared = rig.apply(TickTarget::Camera(&video_only)).await;
        assert!(matches!(cleared, CacheSync::Idle { fail: None }));
        assert!(rig.cached.is_none());
        assert_one_stop(&rig.counts("cam-a"));
        assert!(
            !rig.saw_factory("cam-video"),
            "a None-protocol camera has no transport"
        );

        rig.apply(TickTarget::Camera(&video_only)).await;
        assert_one_stop(&rig.counts("cam-a"));
        assert_eq!(rig.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn clearing_active_camera_stops_the_old_transport_once() {
        let mut rig = SwitchRig::new();
        let a = SwitchRig::camera("cam-a", CameraProtocol::ViscaUdp);

        rig.apply(TickTarget::Camera(&a)).await;
        rig.move_cached().await;

        let cleared = rig.apply(TickTarget::NoCamera).await;
        assert!(matches!(cleared, CacheSync::Idle { fail: None }));
        assert!(rig.cached.is_none());
        assert_one_stop(&rig.counts("cam-a"));

        rig.apply(TickTarget::NoCamera).await;
        assert_one_stop(&rig.counts("cam-a"));
        assert_eq!(rig.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn same_camera_rearm_does_not_send_another_stop() {
        let mut rig = SwitchRig::new();
        let a = SwitchRig::camera("cam-a", CameraProtocol::ViscaUdp);

        let created = rig.apply(TickTarget::Camera(&a)).await;
        assert!(matches!(created, CacheSync::Ready { created: true }));
        rig.move_cached().await;

        // Id unchanged while still armed: not a replacement.
        let held = rig.apply(TickTarget::Camera(&a)).await;
        assert!(matches!(held, CacheSync::Ready { created: false }));
        assert_no_stop(&rig.counts("cam-a"));
        assert_eq!(rig.counts("cam-a").moves.load(Ordering::SeqCst), 1);

        let disarmed = rig.apply(TickTarget::Disarmed).await;
        assert!(matches!(disarmed, CacheSync::Disarmed));
        assert!(rig.cached.is_none());
        assert_one_stop(&rig.counts("cam-a"));

        // Re-arm builds a new transport for the same id and must not stop it.
        let rearmed = rig.apply(TickTarget::Camera(&a)).await;
        assert!(matches!(rearmed, CacheSync::Ready { created: true }));
        assert_eq!(rig.cached.as_ref().map(|(id, _)| *id), Some(a.id));
        assert_one_stop(&rig.counts("cam-a"));
        assert_eq!(rig.calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn send_failures_below_limit_do_not_reset() {
        let mut tracker = SendFailTracker::new();
        let id = Uuid::new_v4();
        let now = Instant::now();
        for n in 1..PTZ_SEND_FAIL_LIMIT {
            let action = tracker.observe(id, true, now);
            assert!(!action.reset, "failure {n} is below {PTZ_SEND_FAIL_LIMIT}");
        }
    }

    #[test]
    fn limit_consecutive_failures_requests_reset_once() {
        let mut tracker = SendFailTracker::new();
        let id = Uuid::new_v4();
        let now = Instant::now();
        let mut resets = 0;
        for _ in 0..PTZ_SEND_FAIL_LIMIT {
            if tracker.observe(id, true, now).reset {
                resets += 1;
            }
        }
        assert_eq!(resets, 1, "the limit crossing requests reset once");
        assert!(
            !tracker.observe(id, true, now).reset,
            "the streak restarts, so the next failure does not reset again"
        );
    }

    #[test]
    fn a_successful_tick_clears_the_failure_count() {
        let mut tracker = SendFailTracker::new();
        let id = Uuid::new_v4();
        let now = Instant::now();
        for _ in 1..PTZ_SEND_FAIL_LIMIT {
            assert!(!tracker.observe(id, true, now).reset);
        }
        let success = tracker.observe(id, false, now);
        assert!(!success.reset);
        assert!(!success.warn);
        for n in 1..PTZ_SEND_FAIL_LIMIT {
            assert!(
                !tracker.observe(id, true, now).reset,
                "failure {n} after a success is a new streak"
            );
        }
        assert!(tracker.observe(id, true, now).reset);
    }

    #[test]
    fn failure_warn_is_rate_limited_per_camera() {
        let mut tracker = SendFailTracker::new();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let t0 = Instant::now();

        let first = tracker.observe(a, true, t0);
        assert!(first.warn, "the first failure for a camera is logged");
        assert!(!first.reset);

        let again = tracker.observe(a, true, t0 + Duration::from_secs(1));
        assert!(!again.warn, "the same camera stays quiet inside 5 s");

        let later = tracker.observe(a, true, t0 + SEND_FAIL_WARN_INTERVAL);
        assert!(
            later.warn,
            "the same camera logs again once 5 s have passed"
        );

        let other = tracker.observe(b, true, t0 + SEND_FAIL_WARN_INTERVAL);
        assert!(other.warn, "a different camera logs immediately");
    }

    #[tokio::test]
    async fn reset_clears_cached_transport_so_sync_recreates_it() {
        let mut rig = SwitchRig::new();
        let camera = SwitchRig::camera("cam-a", CameraProtocol::ViscaSerial);

        let created = rig.apply(TickTarget::Camera(&camera)).await;
        assert!(matches!(created, CacheSync::Ready { created: true }));
        rig.move_cached().await;
        assert_eq!(rig.calls.load(Ordering::SeqCst), 1);
        assert_eq!(rig.counts("cam-a").moves.load(Ordering::SeqCst), 1);

        let mut tracker = SendFailTracker::new();
        let now = Instant::now();
        let mut reset = false;
        for _ in 0..PTZ_SEND_FAIL_LIMIT {
            reset = tracker.observe(camera.id, true, now).reset;
        }
        assert!(reset, "the limit asks the loop to drop the dead transport");

        drop_dead_transport(&mut rig.cached);
        assert!(rig.cached.is_none());
        assert_no_stop(&rig.counts("cam-a"));

        let recreated = rig.apply(TickTarget::Camera(&camera)).await;
        assert!(matches!(recreated, CacheSync::Ready { created: true }));
        assert_eq!(rig.cached.as_ref().map(|(id, _)| *id), Some(camera.id));
        assert_eq!(rig.calls.load(Ordering::SeqCst), 2);
        assert_no_stop(&rig.counts("cam-a"));
    }

    #[test]
    fn a_new_transport_clears_the_failure_streak() {
        let mut tracker = SendFailTracker::new();
        let id = Uuid::new_v4();
        let now = Instant::now();
        for _ in 1..PTZ_SEND_FAIL_LIMIT {
            assert!(!tracker.observe(id, true, now).reset);
        }
        tracker.clear_streak();
        for n in 1..PTZ_SEND_FAIL_LIMIT {
            assert!(
                !tracker.observe(id, true, now).reset,
                "failure {n} on the new transport is a new streak"
            );
        }
        assert!(tracker.observe(id, true, now).reset);
    }

    #[test]
    fn dead_link_marks_only_live_cameras_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = CameraManager::new(dir.path().to_path_buf());
        let camera = SwitchRig::camera("cam-a", CameraProtocol::ViscaSerial);
        let id = camera.id;
        mgr.add_camera(camera).unwrap();

        for (before, changed) in [
            (CameraConnectionStatus::Connected, true),
            (CameraConnectionStatus::Streaming, true),
            (CameraConnectionStatus::Disconnected, false),
            (CameraConnectionStatus::Error, false),
        ] {
            mgr.update_camera_status(&id, before.clone());
            assert_eq!(mark_error_if_live(&mut mgr, &id), changed, "{before:?}");
            let after = mgr.get_camera(&id).unwrap().status.clone();
            let want = if changed {
                CameraConnectionStatus::Error
            } else {
                before
            };
            assert_eq!(format!("{after:?}"), format!("{want:?}"));
        }
        assert!(!mark_error_if_live(&mut mgr, &Uuid::new_v4()));
    }

    #[test]
    fn ptz_loop_delays_missed_ticks() {
        assert!(matches!(
            ptz_missed_tick_behavior(),
            tokio::time::MissedTickBehavior::Delay
        ));
    }

    #[test]
    fn latest_wins_keeps_only_the_newest_pending_command() {
        let mut wins = LatestWins::new();
        assert!(matches!(wins.submit(1), CoalesceSubmit::Start(1)));
        assert!(matches!(wins.submit(2), CoalesceSubmit::Replaced));
        assert!(matches!(wins.submit(3), CoalesceSubmit::Replaced));
        wins.complete();
        assert_eq!(wins.take_pending(), Some(3));
    }

    #[test]
    fn latest_wins_fresh_submit_drops_the_pending_command() {
        let mut wins = LatestWins::new();
        assert!(matches!(wins.submit(1), CoalesceSubmit::Start(1)));
        assert!(matches!(wins.submit(2), CoalesceSubmit::Replaced));
        wins.complete();
        assert!(matches!(wins.submit(4), CoalesceSubmit::Start(4)));
        wins.complete();
        assert_eq!(wins.take_pending(), None);
    }

    #[test]
    fn latest_wins_idle_stop_replaces_a_queued_move() {
        let mut wins = LatestWins::new();
        let _ = wins.submit(5);
        let _ = wins.submit(6);
        wins.supersede_with_stop(0);
        wins.complete();
        assert_eq!(wins.take_pending(), Some(0));
    }

    #[test]
    fn latest_wins_clear_drops_inflight_and_pending() {
        let mut wins = LatestWins::new();
        let _ = wins.submit(1);
        let _ = wins.submit(2);
        wins.clear();
        assert!(matches!(wins.submit(9), CoalesceSubmit::Start(9)));
        wins.complete();
        assert_eq!(wins.take_pending(), None);
    }

    #[test]
    fn plan_uvc_idle_does_not_replay_a_queued_move() {
        let mut wins = LatestWins::new();
        let now = Instant::now();
        let start = plan_uvc_command(
            &mut wins,
            UvcSample {
                moving: true,
                stop_due: false,
                send_zoom_stop: false,
                pan: 1.0,
                tilt: 0.5,
                speed: 0.4,
                zoom: 0.0,
                zoom_speed: 0.0,
                sampled_at: now,
            },
        );
        assert!(start.is_some());
        let queued = plan_uvc_command(
            &mut wins,
            UvcSample {
                moving: true,
                stop_due: false,
                send_zoom_stop: false,
                pan: -1.0,
                tilt: -0.5,
                speed: 0.4,
                zoom: 0.0,
                zoom_speed: 0.0,
                sampled_at: now,
            },
        );
        assert!(queued.is_none());
        wins.complete();
        let idle = plan_uvc_command(
            &mut wins,
            UvcSample {
                moving: false,
                stop_due: false,
                send_zoom_stop: false,
                pan: 0.0,
                tilt: 0.0,
                speed: 0.0,
                zoom: 0.0,
                zoom_speed: 0.0,
                sampled_at: now,
            },
        );
        let idle = idle.expect("stop");
        assert!(idle.is_stop());
        assert_eq!(idle.pan, 0.0);
        assert_eq!(idle.tilt, 0.0);
    }
}
