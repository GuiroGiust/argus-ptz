use std::collections::HashMap;
use std::path::PathBuf;

use tokio::time::{interval, Duration};
use tracing::info;
use uuid::Uuid;

use crate::models::{AppError, CameraConnectionStatus, CameraSource};

pub struct CameraManager {
    cameras: HashMap<Uuid, CameraSource>,
    active_camera_id: Option<Uuid>,
    data_dir: PathBuf,
    persist_path: PathBuf,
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
        }
    }

    pub fn load(data_dir: PathBuf) -> Result<Self, AppError> {
        let persist_path = data_dir.join("CameraSources.json");
        let mut manager = Self::new(data_dir);

        if persist_path.exists() {
            let content = std::fs::read_to_string(&persist_path)
                .map_err(|e| AppError::Internal(format!("Failed to read camera data: {e}")))?;
            let sources: Vec<CameraSource> = serde_json::from_str(&content)
                .map_err(|e| AppError::Internal(format!("Failed to parse camera data: {e}")))?;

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
        }

        Ok(manager)
    }

    pub fn save(&self) -> Result<(), AppError> {
        std::fs::create_dir_all(&self.data_dir)
            .map_err(|e| AppError::Internal(format!("Failed to create data directory: {e}")))?;

        let sources: Vec<&CameraSource> = self.cameras.values().collect();
        let content = serde_json::to_string_pretty(&sources)
            .map_err(|e| AppError::Internal(format!("Failed to serialize camera data: {e}")))?;

        // Atomic-ish write: temp file then rename (avoids truncated JSON on crash).
        let tmp_path = self.persist_path.with_extension("json.tmp");
        std::fs::write(&tmp_path, &content)
            .map_err(|e| AppError::Internal(format!("Failed to write camera data temp: {e}")))?;
        std::fs::rename(&tmp_path, &self.persist_path).or_else(|_| {
            // Windows/OneDrive: rename can fail if dest exists — fall back to direct write.
            std::fs::write(&self.persist_path, &content)
                .map_err(|e| AppError::Internal(format!("Failed to write camera data: {e}")))
        })?;

        info!(path = %self.persist_path.display(), count = %sources.len(), "Camera sources saved");

        Ok(())
    }

    /// Replace in-memory state with another manager (used after loading from app data dir).
    pub fn replace_from(&mut self, other: CameraManager) {
        self.cameras = other.cameras;
        self.active_camera_id = other.active_camera_id;
        self.data_dir = other.data_dir;
        self.persist_path = other.persist_path;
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

    pub fn add_camera(&mut self, mut source: CameraSource) -> Result<(), AppError> {
        if source.id.is_nil() {
            source.id = Uuid::new_v4();
        }
        if self.cameras.contains_key(&source.id) {
            return Err(AppError::Internal(format!(
                "Camera with id {} already exists",
                source.id
            )));
        }
        self.cameras.insert(source.id, source.clone());
        self.save()?;
        info!(id = %source.id, "Camera added");
        Ok(())
    }

    pub fn update_camera(&mut self, source: CameraSource) -> Result<(), AppError> {
        let id = source.id;
        if !self.cameras.contains_key(&id) {
            return Err(AppError::CameraNotFound(id.to_string()));
        }
        self.cameras.insert(id, source);
        self.save()?;
        info!(id = %id, "Camera updated");
        Ok(())
    }

    pub fn remove_camera(&mut self, id: &Uuid) -> Result<CameraSource, AppError> {
        let source = self
            .cameras
            .remove(id)
            .ok_or(AppError::CameraNotFound(id.to_string()))?;

        if self.active_camera_id == Some(*id) {
            self.active_camera_id = None;
        }

        self.save()?;
        info!(id = %id, "Camera removed");
        Ok(source)
    }

    pub fn get_active_camera(&self) -> Option<&CameraSource> {
        self.active_camera_id
            .as_ref()
            .and_then(|id| self.cameras.get(id))
    }

    pub fn get_active_camera_id(&self) -> Option<Uuid> {
        self.active_camera_id
    }

    pub fn set_active_camera(&mut self, id: Uuid) -> Result<(), AppError> {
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

        self.save()?;
        info!(id = %id, "Active camera set");
        Ok(())
    }

    pub fn update_camera_status(&mut self, id: &Uuid, status: CameraConnectionStatus) {
        if let Some(cam) = self.cameras.get_mut(id) {
            cam.status = status;
        }
    }

    pub fn camera_count(&self) -> usize {
        self.cameras.len()
    }

    pub fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }

    pub fn start_reconnect_loop(
        manager: std::sync::Arc<std::sync::RwLock<Self>>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut timer = interval(Duration::from_secs(5));
            loop {
                timer.tick().await;
                let disconnected_ids = {
                    let mgr = manager.read().expect("lock poisoned");
                    mgr.cameras
                        .iter()
                        .filter(|(_, cam)| {
                            matches!(
                                cam.status,
                                CameraConnectionStatus::Disconnected | CameraConnectionStatus::Error
                            )
                        })
                        .map(|(id, _)| *id)
                        .collect::<Vec<_>>()
                };

                for id in disconnected_ids {
                    let mut mgr = manager.write().expect("lock poisoned");
                    mgr.update_camera_status(&id, CameraConnectionStatus::Connecting);
                    info!(id = %id, "Attempting reconnect");

                    // TODO: Actual reconnection logic will be implemented when transports are available (Task 3.x)
                    mgr.update_camera_status(&id, CameraConnectionStatus::Disconnected);
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CameraConnectionStatus, CameraSource, ControlConnectionSettings, UvcSettings, VideoConnectionSettings};
    use uuid::Uuid;

    fn create_test_source(name: &str) -> CameraSource {
        CameraSource {
            id: Uuid::new_v4(),
            source_name: name.to_string(),
            video: VideoConnectionSettings::default(),
            control: ControlConnectionSettings::default(),
            uvc: UvcSettings::default(),
            presets: Vec::new(),
            preset_offset: (0.0, 0.0, 0.0),
            status: CameraConnectionStatus::Disconnected,
            is_active: false,
        }
    }

    fn create_manager() -> (CameraManager, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let manager = CameraManager::load(dir.path().to_path_buf()).expect("Failed to load manager");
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
        let mut dup = CameraSource { id, ..create_test_source("Camera 1 dup") };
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
            let cam = manager.get_camera(&manager.get_active_camera_id().unwrap()).unwrap();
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
    fn test_save_and_load_empty() {
        let dir = tempfile::tempdir().expect("Failed to create temp dir");
        let data_dir = dir.path().to_path_buf();

        {
            let manager = CameraManager::load(data_dir.clone()).unwrap();
            manager.save().unwrap();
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
}
