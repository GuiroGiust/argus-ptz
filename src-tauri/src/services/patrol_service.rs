//! Patrol: cycle active/target camera through presets with dwell times.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

use crate::models::{AppError, AppErrorDto, CameraProtocol};
use crate::state::AppState;

type JoinHandle = tokio::task::JoinHandle<()>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatrolStep {
    pub preset_number: u32,
    /// Dwell time in seconds (clamped 1..=300 when starting).
    pub dwell_secs: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PatrolProgressPayload {
    pub camera_id: String,
    pub preset_number: u32,
    pub step_index: usize,
    pub step_count: usize,
    pub running: bool,
    pub message: String,
}

/// Side effects a patrol loop needs. Production uses [`AppHandle`]; tests use a fake.
#[async_trait]
pub(crate) trait PatrolHost: Send + Sync + 'static {
    fn emit_progress(&self, p: &PatrolProgressPayload);
    async fn recall(&self, camera_id: Uuid, preset: u32) -> Result<(), AppError>;

    #[cfg(test)]
    fn observe_run(&self, _token: &Arc<RunToken>) {}
}

#[async_trait]
impl PatrolHost for AppHandle {
    fn emit_progress(&self, p: &PatrolProgressPayload) {
        let _ = self.emit(crate::events::PATROL_PROGRESS, p);
    }

    async fn recall(&self, camera_id: Uuid, preset: u32) -> Result<(), AppError> {
        let state = self.state::<AppState>();
        let id = camera_id.to_string();
        crate::commands::preset_commands::recall_preset_with_offset(&state, &id, preset)
            .await
            .map_err(app_error_from_dto)
    }
}

/// Cancel token for one patrol run. `replaced` marks a run cancelled by a
/// newer `start`; it must not emit its "Patrol stopped" after the new run's
/// progress, or the UI flips to stopped while the new run drives the camera.
#[derive(Default)]
pub(crate) struct RunToken {
    running: AtomicBool,
    replaced: AtomicBool,
}

impl RunToken {
    fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

pub struct PatrolService {
    /// Cancel token of the active run. Each start installs a fresh `Arc`;
    /// the previous loop keeps the old one and sees `false`.
    running: Mutex<Arc<RunToken>>,
    handle: Mutex<Option<JoinHandle>>,
    camera_id: Mutex<Option<Uuid>>,
}

impl Default for PatrolService {
    fn default() -> Self {
        Self {
            running: Mutex::new(Arc::new(RunToken::default())),
            handle: Mutex::new(None),
            camera_id: Mutex::new(None),
        }
    }
}

impl PatrolService {
    pub fn is_running(&self) -> bool {
        self.running
            .lock()
            .map(|running| running.is_running())
            .unwrap_or(false)
    }

    pub fn stop(&self) {
        let running = self.running.lock().ok();
        if let Some(running) = running.as_ref() {
            running.running.store(false, Ordering::SeqCst);
        }
        if let Ok(mut h) = self.handle.lock() {
            // Detach so the loop can leave its dwell slice and emit "Patrol stopped".
            // Aborting drops the task on the in-flight sleep and skips that emit.
            h.take();
        }
        if let Ok(mut id) = self.camera_id.lock() {
            id.take();
        }
    }

    pub fn start(
        &self,
        app: AppHandle,
        camera_id: Uuid,
        steps: Vec<PatrolStep>,
    ) -> Result<(), AppError> {
        self.start_with(app, camera_id, steps)
    }

    pub(crate) fn start_with<H: PatrolHost>(
        &self,
        host: H,
        camera_id: Uuid,
        steps: Vec<PatrolStep>,
    ) -> Result<(), AppError> {
        if steps.is_empty() {
            return Err(AppError::Internal(
                "Patrol requires at least one step".to_string(),
            ));
        }

        let running = Arc::new(RunToken {
            running: AtomicBool::new(true),
            replaced: AtomicBool::new(false),
        });

        let mut current = self.running.lock().unwrap();
        current.replaced.store(true, Ordering::SeqCst);
        current.running.store(false, Ordering::SeqCst);
        if let Ok(mut h) = self.handle.lock() {
            h.take();
        }
        *current = running.clone();
        *self.camera_id.lock().unwrap() = Some(camera_id);

        // Current runtime: Tauri commands, and the paused runtime in tests.
        // `tauri::async_runtime::spawn` keeps its own runtime, so `start_paused` would not
        // advance these dwell sleeps.
        let handle = tokio::spawn(async move {
            run_patrol(host, camera_id, steps, running).await;
        });
        *self.handle.lock().unwrap() = Some(handle);
        Ok(())
    }
}

async fn run_patrol<H: PatrolHost>(
    host: H,
    camera_id: Uuid,
    steps: Vec<PatrolStep>,
    running: Arc<RunToken>,
) {
    #[cfg(test)]
    host.observe_run(&running);

    let cam_id_str = camera_id.to_string();
    let step_count = steps.len();

    while running.is_running() {
        for (step_index, step) in steps.iter().enumerate() {
            if !running.is_running() {
                break;
            }

            let dwell = step.dwell_secs.clamp(1, 300);
            host.emit_progress(&PatrolProgressPayload {
                camera_id: cam_id_str.clone(),
                preset_number: step.preset_number,
                step_index,
                step_count,
                running: true,
                message: format!(
                    "Recalling preset {} (step {}/{})",
                    step.preset_number,
                    step_index + 1,
                    step_count
                ),
            });

            if let Err(e) = host.recall(camera_id, step.preset_number).await {
                tracing::warn!(error = %e, "patrol recall failed");
                let camera_gone = matches!(e, AppError::CameraNotFound(_));
                host.emit_progress(&PatrolProgressPayload {
                    camera_id: cam_id_str.clone(),
                    preset_number: step.preset_number,
                    step_index,
                    step_count,
                    running: true,
                    message: format!("Error: {e}"),
                });
                if camera_gone {
                    // A removed camera fails every later step. Stop instead of
                    // emitting CameraNotFound on each dwell. The tail emit is
                    // "Patrol stopped" unless this run was replaced.
                    running.running.store(false, Ordering::SeqCst);
                    break;
                }
            }

            // Interruptible dwell
            let slices = (dwell * 10).max(1);
            for _ in 0..slices {
                if !running.is_running() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }

    if running.replaced.load(Ordering::SeqCst) {
        return;
    }
    host.emit_progress(&PatrolProgressPayload {
        camera_id: cam_id_str,
        preset_number: 0,
        step_index: 0,
        step_count,
        running: false,
        message: "Patrol stopped".to_string(),
    });
}

/// `recall_preset_with_offset` returns an IPC DTO. CameraNotFound must stay
/// that variant so the loop stops; other codes keep the original Display text.
fn app_error_from_dto(dto: AppErrorDto) -> AppError {
    let message = dto.message;
    match dto.code.as_str() {
        "CameraNotFound" => AppError::CameraNotFound(strip_prefix(&message, "Camera not found: ")),
        "Internal" => AppError::Internal(strip_prefix(&message, "Internal error: ")),
        "ProtocolNotSupported" => AppError::ProtocolNotSupported(protocol_from_name(
            &strip_prefix(&message, "Protocol not supported: "),
        )),
        "TransportError" => transport_error_from_message(message),
        _ => AppError::Internal(message),
    }
}

fn strip_prefix(message: &str, prefix: &str) -> String {
    message.strip_prefix(prefix).unwrap_or(message).to_string()
}

fn protocol_from_name(name: &str) -> CameraProtocol {
    match name {
        "ViscaUdp" => CameraProtocol::ViscaUdp,
        "ViscaSerial" => CameraProtocol::ViscaSerial,
        "ObsbotOsc" => CameraProtocol::ObsbotOsc,
        "Uvc" => CameraProtocol::Uvc,
        "Ndi" => CameraProtocol::Ndi,
        "Rtmp" => CameraProtocol::Rtmp,
        "None" => CameraProtocol::None,
        _ => CameraProtocol::Unknown,
    }
}

fn transport_error_from_message(message: String) -> AppError {
    const PREFIX: &str = "Transport error for camera '";
    match message
        .strip_prefix(PREFIX)
        .and_then(|rest| rest.split_once("': "))
    {
        Some((camera, detail)) => AppError::TransportError {
            camera: camera.to_string(),
            message: detail.to_string(),
        },
        None => AppError::TransportError {
            camera: String::new(),
            message,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Record {
        emits: Vec<PatrolProgressPayload>,
        recalls: Vec<u32>,
        fail_presets: Vec<u32>,
        missing_camera: bool,
    }

    #[derive(Clone, Default)]
    struct FakeHost {
        inner: Arc<Mutex<Record>>,
    }

    impl FakeHost {
        fn failing(presets: Vec<u32>) -> Self {
            Self {
                inner: Arc::new(Mutex::new(Record {
                    fail_presets: presets,
                    ..Record::default()
                })),
            }
        }

        fn camera_not_found() -> Self {
            Self {
                inner: Arc::new(Mutex::new(Record {
                    missing_camera: true,
                    ..Record::default()
                })),
            }
        }

        fn presets(&self) -> Vec<u32> {
            self.inner.lock().unwrap().recalls.clone()
        }

        fn emits(&self) -> Vec<PatrolProgressPayload> {
            self.inner.lock().unwrap().emits.clone()
        }
    }

    fn step(preset_number: u32, dwell_secs: u32) -> PatrolStep {
        PatrolStep {
            preset_number,
            dwell_secs,
        }
    }

    #[async_trait]
    impl PatrolHost for FakeHost {
        fn emit_progress(&self, p: &PatrolProgressPayload) {
            self.inner.lock().unwrap().emits.push(p.clone());
        }

        async fn recall(&self, camera_id: Uuid, preset: u32) -> Result<(), AppError> {
            let mut guard = self.inner.lock().unwrap();
            guard.recalls.push(preset);
            if guard.missing_camera {
                Err(AppError::CameraNotFound(camera_id.to_string()))
            } else if guard.fail_presets.contains(&preset) {
                Err(AppError::Internal(format!("preset {preset} failed")))
            } else {
                Ok(())
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn start_twice_first_token_false_and_only_one_loop_recalls() {
        let svc = PatrolService::default();
        let host = FakeHost::default();
        let camera_id = Uuid::new_v4();
        let steps = vec![
            PatrolStep {
                preset_number: 1,
                dwell_secs: 1,
            },
            PatrolStep {
                preset_number: 2,
                dwell_secs: 1,
            },
        ];

        svc.start_with(host.clone(), camera_id, steps.clone())
            .unwrap();
        let first_token = svc.running.lock().unwrap().clone();
        assert!(first_token.is_running());

        svc.start_with(host.clone(), camera_id, steps).unwrap();
        assert!(!first_token.is_running(), "first run's token stays false");
        assert!(
            svc.is_running(),
            "the replacement run is the one that is running"
        );

        // Two 1s steps, just past the loop boundary: one loop recalls 1,2,1,2.
        tokio::time::sleep(Duration::from_millis(3_050)).await;
        assert_eq!(host.presets(), vec![1, 2, 1, 2]);
        assert!(
            host.emits().iter().all(|e| e.running),
            "replaced run must not emit a late running:false"
        );
    }

    #[test]
    fn empty_steps_are_rejected() {
        let svc = PatrolService::default();
        let err = svc
            .start_with(FakeHost::default(), Uuid::new_v4(), vec![])
            .unwrap_err();
        match err {
            AppError::Internal(message) => {
                assert!(message.contains("at least one step"), "{message}");
            }
            other => panic!("expected Internal, got {other:?}"),
        }
        assert!(!svc.is_running());
    }

    #[tokio::test(start_paused = true)]
    async fn dwell_clamps_zero_to_one_second_and_999_to_300_seconds() {
        let svc = PatrolService::default();
        let host = FakeHost::default();
        svc.start_with(host.clone(), Uuid::new_v4(), vec![step(7, 0), step(8, 999)])
            .unwrap();

        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(host.presets(), vec![7]);

        tokio::time::sleep(Duration::from_millis(900)).await;
        assert_eq!(host.presets(), vec![7], "dwell 0 clamps to 1s");

        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(host.presets(), vec![7, 8]);

        tokio::time::sleep(Duration::from_secs(299)).await;
        assert_eq!(host.presets(), vec![7, 8], "dwell 999 clamps to 300s");

        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(host.presets(), vec![7, 8, 7]);
    }

    #[tokio::test(start_paused = true)]
    async fn steps_are_recalled_in_order_then_loop() {
        let svc = PatrolService::default();
        let host = FakeHost::default();
        svc.start_with(
            host.clone(),
            Uuid::new_v4(),
            vec![step(3, 1), step(4, 1), step(5, 1)],
        )
        .unwrap();

        tokio::time::sleep(Duration::from_millis(3_050)).await;
        assert_eq!(host.presets(), vec![3, 4, 5, 3]);
    }

    #[tokio::test(start_paused = true)]
    async fn recall_error_emits_and_loop_continues() {
        let svc = PatrolService::default();
        let host = FakeHost::failing(vec![4]);
        svc.start_with(
            host.clone(),
            Uuid::new_v4(),
            vec![step(3, 1), step(4, 1), step(5, 1)],
        )
        .unwrap();

        tokio::time::sleep(Duration::from_millis(3_050)).await;
        assert_eq!(host.presets(), vec![3, 4, 5, 3]);

        let errors: Vec<_> = host
            .emits()
            .into_iter()
            .filter(|e| e.message.starts_with("Error:"))
            .collect();
        assert_eq!(errors.len(), 1, "only the failed preset emits an error");
        assert!(errors[0].running);
        assert_eq!(errors[0].preset_number, 4);
        assert!(
            errors[0].message.starts_with("Error: "),
            "{}",
            errors[0].message
        );
    }

    #[tokio::test(start_paused = true)]
    async fn camera_not_found_stops_after_one_step_and_emits_stopped() {
        let svc = PatrolService::default();
        let host = FakeHost::camera_not_found();
        svc.start_with(host.clone(), Uuid::new_v4(), vec![step(1, 1), step(2, 1)])
            .unwrap();

        // Long enough that a continuing loop would recall the next step.
        tokio::time::sleep(Duration::from_millis(2_050)).await;

        assert_eq!(
            host.presets(),
            vec![1],
            "CameraNotFound stops the run after the first step"
        );
        assert!(!svc.is_running());

        let emits = host.emits();
        let errors: Vec<_> = emits
            .iter()
            .filter(|e| e.message.starts_with("Error:"))
            .collect();
        assert_eq!(errors.len(), 1, "the missing camera is reported once");
        assert!(errors[0].running);

        let stopped: Vec<_> = emits.iter().filter(|e| !e.running).collect();
        assert_eq!(stopped.len(), 1, "one running:false emit");
        assert_eq!(stopped[0].message, "Patrol stopped");
    }

    #[test]
    fn recall_dto_camera_not_found_stays_that_variant() {
        let missing = AppError::CameraNotFound("cam-removed".into());
        let display = missing.to_string();
        let back = app_error_from_dto(AppErrorDto::from(missing));
        assert!(matches!(back, AppError::CameraNotFound(ref got) if got == "cam-removed"));
        assert_eq!(back.to_string(), display);

        let cases = [
            AppError::Internal("Preset 4 not found".into()),
            AppError::TransportError {
                camera: "Cam A".into(),
                message: "timed out".into(),
            },
            AppError::ProtocolNotSupported(CameraProtocol::Uvc),
        ];
        for err in cases {
            let display = err.to_string();
            let back = app_error_from_dto(AppErrorDto::from(err));
            assert!(
                !matches!(back, AppError::CameraNotFound(_)),
                "non-missing recall errors must keep the loop running"
            );
            assert_eq!(back.to_string(), display);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn stop_mid_dwell_exits_within_one_slice_and_emits_stopped() {
        let svc = PatrolService::default();
        let host = FakeHost::default();
        svc.start_with(host.clone(), Uuid::new_v4(), vec![step(4, 30)])
            .unwrap();

        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(host.presets(), vec![4]);

        svc.stop();
        assert!(!svc.is_running());

        tokio::time::sleep(Duration::from_millis(100)).await;
        let emits = host.emits();
        let last = emits.last().expect("final progress emit");
        assert!(!last.running);
        assert_eq!(last.message, "Patrol stopped");

        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(
            host.presets(),
            vec![4],
            "dwell does not continue after stop"
        );
    }

    struct LoopTracking {
        tokens: Mutex<Vec<Arc<RunToken>>>,
        exited: Mutex<usize>,
        changed: tokio::sync::Notify,
        release: tokio::sync::watch::Sender<bool>,
    }

    impl LoopTracking {
        async fn wait_for(&self, done: impl Fn(&Self) -> bool) {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let changed = self.changed.notified();
                    tokio::pin!(changed);
                    changed.as_mut().enable();
                    if done(self) {
                        break;
                    }
                    changed.await;
                }
            })
            .await
            .expect("patrol loops did not reach the expected state");
        }
    }

    struct LoopHost {
        tracking: Arc<LoopTracking>,
        token: std::sync::OnceLock<Arc<RunToken>>,
    }

    impl LoopHost {
        fn new(tracking: &Arc<LoopTracking>) -> Self {
            Self {
                tracking: tracking.clone(),
                token: std::sync::OnceLock::new(),
            }
        }
    }

    impl Drop for LoopHost {
        fn drop(&mut self) {
            *self.tracking.exited.lock().unwrap() += 1;
            self.tracking.changed.notify_waiters();
        }
    }

    #[async_trait]
    impl PatrolHost for LoopHost {
        fn emit_progress(&self, _p: &PatrolProgressPayload) {}

        fn observe_run(&self, token: &Arc<RunToken>) {
            let _ = self.token.set(token.clone());
            self.tracking.tokens.lock().unwrap().push(token.clone());
            self.tracking.changed.notify_waiters();
        }

        async fn recall(&self, camera_id: Uuid, _preset: u32) -> Result<(), AppError> {
            let mut release = self.tracking.release.subscribe();
            let _ = release.wait_for(|released| *released).await;
            // End orphaned loops too, so a failing test cleans up quickly.
            if self.token.get().is_some_and(|token| token.is_running()) {
                Err(AppError::CameraNotFound(camera_id.to_string()))
            } else {
                Ok(())
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_starts_leave_exactly_one_loop() {
        use std::sync::Barrier;

        const ROUNDS: usize = 500;
        const CALLERS: usize = 8;
        const LOOPS: usize = CALLERS + 1;

        let mut failures = 0usize;
        for _ in 0..ROUNDS {
            let svc = Arc::new(PatrolService::default());
            let tracking = Arc::new(LoopTracking {
                tokens: Mutex::new(Vec::new()),
                exited: Mutex::new(0),
                changed: tokio::sync::Notify::new(),
                release: tokio::sync::watch::channel(false).0,
            });
            svc.start_with(LoopHost::new(&tracking), Uuid::new_v4(), vec![step(1, 1)])
                .unwrap();

            let barrier = Arc::new(Barrier::new(CALLERS));
            let rt = tokio::runtime::Handle::current();
            std::thread::scope(|scope| {
                for _ in 0..CALLERS {
                    scope.spawn(|| {
                        let _runtime = rt.enter();
                        barrier.wait();
                        svc.start_with(LoopHost::new(&tracking), Uuid::new_v4(), vec![step(1, 1)])
                            .unwrap();
                    });
                }
            });

            tracking
                .wait_for(|t| t.tokens.lock().unwrap().len() == LOOPS)
                .await;
            let active: Vec<_> = tracking
                .tokens
                .lock()
                .unwrap()
                .iter()
                .filter(|token| token.is_running())
                .cloned()
                .collect();
            let current = svc.running.lock().unwrap().clone();
            let stored_handle = svc
                .handle
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|h| !h.is_finished());
            if active.len() != 1
                || !Arc::ptr_eq(&active[0], &current)
                || !stored_handle
                || !svc.is_running()
            {
                failures += 1;
            }

            svc.stop();
            tracking.release.send_replace(true);
            tracking
                .wait_for(|t| *t.exited.lock().unwrap() == LOOPS)
                .await;
        }
        println!("concurrent_starts_leave_exactly_one_loop: {failures}/{ROUNDS} failing rounds");
        assert_eq!(failures, 0, "{failures} of {ROUNDS} rounds failed");
    }
}
