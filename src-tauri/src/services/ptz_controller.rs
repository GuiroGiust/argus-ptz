use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};
use uuid::Uuid;

use crate::models::{
    BezierParams, CameraProtocol, ControllerProfile, CurveType, JoystickValues, VendorProfile,
};
use crate::services::latency_window::LatencyWindow;
use crate::state::AppState;
use crate::transports::CameraTransport;

type JoinHandle = tauri::async_runtime::JoinHandle<()>;

const PTZ_LOOP_INTERVAL: Duration = Duration::from_millis(50);
/// Log rolling dispatch p50/p95 every N sends (~5 s of continuous driving).
const DISPATCH_LOG_EVERY: u64 = 100;

/// Tick start (input snapshot) → transport send returned. Pure in-loop bookkeeping, no locks.
fn record_dispatch(window: &mut LatencyWindow, tick_start: Instant) {
    window.record(tick_start.elapsed());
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

/// Fallback if UI Speed scale is missing (matches frontend DEFAULT_SPEED_MULTIPLIER).
const DEFAULT_SPEED_MULTIPLIER: f64 = 0.5;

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

async fn run_loop(app_handle: AppHandle, running: Arc<AtomicBool>) {
    let mut interval = tokio::time::interval(PTZ_LOOP_INTERVAL);
    let mut cached_transport: Option<(Uuid, Box<dyn CameraTransport>)> = None;
    let mut last_values = JoystickValues::default();
    let mut last_stop_request = Instant::now();
    let mut stop_cycle_count = 0u32;
    let mut cached_rests: HashMap<String, f64> = HashMap::new();
    let mut cached_rests_for: String = String::new();
    let mut rest_reload_ticks: u32 = 0;
    let mut last_create_fail_log: Option<(Uuid, Instant)> = None;
    let mut was_armed = true;
    let mut dispatch_lat = LatencyWindow::new(200);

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

        // Outside Main Cameras (or Remap open): no stick/mouse PTZ. Drop transport so
        // reconnect seeds cleanly; do not send continuous motion.
        if !armed {
            if was_armed {
                // Best-effort stop on cached transport when leaving Cameras.
                if let Some((_, ref transport)) = cached_transport {
                    let _ = transport.send_pan_tilt_relative(0.0, 0.0, 0.0).await;
                    let _ = transport.send_zoom_relative(0.0, 0.0).await;
                }
                was_armed = false;
            }
            cached_transport = None;
            last_values = JoystickValues::default();
            continue;
        }
        was_armed = true;

        let Some(camera) = active_camera else {
            cached_transport = None;
            continue;
        };

        // Video-only cameras: no transport, quiet skip (do not spam warnings).
        if matches!(camera.control.protocol, CameraProtocol::None) {
            cached_transport = None;
            continue;
        }

        let needs_recreate = cached_transport
            .as_ref()
            .map(|(id, _)| *id != camera.id)
            .unwrap_or(true);

        if needs_recreate {
            let transport_registry = app_handle
                .state::<AppState>()
                .transport_registry
                .clone();
            let mut control = camera.control.clone().with_uvc_identity(&camera.uvc);
            if control.port == 0 {
                control.port = match control.protocol {
                    CameraProtocol::ViscaUdp => 52381,
                    CameraProtocol::ObsbotOsc => 16284,
                    _ => control.port,
                };
            }
            let factory = transport_registry
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get_factory(&control.protocol);
            match factory {
                Some(f) => match f(control).await {
                    Ok(t) => {
                        // Seed OBSBOT software pose so relative steps continue across recreates.
                        {
                            let state = app_handle.state::<AppState>();
                            state.seed_transport_pose(&camera.id, t.as_ref());
                        }
                        cached_transport = Some((camera.id, t));
                        last_create_fail_log = None;
                    }
                    Err(e) => {
                        cached_transport = None;
                        let should_log = last_create_fail_log
                            .map(|(id, t)| id != camera.id || t.elapsed() >= Duration::from_secs(5))
                            .unwrap_or(true);
                        if should_log {
                            tracing::warn!(
                                "Failed to create transport for {}: {e}",
                                camera.source_name
                            );
                            last_create_fail_log = Some((camera.id, Instant::now()));
                        }
                        continue;
                    }
                },
                None => {
                    cached_transport = None;
                    let should_log = last_create_fail_log
                        .map(|(id, t)| id != camera.id || t.elapsed() >= Duration::from_secs(5))
                        .unwrap_or(true);
                    if should_log {
                        tracing::warn!("No transport factory for {:?}", camera.control.protocol);
                        last_create_fail_log = Some((camera.id, Instant::now()));
                    }
                    continue;
                }
            }
        }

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
        if !moving {
            let was_moving = last_values.pan != 0.0
                || last_values.tilt != 0.0
                || last_values.zoom != 0.0;
            let debounce_ms = if stop_cycle_count == 0 { 800 } else { 300 };

            if was_moving || last_stop_request.elapsed() >= Duration::from_millis(debounce_ms) {
                transport.send_pan_tilt_relative(0.0, 0.0, 0.0).await.ok();
                if zoom != last_values.zoom {
                    transport.send_zoom_relative(0.0, 0.0).await.ok();
                }
                last_stop_request = Instant::now();
                stop_cycle_count += 1;
                record_dispatch(&mut dispatch_lat, tick_start);
            }
            // Do NOT record pose while idle — would overwrite progress from mouse one-shots
            // with a stale loop-transport pose (often stuck at 0° for OBSBOT).
        } else {
            transport
                .send_pan_tilt_relative(pan, tilt, speed)
                .await
                .ok();
            transport.send_zoom_relative(zoom, zoom_speed).await.ok();
            record_dispatch(&mut dispatch_lat, tick_start);
            stop_cycle_count = 0;
            let state = app_handle.state::<AppState>();
            state.record_transport_pose(camera.id, transport.as_ref());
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
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::sync::Barrier;

    use super::*;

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

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Tick {
        /// Stick deflected: the pan/tilt + zoom pair `run_loop` sends while moving.
        Move,
        /// Stick centered: the zero pair `run_loop` sends when a move ends.
        Center,
    }

    #[derive(Debug, PartialEq, Eq)]
    enum Ack {
        Sent,
        Exited,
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

    async fn recv_ack(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Ack>) -> Ack {
        match tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
            Ok(Some(ack)) => ack,
            Ok(None) => panic!("ack channel closed"),
            Err(_) => panic!("timed out waiting for the PTZ loop"),
        }
    }

    /// Dispatch `ticks`, then `PtzController::stop`.
    ///
    /// The body is a model of `run_loop`'s exit path, not `run_loop` itself (that needs an
    /// `AppHandle`), so this test documents the gap until a seam lets it drive the real loop.
    /// It follows `run_loop`: each wake re-reads the run token and, once `stop`
    /// has cleared it, breaks without `send_pan_tilt_relative(0, 0, 0)` or
    /// `send_zoom_relative(0, 0)`. `Tick::Move` sends the moving pair; `Tick::Center`
    /// sends the zero pair.
    async fn drive(ticks: &[Tick]) -> Vec<PtzSend> {
        let ctl = PtzController::default();
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let transport = Arc::new(RecordingTransport {
            log: Arc::clone(&log),
        });
        let (step_tx, mut step_rx) = tokio::sync::mpsc::unbounded_channel::<Tick>();
        let (ack_tx, mut ack_rx) = tokio::sync::mpsc::unbounded_channel::<Ack>();

        ctl.start_with(move |running| {
            let transport = Arc::clone(&transport);
            async move {
                while let Some(tick) = step_rx.recv().await {
                    if !running.load(Ordering::SeqCst) {
                        let _ = ack_tx.send(Ack::Exited);
                        break;
                    }
                    match tick {
                        Tick::Move => {
                            transport.send_pan_tilt_relative(1.0, 0.0, 0.5).await.ok();
                            transport.send_zoom_relative(0.25, 0.5).await.ok();
                        }
                        Tick::Center => {
                            transport.send_pan_tilt_relative(0.0, 0.0, 0.0).await.ok();
                            transport.send_zoom_relative(0.0, 0.0).await.ok();
                        }
                    }
                    let _ = ack_tx.send(Ack::Sent);
                }
            }
        });

        for tick in ticks {
            step_tx.send(*tick).expect("step channel open");
            let ack = recv_ack(&mut ack_rx).await;
            assert_eq!(ack, Ack::Sent, "tick {tick:?} was not dispatched");
        }
        ctl.stop();
        assert!(!ctl.is_running(), "stop() marks the controller idle");
        // One more wake: `run_loop` notices cancel only after the next interval tick.
        step_tx.send(Tick::Move).expect("wake channel open");
        let ack = recv_ack(&mut ack_rx).await;
        assert_eq!(ack, Ack::Exited, "cancel must be observed on the next tick");
        let sent = log.lock().unwrap().clone();
        sent
    }

    /// Cancel tick `k` means `k` move dispatches finished, then `stop`.
    ///
    /// Failing tick 1: the first move is still open when the loop goes idle.
    /// Tick 0 (no dispatch) stays closed. Later move ticks fail the same way.
    /// `run_loop` breaks on a clear run token and never sends the matching stop.
    #[tokio::test]
    #[ignore = "failing tick 1"]
    async fn cancel_at_any_tick_pairs_every_move_with_stop() {
        const N: usize = 8;

        let closed = drive(&[Tick::Move, Tick::Center]).await;
        assert!(
            open_move(&closed).is_none(),
            "a center tick must close the move before cancel, log={closed:?}"
        );

        for cancel_tick in 0..N {
            let ticks = vec![Tick::Move; cancel_tick];
            let log = drive(&ticks).await;
            let channel = open_move(&log);
            assert!(
                channel.is_none(),
                "failing tick {cancel_tick}: {channel:?} move has no matching stop before idle; log={log:?}"
            );
        }
    }
}
