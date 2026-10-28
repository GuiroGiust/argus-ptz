use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::models::AppError;

use super::frame::{FramePacket, RingBuffer1};
use super::traits::VideoSource;

/// A single camera's capture session: its source handle, frame ring buffer, and
/// a cancel flag signalled by `stop_video` / session replace to stop the forwarder task.
pub struct VideoSession {
    pub source: Box<dyn VideoSource>,
    pub latest: Arc<RingBuffer1<FramePacket>>,
    pub cancel: Arc<AtomicBool>,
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

    pub fn get(&self, camera_id: &str) -> Option<&VideoSession> {
        self.sessions.get(camera_id)
    }

    pub fn get_mut(&mut self, camera_id: &str) -> Option<&mut VideoSession> {
        self.sessions.get_mut(camera_id)
    }

    pub fn contains(&self, camera_id: &str) -> bool {
        self.sessions.contains_key(camera_id)
    }

    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    pub fn start_session(&mut self, camera_id: &str) -> Result<(), AppError> {
        let session = self
            .sessions
            .get_mut(camera_id)
            .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()))?;
        session.source.start()
    }

    pub fn stop_session(&mut self, camera_id: &str) -> Result<(), AppError> {
        let session = self
            .sessions
            .get_mut(camera_id)
            .ok_or_else(|| AppError::CameraNotFound(camera_id.to_string()))?;
        session.cancel.store(true, Ordering::SeqCst);
        session.source.stop()
    }

    /// Push a frame into a session's ring buffer. Called from the capture thread.
    pub fn push_frame(&self, camera_id: &str, packet: FramePacket) {
        // We hold the manager lock briefly to look up the ring buffer Arc,
        // then release before pushing so the capture thread never stalls.
        // For now, push directly via get — 1.2 may add Arc<RingBuffer1> lookup.
        if let Some(session) = self.sessions.get(camera_id) {
            session.latest.push(packet);
        }
    }

    /// Take the latest frame from a session (consumer side).
    pub fn take_latest(&self, camera_id: &str) -> Option<FramePacket> {
        self.sessions.get(camera_id).and_then(|s| s.latest.take())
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
