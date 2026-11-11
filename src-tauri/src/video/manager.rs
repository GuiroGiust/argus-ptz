use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::models::AppError;

use super::frame::{FramePacket, RingBuffer1};
use super::traits::VideoSource;

/// Opaque ownership token for ONE frame forwarder of a session. Minted on every successful
/// start_video (fresh open or reattach); a reattach replaces it, so an older holder can no
/// longer stop the session. IPC: a JSON string; callers must treat it as opaque.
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

/// A single camera's capture session: its source handle, frame ring buffer, the cancel
/// flag of its CURRENT forwarder, and that forwarder's lease (the only stop_video key).
pub struct VideoSession {
    pub source: Box<dyn VideoSource>,
    pub latest: Arc<RingBuffer1<FramePacket>>,
    pub cancel: Arc<AtomicBool>,
    pub lease: VideoLease,
}

impl VideoSession {
    pub fn new(
        source: Box<dyn VideoSource>,
        latest: Arc<RingBuffer1<FramePacket>>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            source,
            latest,
            cancel,
            lease: VideoLease::mint(),
        }
    }

    /// Hand the session to a new forwarder: cancel the old forwarder, install a fresh
    /// cancel flag and a fresh lease (old lease becomes stale). Returns both.
    pub fn reattach(&mut self) -> (Arc<AtomicBool>, VideoLease) {
        self.cancel.store(true, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.lease = VideoLease::mint();
        (cancel, self.lease.clone())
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
        session.cancel.store(true, Ordering::SeqCst);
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

    /// US-004-4.3: cancel flag on session stops consumers that watch it.
    #[test]
    fn session_cancel_signals_forwarder() {
        let cancel = Arc::new(AtomicBool::new(false));
        let session = VideoSession::new(
            Box::new(MockSource),
            Arc::new(RingBuffer1::new()),
            cancel.clone(),
        );
        assert!(!session.cancel.load(Ordering::SeqCst));
        session.cancel.store(true, Ordering::SeqCst);
        assert!(cancel.load(Ordering::SeqCst));
        drop(session);
    }

    #[test]
    fn manager_start_stop_session() {
        let mut mgr = VideoManager::new();
        mgr.insert("cam-1".into(), make_session());
        assert!(mgr.start_session("cam-1").is_ok());
        assert!(mgr.stop_session("cam-1").is_ok());
    }

    #[test]
    fn manager_start_nonexistent_fails() {
        let mut mgr = VideoManager::new();
        let result = mgr.start_session("no-such-camera");
        assert!(result.is_err());
    }
}
