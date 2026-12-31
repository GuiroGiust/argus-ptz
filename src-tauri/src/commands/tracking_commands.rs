use std::sync::Arc;

use tauri::{AppHandle, Manager, State};

use crate::models::{AppError, AppErrorDto};
use crate::services::tracking_service::resolve_tracking_dir;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppErrorDto>;

/// Enable or disable person tracking. Loads the ONNX runtime/model only when enabling.
/// `descriptor_id` is `default`, `fallback`, or another `{id}.json` in the tracking resources dir.
/// Enable returns the chosen provider/backend name. Disable returns `None`.
/// Model load and sidecar spawn run on a blocking thread so the tokio runtime stays free.
#[tauri::command]
pub async fn set_tracking_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
    descriptor_id: Option<String>,
) -> CmdResult<Option<String>> {
    let resource_dir = app.path().resource_dir().ok();
    let tracking_dir = resolve_tracking_dir(resource_dir.as_deref());
    let tracking = Arc::clone(&state.tracking_service);
    let id = descriptor_id.unwrap_or_else(|| "default".into());
    tauri::async_runtime::spawn_blocking(move || {
        tracking.set_resources_dir(tracking_dir);
        if enabled {
            let provider = tracking
                .enable(&id)
                .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?;
            tracing::info!(
                descriptor = %tracking.descriptor_id(),
                provider = %provider,
                "tracking enabled"
            );
            Ok(Some(provider))
        } else {
            tracking.disable();
            if let Some(err) = tracking.last_error() {
                tracing::debug!(error = %err, "tracking disabled with last error");
            }
            Ok(None)
        }
    })
    .await
    .map_err(|e| AppErrorDto::from(AppError::Internal(e.to_string())))?
}
