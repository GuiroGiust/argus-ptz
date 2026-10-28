//! Active NDI receivers shared between video capture and PTZ control.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(windows)]
use super::ndi_ffi::NdiReceiver;

fn map() -> &'static Mutex<HashMap<String, Arc<Mutex<NdiHandle>>>> {
    static M: OnceLock<Mutex<HashMap<String, Arc<Mutex<NdiHandle>>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Keys: camera UUID and NDI source name (lowercase).
#[cfg(windows)]
pub struct NdiHandle {
    pub camera_id: String,
    pub source_name: String,
    pub receiver: NdiReceiver,
}

#[cfg(not(windows))]
pub struct NdiHandle {
    pub camera_id: String,
    pub source_name: String,
}

pub fn register(camera_id: &str, source_name: &str, handle: Arc<Mutex<NdiHandle>>) {
    let mut m = map().lock().unwrap_or_else(|e| e.into_inner());
    m.insert(camera_id.to_string(), handle.clone());
    let sn = source_name.trim().to_lowercase();
    if !sn.is_empty() {
        m.insert(format!("src:{sn}"), handle);
    }
}

pub fn unregister(camera_id: &str, source_name: &str) {
    let mut m = map().lock().unwrap_or_else(|e| e.into_inner());
    m.remove(camera_id);
    let sn = source_name.trim().to_lowercase();
    if !sn.is_empty() {
        m.remove(&format!("src:{sn}"));
    }
}

pub fn lookup_by_camera(camera_id: &str) -> Option<Arc<Mutex<NdiHandle>>> {
    map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(camera_id)
        .cloned()
}

pub fn lookup_by_source(source_name: &str) -> Option<Arc<Mutex<NdiHandle>>> {
    let sn = source_name.trim().to_lowercase();
    if sn.is_empty() {
        return None;
    }
    map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&format!("src:{sn}"))
        .cloned()
}
