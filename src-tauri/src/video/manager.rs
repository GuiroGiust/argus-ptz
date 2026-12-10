use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

#[cfg(test)]
use crate::models::AppError;

use super::frame::{FramePacket, RingBuffer1};
use super::traits::VideoSource;

/// Opaque ownership token for ONE subscriber of a session. Minted on every successful
/// `start_video` (fresh open or an additional viewer). IPC: a JSON string; callers must
/// treat it as opaque. Stopping one lease removes only that subscriber.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VideoLease(String);

impl VideoLease {
    /// Process-unique (monotonic counter); never reused while the app runs.
    pub fn mint() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(format!("vl-{}", NEXT.fetch_add(1, Ordering::Relaxed)))
    }
}

/// One viewer of a session (main feed, pop-out, …). The session pump sends each frame
/// to every live subscriber. `cancel` drops this viewer without touching the others.
#[derive(Clone)]
pub struct FrameSubscriber {
    pub lease: VideoLease,
    pub cancel: Arc<AtomicBool>,
    pub channel: Channel<Vec<u8>>,
    /// Label of the window whose webview owns the channel ("main", "popout").
    pub owner: String,
}

/// A single camera's capture session: its source, the size-1 ring, and N subscribers
/// fed by one pump. `pump_cancel` stops that pump. `closing_lease` is the last
/// subscriber whose `stop_video` armed the soft-stop grace.
pub struct VideoSession {
    pub source: Box<dyn VideoSource>,
    pub latest: Arc<RingBuffer1<FramePacket>>,
    pub subscribers: Arc<Mutex<Vec<FrameSubscriber>>>,
    pub pump_cancel: Arc<AtomicBool>,
    pump_started: bool,
    closing_lease: Option<VideoLease>,
}

impl VideoSession {
    pub fn new(
        source: Box<dyn VideoSource>,
        latest: Arc<RingBuffer1<FramePacket>>,
        pump_cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            source,
            latest,
            subscribers: Arc::new(Mutex::new(Vec::new())),
            pump_cancel,
            pump_started: false,
            closing_lease: None,
        }
    }

    fn subs(&self) -> std::sync::MutexGuard<'_, Vec<FrameSubscriber>> {
        self.subscribers.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Add a viewer. Does not cancel anyone already subscribed. The bool is true only
    /// when no pump is running yet, so the caller spawns exactly one pump per session.
    /// A new subscriber also clears a pending soft-stop lease (the grace must not
    /// tear the session down once someone is watching again).
    pub fn subscribe(&mut self, channel: Channel<Vec<u8>>, owner: &str) -> (VideoLease, bool) {
        self.closing_lease = None;
        let lease = VideoLease::mint();
        let cancel = Arc::new(AtomicBool::new(false));
        self.subs().push(FrameSubscriber {
            lease: lease.clone(),
            cancel,
            channel,
            owner: owner.to_string(),
        });
        let start_pump = !self.pump_started;
        if start_pump {
            self.pump_started = true;
        }
        (lease, start_pump)
    }

    /// Remove one viewer. `None` when this lease is not subscribed. Otherwise the
    /// number of subscribers still attached (0 means the caller may arm a soft-stop).
    pub fn unsubscribe(&mut self, lease: &VideoLease) -> Option<usize> {
        let mut subs = self.subs();
        let idx = subs.iter().position(|s| &s.lease == lease)?;
        let removed = subs.remove(idx);
        removed.cancel.store(true, Ordering::SeqCst);
        Some(subs.len())
    }

    /// Remove every viewer owned by window OWNER (its webview is gone, so its
    /// React cleanup never calls stop_video). Returns one released lease, if any.
    pub fn unsubscribe_owner(&mut self, owner: &str) -> Option<VideoLease> {
        let mut subs = self.subs();
        let mut released = None;
        subs.retain(|s| {
            if s.owner != owner {
                return true;
            }
            s.cancel.store(true, Ordering::SeqCst);
            released = Some(s.lease.clone());
            false
        });
        released
    }

    pub fn subscriber_count(&self) -> usize {
        self.subs().len()
    }

    #[cfg(test)]
    pub fn subscriber_leases(&self) -> Vec<VideoLease> {
        self.subs().iter().map(|s| s.lease.clone()).collect()
    }

    #[cfg(test)]
    pub fn subscriber_cancel(&self, lease: &VideoLease) -> Option<Arc<AtomicBool>> {
        self.subs()
            .iter()
            .find(|s| &s.lease == lease)
            .map(|s| s.cancel.clone())
    }

    /// Remember which lease armed the soft-stop, so a stale lease cannot finish it.
    pub fn arm_closing(&mut self, lease: VideoLease) {
        self.closing_lease = Some(lease);
    }

    pub fn closing_lease_is(&self, lease: &VideoLease) -> bool {
        self.closing_lease.as_ref() == Some(lease)
    }

    /// Capture failure, disconnect, and soft-stop completion: stop the pump and every
    /// subscriber. Does not stop the source; callers that are not on the capture thread
    /// do that themselves.
    pub fn cancel_all(&self) {
        self.pump_cancel.store(true, Ordering::SeqCst);
        for sub in self.subs().iter() {
            sub.cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// Owns all active video sessions. Each session is identified by camera UUID string.
pub struct VideoManager {
    sessions: HashMap<String, VideoSession>,
}

impl VideoManager {
    pub fn new() -> Self {
        Self {
            sessions: HashMap::new(),
        }
    }

    pub fn insert(&mut self, camera_id: String, session: VideoSession) {
        self.sessions.insert(camera_id, session);
    }

    pub fn remove(&mut self, camera_id: &str) -> Option<VideoSession> {
        self.sessions.remove(camera_id)
    }

    pub fn get_mut(&mut self, camera_id: &str) -> Option<&mut VideoSession> {
        self.sessions.get_mut(camera_id)
    }

    pub fn sessions_mut(&mut self) -> impl Iterator<Item = (&String, &mut VideoSession)> {
        self.sessions.iter_mut()
    }

    pub fn contains(&self, camera_id: &str) -> bool {
        self.sessions.contains_key(camera_id)
    }

    #[cfg(test)]
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    #[cfg(test)]
    pub fn start_session(&mut self, camera_id: &str) -> Result<(), AppError> {
        let session = self
            .sessions
            .get_mut(camera_id)
            .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()))?;
        session.source.start()
    }

    #[cfg(test)]
    pub fn stop_session(&mut self, camera_id: &str) -> Result<(), AppError> {
        let session = self
            .sessions
            .get_mut(camera_id)
            .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()))?;
        session.cancel_all();
        session.source.stop()
    }
}

impl Default for VideoManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::VideoSourceConfig;

    struct MockSource;

    impl VideoSource for MockSource {
        fn start(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn stop(&mut self) -> Result<(), AppError> {
            Ok(())
        }
        fn configure(&mut self, _config: VideoSourceConfig) -> Result<(), AppError> {
            Ok(())
        }
    }

    fn make_session() -> VideoSession {
        VideoSession::new(
            Box::new(MockSource),
            Arc::new(RingBuffer1::new()),
            Arc::new(AtomicBool::new(false)),
        )
    }

    #[test]
    fn manager_insert_and_contains() {
        let mut mgr = VideoManager::new();
        let session = make_session();
        mgr.insert("cam-1".into(), session);
        assert!(mgr.contains("cam-1"));
        assert_eq!(mgr.session_count(), 1);
    }

    #[test]
    fn manager_remove() {
        let mut mgr = VideoManager::new();
        mgr.insert("cam-1".into(), make_session());
        let removed = mgr.remove("cam-1");
        assert!(removed.is_some());
        assert!(!mgr.contains("cam-1"));
    }

    /// US-004-4.3: the pump cancel flag stops the session forwarder that watches it.
    #[test]
    fn session_cancel_signals_forwarder() {
        let cancel = Arc::new(AtomicBool::new(false));
        let session = VideoSession::new(
            Box::new(MockSource),
            Arc::new(RingBuffer1::new()),
            cancel.clone(),
        );
        assert!(!session.pump_cancel.load(Ordering::SeqCst));
        session.pump_cancel.store(true, Ordering::SeqCst);
        assert!(cancel.load(Ordering::SeqCst));
        drop(session);
    }

    #[test]
    fn manager_start_stop_session() {
        let mut mgr = VideoManager::new();
        mgr.insert("cam-1".into(), make_session());
        assert!(mgr.start_session("cam-1").is_ok());
        assert!(mgr.stop_session("cam-1").is_ok());
        assert!(mgr
            .get_mut("cam-1")
            .unwrap()
            .pump_cancel
            .load(Ordering::SeqCst));
    }

    #[test]
    fn manager_start_nonexistent_fails() {
        let mut mgr = VideoManager::new();
        let result = mgr.start_session("no-such-camera");
        assert!(result.is_err());
    }
}
