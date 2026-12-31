use std::collections::HashMap;
use std::path::{Path, PathBuf};

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use tokio::time::{interval_at, Duration, Instant, MissedTickBehavior};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::models::persist::write_atomic;
use crate::models::{
    AppError, AppErrorDto, CameraConnectionStatus, CameraProtocol, CameraSource,
    ControlConnectionSettings,
};
use crate::state::ReconnectGate;

type SaveWriter = Arc<dyn Fn(&Path, &str) -> Result<(), String> + Send + Sync>;

/// Outcome of writing `CameraSources.json`. Validation errors are not this type:
/// those still return `Err` from the mutation and do not touch disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersistReport {
    /// The write succeeded, and no earlier failure was waiting.
    Saved,
    /// The write failed. The in-memory change stands. The manager stays dirty.
    Failed { message: String },
    /// This write succeeded after one or more failures. Dirty is clear. Emit once.
    Recovered,
}

struct PersistState {
    written_seq: u64,
    dirty: bool,
    last: PersistReport,
}

struct Persistence {
    seq: AtomicU64,
    state: Mutex<PersistState>,
}

impl Persistence {
    fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            state: Mutex::new(PersistState {
                written_seq: 0,
                dirty: false,
                last: PersistReport::Saved,
            }),
        }
    }

    fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn save(
        &self,
        seq: u64,
        data_dir: &Path,
        persist_path: &Path,
        content: Result<String, AppError>,
        save_writer: Option<&SaveWriter>,
    ) -> PersistReport {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if seq <= state.written_seq {
            return state.last.clone();
        }
        let had_dirty = state.dirty;
        let report = match content
            .and_then(|content| write_sources(data_dir, persist_path, &content, save_writer))
        {
            Ok(()) => {
                state.written_seq = seq;
                if had_dirty {
                    PersistReport::Recovered
                } else {
                    PersistReport::Saved
                }
            }
            Err(e) => {
                let message = match &e {
                    AppError::Internal(inner) => inner.clone(),
                    other => other.to_string(),
                };
                warn!(
                    error = %message,
                    path = %persist_path.display(),
                    "Failed to save camera sources; keeping in-memory state"
                );
                PersistReport::Failed { message }
            }
        };
        state.dirty = matches!(&report, PersistReport::Failed { .. });
        state.last = report.clone();
        report
    }
}

/// Owned snapshot of all cameras taken while recording a UVC image prop.
pub struct CameraSaveSnapshot {
    seq: u64,
    data_dir: PathBuf,
    persist_path: PathBuf,
    content: Result<String, AppError>,
    persistence: Arc<Persistence>,
    #[cfg(test)]
    save_writer: Option<SaveWriter>,
}

impl CameraSaveSnapshot {
    pub fn save(self) -> PersistReport {
        #[cfg(test)]
        let save_writer = self.save_writer.as_ref();
        #[cfg(not(test))]
        let save_writer = None;
        self.persistence.save(
            self.seq,
            &self.data_dir,
            &self.persist_path,
            self.content,
            save_writer,
        )
    }

    pub async fn save_blocking(self) -> Result<PersistReport, AppErrorDto> {
        tokio::task::spawn_blocking(move || self.save())
            .await
            .map_err(|e| {
                AppErrorDto::from(AppError::Internal(format!("camera save task failed: {e}")))
            })
    }
}

pub struct CameraManager {
    cameras: HashMap<Uuid, CameraSource>,
    active_camera_id: Option<Uuid>,
    data_dir: PathBuf,
    persist_path: PathBuf,
    /// Bumped only by a user Disconnect. A start in flight compares it to the value it
    /// captured; `status` is not a signal (it starts Disconnected and is clobbered).
    user_disconnects: HashMap<Uuid, u64>,
    /// Runtime-only generation of recorded UVC image settings per camera.
    uvc_image_generations: HashMap<Uuid, u64>,
    persistence: Arc<Persistence>,
    /// Test double for the atomic write. Production always uses `write_atomic`.
    #[cfg(test)]
    save_writer: Option<SaveWriter>,
}

impl Default for CameraManager {
    fn default() -> Self {
        let data_dir = PathBuf::from("data");
        Self::new(data_dir)
    }
}

impl CameraManager {
    pub fn new(data_dir: PathBuf) -> Self {
        let persist_path = data_dir.join("CameraSources.json");
        Self {
            cameras: HashMap::new(),
            active_camera_id: None,
            data_dir,
            persist_path,
            user_disconnects: HashMap::new(),
            uvc_image_generations: HashMap::new(),
            persistence: Arc::new(Persistence::new()),
            #[cfg(test)]
            save_writer: None,
        }
    }

    pub fn load(data_dir: PathBuf) -> Result<Self, AppError> {
        let persist_path = data_dir.join("CameraSources.json");
        let mut manager = Self::new(data_dir);

        if persist_path.exists() {
            // One bad entry used to fail the whole file. lib.rs then swaps in an empty
            // manager on this same path, and the next save overwrites every camera.
            // Bytes, not a String: a torn write can end mid UTF-8 char, and that must
            // be quarantined like any other unreadable file.
            let parsed = std::fs::read(&persist_path)
                .map_err(|e| AppError::Internal(format!("Failed to read camera data: {e}")))
                .and_then(|bytes| parse_camera_sources(&bytes));
            let sources = match parsed {
                Ok(parsed) => {
                    // A failed backup must not fail the load, for the same reason: keep
                    // the good cameras rather than hand lib.rs an Err.
                    if parsed.skipped > 0 {
                        if let Err(e) = backup_skipped_entries(&persist_path, parsed.skipped) {
                            warn!(error = %e, "Loading remaining cameras without a backup");
                        }
                    }
                    parsed.sources
                }
                Err(e) => {
                    if let Err(quarantine_err) = quarantine_unreadable(&persist_path) {
                        return Err(AppError::Internal(format!(
                            "{e}; also failed to quarantine camera data: {quarantine_err}"
                        )));
                    }
                    return Err(e);
                }
            };

            for mut source in sources {
                let is_active = source.is_active;
                let id = source.id;
                // Never restore "Streaming" from disk — video sessions do not survive restart.
                source.status = CameraConnectionStatus::Disconnected;
                manager.cameras.insert(id, source);
                if is_active {
                    manager.active_camera_id = Some(id);
                }
            }

            // Files written before #183 can flag several cameras active. The last one
            // in file order is the active camera; drop the stale flags so the UI and
            // pop-out agree with it. In memory only: the next save persists the repair.
            let active_id = manager.active_camera_id;
            for (id, camera) in manager.cameras.iter_mut() {
                if active_id != Some(*id) {
                    camera.is_active = false;
                }
            }
        }

        Ok(manager)
    }

    /// Write cameras to disk. A failure is logged, remembered, and returned as
    /// [`PersistReport::Failed`]. Callers keep the in-memory change (spec §8.4).
    /// The next successful save after a failure is [`PersistReport::Recovered`] once.
    #[cfg(test)]
    pub fn save(&mut self) -> PersistReport {
        self.save_snapshot(serialize_sources(&self.cameras)).save()
    }

    fn save_snapshot(&self, content: Result<String, AppError>) -> CameraSaveSnapshot {
        CameraSaveSnapshot {
            seq: self.persistence.next_seq(),
            data_dir: self.data_dir.clone(),
            persist_path: self.persist_path.clone(),
            content,
            persistence: Arc::clone(&self.persistence),
            #[cfg(test)]
            save_writer: self.save_writer.clone(),
        }
    }

    /// Outcome of the most recent [`Self::save`]. `Saved` until the first attempt.
    #[cfg(test)]
    pub fn persist_report(&self) -> PersistReport {
        self.persistence
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn set_save_writer(
        &mut self,
        writer: impl Fn(&Path, &str) -> Result<(), String> + Send + Sync + 'static,
    ) {
        self.save_writer = Some(Arc::new(writer));
    }

    #[cfg(test)]
    pub(crate) fn clear_save_writer(&mut self) {
        self.save_writer = None;
    }

    /// Replace in-memory state with another manager (used after loading from app data dir).
    pub fn replace_from(&mut self, other: CameraManager) {
        self.cameras = other.cameras;
        self.active_camera_id = other.active_camera_id;
        self.data_dir = other.data_dir;
        self.persist_path = other.persist_path;
        #[cfg(test)]
        {
            self.save_writer = other.save_writer;
        }
        let (dirty, last) = {
            let state = other
                .persistence
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            (state.dirty, state.last.clone())
        };
        let mut state = self
            .persistence
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.written_seq = self.persistence.seq.load(Ordering::SeqCst);
        state.dirty = dirty;
        state.last = last;
    }

    pub fn get_cameras(&self) -> Vec<CameraSource> {
        let mut list: Vec<CameraSource> = self.cameras.values().cloned().collect();
        // Stable grid order (HashMap iteration order is random).
        list.sort_by(|a, b| {
            a.source_name
                .to_lowercase()
                .cmp(&b.source_name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        list
    }

    pub fn get_camera(&self, id: &Uuid) -> Option<&CameraSource> {
        self.cameras.get(id)
    }

    #[cfg(test)]
    pub fn add_camera(&mut self, source: CameraSource) -> Result<(), AppError> {
        self.add_camera_deferred(source)?.save();
        Ok(())
    }

    pub fn add_camera_deferred(
        &mut self,
        source: CameraSource,
    ) -> Result<CameraSaveSnapshot, AppError> {
        let id = self.insert_camera(source)?;
        let snapshot = self.save_snapshot(serialize_sources(&self.cameras));
        info!(id = %id, "Camera added");
        Ok(snapshot)
    }

    fn insert_camera(&mut self, mut source: CameraSource) -> Result<Uuid, AppError> {
        if source.id.is_nil() {
            source.id = Uuid::new_v4();
        }
        if self.cameras.contains_key(&source.id) {
            return Err(AppError::Internal(format!(
                "Camera with id {} already exists",
                source.id
            )));
        }
        // Runtime state is never taken from the caller (IPC, import, ...).
        source.is_active = false;
        source.status = CameraConnectionStatus::Disconnected;
        let id = source.id;
        self.cameras.insert(id, source);
        Ok(id)
    }

    /// Insert imported cameras, skipping invalid or duplicate ones, and return one snapshot.
    pub(crate) fn add_cameras_deferred(
        &mut self,
        sources: Vec<CameraSource>,
    ) -> (usize, Option<CameraSaveSnapshot>) {
        let mut added = 0;
        for source in sources {
            let id = source.id;
            match self.insert_camera(source) {
                Ok(inserted) => {
                    added += 1;
                    info!(id = %inserted, "Camera added");
                }
                Err(err) => {
                    tracing::warn!(id = %id, reason = %err, "Skipped camera source during import");
                }
            }
        }
        let snapshot = (added > 0).then(|| self.save_snapshot(serialize_sources(&self.cameras)));
        (added, snapshot)
    }

    #[cfg(test)]
    pub fn update_camera(&mut self, source: CameraSource) -> Result<(), AppError> {
        self.update_camera_deferred(source)?.save();
        Ok(())
    }

    pub fn update_camera_deferred(
        &mut self,
        mut source: CameraSource,
    ) -> Result<CameraSaveSnapshot, AppError> {
        let id = source.id;
        let Some(existing) = self.cameras.get(&id) else {
            return Err(AppError::CameraNotFound(id.to_string()));
        };
        // Only record_uvc_image_prop writes uvc_image; full-record saves keep the stored value.
        source.uvc_image = existing.uvc_image.clone();
        // Same for live runtime state: a config update must not clobber it.
        source.is_active = existing.is_active;
        source.status = existing.status.clone();
        self.cameras.insert(id, source);
        let snapshot = self.save_snapshot(serialize_sources(&self.cameras));
        info!(id = %id, "Camera updated");
        Ok(snapshot)
    }

    /// Remember the last-set UVC image prop for a camera and return a snapshot to save.
    pub fn record_uvc_image_prop(
        &mut self,
        id: &Uuid,
        prop_id: String,
        value: i32,
        auto: Option<bool>,
    ) -> Result<CameraSaveSnapshot, AppError> {
        let cam = self
            .cameras
            .get_mut(id)
            .ok_or_else(|| AppError::CameraNotFound(id.to_string()))?;
        cam.uvc_image
            .get_or_insert_with(Default::default)
            .insert(prop_id, crate::models::camera::UvcImageSetting { value, auto });
        let generation = self.uvc_image_generations.entry(*id).or_insert(0);
        *generation = generation.wrapping_add(1);
        let content = serialize_sources(&self.cameras)?;
        Ok(self.save_snapshot(Ok(content)))
    }

    #[cfg(test)]
    pub fn remove_camera(&mut self, id: &Uuid) -> Result<CameraSource, AppError> {
        let (source, snapshot) = self.remove_camera_deferred(id)?;
        snapshot.save();
        Ok(source)
    }

    pub fn remove_camera_deferred(
        &mut self,
        id: &Uuid,
    ) -> Result<(CameraSource, CameraSaveSnapshot), AppError> {
        let source = self
            .cameras
            .remove(id)
            .ok_or(AppError::CameraNotFound(id.to_string()))?;

        if self.active_camera_id == Some(*id) {
            self.active_camera_id = None;
        }

        let snapshot = self.save_snapshot(serialize_sources(&self.cameras));
        info!(id = %id, "Camera removed");
        Ok((source, snapshot))
    }

    pub fn get_active_camera(&self) -> Option<&CameraSource> {
        self.active_camera_id
            .as_ref()
            .and_then(|id| self.cameras.get(id))
    }

    pub fn get_active_camera_id(&self) -> Option<Uuid> {
        self.active_camera_id
    }

    #[cfg(test)]
    pub fn set_active_camera(&mut self, id: Uuid) -> Result<(), AppError> {
        self.set_active_camera_deferred(id)?.save();
        Ok(())
    }

    pub fn set_active_camera_deferred(
        &mut self,
        id: Uuid,
    ) -> Result<CameraSaveSnapshot, AppError> {
        if !self.cameras.contains_key(&id) {
            return Err(AppError::CameraNotFound(id.to_string()));
        }

        if let Some(old_id) = self.active_camera_id {
            if let Some(old_cam) = self.cameras.get_mut(&old_id) {
                old_cam.is_active = false;
            }
        }

        self.active_camera_id = Some(id);
        if let Some(cam) = self.cameras.get_mut(&id) {
            cam.is_active = true;
        }

        let snapshot = self.save_snapshot(serialize_sources(&self.cameras));
        info!(id = %id, "Active camera set");
        Ok(snapshot)
    }

    /// Clear the active camera. Returns the id that was active, if any.
    #[cfg(test)]
    pub fn clear_active_camera(&mut self) -> Option<Uuid> {
        let (former, snapshot) = self.clear_active_camera_deferred()?;
        snapshot.save();
        Some(former)
    }

    pub fn clear_active_camera_deferred(&mut self) -> Option<(Uuid, CameraSaveSnapshot)> {
        let former = self.active_camera_id.take()?;
        if let Some(cam) = self.cameras.get_mut(&former) {
            cam.is_active = false;
        }
        let snapshot = self.save_snapshot(serialize_sources(&self.cameras));
        info!(id = %former, "Active camera cleared");
        Some((former, snapshot))
    }

    pub fn user_disconnect_epoch(&self, id: &Uuid) -> u64 {
        self.user_disconnects.get(id).copied().unwrap_or(0)
    }

    /// Per-camera generation of recorded UVC image settings; 0 if none recorded this session.
    pub fn uvc_image_generation(&self, id: &Uuid) -> u64 {
        self.uvc_image_generations.get(id).copied().unwrap_or(0)
    }

    pub fn camera_status(&self, id: &Uuid) -> Option<CameraConnectionStatus> {
        self.cameras.get(id).map(|cam| cam.status.clone())
    }

    /// User Disconnect: Disconnected, and any start that captured an older epoch must not open.
    pub fn mark_user_disconnected(&mut self, id: &Uuid) {
        *self.user_disconnects.entry(*id).or_insert(0) += 1;
        self.update_camera_status(id, CameraConnectionStatus::Disconnected);
    }

    pub fn update_camera_status(&mut self, id: &Uuid, status: CameraConnectionStatus) {
        if let Some(cam) = self.cameras.get_mut(id) {
            if matches!(status, CameraConnectionStatus::Connected)
                && !matches!(
                    cam.status,
                    CameraConnectionStatus::Connected | CameraConnectionStatus::Streaming
                )
            {
                crate::transports::uvc_image::begin_restore(*id);
            }
            cam.status = status;
        }
    }

    /// Control connect starting: Connecting, but never over a CURRENT Streaming
    /// (start_video may have committed after connect_camera's snapshot).
    pub fn mark_control_connecting(&mut self, id: &Uuid) {
        if let Some(cam) = self.cameras.get_mut(id) {
            if !matches!(cam.status, CameraConnectionStatus::Streaming) {
                cam.status = CameraConnectionStatus::Connecting;
            }
        }
    }

    /// Control connect/probe succeeded: Connected, but keep a CURRENT Streaming (read under
    /// this write lock, not a pre-probe snapshot). Returns the status now set.
    pub fn mark_control_connected(&mut self, id: &Uuid) -> Option<CameraConnectionStatus> {
        let cam = self.cameras.get_mut(id)?;
        if !matches!(
            cam.status,
            CameraConnectionStatus::Connected | CameraConnectionStatus::Streaming
        ) {
            crate::transports::uvc_image::begin_restore(*id);
        }
        if !matches!(cam.status, CameraConnectionStatus::Streaming) {
            cam.status = CameraConnectionStatus::Connected;
        }
        Some(cam.status.clone())
    }

    pub fn camera_count(&self) -> usize {
        self.cameras.len()
    }

    /// Spawn `apply` off the reconnect pass when a reconnect transitions to `Connected`.
    pub(crate) fn spawn_reapply_on_reconnect<F, Fut>(status: &CameraConnectionStatus, apply: F)
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        spawn_reapply_on_reconnect(status, apply);
    }

    /// Spec §8.4: spawn the 5s auto-reconnect loop on the tauri runtime.
    /// Abort the returned handle on shutdown.
    pub fn start_reconnect_loop<P, Fut, C>(
        manager: Arc<RwLock<Self>>,
        gate: Arc<ReconnectGate>,
        probe: P,
        on_change: C,
    ) -> tauri::async_runtime::JoinHandle<()>
    where
        P: Fn(ControlConnectionSettings) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<String, AppError>> + Send + 'static,
        C: Fn(Uuid, CameraConnectionStatus) + Send + Sync + 'static,
    {
        tauri::async_runtime::spawn(run_reconnect_loop(manager, gate, probe, on_change))
    }

    /// The loop future itself, so other modules' tests can drive it on paused tokio time.
    #[cfg(test)]
    pub(crate) fn reconnect_loop<P, Fut, C>(
        manager: Arc<RwLock<Self>>,
        gate: Arc<ReconnectGate>,
        probe: P,
        on_change: C,
    ) -> impl Future<Output = ()>
    where
        P: Fn(ControlConnectionSettings) -> Fut,
        Fut: Future<Output = Result<String, AppError>>,
        C: Fn(Uuid, CameraConnectionStatus),
    {
        run_reconnect_loop(manager, gate, probe, on_change)
    }

    /// Same loop with an injected UVC presence check (tests; no device enumerate).
    #[cfg(test)]
    pub(crate) fn reconnect_loop_with_video<P, Fut, V, VFut, C>(
        manager: Arc<RwLock<Self>>,
        gate: Arc<ReconnectGate>,
        probe: P,
        video_present: V,
        on_change: C,
    ) -> impl Future<Output = ()>
    where
        P: Fn(ControlConnectionSettings) -> Fut,
        Fut: Future<Output = Result<String, AppError>>,
        V: Fn(String, u32) -> VFut,
        VFut: Future<Output = bool>,
        C: Fn(Uuid, CameraConnectionStatus),
    {
        run_reconnect_loop_with(manager, gate, probe, video_present, on_change)
    }
}

fn serialize_sources(cameras: &HashMap<Uuid, CameraSource>) -> Result<String, AppError> {
    let sources: Vec<&CameraSource> = cameras.values().collect();
    serde_json::to_string_pretty(&sources)
        .map_err(|e| AppError::Internal(format!("Failed to serialize camera data: {e}")))
}

fn write_sources(
    data_dir: &Path,
    persist_path: &Path,
    content: &str,
    save_writer: Option<&SaveWriter>,
) -> Result<(), AppError> {
    std::fs::create_dir_all(data_dir)
        .map_err(|e| AppError::Internal(format!("Failed to create data directory: {e}")))?;
    let result = match save_writer {
        Some(writer) => writer(persist_path, content)
            .map_err(|e| AppError::Internal(format!("Failed to write camera data: {e}"))),
        None => write_atomic(persist_path, content)
            .map_err(|e| AppError::Internal(format!("Failed to write camera data: {e}"))),
    };
    result?;
    info!(path = %persist_path.display(), bytes = content.len(), "Camera sources saved");
    Ok(())
}

struct ParsedCameraSources {
    sources: Vec<CameraSource>,
    skipped: usize,
}

/// Parse a camera file entry by entry. A truncated document is an error. A single
/// unreadable entry is skipped so the cameras around it still load.
fn parse_camera_sources(content: &[u8]) -> Result<ParsedCameraSources, AppError> {
    let values: Vec<serde_json::Value> = serde_json::from_slice(content)
        .map_err(|e| AppError::Internal(format!("Failed to parse camera data: {e}")))?;

    let mut sources = Vec::with_capacity(values.len());
    let mut skipped = 0usize;
    for (index, value) in values.into_iter().enumerate() {
        match serde_json::from_value::<CameraSource>(value) {
            Ok(source) => sources.push(source),
            Err(e) => {
                skipped += 1;
                warn!(index, error = %e, "Skipping unparseable camera entry");
            }
        }
    }
    Ok(ParsedCameraSources { sources, skipped })
}

/// Rename an unreadable file to `CameraSources.json.corrupt-<unix_secs>` before load returns Err.
fn quarantine_unreadable(persist_path: &Path) -> Result<(), AppError> {
    let backup = crate::models::persist::quarantine_corrupt_file(persist_path, "CameraSources.json")
        .map_err(|e| AppError::Internal(format!("Failed to quarantine corrupt camera data: {e}")))?;
    warn!(path = %backup.display(), "Quarantined unreadable CameraSources.json");
    Ok(())
}

/// Keep a byte-for-byte copy when some entries were skipped. The canonical file stays,
/// so a later save replaces only `CameraSources.json` and leaves this backup alone.
fn backup_skipped_entries(persist_path: &Path, skipped: usize) -> Result<(), AppError> {
    let backup = crate::models::persist::corrupt_backup_path(persist_path, "CameraSources.json");
    std::fs::copy(persist_path, &backup)
        .map_err(|e| AppError::Internal(format!("Failed to back up camera data: {e}")))?;
    warn!(
        path = %backup.display(),
        skipped,
        "Backed up CameraSources.json after skipping unparseable entries"
    );
    Ok(())
}

/// Spawn `apply` off the reconnect pass when a reconnect transitions to `Connected`.
/// Returns without awaiting the spawned task; other statuses never call `apply`.
pub(crate) fn spawn_reapply_on_reconnect<F, Fut>(status: &CameraConnectionStatus, apply: F)
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    if matches!(status, CameraConnectionStatus::Connected) {
        tokio::spawn(apply());
    }
}

pub const RECONNECT_INTERVAL: Duration = Duration::from_secs(5);

fn needs_reconnect(status: &CameraConnectionStatus) -> bool {
    matches!(
        status,
        CameraConnectionStatus::Disconnected | CameraConnectionStatus::Error
    )
}

/// UVC video, matching `start_video`: canonical `Uvc` (any case) or a blank protocol.
/// Persisted cameras are stored as `Uvc` by `normalize_video_protocol`.
fn video_is_uvc(protocol: &str) -> bool {
    let proto = protocol.to_ascii_lowercase();
    proto == "uvc" || proto.is_empty()
}

struct ReconnectTarget {
    id: Uuid,
    control: ControlConnectionSettings,
    video_protocol: String,
    device_name: String,
    device_index: u32,
}

/// Every `RECONNECT_INTERVAL` (first pass one interval after start, so it does not race
/// the frontend's own connect on launch), run one `reconnect_pass`.
pub async fn run_reconnect_loop<P, Fut, C>(
    manager: Arc<RwLock<CameraManager>>,
    gate: Arc<ReconnectGate>,
    probe: P,
    on_change: C,
) where
    P: Fn(ControlConnectionSettings) -> Fut,
    Fut: Future<Output = Result<String, AppError>>,
    C: Fn(Uuid, CameraConnectionStatus),
{
    run_reconnect_loop_with(
        manager,
        gate,
        probe,
        |name, index| async move {
            // Enumerate can block (Media Foundation); keep it off the async worker.
            tokio::task::spawn_blocking(move || {
                crate::video::uvc_resolve::uvc_device_present(&name, index)
            })
            .await
            .unwrap_or(false)
        },
        on_change,
    )
    .await
}

async fn run_reconnect_loop_with<P, Fut, V, VFut, C>(
    manager: Arc<RwLock<CameraManager>>,
    gate: Arc<ReconnectGate>,
    probe: P,
    video_present: V,
    on_change: C,
) where
    P: Fn(ControlConnectionSettings) -> Fut,
    Fut: Future<Output = Result<String, AppError>>,
    V: Fn(String, u32) -> VFut,
    VFut: Future<Output = bool>,
    C: Fn(Uuid, CameraConnectionStatus),
{
    let mut timer = interval_at(Instant::now() + RECONNECT_INTERVAL, RECONNECT_INTERVAL);
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        timer.tick().await;
        reconnect_pass(&manager, &gate, &probe, &video_present, &on_change).await;
    }
}

/// Snapshot Error/Disconnected cameras flagged `auto_reconnect` (seen Connected this
/// session, not user-disconnected; protocol Unknown skipped) under the read lock, probe
/// with no lock held and the camera's single-flight slot taken, then write results only
/// if the camera is still Error/Disconnected and still flagged (so a concurrent
/// connect/stream or user Disconnect is never overwritten).
///
/// UVC video (including control protocol None, and network control that stays reachable
/// while USB is gone) is not marked Connected until `video_present` says the device is
/// enumerated. The pass does not open the device and does not call `start_video`.
async fn reconnect_pass<P, Fut, V, VFut, C>(
    manager: &Arc<RwLock<CameraManager>>,
    gate: &ReconnectGate,
    probe: &P,
    video_present: &V,
    on_change: &C,
) where
    P: Fn(ControlConnectionSettings) -> Fut,
    Fut: Future<Output = Result<String, AppError>>,
    V: Fn(String, u32) -> VFut,
    VFut: Future<Output = bool>,
    C: Fn(Uuid, CameraConnectionStatus),
{
    let targets: Vec<ReconnectTarget> = match manager.read() {
        Ok(mgr) => mgr
            .cameras
            .values()
            .filter(|cam| {
                needs_reconnect(&cam.status)
                    && !matches!(cam.control.protocol, CameraProtocol::Unknown)
                    && gate.auto_reconnect(&cam.id)
            })
            .map(|cam| ReconnectTarget {
                id: cam.id,
                control: cam.control.clone().with_uvc_identity(&cam.uvc),
                video_protocol: cam.video.protocol.clone(),
                device_name: cam.uvc.device_name.clone(),
                device_index: cam.uvc.device_index,
            })
            .collect(),
        Err(_) => return,
    };

    for target in targets {
        let id = target.id;
        // Single-flight: a connect_camera (or earlier probe) owns this camera right now.
        let Some(flight) = gate.try_begin(id) else {
            debug!(id = %id, "reconnect: connect in flight, skip");
            continue;
        };
        let mut result = if matches!(target.control.protocol, CameraProtocol::None) {
            CameraConnectionStatus::Connected
        } else {
            match probe(target.control).await {
                Ok(_) => CameraConnectionStatus::Connected,
                Err(e) => {
                    debug!(id = %id, error = %e, "reconnect: probe failed");
                    CameraConnectionStatus::Error
                }
            }
        };
        // Enumerate-only presence, no manager lock held. Skip it when control is down so a
        // dead network does not also walk USB. Absent → Error; the frontend restarts video only on Error→Connected.
        if matches!(result, CameraConnectionStatus::Connected)
            && video_is_uvc(&target.video_protocol)
            && !video_present(target.device_name, target.device_index).await
        {
            debug!(id = %id, "reconnect: uvc video device absent");
            result = CameraConnectionStatus::Error;
        }

        let changed = match manager.write() {
            Ok(mut mgr) => match mgr.cameras.get_mut(&id) {
                Some(cam) if needs_reconnect(&cam.status) && gate.auto_reconnect(&id) => {
                    let changed =
                        std::mem::discriminant(&cam.status) != std::mem::discriminant(&result);
                    if matches!(result, CameraConnectionStatus::Connected) {
                        crate::transports::uvc_image::begin_restore(id);
                    }
                    cam.status = result.clone();
                    changed
                }
                // Removed, or connect/stream moved it meanwhile: leave it (keeps Streaming).
                _ => false,
            },
            Err(_) => false,
        };
        // Release the single-flight slot before spawning re-apply from on_change.
        drop(flight);
        if changed {
            info!(id = %id, status = ?result, "reconnect: status changed");
            on_change(id, result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        CameraConnectionStatus, CameraSource, ControlConnectionSettings, UvcSettings,
        VideoConnectionSettings,
    };
    use uuid::Uuid;

    fn create_test_source(name: &str) -> CameraSource {
        CameraSource {
            id: Uuid::new_v4(),
            source_name: name.to_string(),
            // Control-only fixtures. Blank / `Uvc` video is presence-checked.
            video: VideoConnectionSettings {
                protocol: "None".into(),
                ..VideoConnectionSettings::default()
            },
            control: ControlConnectionSettings::default(),
            uvc: UvcSettings::default(),
            presets: Vec::new(),
            preset_offset: (0.0, 0.0, 0.0),
            status: CameraConnectionStatus::Disconnected,
            is_active: false,
            uvc_image: None,
        }
    }

    fn create_manager() -> (CameraManager, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let manager =
            CameraManager::load(dir.path().to_path_buf()).expect("Failed to load manager");
        (manager, dir)
    }

    #[test]
    fn test_new_manager_has_no_cameras() {
        let (manager, _dir) = create_manager();
        assert_eq!(manager.camera_count(), 0);
        assert!(manager.get_cameras().is_empty());
        assert!(manager.get_active_camera().is_none());
    }

    #[test]
    fn test_add_camera() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("Camera 1");
        let id = source.id;

        assert!(manager.add_camera(source).is_ok());
        assert_eq!(manager.camera_count(), 1);
        assert!(manager.get_camera(&id).is_some());
    }

    #[test]
    fn test_add_duplicate_camera_fails() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("Camera 1");
        let id = source.id;

        manager.add_camera(source).unwrap();
        let mut dup = CameraSource {
            id,
            ..create_test_source("Camera 1 dup")
        };
        dup.id = id;

        let result = manager.add_camera(dup);
        assert!(result.is_err());
    }

    #[test]
    fn test_remove_camera() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("Camera 1");
        let id = source.id;
        manager.add_camera(source).unwrap();

        let removed = manager.remove_camera(&id);
        assert!(removed.is_ok());
        assert_eq!(manager.camera_count(), 0);
    }

    #[test]
    fn test_remove_nonexistent_camera_fails() {
        let (mut manager, _dir) = create_manager();
        let result = manager.remove_camera(&Uuid::new_v4());
        assert!(result.is_err());
    }

    #[test]
    fn test_update_camera() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("Camera 1");
        let id = source.id;
        manager.add_camera(source).unwrap();

        let mut updated = create_test_source("Camera 1 Updated");
        updated.id = id;
        assert!(manager.update_camera(updated).is_ok());

        let cam = manager.get_camera(&id).unwrap();
        assert_eq!(cam.source_name, "Camera 1 Updated");
    }

    #[test]
    fn test_update_nonexistent_camera_fails() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("Ghost");
        let result = manager.update_camera(source);
        assert!(result.is_err());
    }

    #[test]
    fn test_set_active_camera() {
        let (mut manager, _dir) = create_manager();
        let cam1 = create_test_source("Camera 1");
        let cam2 = create_test_source("Camera 2");
        let id1 = cam1.id;
        let id2 = cam2.id;

        manager.add_camera(cam1).unwrap();
        manager.add_camera(cam2).unwrap();

        assert!(manager.set_active_camera(id1).is_ok());
        assert_eq!(manager.get_active_camera_id(), Some(id1));
        assert!(manager.get_active_camera().unwrap().is_active);

        assert!(manager.set_active_camera(id2).is_ok());
        assert_eq!(manager.get_active_camera_id(), Some(id2));
        assert!(manager.get_active_camera().unwrap().is_active);

        // First camera should no longer be active
        assert!(!manager.get_camera(&id1).unwrap().is_active);
    }

    #[test]
    fn test_clear_active_camera_clears_id_and_flag() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("Camera 1");
        let id = source.id;
        manager.add_camera(source).unwrap();
        manager.set_active_camera(id).unwrap();

        assert_eq!(manager.clear_active_camera(), Some(id));
        assert_eq!(manager.get_active_camera_id(), None);
        assert!(!manager.get_camera(&id).unwrap().is_active);
        // No active camera to clear: no-op.
        assert_eq!(manager.clear_active_camera(), None);
    }

    #[test]
    fn test_set_active_nonexistent_camera_fails() {
        let (mut manager, _dir) = create_manager();
        let result = manager.set_active_camera(Uuid::new_v4());
        assert!(result.is_err());
    }

    #[test]
    fn test_persistence_across_reload() {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let data_dir = dir.path().to_path_buf();

        // Create manager, add camera, set active, save
        {
            let mut manager = CameraManager::load(data_dir.clone()).unwrap();
            let source = create_test_source("Persist Test");
            let id = source.id;
            manager.add_camera(source).unwrap();
            manager.set_active_camera(id).unwrap();
            // save is called automatically on add and set_active_camera
        }

        // Reload from same directory
        {
            let manager = CameraManager::load(data_dir.clone()).unwrap();
            assert_eq!(manager.camera_count(), 1);
            assert!(manager.get_active_camera_id().is_some());
            let cam = manager
                .get_camera(&manager.get_active_camera_id().unwrap())
                .unwrap();
            assert_eq!(cam.source_name, "Persist Test");
            assert!(cam.is_active);
        }
    }

    #[test]
    fn test_update_camera_status() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("Camera 1");
        let id = source.id;
        manager.add_camera(source).unwrap();

        manager.update_camera_status(&id, CameraConnectionStatus::Connected);
        assert!(matches!(
            manager.get_camera(&id).unwrap().status,
            CameraConnectionStatus::Connected
        ));
    }

    #[test]
    fn test_add_camera_generates_id_if_nil() {
        let (mut manager, _dir) = create_manager();
        let mut source = create_test_source("No ID");
        source.id = Uuid::nil();
        manager.add_camera(source).unwrap();

        let cameras = manager.get_cameras();
        assert_eq!(cameras.len(), 1);
        assert_ne!(cameras[0].id, Uuid::nil());
    }

    #[test]
    fn test_remove_active_camera_clears_active() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("Camera 1");
        let id = source.id;
        manager.add_camera(source).unwrap();
        manager.set_active_camera(id).unwrap();
        assert!(manager.get_active_camera_id().is_some());

        manager.remove_camera(&id).unwrap();
        assert!(manager.get_active_camera_id().is_none());
    }

    #[test]
    fn save_leaves_no_temp_file_and_json_round_trips() {
        let (mut manager, dir) = create_manager();
        let source = create_test_source("Round Trip");
        let id = source.id;
        manager.add_camera(source).unwrap();

        let mut updated = create_test_source("Round Trip Updated");
        updated.id = id;
        manager.update_camera(updated).unwrap();

        let tmp = manager.persist_path.with_extension("json.tmp");
        assert!(!tmp.exists(), "save left {}", tmp.display());

        let saved = vec![manager.get_camera(&id).unwrap()];
        let expected = serde_json::to_string_pretty(&saved).unwrap();
        let on_disk = std::fs::read_to_string(&manager.persist_path).unwrap();
        assert_eq!(on_disk, expected);

        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert!(
            !loaded.persist_path.with_extension("json.tmp").exists(),
            "temp file present after reload"
        );
        let round_trip =
            serde_json::to_string_pretty(&vec![loaded.get_camera(&id).unwrap()]).unwrap();
        assert_eq!(round_trip, on_disk);
    }

    #[test]
    fn test_save_and_load_empty() {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let data_dir = dir.path().to_path_buf();

        {
            let mut manager = CameraManager::load(data_dir.clone()).unwrap();
            assert_eq!(manager.save(), PersistReport::Saved);
        }

        {
            let manager = CameraManager::load(data_dir.clone()).unwrap();
            assert_eq!(manager.camera_count(), 0);
        }
    }

    #[test]
    fn test_add_camera_auto_saves() {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let data_dir = dir.path().to_path_buf();

        let id;
        {
            let mut manager = CameraManager::load(data_dir.clone()).unwrap();
            let source = create_test_source("Auto Save");
            id = source.id;
            manager.add_camera(source).unwrap();
        }
        // Manager dropped, file should exist
        let persist_path = data_dir.join("CameraSources.json");
        assert!(persist_path.exists());

        {
            let manager = CameraManager::load(data_dir.clone()).unwrap();
            assert_eq!(manager.camera_count(), 1);
            assert!(manager.get_camera(&id).is_some());
        }
    }

    fn assert_failed_read_only(report: &PersistReport) {
        match report {
            PersistReport::Failed { message } => {
                assert!(message.contains("read-only"), "{message}");
            }
            other => panic!("expected persist failure, got {other:?}"),
        }
    }

    #[test]
    fn add_with_failed_save_keeps_state_and_reports_persist_failure() {
        let (mut manager, _dir) = create_manager();
        manager.set_save_writer(|_, _| Err("read-only".into()));
        let source = create_test_source("Kept");
        let id = source.id;

        assert!(manager.add_camera(source).is_ok());
        assert_eq!(manager.camera_count(), 1);
        assert_eq!(manager.get_camera(&id).unwrap().source_name, "Kept");
        assert!(manager.persistence.state.lock().unwrap().dirty);
        assert_failed_read_only(&manager.persist_report());
        assert!(
            !manager.persist_path.exists(),
            "a failed save must not create CameraSources.json"
        );

        let mut dup = create_test_source("Dup");
        dup.id = id;
        assert!(
            manager.add_camera(dup).is_err(),
            "duplicate id is still a validation error"
        );
        assert_eq!(manager.camera_count(), 1);
        assert!(manager.persistence.state.lock().unwrap().dirty);
        assert_failed_read_only(&manager.persist_report());
    }

    #[test]
    fn next_successful_save_clears_dirty_and_reports_recovered_once() {
        let (mut manager, dir) = create_manager();
        manager.set_save_writer(|_, _| Err("read-only".into()));
        let source = create_test_source("Retry");
        let id = source.id;
        manager.add_camera(source).unwrap();
        assert!(manager.persistence.state.lock().unwrap().dirty);
        assert_failed_read_only(&manager.persist_report());

        manager.clear_save_writer();
        assert_eq!(manager.save(), PersistReport::Recovered);
        assert!(!manager.persistence.state.lock().unwrap().dirty);
        let on_disk = std::fs::read_to_string(dir.path().join("CameraSources.json")).unwrap();
        assert!(on_disk.contains("Retry"));

        assert_eq!(manager.save(), PersistReport::Saved);
        assert!(!manager.persistence.state.lock().unwrap().dirty);

        let mut updated = create_test_source("Retry Saved");
        updated.id = id;
        manager.update_camera(updated).unwrap();
        assert_eq!(manager.persist_report(), PersistReport::Saved);
        assert!(!manager.persistence.state.lock().unwrap().dirty);
    }

    #[test]
    fn update_and_remove_same() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("Stable");
        let id = source.id;
        manager.add_camera(source).unwrap();
        manager.set_active_camera(id).unwrap();
        let before = std::fs::read_to_string(&manager.persist_path).unwrap();

        manager.set_save_writer(|_, _| Err("read-only".into()));

        let mut updated = create_test_source("Renamed");
        updated.id = id;
        assert!(manager.update_camera(updated).is_ok());
        assert_eq!(manager.get_camera(&id).unwrap().source_name, "Renamed");
        assert!(manager.persistence.state.lock().unwrap().dirty);
        assert_failed_read_only(&manager.persist_report());
        assert_eq!(
            std::fs::read_to_string(&manager.persist_path).unwrap(),
            before
        );

        assert!(manager
            .update_camera(create_test_source("Missing"))
            .is_err());
        assert!(manager.persistence.state.lock().unwrap().dirty);
        assert_failed_read_only(&manager.persist_report());
        assert_eq!(
            std::fs::read_to_string(&manager.persist_path).unwrap(),
            before
        );

        assert!(manager.remove_camera(&id).is_ok());
        assert_eq!(manager.camera_count(), 0);
        assert!(manager.get_active_camera_id().is_none());
        assert!(manager.persistence.state.lock().unwrap().dirty);
        assert_failed_read_only(&manager.persist_report());
        assert_eq!(
            std::fs::read_to_string(&manager.persist_path).unwrap(),
            before
        );

        assert!(manager.remove_camera(&id).is_err());
        assert_eq!(
            std::fs::read_to_string(&manager.persist_path).unwrap(),
            before
        );

        manager.clear_save_writer();
        assert_eq!(manager.save(), PersistReport::Recovered);
        assert!(!manager.persistence.state.lock().unwrap().dirty);
        let after = std::fs::read_to_string(&manager.persist_path).unwrap();
        assert!(!after.contains("Stable"));
        assert!(!after.contains("Renamed"));
    }

    fn corrupt_backups(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .expect("read data dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| name.starts_with("CameraSources.json.corrupt-"))
                    .unwrap_or(false)
            })
            .collect();
        found.sort();
        found
    }

    #[test]
    fn truncated_json_is_quarantined_and_load_returns_err() {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let data_dir = dir.path().to_path_buf();
        let original = "[\n  {\n    \"id\": \"11111111-1111-1111-1111-111111111111\",\n    \"source_name\": \"Stage Left\"\n";
        std::fs::write(data_dir.join("CameraSources.json"), original).unwrap();

        let loaded = CameraManager::load(data_dir.clone());
        assert!(
            loaded.is_err(),
            "truncated CameraSources.json must not load"
        );

        assert!(
            !data_dir.join("CameraSources.json").exists(),
            "unreadable CameraSources.json must be moved aside"
        );
        let backups = corrupt_backups(dir.path());
        assert_eq!(backups.len(), 1, "expected one .corrupt-* backup");
        assert_eq!(std::fs::read(&backups[0]).unwrap(), original.as_bytes());
    }

    #[test]
    fn invalid_utf8_is_quarantined_and_load_returns_err() {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let data_dir = dir.path().to_path_buf();
        // Torn write ending inside a multi-byte char.
        let original: &[u8] = b"[{\"source_name\": \"C\xC3";
        std::fs::write(data_dir.join("CameraSources.json"), original).unwrap();

        assert!(CameraManager::load(data_dir.clone()).is_err());
        assert!(!data_dir.join("CameraSources.json").exists());
        let backups = corrupt_backups(dir.path());
        assert_eq!(backups.len(), 1, "expected one .corrupt-* backup");
        assert_eq!(std::fs::read(&backups[0]).unwrap(), original);
    }

    #[test]
    fn save_after_failed_load_leaves_corrupt_backup_untouched() {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let data_dir = dir.path().to_path_buf();
        let original = "[\n  {\n    \"id\": \"22222222-2222-2222-2222-222222222222\",\n    \"source_name\": \"Stage Right\"\n";
        std::fs::write(data_dir.join("CameraSources.json"), original).unwrap();

        assert!(CameraManager::load(data_dir.clone()).is_err());
        let backups = corrupt_backups(dir.path());
        assert_eq!(backups.len(), 1);
        let backup_bytes = std::fs::read(&backups[0]).unwrap();
        assert_eq!(backup_bytes, original.as_bytes());

        // lib.rs swaps in CameraManager::new on the same path, then a later save runs.
        let mut manager = CameraManager::new(data_dir.clone());
        manager
            .add_camera(create_test_source("Replacement"))
            .unwrap();

        assert_eq!(std::fs::read(&backups[0]).unwrap(), backup_bytes);
        let rewritten = std::fs::read_to_string(data_dir.join("CameraSources.json")).unwrap();
        assert!(rewritten.contains("Replacement"));
        assert!(!rewritten.contains("Stage Right"));
    }

    #[test]
    fn one_bad_entry_loads_the_rest_and_backs_up_original() {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let data_dir = dir.path().to_path_buf();

        let good_a = create_test_source("Alpha");
        let good_b = create_test_source("Beta");
        let id_a = good_a.id;
        let id_b = good_b.id;
        let mut broken = serde_json::to_value(create_test_source("Broken")).unwrap();
        broken["control"]["protocol"] = serde_json::Value::String("NotARealProtocol".to_string());
        let entries = vec![
            serde_json::to_value(&good_a).unwrap(),
            broken,
            serde_json::to_value(&good_b).unwrap(),
        ];
        let original = serde_json::to_string_pretty(&entries).unwrap();
        std::fs::write(data_dir.join("CameraSources.json"), &original).unwrap();

        let mut manager = CameraManager::load(data_dir.clone()).expect("good entries should load");
        assert_eq!(manager.camera_count(), 2);
        assert_eq!(manager.get_camera(&id_a).unwrap().source_name, "Alpha");
        assert_eq!(manager.get_camera(&id_b).unwrap().source_name, "Beta");
        assert!(manager
            .get_cameras()
            .iter()
            .all(|cam| cam.source_name != "Broken"));

        let backups = corrupt_backups(dir.path());
        assert_eq!(backups.len(), 1, "skipped entry must leave a backup");
        let backup_bytes = std::fs::read(&backups[0]).unwrap();
        assert_eq!(backup_bytes, original.as_bytes());

        manager.add_camera(create_test_source("After")).unwrap();
        assert_eq!(std::fs::read(&backups[0]).unwrap(), backup_bytes);
        assert_eq!(manager.camera_count(), 3);
    }

    fn write_legacy_file(dir: &std::path::Path, sources: &[CameraSource]) -> String {
        let json = serde_json::to_string(sources).unwrap();
        std::fs::write(dir.join("CameraSources.json"), &json).unwrap();
        json
    }

    fn active_source(name: &str) -> CameraSource {
        let mut source = create_test_source(name);
        source.is_active = true;
        source
    }

    #[test]
    fn load_keeps_only_one_active_flag() {
        let dir = tempfile::tempdir().unwrap();
        let sources = [
            active_source("Alpha"),
            active_source("Beta"),
            create_test_source("Gamma"),
        ];
        let before = write_legacy_file(dir.path(), &sources);

        let manager = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(manager.camera_count(), 3);
        let active_flags = manager.get_cameras().iter().filter(|c| c.is_active).count();
        assert_eq!(active_flags, 1);
        let after = std::fs::read_to_string(dir.path().join("CameraSources.json")).unwrap();
        assert_eq!(after, before, "load must not write the file");
    }

    #[test]
    fn load_active_flag_matches_active_camera_id() {
        let dir = tempfile::tempdir().unwrap();
        let first = active_source("Alpha");
        let last = active_source("Beta");
        let last_id = last.id;
        write_legacy_file(dir.path(), &[first, last, create_test_source("Gamma")]);

        let manager = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(manager.get_active_camera_id(), Some(last_id));
        let flagged: Vec<Uuid> = manager
            .get_cameras()
            .iter()
            .filter(|c| c.is_active)
            .map(|c| c.id)
            .collect();
        assert_eq!(flagged, vec![last_id]);

        let none_dir = tempfile::tempdir().unwrap();
        write_legacy_file(
            none_dir.path(),
            &[create_test_source("Alpha"), create_test_source("Beta")],
        );
        let manager = CameraManager::load(none_dir.path().to_path_buf()).unwrap();
        assert_eq!(manager.get_active_camera_id(), None);
        assert!(manager.get_cameras().iter().all(|c| !c.is_active));
    }

    #[test]
    fn load_single_active_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let active = active_source("Beta");
        let active_id = active.id;
        let inactive = create_test_source("Alpha");
        let inactive_id = inactive.id;
        write_legacy_file(dir.path(), &[inactive, active, create_test_source("Gamma")]);

        let manager = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(manager.get_active_camera_id(), Some(active_id));
        assert!(manager.get_camera(&active_id).unwrap().is_active);
        assert!(!manager.get_camera(&inactive_id).unwrap().is_active);
        let active_flags = manager.get_cameras().iter().filter(|c| c.is_active).count();
        assert_eq!(active_flags, 1);
    }

    #[test]
    fn valid_file_loads_without_backup() {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let data_dir = dir.path().to_path_buf();
        let mut source = create_test_source("Keep Me");
        source.status = CameraConnectionStatus::Streaming;
        source.is_active = true;
        let id = source.id;
        {
            let mut manager = CameraManager::load(data_dir.clone()).unwrap();
            manager.add_camera(source).unwrap();
            manager.set_active_camera(id).unwrap();
        }
        assert!(corrupt_backups(dir.path()).is_empty());

        let manager = CameraManager::load(data_dir).unwrap();
        assert!(corrupt_backups(dir.path()).is_empty());
        assert_eq!(manager.camera_count(), 1);
        let cam = manager.get_camera(&id).unwrap();
        assert_eq!(cam.source_name, "Keep Me");
        assert!(cam.is_active);
        assert_eq!(manager.get_active_camera_id(), Some(id));
        assert!(matches!(cam.status, CameraConnectionStatus::Disconnected));
    }

    // --- §8.4 reconnect loop (paused tokio time, mock probe) ---

    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    type Changes = Arc<Mutex<Vec<(Uuid, String)>>>;

    fn shared_with(
        cams: Vec<(CameraProtocol, CameraConnectionStatus)>,
    ) -> (
        Arc<RwLock<CameraManager>>,
        Vec<Uuid>,
        Arc<ReconnectGate>,
        tempfile::TempDir,
    ) {
        let (mut manager, dir) = create_manager();
        let gate = Arc::new(ReconnectGate::default());
        let mut ids = Vec::new();
        for (i, (protocol, status)) in cams.into_iter().enumerate() {
            let mut src = create_test_source(&format!("Cam {i}"));
            src.control.protocol = protocol;
            ids.push(src.id);
            manager.add_camera(src).unwrap();
            manager.update_camera_status(&ids[i], status);
            // Seen Connected this session, then dropped (tests opt out per case).
            gate.set_auto_reconnect(ids[i], true);
        }
        (Arc::new(RwLock::new(manager)), ids, gate, dir)
    }

    fn status_of(mgr: &Arc<RwLock<CameraManager>>, id: &Uuid) -> String {
        format!("{:?}", mgr.read().unwrap().get_camera(id).unwrap().status)
    }

    fn spawn_loop(
        mgr: &Arc<RwLock<CameraManager>>,
        gate: &Arc<ReconnectGate>,
        ok: bool,
    ) -> (tokio::task::JoinHandle<()>, Arc<AtomicUsize>, Changes) {
        let calls = Arc::new(AtomicUsize::new(0));
        let changes: Changes = Arc::new(Mutex::new(Vec::new()));
        let c = calls.clone();
        let ch = changes.clone();
        let handle = tokio::spawn(run_reconnect_loop(
            mgr.clone(),
            gate.clone(),
            move |_settings| {
                c.fetch_add(1, Ordering::SeqCst);
                async move {
                    if ok {
                        Ok("mock ok".to_string())
                    } else {
                        Err(AppError::Internal("mock unreachable".to_string()))
                    }
                }
            },
            move |id, status| ch.lock().unwrap().push((id, format!("{status:?}"))),
        ));
        (handle, calls, changes)
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_probe_success_sets_connected_and_keeps_streaming() {
        let (mgr, ids, gate, _dir) = shared_with(vec![
            (CameraProtocol::ViscaUdp, CameraConnectionStatus::Error),
            (CameraProtocol::ViscaUdp, CameraConnectionStatus::Streaming),
        ]);
        let (handle, calls, changes) = spawn_loop(&mgr, &gate, true);

        tokio::time::sleep(Duration::from_millis(4_900)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "no probe before first 5s tick"
        );

        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "only the Error cam is probed"
        );
        assert_eq!(status_of(&mgr, &ids[0]), "Connected");
        assert_eq!(status_of(&mgr, &ids[1]), "Streaming");
        assert_eq!(
            *changes.lock().unwrap(),
            vec![(ids[0], "Connected".to_string())]
        );

        tokio::time::sleep(RECONNECT_INTERVAL).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "Connected cam is not re-probed"
        );
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_probe_failure_sets_error_and_retries_every_5s() {
        let (mgr, ids, gate, _dir) = shared_with(vec![(
            CameraProtocol::ViscaUdp,
            CameraConnectionStatus::Disconnected,
        )]);
        let (handle, calls, changes) = spawn_loop(&mgr, &gate, false);

        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(status_of(&mgr, &ids[0]), "Error");

        tokio::time::sleep(RECONNECT_INTERVAL).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "Error cam re-probed on next tick"
        );
        assert_eq!(status_of(&mgr, &ids[0]), "Error");
        // Error -> Error is not re-emitted.
        assert_eq!(
            *changes.lock().unwrap(),
            vec![(ids[0], "Error".to_string())]
        );
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_protocol_none_connects_without_probe() {
        let (mgr, ids, gate, _dir) = shared_with(vec![(
            CameraProtocol::None,
            CameraConnectionStatus::Disconnected,
        )]);
        let (handle, calls, changes) = spawn_loop(&mgr, &gate, false);

        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "protocol None is never probed"
        );
        assert_eq!(status_of(&mgr, &ids[0]), "Connected");
        assert_eq!(
            *changes.lock().unwrap(),
            vec![(ids[0], "Connected".to_string())]
        );
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_user_disconnect_stays_disconnected() {
        let (mgr, ids, gate, _dir) = shared_with(vec![(
            CameraProtocol::ViscaUdp,
            CameraConnectionStatus::Connected,
        )]);
        // Mirror disconnect_camera: flag off + Disconnected under the manager write lock.
        {
            let mut m = mgr.write().unwrap();
            gate.set_auto_reconnect(ids[0], false);
            m.update_camera_status(&ids[0], CameraConnectionStatus::Disconnected);
        }
        let (handle, calls, changes) = spawn_loop(&mgr, &gate, true);

        tokio::time::sleep(Duration::from_millis(15_100)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "user-disconnected cam is never probed"
        );
        assert_eq!(status_of(&mgr, &ids[0]), "Disconnected");
        assert!(changes.lock().unwrap().is_empty());
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_launch_disconnected_never_probed() {
        let (mgr, ids, gate, _dir) = shared_with(vec![
            (
                CameraProtocol::ObsbotOsc,
                CameraConnectionStatus::Disconnected,
            ),
            (CameraProtocol::Uvc, CameraConnectionStatus::Disconnected),
        ]);
        // Loaded at launch: never seen Connected this session -> flag defaults off.
        let gate_fresh = Arc::new(ReconnectGate::default());
        assert!(!gate_fresh.auto_reconnect(&ids[0]));
        drop(gate);
        let (handle, calls, _changes) = spawn_loop(&mgr, &gate_fresh, true);

        tokio::time::sleep(Duration::from_millis(15_100)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "no launch probe (no +5s recenter)"
        );
        assert_eq!(status_of(&mgr, &ids[0]), "Disconnected");
        assert_eq!(status_of(&mgr, &ids[1]), "Disconnected");
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_dropped_cam_reconnects_within_5s() {
        let (mgr, ids, gate, _dir) = shared_with(vec![(
            CameraProtocol::ViscaUdp,
            CameraConnectionStatus::Connected,
        )]);
        let (handle, calls, changes) = spawn_loop(&mgr, &gate, true);
        // Drops by itself (video/ptz failure path) -> Error; flag stays on.
        mgr.write()
            .unwrap()
            .update_camera_status(&ids[0], CameraConnectionStatus::Error);

        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(status_of(&mgr, &ids[0]), "Connected");
        assert_eq!(
            *changes.lock().unwrap(),
            vec![(ids[0], "Connected".to_string())]
        );
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_no_double_probe_while_in_flight() {
        let (mgr, ids, gate, _dir) = shared_with(vec![(
            CameraProtocol::ViscaUdp,
            CameraConnectionStatus::Error,
        )]);
        // A connect_camera (or earlier probe) holds the camera's slot.
        let held = gate.try_begin(ids[0]).expect("slot free");
        assert!(gate.try_begin(ids[0]).is_none(), "second begin is refused");
        let (handle, calls, _changes) = spawn_loop(&mgr, &gate, true);

        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "loop skips while in flight"
        );
        assert_eq!(status_of(&mgr, &ids[0]), "Error");

        drop(held);
        tokio::time::sleep(RECONNECT_INTERVAL).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "probed once the slot is free"
        );
        assert_eq!(status_of(&mgr, &ids[0]), "Connected");
        assert!(gate.try_begin(ids[0]).is_some(), "loop released its slot");
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_protocol_unknown_state_unchanged() {
        let (mgr, ids, gate, _dir) = shared_with(vec![(
            CameraProtocol::Unknown,
            CameraConnectionStatus::Disconnected,
        )]);
        let (handle, calls, changes) = spawn_loop(&mgr, &gate, false);

        tokio::time::sleep(Duration::from_millis(15_100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0, "Unknown is not probed");
        assert_eq!(
            status_of(&mgr, &ids[0]),
            "Disconnected",
            "not flipped to Error"
        );
        assert!(changes.lock().unwrap().is_empty());
        handle.abort();
    }

    fn shared_uvc(
        protocol: CameraProtocol,
        status: CameraConnectionStatus,
    ) -> (
        Arc<RwLock<CameraManager>>,
        Uuid,
        Arc<ReconnectGate>,
        tempfile::TempDir,
    ) {
        let (mut manager, dir) = create_manager();
        let gate = Arc::new(ReconnectGate::default());
        let mut src = create_test_source("Uvc Cam");
        src.control.protocol = protocol;
        // Must not be what the presence check sees (with_uvc_identity only copies for Uvc control).
        src.control.uvc_device_name = "control-identity".into();
        src.control.uvc_device_index = 9;
        src.video.protocol = "Uvc".into();
        src.uvc.device_name = "OBSBOT Tiny 2".into();
        src.uvc.device_index = 2;
        let id = src.id;
        manager.add_camera(src).unwrap();
        manager.update_camera_status(&id, status);
        gate.set_auto_reconnect(id, true);
        (Arc::new(RwLock::new(manager)), id, gate, dir)
    }

    struct UvcLoopObs {
        handle: tokio::task::JoinHandle<()>,
        probes: Arc<AtomicUsize>,
        checks: Arc<AtomicUsize>,
        changes: Changes,
        seen: Arc<Mutex<Vec<(String, u32)>>>,
    }

    fn spawn_uvc_loop(
        mgr: &Arc<RwLock<CameraManager>>,
        gate: &Arc<ReconnectGate>,
        probe_ok: bool,
        present: Arc<AtomicBool>,
    ) -> UvcLoopObs {
        let probes = Arc::new(AtomicUsize::new(0));
        let checks = Arc::new(AtomicUsize::new(0));
        let seen: Arc<Mutex<Vec<(String, u32)>>> = Arc::new(Mutex::new(Vec::new()));
        let changes: Changes = Arc::new(Mutex::new(Vec::new()));
        let p = probes.clone();
        let c = checks.clone();
        let s = seen.clone();
        let ch = changes.clone();
        let handle = tokio::spawn(run_reconnect_loop_with(
            mgr.clone(),
            gate.clone(),
            move |_settings| {
                p.fetch_add(1, Ordering::SeqCst);
                async move {
                    if probe_ok {
                        Ok("mock ok".to_string())
                    } else {
                        Err(AppError::Internal("mock unreachable".to_string()))
                    }
                }
            },
            move |name, index| {
                c.fetch_add(1, Ordering::SeqCst);
                s.lock().unwrap().push((name, index));
                let found = present.load(Ordering::SeqCst);
                async move { found }
            },
            move |id, status| ch.lock().unwrap().push((id, format!("{status:?}"))),
        ));
        UvcLoopObs {
            handle,
            probes,
            checks,
            changes,
            seen,
        }
    }

    #[test]
    fn video_is_uvc_matches_start_video_gate() {
        assert!(video_is_uvc("Uvc"));
        assert!(video_is_uvc("uvc"));
        assert!(video_is_uvc("UVC"));
        assert!(video_is_uvc(""));
        assert!(!video_is_uvc("None"));
        assert!(!video_is_uvc("Ndi"));
        assert!(!video_is_uvc(" Uvc "));
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_uvc_absent_then_present_connects_once() {
        let (mgr, id, gate, _dir) =
            shared_uvc(CameraProtocol::ObsbotOsc, CameraConnectionStatus::Error);
        let present = Arc::new(AtomicBool::new(false));
        let UvcLoopObs {
            handle,
            probes,
            checks,
            changes,
            seen,
        } = spawn_uvc_loop(&mgr, &gate, true, present.clone());

        tokio::time::sleep(Duration::from_millis(4_900)).await;
        assert_eq!(
            probes.load(Ordering::SeqCst),
            0,
            "no probe before the 5s tick"
        );

        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(probes.load(Ordering::SeqCst), 1, "control probe ran");
        assert_eq!(checks.load(Ordering::SeqCst), 1);
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            [("OBSBOT Tiny 2".to_string(), 2)]
        );
        assert_eq!(status_of(&mgr, &id), "Error");
        assert!(
            changes.lock().unwrap().is_empty(),
            "video-absent pass does not emit Connected"
        );

        present.store(true, Ordering::SeqCst);
        tokio::time::sleep(RECONNECT_INTERVAL).await;
        assert_eq!(probes.load(Ordering::SeqCst), 2);
        assert_eq!(checks.load(Ordering::SeqCst), 2);
        assert_eq!(status_of(&mgr, &id), "Connected");
        assert_eq!(
            *changes.lock().unwrap(),
            vec![(id, "Connected".to_string())]
        );

        tokio::time::sleep(RECONNECT_INTERVAL).await;
        assert_eq!(
            probes.load(Ordering::SeqCst),
            2,
            "Connected cam is not re-probed"
        );
        assert_eq!(checks.load(Ordering::SeqCst), 2);
        assert_eq!(changes.lock().unwrap().len(), 1, "Error→Connected once");
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_protocol_none_uvc_missing_stays_error() {
        let (mgr, id, gate, _dir) = shared_uvc(CameraProtocol::None, CameraConnectionStatus::Error);
        let present = Arc::new(AtomicBool::new(false));
        let UvcLoopObs {
            handle,
            probes,
            checks,
            changes,
            seen,
        } = spawn_uvc_loop(&mgr, &gate, true, present.clone());

        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(
            probes.load(Ordering::SeqCst),
            0,
            "protocol None is never probed"
        );
        assert_eq!(checks.load(Ordering::SeqCst), 1);
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            [("OBSBOT Tiny 2".to_string(), 2)]
        );
        assert_eq!(status_of(&mgr, &id), "Error");
        assert!(changes.lock().unwrap().is_empty());

        present.store(true, Ordering::SeqCst);
        tokio::time::sleep(RECONNECT_INTERVAL).await;
        assert_eq!(probes.load(Ordering::SeqCst), 0);
        assert_eq!(checks.load(Ordering::SeqCst), 2);
        assert_eq!(status_of(&mgr, &id), "Connected");
        assert_eq!(
            *changes.lock().unwrap(),
            vec![(id, "Connected".to_string())]
        );
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_user_disconnect_uvc_never_probed() {
        let (mgr, id, gate, _dir) =
            shared_uvc(CameraProtocol::ObsbotOsc, CameraConnectionStatus::Connected);
        {
            let mut m = mgr.write().unwrap();
            gate.set_auto_reconnect(id, false);
            m.update_camera_status(&id, CameraConnectionStatus::Disconnected);
        }
        let UvcLoopObs {
            handle,
            probes,
            checks,
            changes,
            ..
        } = spawn_uvc_loop(&mgr, &gate, true, Arc::new(AtomicBool::new(true)));

        tokio::time::sleep(Duration::from_millis(15_100)).await;
        assert_eq!(probes.load(Ordering::SeqCst), 0);
        assert_eq!(
            checks.load(Ordering::SeqCst),
            0,
            "user Disconnect skips presence too"
        );
        assert_eq!(status_of(&mgr, &id), "Disconnected");
        assert!(changes.lock().unwrap().is_empty());
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_control_failure_skips_uvc_presence() {
        let (mgr, id, gate, _dir) = shared_uvc(
            CameraProtocol::ViscaUdp,
            CameraConnectionStatus::Disconnected,
        );
        let UvcLoopObs {
            handle,
            probes,
            checks,
            changes,
            ..
        } = spawn_uvc_loop(&mgr, &gate, false, Arc::new(AtomicBool::new(true)));

        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(probes.load(Ordering::SeqCst), 1);
        assert_eq!(
            checks.load(Ordering::SeqCst),
            0,
            "dead control does not enumerate USB"
        );
        assert_eq!(status_of(&mgr, &id), "Error");
        assert_eq!(*changes.lock().unwrap(), vec![(id, "Error".to_string())]);
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_non_uvc_video_skips_presence() {
        let (mgr, ids, gate, _dir) = shared_with(vec![(
            CameraProtocol::None,
            CameraConnectionStatus::Disconnected,
        )]);
        {
            let mut cam = mgr.read().unwrap().get_camera(&ids[0]).unwrap().clone();
            cam.video.protocol = "Ndi".into();
            cam.status = CameraConnectionStatus::Disconnected;
            mgr.write().unwrap().update_camera(cam).unwrap();
        }
        let UvcLoopObs {
            handle,
            probes,
            checks,
            changes,
            ..
        } = spawn_uvc_loop(&mgr, &gate, false, Arc::new(AtomicBool::new(false)));

        tokio::time::sleep(Duration::from_millis(5_100)).await;
        assert_eq!(probes.load(Ordering::SeqCst), 0);
        assert_eq!(checks.load(Ordering::SeqCst), 0);
        assert_eq!(status_of(&mgr, &ids[0]), "Connected");
        assert_eq!(
            *changes.lock().unwrap(),
            vec![(ids[0], "Connected".to_string())]
        );
        handle.abort();
    }

    #[test]
    fn recording_a_prop_upserts_without_dropping_other_props() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("UVC Image");
        let id = source.id;
        manager.add_camera(source).unwrap();

        manager
            .record_uvc_image_prop(&id, "brightness".into(), 10, None)
            .unwrap();
        manager
            .record_uvc_image_prop(&id, "exposure".into(), -5, Some(true))
            .unwrap();
        manager
            .record_uvc_image_prop(&id, "brightness".into(), 20, Some(false))
            .unwrap();

        let stored = manager
            .get_camera(&id)
            .unwrap()
            .uvc_image
            .as_ref()
            .expect("uvc_image recorded");
        assert_eq!(stored.len(), 2);
        assert_eq!(
            stored.get("brightness"),
            Some(&crate::models::camera::UvcImageSetting {
                value: 20,
                auto: Some(false),
            })
        );
        assert_eq!(
            stored.get("exposure"),
            Some(&crate::models::camera::UvcImageSetting {
                value: -5,
                auto: Some(true),
            })
        );

        let missing = Uuid::new_v4();
        assert!(matches!(
            manager.record_uvc_image_prop(&missing, "brightness".into(), 1, None),
            Err(AppError::CameraNotFound(_))
        ));
    }

    #[test]
    fn saved_uvc_image_settings_survive_reload_from_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let data_dir = dir.path().to_path_buf();
        let source = create_test_source("UVC Reload");
        let id = source.id;
        {
            let mut manager = CameraManager::load(data_dir.clone()).unwrap();
            manager.add_camera(source).unwrap();
            manager
                .record_uvc_image_prop(&id, "brightness".into(), 42, None)
                .unwrap();
            manager
                .record_uvc_image_prop(&id, "white_balance".into(), 4500, Some(true))
                .unwrap()
                .save();
        }

        let manager = CameraManager::load(data_dir).unwrap();
        let stored = manager
            .get_camera(&id)
            .unwrap()
            .uvc_image
            .as_ref()
            .expect("uvc_image reloaded");
        assert_eq!(stored.len(), 2);
        assert_eq!(stored["brightness"].value, 42);
        assert_eq!(stored["brightness"].auto, None);
        assert_eq!(stored["white_balance"].value, 4500);
        assert_eq!(stored["white_balance"].auto, Some(true));
    }

    #[test]
    fn older_uvc_snapshot_does_not_overwrite_newer() {
        let (mut manager, dir) = create_manager();
        let a = create_test_source("A");
        let b = create_test_source("B");
        let (a_id, b_id) = (a.id, b.id);
        manager.add_camera(a).unwrap();
        manager.add_camera(b).unwrap();

        let older = manager
            .record_uvc_image_prop(&a_id, "brightness".into(), 10, None)
            .unwrap();
        let newer = manager
            .record_uvc_image_prop(&a_id, "brightness".into(), 20, None)
            .unwrap();
        assert_eq!(newer.save(), PersistReport::Saved);
        older.save();
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            loaded
                .get_camera(&a_id)
                .unwrap()
                .uvc_image
                .as_ref()
                .unwrap()["brightness"]
                .value,
            20
        );

        let older = manager
            .record_uvc_image_prop(&a_id, "brightness".into(), 30, None)
            .unwrap();
        let newer = manager
            .record_uvc_image_prop(&b_id, "brightness".into(), 40, None)
            .unwrap();
        newer.save();
        older.save();
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert!(loaded.get_camera(&b_id).unwrap().uvc_image.is_some());

        let pending = manager
            .record_uvc_image_prop(&a_id, "brightness".into(), 50, None)
            .unwrap();
        manager.remove_camera(&a_id).unwrap();
        pending.save();
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert!(loaded.get_camera(&a_id).is_none());
    }

    #[test]
    fn failed_newer_save_lets_older_pending_land() {
        let (mut manager, dir) = create_manager();
        let source = create_test_source("Recover");
        let id = source.id;
        manager.add_camera(source).unwrap();

        let older = manager
            .record_uvc_image_prop(&id, "brightness".into(), 10, None)
            .unwrap();
        manager.set_save_writer(|_, _| Err("read-only".into()));
        let newer = manager
            .record_uvc_image_prop(&id, "brightness".into(), 20, None)
            .unwrap();
        assert_failed_read_only(&newer.save());
        assert!(manager.persistence.state.lock().unwrap().dirty);
        assert_eq!(older.save(), PersistReport::Recovered);
        assert!(!manager.persistence.state.lock().unwrap().dirty);
        let loaded = CameraManager::load(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            loaded.get_camera(&id).unwrap().uvc_image.as_ref().unwrap()["brightness"].value,
            10
        );
    }

    fn uvc_map(
        value: i32,
    ) -> Option<std::collections::BTreeMap<String, crate::models::camera::UvcImageSetting>> {
        let mut m = std::collections::BTreeMap::new();
        m.insert(
            "brightness".to_string(),
            crate::models::camera::UvcImageSetting { value, auto: None },
        );
        Some(m)
    }

    #[test]
    fn update_camera_keeps_stored_uvc_image_when_incoming_has_none() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("UVC Wipe");
        let id = source.id;
        manager.add_camera(source.clone()).unwrap();
        manager
            .record_uvc_image_prop(&id, "brightness".into(), 10, None)
            .unwrap();

        let mut incoming = source;
        incoming.source_name = "Renamed".into();
        assert!(incoming.uvc_image.is_none());
        manager.update_camera(incoming).unwrap();

        let stored = manager.get_camera(&id).unwrap();
        assert_eq!(stored.source_name, "Renamed");
        assert_eq!(stored.uvc_image, uvc_map(10));
    }

    #[test]
    fn update_camera_keeps_stored_uvc_image_over_stale_incoming_value() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("UVC Stale");
        let id = source.id;
        manager.add_camera(source.clone()).unwrap();
        manager
            .record_uvc_image_prop(&id, "brightness".into(), 10, None)
            .unwrap();

        let mut incoming = source;
        incoming.uvc_image = uvc_map(1);
        manager.update_camera(incoming).unwrap();

        assert_eq!(manager.get_camera(&id).unwrap().uvc_image, uvc_map(10));
    }

    #[test]
    fn update_camera_without_stored_uvc_image_stays_none() {
        let (mut manager, _dir) = create_manager();
        let source = create_test_source("UVC None");
        let id = source.id;
        manager.add_camera(source.clone()).unwrap();

        let mut incoming = source;
        incoming.uvc_image = uvc_map(5);
        manager.update_camera(incoming).unwrap();

        assert!(manager.get_camera(&id).unwrap().uvc_image.is_none());
    }

    #[test]
    fn add_camera_clears_runtime_active_and_status() {
        let (mut manager, _dir) = create_manager();
        let a = create_test_source("A");
        let a_id = a.id;
        manager.add_camera(a).unwrap();
        manager.set_active_camera(a_id).unwrap();

        let mut b = create_test_source("B");
        b.is_active = true;
        b.status = CameraConnectionStatus::Streaming;
        let b_id = b.id;
        manager.add_camera(b).unwrap();

        let stored = manager.get_camera(&b_id).unwrap();
        assert!(!stored.is_active);
        assert!(matches!(
            stored.status,
            CameraConnectionStatus::Disconnected
        ));
        assert_eq!(manager.get_active_camera_id(), Some(a_id));
        assert!(manager.get_camera(&a_id).unwrap().is_active);
    }

    #[test]
    fn update_camera_preserves_runtime_active_and_status() {
        let (mut manager, _dir) = create_manager();
        let a = create_test_source("A");
        let a_id = a.id;
        let c = create_test_source("C");
        let c_id = c.id;
        manager.add_camera(a).unwrap();
        manager.add_camera(c).unwrap();
        manager.set_active_camera(a_id).unwrap();
        manager.update_camera_status(&a_id, CameraConnectionStatus::Streaming);

        let mut renamed = manager.get_camera(&a_id).unwrap().clone();
        renamed.source_name = "A renamed".into();
        renamed.is_active = false;
        renamed.status = CameraConnectionStatus::Disconnected;
        manager.update_camera(renamed).unwrap();
        let stored = manager.get_camera(&a_id).unwrap();
        assert_eq!(stored.source_name, "A renamed");
        assert!(stored.is_active);
        assert!(matches!(stored.status, CameraConnectionStatus::Streaming));

        let mut incoming = manager.get_camera(&c_id).unwrap().clone();
        incoming.is_active = true;
        incoming.status = CameraConnectionStatus::Connected;
        manager.update_camera(incoming).unwrap();
        let stored = manager.get_camera(&c_id).unwrap();
        assert!(!stored.is_active);
        assert!(matches!(
            stored.status,
            CameraConnectionStatus::Disconnected
        ));
        assert_eq!(manager.get_active_camera_id(), Some(a_id));
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_success_triggers_reapply_once() {
        let (mgr, ids, gate, _dir) = shared_with(vec![(
            CameraProtocol::ViscaUdp,
            CameraConnectionStatus::Error,
        )]);
        let id = ids[0];
        let applies: Arc<Mutex<Vec<Uuid>>> = Arc::new(Mutex::new(Vec::new()));
        let gate_free_on_apply = Arc::new(AtomicBool::new(false));
        let mgr_free_on_apply = Arc::new(AtomicBool::new(false));
        let cb_gate = gate.clone();
        let cb_mgr = mgr.clone();
        let cb_applies = applies.clone();
        let cb_gate_free = gate_free_on_apply.clone();
        let cb_mgr_free = mgr_free_on_apply.clone();
        let on_change = move |changed_id: Uuid, status: CameraConnectionStatus| {
            let gate = cb_gate.clone();
            let mgr = cb_mgr.clone();
            let applies = cb_applies.clone();
            let gate_free = cb_gate_free.clone();
            let mgr_free = cb_mgr_free.clone();
            spawn_reapply_on_reconnect(&status, move || async move {
                gate_free.store(gate.try_begin(changed_id).is_some(), Ordering::SeqCst);
                mgr_free.store(mgr.try_write().is_ok(), Ordering::SeqCst);
                applies.lock().unwrap().push(changed_id);
            });
        };
        let probe =
            |_: ControlConnectionSettings| async { Ok::<String, AppError>("mock ok".to_string()) };
        let present = |_: String, _: u32| async { true };

        reconnect_pass(&mgr, &gate, &probe, &present, &on_change).await;
        tokio::task::yield_now().await;
        assert_eq!(*applies.lock().unwrap(), vec![id]);
        assert!(
            gate_free_on_apply.load(Ordering::SeqCst),
            "reconnect gate must be free when apply starts"
        );
        assert!(
            mgr_free_on_apply.load(Ordering::SeqCst),
            "camera manager must be free when apply starts"
        );

        mgr.write()
            .unwrap()
            .update_camera_status(&id, CameraConnectionStatus::Disconnected);
        reconnect_pass(&mgr, &gate, &probe, &present, &on_change).await;
        tokio::task::yield_now().await;
        assert_eq!(*applies.lock().unwrap(), vec![id, id]);
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_failure_does_not_reapply() {
        let (mgr, ids, gate, _dir) = shared_with(vec![(
            CameraProtocol::ViscaUdp,
            CameraConnectionStatus::Disconnected,
        )]);
        let applies = Arc::new(AtomicUsize::new(0));
        let apply_count = applies.clone();
        let on_change = move |_changed_id: Uuid, status: CameraConnectionStatus| {
            let applies = apply_count.clone();
            spawn_reapply_on_reconnect(&status, move || async move {
                applies.fetch_add(1, Ordering::SeqCst);
            });
        };
        let probe = |_: ControlConnectionSettings| async {
            Err::<String, AppError>(AppError::Internal("mock unreachable".to_string()))
        };
        let present = |_: String, _: u32| async { true };

        for _ in 0..3 {
            reconnect_pass(&mgr, &gate, &probe, &present, &on_change).await;
            tokio::task::yield_now().await;
        }
        assert_eq!(applies.load(Ordering::SeqCst), 0);
        assert_eq!(status_of(&mgr, &ids[0]), "Error");
    }

    #[tokio::test(start_paused = true)]
    async fn still_connected_pass_does_not_reapply() {
        let (mgr, ids, gate, _dir) = shared_with(vec![
            (CameraProtocol::ViscaUdp, CameraConnectionStatus::Connected),
            (CameraProtocol::ViscaUdp, CameraConnectionStatus::Streaming),
        ]);
        let applies: Arc<Mutex<Vec<Uuid>>> = Arc::new(Mutex::new(Vec::new()));
        let apply_ids = applies.clone();
        let on_change = move |changed_id: Uuid, status: CameraConnectionStatus| {
            let applies = apply_ids.clone();
            spawn_reapply_on_reconnect(&status, move || async move {
                applies.lock().unwrap().push(changed_id);
            });
        };
        let probe =
            |_: ControlConnectionSettings| async { Ok::<String, AppError>("mock ok".to_string()) };
        let present = |_: String, _: u32| async { true };

        for _ in 0..3 {
            reconnect_pass(&mgr, &gate, &probe, &present, &on_change).await;
            tokio::task::yield_now().await;
        }
        assert!(applies.lock().unwrap().is_empty());

        mgr.write()
            .unwrap()
            .update_camera_status(&ids[0], CameraConnectionStatus::Error);
        reconnect_pass(&mgr, &gate, &probe, &present, &on_change).await;
        tokio::task::yield_now().await;
        assert_eq!(*applies.lock().unwrap(), vec![ids[0]]);

        for _ in 0..3 {
            reconnect_pass(&mgr, &gate, &probe, &present, &on_change).await;
            tokio::task::yield_now().await;
        }
        assert_eq!(applies.lock().unwrap().len(), 1);
        assert_eq!(status_of(&mgr, &ids[0]), "Connected");
        assert_eq!(status_of(&mgr, &ids[1]), "Streaming");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn old_restore_stops_when_camera_reconnects() {
        use std::sync::mpsc;
        use std::time::Duration;

        for path in 0..3 {
            let (mut mgr, _dir) = create_manager();
            let mut cam = create_test_source("Reconnect");
            cam.video.protocol = "Uvc".into();
            let id = cam.id;
            cam.uvc.device_name = format!("connect-epoch-{id}");
            cam.control.protocol = CameraProtocol::None;
            mgr.add_camera(cam).unwrap();
            mgr.mark_control_connected(&id);
            for prop in ["brightness", "contrast"] {
                let snapshot = mgr
                    .record_uvc_image_prop(&id, prop.into(), 10, None)
                    .unwrap();
                snapshot.save();
            }
            let state = Arc::new(crate::state::AppState {
                camera_manager: Arc::new(RwLock::new(mgr)),
                ..Default::default()
            });
            let calls = Arc::new(Mutex::new(Vec::<String>::new()));
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel::<()>();
            let recorded = Arc::clone(&calls);
            let restore_state = Arc::clone(&state);
            let restore = tokio::spawn(async move {
                crate::commands::uvc_image_commands::apply_saved_uvc_image_with(
                    &restore_state,
                    id,
                    move |_, _, prop, _, _| {
                        recorded.lock().unwrap().push(prop.to_string());
                        if prop == "brightness" {
                            let _ = entered_tx.send(());
                            let _ = release_rx.recv_timeout(Duration::from_secs(5));
                        }
                        Ok(())
                    },
                )
                .await;
            });
            let entered = tokio::task::spawn_blocking(move || {
                entered_rx.recv_timeout(Duration::from_secs(5))
            })
            .await
            .unwrap();

            state
                .camera_manager
                .write()
                .unwrap()
                .update_camera_status(&id, CameraConnectionStatus::Disconnected);
            match path {
                0 => {
                    state
                        .camera_manager
                        .write()
                        .unwrap()
                        .mark_control_connected(&id);
                }
                1 => {
                    let gate = crate::state::ReconnectGate::default();
                    gate.set_auto_reconnect(id, true);
                    let probe = |_: ControlConnectionSettings| async {
                        Ok::<String, AppError>(String::new())
                    };
                    let present = |_: String, _: u32| async { true };
                    reconnect_pass(&state.camera_manager, &gate, &probe, &present, &|_, _| {})
                        .await;
                }
                _ => {
                    state
                        .camera_manager
                        .write()
                        .unwrap()
                        .update_camera_status(&id, CameraConnectionStatus::Connected);
                }
            }
            let status = status_of(&state.camera_manager, &id);
            let _ = release_tx.send(());
            restore.await.unwrap();

            assert!(entered.is_ok(), "restore did not start, path {path}");
            assert_eq!(status, "Connected");
            assert_eq!(*calls.lock().unwrap(), ["brightness"], "path {path}");
        }
    }

    #[test]
    fn control_connected_keeps_restore_epoch_when_streaming() {
        use crate::transports::uvc_image::{begin_restore, restore_epoch};
        let (mut mgr, _dir) = create_manager();
        let cam = create_test_source("Streaming");
        let id = cam.id;
        mgr.add_camera(cam).unwrap();
        mgr.update_camera_status(&id, CameraConnectionStatus::Streaming);
        let epoch = begin_restore(id);

        let status = mgr.mark_control_connected(&id);

        assert!(matches!(status, Some(CameraConnectionStatus::Streaming)));
        assert_eq!(restore_epoch(id), epoch);
    }
}
