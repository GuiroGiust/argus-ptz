//! Minimal OBS WebSocket 5 client for scene switching on camera select.
//!
//! Uses raw JSON over WebSocket (no heavy `obws` dependency). Optional password
//! authentication via SHA256 challenge/response per OBS WebSocket 5.
//! Settings persist to `{app_data}/ObsSettings.json` when a path is configured.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::models::AppError;

/// Filename under the app data directory.
pub const OBS_SETTINGS_FILE: &str = "ObsSettings.json";

/// One OBS WebSocket round trip. A half-open host must not hang a camera select.
const OBS_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);

/// Stable [`AppError::Internal`] payload when [`OBS_REQUEST_TIMEOUT`] elapses.
const OBS_REQUEST_TIMED_OUT: &str = "OBS request timed out";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ObsSettings {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub password: String,
    /// Map camera source_name (or id string) → OBS scene name.
    pub scene_by_camera: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub controller_select_switches_obs_scene: bool,
}

impl ObsSettings {
    pub fn default_local() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".to_string(),
            port: 4455,
            password: String::new(),
            scene_by_camera: std::collections::HashMap::new(),
            controller_select_switches_obs_scene: false,
        }
    }
}

pub struct ObsService {
    settings: Mutex<ObsSettings>,
    /// App data path for `ObsSettings.json` (set during Tauri setup).
    persist_path: std::sync::Mutex<Option<PathBuf>>,
    /// Monotonic camera-select generation. A switch sends only while it is still latest.
    select_seq: AtomicU64,
    /// One scene switch at a time, so an older select cannot land after a newer one.
    switch_lock: Mutex<()>,
    /// Milliseconds for [`OBS_REQUEST_TIMEOUT`]. Tests shorten this.
    request_timeout_ms: AtomicU64,
}

impl Default for ObsService {
    fn default() -> Self {
        Self {
            settings: Mutex::new(ObsSettings::default_local()),
            persist_path: std::sync::Mutex::new(None),
            select_seq: AtomicU64::new(0),
            switch_lock: Mutex::new(()),
            request_timeout_ms: AtomicU64::new(OBS_REQUEST_TIMEOUT.as_millis() as u64),
        }
    }
}

/// Move a corrupt settings file aside so the next save cannot overwrite it.
/// A failed rename leaves the file as-is; defaults are loaded either way.
fn quarantine_corrupt_obs_settings(path: &Path) {
    match crate::models::persist::quarantine_corrupt_file(path, OBS_SETTINGS_FILE) {
        Ok(backup) => tracing::warn!(
            path = %backup.display(),
            "Quarantined corrupt ObsSettings.json; loading defaults"
        ),
        Err(e) => tracing::warn!(
            path = %path.display(),
            error = %e,
            "Failed to quarantine corrupt ObsSettings.json; keeping file, loading defaults"
        ),
    }
}

fn load_obs_settings_file(path: &Path) -> Option<ObsSettings> {
    let data = match std::fs::read_to_string(path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "Failed to read OBS settings");
            quarantine_corrupt_obs_settings(path);
            return None;
        }
    };
    match serde_json::from_str::<ObsSettings>(&data) {
        Ok(s) => {
            tracing::info!(path = %path.display(), "Loaded OBS settings from disk");
            Some(s)
        }
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "Failed to parse OBS settings");
            quarantine_corrupt_obs_settings(path);
            None
        }
    }
}

fn save_obs_settings_file(path: &Path, settings: &ObsSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    crate::models::persist::write_atomic(path, &json).map_err(|e| e.to_string())
}

impl ObsService {
    /// Point persistence at `{app_data}/ObsSettings.json` and load if present.
    pub async fn init_persist(&self, data_dir: PathBuf) {
        let path = data_dir.join(OBS_SETTINGS_FILE);
        if let Some(loaded) = load_obs_settings_file(&path) {
            *self.settings.lock().await = loaded;
        }
        if let Ok(mut p) = self.persist_path.lock() {
            *p = Some(path);
        }
    }

    pub async fn get_settings(&self) -> ObsSettings {
        self.settings.lock().await.clone()
    }

    /// Update in-memory settings, then persist. Memory keeps the new settings
    /// even when the disk write fails; the error is returned so callers can show it.
    pub async fn set_settings(&self, settings: ObsSettings) -> Result<(), String> {
        *self.settings.lock().await = settings.clone();
        let path = self.persist_path.lock().ok().and_then(|g| g.clone());
        if let Some(path) = path {
            if let Err(e) = save_obs_settings_file(&path, &settings) {
                tracing::warn!(path = %path.display(), error = %e, "Failed to save OBS settings");
                return Err(e);
            }
            tracing::debug!(path = %path.display(), "OBS settings saved");
        }
        Ok(())
    }

    /// Allocate the selection generation synchronously, before spawning a switch task.
    pub(crate) fn begin_camera_selection(&self) -> u64 {
        self.select_seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    async fn mapped_obs_scene(
        &self,
        camera_id: &str,
        camera_name: &str,
    ) -> Option<(ObsSettings, String)> {
        let settings = self.settings.lock().await.clone();
        if !settings.enabled {
            return None;
        }

        let scene = settings
            .scene_by_camera
            .get(camera_id)
            .or_else(|| settings.scene_by_camera.get(camera_name))
            .cloned();

        let Some(scene_name) = scene else {
            tracing::debug!(camera_id, camera_name, "OBS: no scene mapping for camera");
            return None;
        };

        Some((settings, scene_name))
    }

    /// Switch OBS scene for a camera if mapping exists and OBS is enabled.
    pub async fn on_camera_selected(
        &self,
        camera_id: &str,
        camera_name: &str,
    ) -> Result<(), AppError> {
        let Some((settings, scene_name)) = self.mapped_obs_scene(camera_id, camera_name).await
        else {
            return Ok(());
        };

        // Bump before waiting so a select that arrives during connect or while
        // queued supersedes this one. The send is skipped when that happens.
        let generation = self.begin_camera_selection();
        self.apply_camera_selection(camera_id, camera_name, &settings, &scene_name, generation)
            .await
    }

    /// Apply a scene switch for a generation allocated before the task was spawned.
    pub(crate) async fn on_camera_selected_with_generation(
        &self,
        camera_id: &str,
        camera_name: &str,
        generation: u64,
    ) -> Result<(), AppError> {
        let Some((settings, scene_name)) = self.mapped_obs_scene(camera_id, camera_name).await
        else {
            return Ok(());
        };

        self.apply_camera_selection(camera_id, camera_name, &settings, &scene_name, generation)
            .await
    }

    async fn apply_camera_selection(
        &self,
        camera_id: &str,
        camera_name: &str,
        settings: &ObsSettings,
        scene_name: &str,
        generation: u64,
    ) -> Result<(), AppError> {
        let timeout = self.request_timeout();
        let _guard = self.switch_lock.lock().await;
        if self.select_seq.load(Ordering::SeqCst) != generation {
            tracing::debug!(
                camera_id,
                camera_name,
                scene = %scene_name,
                "OBS: stale camera select skipped"
            );
            return Ok(());
        }

        let select_seq = &self.select_seq;
        set_current_program_scene(settings, scene_name, timeout, || {
            select_seq.load(Ordering::SeqCst) == generation
        })
        .await
    }

    pub async fn test_connection(&self) -> Result<String, AppError> {
        let settings = self.settings.lock().await.clone();
        if settings.host.trim().is_empty() {
            return Err(AppError::Internal("OBS host is empty".into()));
        }
        let resp = obs_request(
            &settings,
            "GetVersion",
            json!({}),
            self.request_timeout(),
            || true,
        )
        .await?
        .ok_or_else(|| AppError::Internal("OBS request produced no response".into()))?;
        let name = resp
            .pointer("/responseData/obsVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        Ok(format!("OK — OBS {name}"))
    }

    fn request_timeout(&self) -> Duration {
        Duration::from_millis(self.request_timeout_ms.load(Ordering::Relaxed))
    }

    #[cfg(test)]
    fn set_request_timeout(&self, timeout: Duration) {
        self.request_timeout_ms
            .store(timeout.as_millis() as u64, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) async fn lock_settings_for_test(&self) -> tokio::sync::MutexGuard<'_, ObsSettings> {
        self.settings.lock().await
    }

    #[cfg(test)]
    pub(crate) fn selection_seq_for_test(&self) -> u64 {
        self.select_seq.load(Ordering::SeqCst)
    }
}

async fn set_current_program_scene(
    settings: &ObsSettings,
    scene_name: &str,
    timeout: Duration,
    still_current: impl Fn() -> bool,
) -> Result<(), AppError> {
    let sent = obs_request(
        settings,
        "SetCurrentProgramScene",
        json!({ "sceneName": scene_name }),
        timeout,
        still_current,
    )
    .await?;
    if sent.is_none() {
        tracing::debug!(scene = %scene_name, "OBS: stale camera select skipped");
        return Ok(());
    }
    tracing::info!(scene = %scene_name, "OBS scene set");
    Ok(())
}

/// One-shot WebSocket request/response for OBS WebSocket 5.
///
/// `None` means the caller asked not to send (a newer camera select arrived).
async fn obs_request(
    settings: &ObsSettings,
    request_type: &str,
    request_data: Value,
    timeout: Duration,
    still_current: impl Fn() -> bool,
) -> Result<Option<Value>, AppError> {
    match tokio::time::timeout(
        timeout,
        obs_request_inner(settings, request_type, request_data, still_current),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => Err(AppError::Internal(OBS_REQUEST_TIMED_OUT.to_string())),
    }
}

async fn obs_request_inner(
    settings: &ObsSettings,
    request_type: &str,
    request_data: Value,
    still_current: impl Fn() -> bool,
) -> Result<Option<Value>, AppError> {
    let url = format!("ws://{}:{}", settings.host.trim(), settings.port);
    let (ws, _) = connect_async(&url)
        .await
        .map_err(|e| AppError::Internal(format!("OBS WebSocket connect failed: {e}")))?;

    let (mut write, mut read) = ws.split();

    let hello = next_json(&mut read).await?;
    if hello.get("op").and_then(|v| v.as_i64()) != Some(0) {
        return Err(AppError::Internal(format!("Unexpected OBS hello: {hello}")));
    }

    let identify = build_identify(&hello, &settings.password)?;
    write
        .send(Message::Text(identify.to_string()))
        .await
        .map_err(|e| AppError::Internal(format!("OBS identify send failed: {e}")))?;

    let identified = next_json(&mut read).await?;
    if identified.get("op").and_then(|v| v.as_i64()) != Some(2) {
        return Err(AppError::Internal(format!(
            "OBS identify failed: {identified}"
        )));
    }

    if !still_current() {
        return Ok(None);
    }

    let request_id = uuid::Uuid::new_v4().to_string();
    let req = json!({
        "op": 6,
        "d": {
            "requestType": request_type,
            "requestId": request_id,
            "requestData": request_data,
        }
    });
    write
        .send(Message::Text(req.to_string()))
        .await
        .map_err(|e| AppError::Internal(format!("OBS request send failed: {e}")))?;

    for _ in 0..10 {
        let msg = next_json(&mut read).await?;
        if msg.get("op").and_then(|v| v.as_i64()) == Some(7) {
            let status = msg
                .pointer("/d/requestStatus/result")
                .and_then(|v| v.as_bool());
            if status == Some(false) {
                let code = msg
                    .pointer("/d/requestStatus/code")
                    .cloned()
                    .unwrap_or(Value::Null);
                let comment = msg
                    .pointer("/d/requestStatus/comment")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                return Err(AppError::Internal(format!(
                    "OBS request error code={code} {comment}"
                )));
            }
            return Ok(Some(msg.get("d").cloned().unwrap_or(msg)));
        }
    }

    Err(AppError::Internal("OBS: no response".into()))
}

fn build_identify(hello: &Value, password: &str) -> Result<Value, AppError> {
    let auth = hello.pointer("/d/authentication");
    let mut d = json!({
        "rpcVersion": 1,
        "eventSubscriptions": 0,
    });

    if let Some(auth_obj) = auth {
        if password.is_empty() {
            return Err(AppError::Internal(
                "OBS requires a password but none is configured".into(),
            ));
        }
        let challenge = auth_obj
            .get("challenge")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::Internal("OBS hello missing challenge".into()))?;
        let salt = auth_obj
            .get("salt")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::Internal("OBS hello missing salt".into()))?;

        let secret = base64_sha256(&format!("{password}{salt}"));
        let auth_str = base64_sha256(&format!("{secret}{challenge}"));
        d["authentication"] = json!(auth_str);
    }

    Ok(json!({ "op": 1, "d": d }))
}

fn base64_sha256(input: &str) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(input.as_bytes());
    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, hash)
}

async fn next_json(
    read: &mut (impl StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin),
) -> Result<Value, AppError> {
    while let Some(msg) = read.next().await {
        let msg = msg.map_err(|e| AppError::Internal(format!("OBS WS read: {e}")))?;
        if let Message::Text(t) = msg {
            return serde_json::from_str(&t)
                .map_err(|e| AppError::Internal(format!("OBS JSON parse: {e}")));
        }
    }
    Err(AppError::Internal("OBS WebSocket closed".into()))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use futures_util::{SinkExt, StreamExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::Notify;
    use tokio_tungstenite::accept_async;
    use tokio_tungstenite::tungstenite::Message;

    use super::*;

    #[test]
    fn round_trip_obs_settings_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(OBS_SETTINGS_FILE);
        let mut settings = ObsSettings::default_local();
        settings.enabled = true;
        settings.host = "10.0.0.2".into();
        settings.port = 4456;
        settings.password = "secret".into();
        settings
            .scene_by_camera
            .insert("cam-1".into(), "Scene A".into());
        save_obs_settings_file(&path, &settings).expect("save");
        let loaded = load_obs_settings_file(&path).expect("load");
        assert!(loaded.enabled);
        assert_eq!(loaded.host, "10.0.0.2");
        assert_eq!(loaded.port, 4456);
        assert_eq!(loaded.password, "secret");
        assert_eq!(
            loaded.scene_by_camera.get("cam-1").map(String::as_str),
            Some("Scene A")
        );
    }

    #[test]
    fn controller_obs_scene_setting_defaults_false() {
        assert!(!ObsSettings::default().controller_select_switches_obs_scene);
        assert!(!ObsSettings::default_local().controller_select_switches_obs_scene);
    }

    #[tokio::test]
    async fn old_obs_settings_without_controller_field_load_false() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(OBS_SETTINGS_FILE);
        let old = r#"{"enabled":true,"host":"10.0.0.2","port":4456,"password":"","scene_by_camera":{"cam-1":"Scene A"}}"#;
        crate::models::persist::write_atomic(&path, old).expect("write");

        let svc = ObsService::default();
        svc.init_persist(dir.path().to_path_buf()).await;
        let mut loaded = svc.get_settings().await;
        assert!(!loaded.controller_select_switches_obs_scene);
        assert!(loaded.enabled);
        assert_eq!(loaded.host, "10.0.0.2");
        assert_eq!(
            loaded.scene_by_camera.get("cam-1").map(String::as_str),
            Some("Scene A")
        );
        assert!(path.exists());
        assert!(corrupt_backups(dir.path()).is_empty());

        loaded.controller_select_switches_obs_scene = true;
        svc.set_settings(loaded).await.expect("save");
        let reloaded = ObsService::default();
        reloaded.init_persist(dir.path().to_path_buf()).await;
        let reloaded = reloaded.get_settings().await;
        assert!(reloaded.controller_select_switches_obs_scene);
        assert_eq!(
            serde_json::to_value(&reloaded).unwrap()["controller_select_switches_obs_scene"],
            json!(true)
        );
    }

    pub(crate) async fn spawn_mock_obs() -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let scenes = Arc::new(Mutex::new(Vec::new()));
        let scenes_bg = scenes.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let _ = serve_obs_v5(sock, scenes_bg.clone()).await;
            }
        });
        (port, scenes)
    }

    /// Hello with no `/d/authentication` must Identify without an auth field,
    /// even when a password is configured.
    #[test]
    fn identify_without_authentication_omits_auth_key() {
        let hello = json!({
            "op": 0,
            "d": {
                "obsWebSocketVersion": "5.5.2",
                "rpcVersion": 1
            }
        });
        let identify = build_identify(&hello, "unused-password").expect("no auth required");
        assert_eq!(
            identify,
            json!({
                "op": 1,
                "d": {
                    "rpcVersion": 1,
                    "eventSubscriptions": 0
                }
            })
        );
        assert!(identify.pointer("/d/authentication").is_none());
    }

    #[test]
    fn identify_auth_required_empty_password_is_err() {
        let hello = json!({
            "op": 0,
            "d": {
                "authentication": {
                    "challenge": "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=",
                    "salt": "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI="
                }
            }
        });
        let err = build_identify(&hello, "").expect_err("empty password");
        let message = err.to_string();
        assert!(message.contains("password"), "{message}");
    }

    #[test]
    fn identify_missing_challenge_or_salt_is_err() {
        let missing_challenge = json!({
            "op": 0,
            "d": {
                "authentication": {
                    "salt": "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI="
                }
            }
        });
        let err = build_identify(&missing_challenge, "supersecretpassword")
            .expect_err("missing challenge");
        let message = err.to_string();
        assert!(message.contains("challenge"), "{message}");

        let missing_salt = json!({
            "op": 0,
            "d": {
                "authentication": {
                    "challenge": "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY="
                }
            }
        });
        let err = build_identify(&missing_salt, "supersecretpassword").expect_err("missing salt");
        let message = err.to_string();
        assert!(message.contains("salt"), "{message}");

        let non_string = json!({
            "op": 0,
            "d": {
                "authentication": {
                    "challenge": 1,
                    "salt": null
                }
            }
        });
        let err =
            build_identify(&non_string, "supersecretpassword").expect_err("non-string fields");
        let message = err.to_string();
        assert!(message.contains("challenge"), "{message}");
    }

    /// obs-websocket v5 protocol, "Creating an authentication string".
    /// Password `supersecretpassword`, salt and challenge from that section.
    /// The docs do not publish the finished string. Computed with:
    /// ```text
    /// secret=$(printf '%s' 'supersecretpasswordlM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=' \
    ///   | openssl dgst -sha256 -binary | base64)
    /// printf '%s' "${secret}+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=" \
    ///   | openssl dgst -sha256 -binary | base64
    /// ```
    /// secret = `H1IfVz1pSREUQzbFTVnX/Tyb+gMhMik5x7yUBCY0PTs=`
    /// authentication = `1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=`
    #[test]
    fn identify_protocol_docs_authentication_string() {
        let hello = json!({
            "op": 0,
            "d": {
                "obsWebSocketVersion": "5.5.2",
                "rpcVersion": 1,
                "authentication": {
                    "challenge": "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=",
                    "salt": "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI="
                }
            }
        });
        let identify = build_identify(&hello, "supersecretpassword").expect("identify");
        assert_eq!(identify["op"], 1);
        assert_eq!(identify["d"]["rpcVersion"], 1);
        assert_eq!(identify["d"]["eventSubscriptions"], 0);
        assert_eq!(
            identify["d"]["authentication"],
            "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4="
        );
    }

    /// `printf '%s' 'abc' | openssl dgst -sha256 -binary | base64`
    #[test]
    fn base64_sha256_matches_openssl_abc() {
        assert_eq!(
            base64_sha256("abc"),
            "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0="
        );
    }

    /// Intermediate secret from the protocol vector above:
    /// `printf '%s' 'supersecretpasswordlM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=' | openssl dgst -sha256 -binary | base64`
    #[test]
    fn base64_sha256_protocol_secret() {
        assert_eq!(
            base64_sha256("supersecretpasswordlM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI="),
            "H1IfVz1pSREUQzbFTVnX/Tyb+gMhMik5x7yUBCY0PTs="
        );
    }

    fn enabled_settings(port: u16) -> ObsSettings {
        let mut settings = ObsSettings::default_local();
        settings.enabled = true;
        settings.host = "127.0.0.1".into();
        settings.port = port;
        settings
    }

    async fn read_text<S>(read: &mut S) -> Result<String, String>
    where
        S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
    {
        while let Some(msg) = read.next().await {
            match msg.map_err(|e| e.to_string())? {
                Message::Text(text) => return Ok(text),
                Message::Close(_) => return Err("OBS mock closed".into()),
                _ => {}
            }
        }
        Err("OBS mock stream ended".into())
    }

    /// OBS WebSocket 5 handshake: Hello, Identify, Identified, then one request.
    async fn serve_obs_v5(sock: TcpStream, scenes: Arc<Mutex<Vec<String>>>) -> Result<(), String> {
        let ws = accept_async(sock)
            .await
            .map_err(|e| format!("accept: {e}"))?;
        let (mut write, mut read) = ws.split();
        let hello = json!({
            "op": 0,
            "d": { "obsWebSocketVersion": "5.5.0", "rpcVersion": 1 }
        });
        write
            .send(Message::Text(hello.to_string()))
            .await
            .map_err(|e| format!("hello: {e}"))?;

        let _identify = read_text(&mut read).await?;
        let identified = json!({
            "op": 2,
            "d": { "negotiatedRpcVersion": 1 }
        });
        write
            .send(Message::Text(identified.to_string()))
            .await
            .map_err(|e| format!("identified: {e}"))?;

        // A superseded select closes the socket instead of sending a request.
        let request_text = match read_text(&mut read).await {
            Ok(text) => text,
            Err(_) => return Ok(()),
        };
        let request: Value =
            serde_json::from_str(&request_text).map_err(|e| format!("request json: {e}"))?;
        let request_type = request
            .pointer("/d/requestType")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if request_type == "SetCurrentProgramScene" {
            let scene = request
                .pointer("/d/requestData/sceneName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            scenes.lock().await.push(scene);
        }
        let request_id = request
            .pointer("/d/requestId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let response = json!({
            "op": 7,
            "d": {
                "requestType": request_type,
                "requestId": request_id,
                "requestStatus": { "result": true, "code": 100 }
            }
        });
        write
            .send(Message::Text(response.to_string()))
            .await
            .map_err(|e| format!("response: {e}"))?;
        Ok(())
    }

    /// First accepted socket delays its WebSocket handshake so a second select can pass it.
    async fn spawn_slow_first_obs() -> (
        u16,
        Arc<Mutex<Vec<String>>>,
        Arc<Notify>,
        Arc<Mutex<Option<String>>>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let scenes = Arc::new(Mutex::new(Vec::new()));
        let accepted = Arc::new(Notify::new());
        let server_error = Arc::new(Mutex::new(None));
        let scenes_bg = scenes.clone();
        let accepted_bg = accepted.clone();
        let server_error_bg = server_error.clone();
        tokio::spawn(async move {
            let mut first = true;
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    break;
                };
                let slow = first;
                first = false;
                let scenes_bg = scenes_bg.clone();
                let accepted_bg = accepted_bg.clone();
                let server_error_bg = server_error_bg.clone();
                tokio::spawn(async move {
                    if slow {
                        accepted_bg.notify_one();
                        tokio::time::sleep(Duration::from_millis(400)).await;
                    }
                    if let Err(e) = serve_obs_v5(sock, scenes_bg).await {
                        *server_error_bg.lock().await = Some(e);
                    }
                });
            }
        });
        (port, scenes, accepted, server_error)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rapid_select_slow_then_fast_lands_latest_scene() {
        let (port, scenes, accepted, server_error) = spawn_slow_first_obs().await;
        let svc = Arc::new(ObsService::default());
        let mut settings = enabled_settings(port);
        settings
            .scene_by_camera
            .insert("cam-a".into(), "Scene A".into());
        settings
            .scene_by_camera
            .insert("cam-b".into(), "Scene B".into());
        let _ = svc.set_settings(settings).await;

        let svc_a = Arc::clone(&svc);
        let select_a =
            tokio::spawn(async move { svc_a.on_camera_selected("cam-a", "Cam A").await });
        tokio::time::timeout(Duration::from_secs(2), accepted.notified())
            .await
            .expect("mock OBS did not accept the first select");

        let select_b = svc.on_camera_selected("cam-b", "Cam B").await;
        let select_a = tokio::time::timeout(Duration::from_secs(3), select_a)
            .await
            .expect("select A hung")
            .expect("select A task");
        select_a.expect("select A");
        select_b.expect("select B");

        let recorded = scenes.lock().await.clone();
        let server_error = server_error.lock().await.clone();
        assert!(
            server_error.is_none(),
            "mock OBS failed: {}",
            server_error.as_deref().unwrap_or("")
        );
        // A stays in the handshake while B is selected, so the stale SetCurrentProgramScene
        // is skipped and only Scene B is applied. B last would also meet the contract.
        assert_eq!(
            recorded,
            vec!["Scene B".to_string()],
            "latest select must be the only program scene; got {recorded:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn obs_scene_generation_follows_selection_order_not_task_start() {
        let (port, scenes) = spawn_mock_obs().await;
        let svc = ObsService::default();
        let mut settings = enabled_settings(port);
        settings
            .scene_by_camera
            .insert("cam-a".into(), "Scene A".into());
        settings
            .scene_by_camera
            .insert("cam-b".into(), "Scene B".into());
        svc.set_settings(settings).await.expect("settings");

        let mut failures = Vec::new();
        for round in 1..=300 {
            scenes.lock().await.clear();
            let generation_a = svc.begin_camera_selection();
            let generation_b = svc.begin_camera_selection();

            svc.on_camera_selected_with_generation("cam-b", "Cam B", generation_b)
                .await
                .expect("select B");
            svc.on_camera_selected_with_generation("cam-a", "Cam A", generation_a)
                .await
                .expect("select A");

            let recorded = scenes.lock().await.clone();
            if recorded != vec!["Scene B".to_string()] {
                failures.push(format!("round {round}: recorded {recorded:?}"));
            }
        }
        println!(
            "obs_scene_generation_follows_selection_order_not_task_start: 300 rounds, {} failures",
            failures.len()
        );
        for failure in &failures {
            println!("  {failure}");
        }
        assert!(failures.is_empty(), "failures: {}", failures.join("; "));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn silent_tcp_obs_errors_within_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let _sock = sock;
                    std::future::pending::<()>().await;
                });
            }
        });

        let svc = ObsService::default();
        // Shorter than the production 3s budget so the test does not wait it out.
        svc.set_request_timeout(Duration::from_millis(200));
        let mut settings = enabled_settings(port);
        settings
            .scene_by_camera
            .insert("cam-a".into(), "Scene A".into());
        let _ = svc.set_settings(settings).await;

        let started = Instant::now();
        let select = tokio::time::timeout(
            Duration::from_secs(2),
            svc.on_camera_selected("cam-a", "Cam A"),
        )
        .await;
        assert_obs_timeout(select, started.elapsed());

        let started = Instant::now();
        let probe = tokio::time::timeout(Duration::from_secs(2), svc.test_connection()).await;
        assert_obs_timeout(probe, started.elapsed());
    }

    fn assert_obs_timeout<T: std::fmt::Debug>(
        result: Result<Result<T, AppError>, tokio::time::error::Elapsed>,
        elapsed: Duration,
    ) {
        let err = result
            .expect("OBS call hung on a silent host")
            .expect_err("silent OBS must return an error");
        assert!(
            elapsed < Duration::from_secs(2),
            "error arrived too late: {elapsed:?}"
        );
        match err {
            AppError::Internal(message) => assert_eq!(message, "OBS request timed out"),
            other => panic!("expected Internal timeout, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn disabled_or_unmapped_does_not_connect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_bg = Arc::clone(&accepts);
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                accepts_bg.fetch_add(1, AtomicOrdering::SeqCst);
                drop(sock);
            }
        });

        let svc = ObsService::default();
        let mut settings = enabled_settings(port);
        settings.enabled = false;
        settings
            .scene_by_camera
            .insert("cam-a".into(), "Scene A".into());
        let _ = svc.set_settings(settings).await;
        svc.on_camera_selected("cam-a", "Cam A")
            .await
            .expect("disabled select is ok");

        let mut settings = svc.get_settings().await;
        settings.enabled = true;
        settings.scene_by_camera.clear();
        let _ = svc.set_settings(settings).await;
        svc.on_camera_selected("cam-a", "Cam A")
            .await
            .expect("unmapped select is ok");
        svc.on_camera_selected("cam-a", "Cam A")
            .await
            .expect("name-only select with no mapping is ok");

        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(accepts.load(AtomicOrdering::SeqCst), 0);
    }

    fn corrupt_backups(dir: &Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .expect("read_dir")
            .map(|e| e.expect("entry").path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("ObsSettings.json.corrupt-"))
            })
            .collect();
        found.sort();
        found
    }

    fn assert_default_settings(s: &ObsSettings) {
        let d = ObsSettings::default_local();
        assert_eq!(s.enabled, d.enabled);
        assert_eq!(s.host, d.host);
        assert_eq!(s.port, d.port);
        assert_eq!(s.password, d.password);
        assert!(s.scene_by_camera.is_empty());
    }

    #[tokio::test]
    async fn corrupt_obs_settings_file_is_quarantined_and_defaults_loaded() {
        let bad_inputs: [&[u8]; 2] = [b"{not json", &[0xff, 0xfe, 0x7b]];
        for bad in bad_inputs {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join(OBS_SETTINGS_FILE);
            std::fs::write(&path, bad).expect("write corrupt");

            let svc = ObsService::default();
            svc.init_persist(dir.path().to_path_buf()).await;

            assert_default_settings(&svc.get_settings().await);
            assert!(!path.exists(), "corrupt file must be moved aside");
            let backups = corrupt_backups(dir.path());
            assert_eq!(backups.len(), 1, "expected one backup, got {backups:?}");
            assert_eq!(std::fs::read(&backups[0]).expect("read backup"), bad);
        }
    }

    #[tokio::test]
    async fn after_quarantine_save_writes_fresh_file_and_backup_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(OBS_SETTINGS_FILE);
        std::fs::write(&path, "{not json").expect("write corrupt");

        let svc = ObsService::default();
        svc.init_persist(dir.path().to_path_buf()).await;
        let backups = corrupt_backups(dir.path());
        assert_eq!(backups.len(), 1);

        let mut settings = ObsSettings::default_local();
        settings.enabled = true;
        settings.host = "10.0.0.9".into();
        svc.set_settings(settings)
            .await
            .expect("save after quarantine");

        let fresh = load_obs_settings_file(&path).expect("fresh file loads");
        assert!(fresh.enabled);
        assert_eq!(fresh.host, "10.0.0.9");
        assert!(backups[0].exists(), "backup must be kept");
        assert_eq!(
            std::fs::read_to_string(&backups[0]).expect("read backup"),
            "{not json"
        );
        assert_eq!(corrupt_backups(dir.path()).len(), 1);
    }

    #[test]
    fn obs_settings_save_is_atomic_and_leaves_no_tmp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(OBS_SETTINGS_FILE);
        let mut first = ObsSettings::default_local();
        first.host = "10.0.0.1".into();
        save_obs_settings_file(&path, &first).expect("first save");
        let mut second = ObsSettings::default_local();
        second.enabled = true;
        second.host = "10.0.0.2".into();
        save_obs_settings_file(&path, &second).expect("second save");

        let expected = serde_json::to_string_pretty(&second).expect("serialize");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), expected);
        assert!(!path.with_extension("json.tmp").exists(), "tmp left behind");
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![OBS_SETTINGS_FILE.to_string()]);
    }

    #[tokio::test]
    async fn failed_obs_settings_save_returns_err_and_keeps_memory_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A regular file where the data dir should be: create_dir_all fails.
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "x").expect("write blocker");

        let svc = ObsService::default();
        svc.init_persist(blocker.clone()).await;
        let mut settings = ObsSettings::default_local();
        settings.enabled = true;
        settings.host = "10.0.0.7".into();

        let result = svc.set_settings(settings).await;
        assert!(result.is_err(), "save under a file must fail");
        let kept = svc.get_settings().await;
        assert!(
            kept.enabled,
            "in-memory settings must be kept on save failure"
        );
        assert_eq!(kept.host, "10.0.0.7");
    }

    #[tokio::test]
    async fn valid_obs_settings_file_is_not_quarantined() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(OBS_SETTINGS_FILE);
        let mut settings = ObsSettings::default_local();
        settings.enabled = true;
        settings.host = "10.0.0.2".into();
        save_obs_settings_file(&path, &settings).expect("save");

        let svc = ObsService::default();
        svc.init_persist(dir.path().to_path_buf()).await;

        let loaded = svc.get_settings().await;
        assert!(loaded.enabled);
        assert_eq!(loaded.host, "10.0.0.2");
        assert!(path.exists());
        assert!(corrupt_backups(dir.path()).is_empty());
    }
}
