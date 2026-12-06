//! Resolve UVC devices by stable name first, index second.

use nokhwa::utils::CameraIndex;

use crate::models::AppError;

/// Blocking enumerate. Call from a blocking thread or via [`list_uvc_devices`].
pub(crate) fn list_uvc_devices_blocking() -> Result<Vec<(u32, String)>, AppError> {
    // Approved: SAM-4. Sole `nokhwa::query` call site (`clippy::disallowed_methods`).
    // Enumerate blocks (Media Foundation). Expires 2027-06-05.
    #[allow(clippy::disallowed_methods)]
    let cameras = nokhwa::query(nokhwa::utils::ApiBackend::Auto)
        .map_err(|e| AppError::VideoError(format!("Failed to query cameras: {e}")))?;

    Ok(cameras
        .into_iter()
        .map(|info| {
            let index = match info.index() {
                CameraIndex::Index(i) => *i,
                CameraIndex::String(s) => s.parse().unwrap_or(0),
            };
            (index, info.human_name().to_string())
        })
        .collect())
}

/// Enumerate webcams as (index, human_name). Runs `nokhwa::query` off the async worker.
pub async fn list_uvc_devices() -> Result<Vec<(u32, String)>, AppError> {
    tokio::task::spawn_blocking(list_uvc_devices_blocking)
        .await
        .map_err(|e| AppError::VideoError(format!("UVC enumerate task failed: {e}")))?
}

fn names_match(a: &str, b: &str) -> bool {
    let a = a.trim().to_lowercase();
    let b = b.trim().to_lowercase();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || a.contains(&b) || b.contains(&a)
}

/// Strip discovery wrapper `Webcam (Real Name)` → `Real Name` for matching.
pub fn normalize_device_label(name: &str) -> String {
    let t = name.trim();
    if let Some(inner) = t.strip_prefix("Webcam (").and_then(|s| s.strip_suffix(')')) {
        return inner.trim().to_string();
    }
    t.to_string()
}

/// Resolve which UVC index to open.
///
/// 1. If `device_name` is set, find by name (exact then fuzzy). Index is updated to match.
/// 2. Else open by `device_index`, but return the live name for logging / persistence.
/// 3. If name is set and index points at a *different* device, prefer name (USB renumber).
pub(crate) fn resolve_uvc_device_blocking(
    device_name: &str,
    device_index: u32,
) -> Result<(u32, String), AppError> {
    let devices = list_uvc_devices_blocking()?;
    if devices.is_empty() {
        return Err(AppError::VideoError(
            "No UVC webcams found on this system".into(),
        ));
    }

    let wanted = normalize_device_label(device_name);
    let available: String = devices
        .iter()
        .map(|(i, n)| format!("[{i}] {n}"))
        .collect::<Vec<_>>()
        .join("; ");

    if !wanted.is_empty() {
        // Exact (normalized) match
        if let Some((i, n)) = devices
            .iter()
            .find(|(_, n)| normalize_device_label(n).eq_ignore_ascii_case(&wanted))
        {
            tracing::info!("UVC resolve: name '{wanted}' -> index {i} ('{n}') [exact]");
            return Ok((*i, n.clone()));
        }
        // Fuzzy contains either way
        if let Some((i, n)) = devices
            .iter()
            .find(|(_, n)| names_match(&normalize_device_label(n), &wanted))
        {
            tracing::info!("UVC resolve: name '{wanted}' -> index {i} ('{n}') [fuzzy]");
            return Ok((*i, n.clone()));
        }
        return Err(AppError::VideoError(format!(
            "UVC device '{wanted}' not found. Available: {available}"
        )));
    }

    // Name empty — use index, report what we actually opened
    if let Some((i, n)) = devices.iter().find(|(i, _)| *i == device_index) {
        tracing::warn!(
            "UVC resolve: no device_name configured; using index {i} ('{n}'). \
             Set device_name to survive USB reordering."
        );
        return Ok((*i, n.clone()));
    }

    Err(AppError::VideoError(format!(
        "UVC device index {device_index} not found. Available: {available}"
    )))
}

/// Resolve which UVC index to open. Runs `nokhwa::query` off the async worker.
pub async fn resolve_uvc_device(
    device_name: &str,
    device_index: u32,
) -> Result<(u32, String), AppError> {
    let device_name = device_name.to_string();
    tokio::task::spawn_blocking(move || resolve_uvc_device_blocking(&device_name, device_index))
        .await
        .map_err(|e| AppError::VideoError(format!("UVC resolve task failed: {e}")))?
}

/// Cheap enumerate-only presence check for the §8.4 reconnect loop.
///
/// True when [`resolve_uvc_device_blocking`] would open this name/index. Does not open
/// the device, and does not change name matching. Call from a blocking thread
/// (the reconnect loop already wraps this in `spawn_blocking`).
pub fn uvc_device_present(device_name: &str, device_index: u32) -> bool {
    resolve_uvc_device_blocking(device_name, device_index).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_webcam_wrapper() {
        assert_eq!(
            normalize_device_label("Webcam (OBSBOT Tiny 2)"),
            "OBSBOT Tiny 2"
        );
        assert_eq!(normalize_device_label("  Logitech C920  "), "Logitech C920");
    }

    #[test]
    fn names_match_contains() {
        assert!(names_match(
            "OBSBOT Tiny 2 Lite",
            "Webcam (OBSBOT Tiny 2 Lite StreamCamera)"
        ));
        assert!(!names_match("OBSBOT", "Logitech"));
    }
}
