//! Patrol: cycle active/target camera through presets with dwell times.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

use crate::models::{AppError, CameraProtocol};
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
}

#[async_trait]
impl PatrolHost for AppHandle {
    fn emit_progress(&self, p: &PatrolProgressPayload) {
        let _ = self.emit(crate::events::PATROL_PROGRESS, p);
    }

    async fn recall(&self, camera_id: Uuid, preset: u32) -> Result<(), AppError> {
        recall_preset_for_patrol(self, camera_id, preset).await
    }
}

/// Cancel token for one patrol run. `replaced` marks a run cancelled by a
/// newer `start`; it must not emit its "Patrol stopped" after the new run's
/// progress, or the UI flips to stopped while the new run drives the camera.
#[derive(Default)]
struct RunToken {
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
        if let Ok(running) = self.running.lock() {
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
        if let Ok(old) = self.running.lock() {
            old.replaced.store(true, Ordering::SeqCst);
        }
        self.stop();

        let running = Arc::new(RunToken {
            running: AtomicBool::new(true),
            replaced: AtomicBool::new(false),
        });
        *self.running.lock().unwrap() = running.clone();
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
                host.emit_progress(&PatrolProgressPayload {
                    camera_id: cam_id_str.clone(),
                    preset_number: step.preset_number,
                    step_index,
                    step_count,
                    running: true,
                    message: format!("Error: {e}"),
                });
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

async fn recall_preset_for_patrol(
    app: &AppHandle,
    camera_id: Uuid,
    preset_number: u32,
) -> Result<(), AppError> {
    let state = app.state::<AppState>();
    let (preset, offset, control, name) = {
        let mgr = state
            .camera_manager
            .read()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let camera = mgr
            .get_camera(&camera_id)
            .cloned()
            .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()))?;
        if matches!(camera.control.protocol, CameraProtocol::None) {
            return Err(AppError::Internal("No control on camera".to_string()));
        }
        let preset = camera
            .presets
            .iter()
            .find(|p| p.number == preset_number)
            .cloned()
            .ok_or_else(|| AppError::Internal(format!("Preset {preset_number} not found")))?;
        (
            preset,
            camera.preset_offset,
            camera.control,
            camera.source_name,
        )
    };

    let (pan, tilt, zoom, focus) = crate::services::preset_math::recall_command(
        (preset.pan, preset.tilt, preset.zoom),
        preset.focus,
        offset,
        matches!(control.protocol, crate::models::CameraProtocol::ObsbotOsc),
    );

    let factory = {
        let registry = state
            .transport_registry
            .read()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        registry
            .get_factory(&control.protocol)
            .ok_or_else(|| AppError::ProtocolNotSupported(control.protocol.clone()))?
    };

    let transport = factory(control)
        .await
        .map_err(|e| AppError::TransportError {
            camera: name.clone(),
            message: e.to_string(),
        })?;

    transport
        .recall_preset(pan, tilt, zoom, focus)
        .await
        .map_err(|e| AppError::TransportError {
            camera: name,
            message: e.to_string(),
        })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Record {
        emits: Vec<PatrolProgressPayload>,
        recalls: Vec<u32>,
        fail_presets: Vec<u32>,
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

        async fn recall(&self, _camera_id: Uuid, preset: u32) -> Result<(), AppError> {
            let mut guard = self.inner.lock().unwrap();
            guard.recalls.push(preset);
            if guard.fail_presets.contains(&preset) {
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
}
