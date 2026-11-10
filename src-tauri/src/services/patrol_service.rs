//! Patrol: cycle active/target camera through presets with dwell times.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

use crate::models::{AppError, CameraProtocol};
use crate::services::preset_math::apply_preset_offset;
use crate::state::AppState;

type JoinHandle = tauri::async_runtime::JoinHandle<()>;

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

pub struct PatrolService {
    running: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle>>,
    camera_id: Mutex<Option<Uuid>>,
}

impl Default for PatrolService {
    fn default() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            handle: Mutex::new(None),
            camera_id: Mutex::new(None),
        }
    }
}

impl PatrolService {
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        if let Ok(mut h) = self.handle.lock() {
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
        if steps.is_empty() {
            return Err(AppError::Internal(
                "Patrol requires at least one step".to_string(),
            ));
        }
        self.stop();

        let running = self.running.clone();
        running.store(true, Ordering::SeqCst);
        *self.camera_id.lock().unwrap() = Some(camera_id);

        let handle = tauri::async_runtime::spawn(async move {
            run_patrol(app, camera_id, steps, running).await;
        });
        *self.handle.lock().unwrap() = Some(handle);
        Ok(())
    }
}

async fn run_patrol(
    app: AppHandle,
    camera_id: Uuid,
    steps: Vec<PatrolStep>,
    running: Arc<AtomicBool>,
) {
    let cam_id_str = camera_id.to_string();
    let step_count = steps.len();

    while running.load(Ordering::SeqCst) {
        for (step_index, step) in steps.iter().enumerate() {
            if !running.load(Ordering::SeqCst) {
                break;
            }

            let dwell = step.dwell_secs.clamp(1, 300);
            let _ = app.emit(
                crate::events::PATROL_PROGRESS,
                &PatrolProgressPayload {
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
                },
            );

            if let Err(e) = recall_preset_for_patrol(&app, camera_id, step.preset_number).await {
                tracing::warn!(error = %e, "patrol recall failed");
                let _ = app.emit(
                    crate::events::PATROL_PROGRESS,
                    &PatrolProgressPayload {
                        camera_id: cam_id_str.clone(),
                        preset_number: step.preset_number,
                        step_index,
                        step_count,
                        running: true,
                        message: format!("Error: {e}"),
                    },
                );
            }

            // Interruptible dwell
            let slices = (dwell * 10).max(1);
            for _ in 0..slices {
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }

    let _ = app.emit(
        crate::events::PATROL_PROGRESS,
        &PatrolProgressPayload {
            camera_id: cam_id_str,
            preset_number: 0,
            step_index: 0,
            step_count,
            running: false,
            message: "Patrol stopped".to_string(),
        },
    );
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
            .ok_or_else(|| {
                AppError::Internal(format!("Preset {preset_number} not found"))
            })?;
        (
            preset,
            camera.preset_offset,
            camera.control,
            camera.source_name,
        )
    };

    let (pan, tilt, zoom) =
        apply_preset_offset(preset.pan, preset.tilt, preset.zoom, offset);

    // OSC-SLOT-OFFSET: an OBSBOT hw slot (focus 1..8) would skip the New Center offset.
    let focus = if matches!(control.protocol, crate::models::CameraProtocol::ObsbotOsc) {
        crate::transports::obsbot_osc::recall_focus(preset.focus, offset)
    } else {
        preset.focus
    };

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
