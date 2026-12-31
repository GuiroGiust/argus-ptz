use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use uuid::Uuid;

use crate::models::{ControllerProfile, JoystickValues, PtzPose};
use crate::services::{
    CameraManager, DiscoveryService, InputService, LatencyMonitor, ObsService, PatrolService,
    PtzController, TrackingService,
};
use crate::transports::{CameraTransport, TransportRegistry};
use crate::video::VideoManager;

/// UI mouse/keyboard **axes** only (pan/tilt/zoom in [-1, 1]).
/// Speed uses `ui_ptz_speed_scale` (Speed slider) or controller speed-axis override — not stored here.
#[derive(Debug, Clone, Copy)]
pub struct ManualPtzOverride {
    pub pan: f64,
    pub tilt: f64,
    pub zoom: f64,
}

/// Spec §8.4 runtime-only reconnect bookkeeping (never persisted; not part of `CameraSource`).
/// `auto_reconnect`: cameras seen Connected/Streaming this session and not user-disconnected.
/// `in_flight`: single-flight guard shared by `connect_camera` and the reconnect loop.
/// Locks are held only for a set op, never across awaits or IO.
#[derive(Default)]
pub struct ReconnectGate {
    auto_reconnect: Mutex<HashSet<Uuid>>,
    in_flight: Mutex<HashSet<Uuid>>,
}

/// Held while a connect/probe runs; releases the camera's in-flight slot on drop.
pub struct InFlight<'a> {
    gate: &'a ReconnectGate,
    id: Uuid,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        lock(&self.gate.in_flight).remove(&self.id);
    }
}

fn lock(m: &Mutex<HashSet<Uuid>>) -> std::sync::MutexGuard<'_, HashSet<Uuid>> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl ReconnectGate {
    pub fn set_auto_reconnect(&self, id: Uuid, on: bool) {
        let mut set = lock(&self.auto_reconnect);
        if on {
            set.insert(id);
        } else {
            set.remove(&id);
        }
    }

    pub fn auto_reconnect(&self, id: &Uuid) -> bool {
        lock(&self.auto_reconnect).contains(id)
    }

    /// `None` when a connect/probe for `id` is already in flight.
    pub fn try_begin(&self, id: Uuid) -> Option<InFlight<'_>> {
        // Release the set lock before building the guard (its Drop re-locks).
        let inserted = lock(&self.in_flight).insert(id);
        inserted.then(|| InFlight { gate: self, id })
    }
}

pub struct AppState {
    pub camera_manager: Arc<RwLock<CameraManager>>,
    pub ptz_controller: Arc<RwLock<PtzController>>,
    pub input_service: Arc<RwLock<InputService>>,
    pub discovery_service: Arc<RwLock<DiscoveryService>>,
    pub transport_registry: Arc<RwLock<TransportRegistry>>,
    pub active_profiles: Arc<RwLock<HashMap<String, ControllerProfile>>>,
    pub configured_controller_names: Arc<RwLock<HashSet<String>>>,
    pub joystick_values: Arc<RwLock<JoystickValues>>,
    /// When `Some`, PTZ loop uses these axes instead of HID joystick (mouse/keyboard).
    pub manual_ptz_override: Arc<RwLock<Option<ManualPtzOverride>>>,
    /// Main Cameras "Speed" slider [0.05, 1]: **default** mult for pan/tilt & zoom.
    /// Replaced only when a controller speed axis is above its dead zone.
    /// Final send speed = mult × camera.control.default_{pan_tilt,zoom}_speed.
    pub ui_ptz_speed_scale: Arc<RwLock<f64>>,
    /// Last software-tracked PTZ pose per camera (OBSBOT absolute coords, etc.).
    /// Cleared on link loss and on reconnect so New Center cannot reuse a pre-unplug pose.
    pub last_ptz_pose: Arc<RwLock<HashMap<Uuid, PtzPose>>>,
    /// Legacy flag (UI/query); prefer latency_monitor_svc.
    pub latency_monitor: Arc<RwLock<bool>>,
    pub latency_monitor_svc: Arc<RwLock<LatencyMonitor>>,
    pub patrol_service: Arc<RwLock<PatrolService>>,
    pub obs_service: Arc<ObsService>,
    pub video_manager: Arc<RwLock<VideoManager>>,
    /// Detector session is loaded only while tracking is enabled.
    pub tracking_service: Arc<TrackingService>,
    /// When false, PTZ loop and discrete camera actions are suppressed (not on Main Cameras,
    /// or Controller Remap is open).
    pub ptz_input_armed: Arc<AtomicBool>,
    pub reconnect_gate: Arc<ReconnectGate>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            camera_manager: Arc::new(RwLock::new(CameraManager::default())),
            ptz_controller: Arc::new(RwLock::new(PtzController::default())),
            input_service: Arc::new(RwLock::new(InputService::default())),
            discovery_service: Arc::new(RwLock::new(DiscoveryService::default())),
            transport_registry: Arc::new(RwLock::new(TransportRegistry::new())),
            active_profiles: Arc::new(RwLock::new(HashMap::new())),
            configured_controller_names: Arc::new(RwLock::new(HashSet::new())),
            joystick_values: Arc::new(RwLock::new(JoystickValues::default())),
            manual_ptz_override: Arc::new(RwLock::new(None)),
            ui_ptz_speed_scale: Arc::new(RwLock::new(0.5)),
            last_ptz_pose: Arc::new(RwLock::new(HashMap::new())),
            latency_monitor: Arc::new(RwLock::new(false)),
            latency_monitor_svc: Arc::new(RwLock::new(LatencyMonitor::default())),
            patrol_service: Arc::new(RwLock::new(PatrolService::default())),
            obs_service: Arc::new(ObsService::default()),
            video_manager: Arc::new(RwLock::new(VideoManager::new())),
            tracking_service: Arc::new(TrackingService::with_default_resources()),
            // Start armed; FE sets false when leaving Main Cameras / opening Remap.
            ptz_input_armed: Arc::new(AtomicBool::new(true)),
            reconnect_gate: Arc::new(ReconnectGate::default()),
        }
    }
}

impl AppState {
    pub fn is_ptz_input_armed(&self) -> bool {
        self.ptz_input_armed.load(Ordering::SeqCst)
    }

    pub fn set_ptz_input_armed(&self, armed: bool) {
        self.ptz_input_armed.store(armed, Ordering::SeqCst);
    }

    pub fn get_last_pose(&self, id: &Uuid) -> Option<PtzPose> {
        self.last_ptz_pose
            .read()
            .ok()
            .and_then(|m| m.get(id).copied())
    }

    pub fn set_last_pose(&self, id: Uuid, pose: PtzPose) {
        if let Ok(mut m) = self.last_ptz_pose.write() {
            m.insert(id, pose);
        }
    }

    /// Drop one camera's cached pose. Other cameras stay. After this,
    /// [`Self::seed_transport_pose`] will not write that camera's old pose.
    pub fn clear_last_pose(&self, id: &Uuid) {
        if let Ok(mut m) = self.last_ptz_pose.write() {
            m.remove(id);
        }
    }

    /// Seed transport from last known pose and record pose after commands.
    pub fn seed_transport_pose(&self, id: &Uuid, transport: &dyn CameraTransport) {
        if let Some(pose) = self.get_last_pose(id) {
            transport.seed_pose(pose.pan, pose.tilt, pose.zoom);
        }
    }

    pub fn record_transport_pose(&self, id: Uuid, transport: &dyn CameraTransport) {
        if let Some((pan, tilt, zoom)) = transport.current_pose() {
            self.set_last_pose(id, PtzPose { pan, tilt, zoom });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use async_trait::async_trait;
    use uuid::Uuid;

    use super::{lock, AppState, ReconnectGate};
    use crate::models::PtzPose;
    use crate::transports::traits::{CameraTransport, TransportResult};

    #[derive(Debug, Default)]
    struct SeedSpy {
        seeded: AtomicBool,
    }

    impl SeedSpy {
        fn was_seeded(&self) -> bool {
            self.seeded.load(Ordering::SeqCst)
        }

        fn reset(&self) {
            self.seeded.store(false, Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl CameraTransport for SeedSpy {
        async fn send_async(&self, _c: Vec<u8>, _d: u64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_relative(&self, _p: f64, _t: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_relative(&self, _z: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_absolute(&self, _p: f64, _t: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_absolute(&self, _z: f64, _s: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn recall_preset(&self, _p: f64, _t: f64, _z: f64, _f: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_command(&self, _c: Vec<u8>) -> TransportResult<()> {
            Ok(())
        }
        fn seed_pose(&self, _pan: f64, _tilt: f64, _zoom: f64) {
            self.seeded.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn clear_last_pose_drops_only_that_camera() {
        let state = AppState::default();
        let dropped = Uuid::new_v4();
        let kept = Uuid::new_v4();
        state.set_last_pose(
            dropped,
            PtzPose {
                pan: 0.2,
                tilt: -0.3,
                zoom: 0.4,
            },
        );
        state.set_last_pose(
            kept,
            PtzPose {
                pan: -0.5,
                tilt: 0.6,
                zoom: 0.7,
            },
        );

        state.clear_last_pose(&dropped);

        assert!(state.get_last_pose(&dropped).is_none());
        let still = state.get_last_pose(&kept).expect("other camera stays");
        assert_eq!((still.pan, still.tilt, still.zoom), (-0.5, 0.6, 0.7));
    }

    #[test]
    fn clear_last_pose_does_not_reseed_transport() {
        let state = AppState::default();
        let id = Uuid::new_v4();
        state.set_last_pose(
            id,
            PtzPose {
                pan: 0.2,
                tilt: -0.3,
                zoom: 0.4,
            },
        );
        let spy = SeedSpy::default();
        state.seed_transport_pose(&id, &spy);
        assert!(spy.was_seeded(), "cached pose is what seed applies");

        state.clear_last_pose(&id);
        spy.reset();
        state.seed_transport_pose(&id, &spy);
        assert!(
            !spy.was_seeded(),
            "cleared pose must not be written back onto the transport"
        );
    }

    #[test]
    fn try_begin_holds_slot_until_guard_drops() {
        let gate = ReconnectGate::default();
        let id = Uuid::new_v4();

        let guard = gate.try_begin(id).expect("slot starts free");
        assert!(
            gate.try_begin(id).is_none(),
            "second try_begin is refused while the guard is alive"
        );
        drop(guard);
        assert!(
            gate.try_begin(id).is_some(),
            "slot is free again after the guard drops"
        );
    }

    #[test]
    fn try_begin_distinct_ids_are_independent() {
        let gate = ReconnectGate::default();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();

        let guard_a = gate.try_begin(a).expect("a starts free");
        let guard_b = gate.try_begin(b).expect("b is free while a is held");
        assert!(gate.try_begin(a).is_none(), "a stays held");
        drop(guard_a);
        assert!(gate.try_begin(a).is_some(), "a freed without releasing b");
        assert!(gate.try_begin(b).is_none(), "b still held");
        drop(guard_b);
    }

    #[test]
    fn set_auto_reconnect_toggles() {
        let gate = ReconnectGate::default();
        let id = Uuid::new_v4();

        assert!(!gate.auto_reconnect(&id), "default is off");
        gate.set_auto_reconnect(id, true);
        assert!(gate.auto_reconnect(&id));
        gate.set_auto_reconnect(id, false);
        assert!(!gate.auto_reconnect(&id));
    }

    #[test]
    fn set_auto_reconnect_off_unknown_is_noop() {
        let gate = ReconnectGate::default();
        let unknown = Uuid::new_v4();
        let kept = Uuid::new_v4();

        gate.set_auto_reconnect(kept, true);
        gate.set_auto_reconnect(unknown, false);
        assert!(!gate.auto_reconnect(&unknown));
        assert!(gate.auto_reconnect(&kept), "other ids stay flagged");
    }

    #[test]
    fn guard_drop_after_panic_frees_poisoned_slot() {
        let gate = ReconnectGate::default();
        let id = Uuid::new_v4();

        let panicked = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let _guard = gate.try_begin(id).expect("slot starts free");
                    // Poison `in_flight` while the guard is still alive. Drop then
                    // runs on the outer unwind and must take the poisoned lock
                    // (`lock`'s `unwrap_or_else(into_inner)`).
                    let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let _held = lock(&gate.in_flight);
                        panic!("poison in_flight");
                    }));
                    assert!(poisoned.is_err(), "panic while holding in_flight");
                    panic!("drop guard during unwind");
                })
                .join()
                .is_err()
        });

        assert!(panicked, "scoped thread panicked with the guard held");
        assert!(
            gate.in_flight.lock().is_err(),
            "in_flight mutex stays poisoned after the guard drop"
        );
        assert!(
            gate.try_begin(id).is_some(),
            "poisoned drop still released the slot"
        );
    }
}
