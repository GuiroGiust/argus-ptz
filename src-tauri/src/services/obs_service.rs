//! Minimal OBS WebSocket 5 client for scene switching on camera select.
//!
//! Uses raw JSON over WebSocket (no heavy `obws` dependency). Optional password
//! authentication via SHA256 challenge/response per OBS WebSocket 5.
//! Settings persist to `{app_data}/ObsSettings.json` when a path is configured.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::models::AppError;

/// Filename under the app data directory.
pub const OBS_SETTINGS_FILE: &str = "ObsSettings.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ObsSettings {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub password: String,
    /// Map camera source_name (or id string) → OBS scene name.
    pub scene_by_camera: std::collections::HashMap<String, String>,
}

impl ObsSettings {
    pub fn default_local() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".to_string(),
            port: 4455,
            password: String::new(),
            scene_by_camera: std::collections::HashMap::new(),
        }
    }
}

pub struct ObsService {
    settings: Mutex<ObsSettings>,
    /// App data path for `ObsSettings.json` (set during Tauri setup).
    persist_path: std::sync::Mutex<Option<PathBuf>>,
}

impl Default for ObsService {
    fn default() -> Self {
        Self {
            settings: Mutex::new(ObsSettings::default_local()),
            persist_path: std::sync::Mutex::new(None),
        }
    }
}

fn load_obs_settings_file(path: &Path) -> Option<ObsSettings> {
    let data = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<ObsSettings>(&data) {
        Ok(s) => {
            tracing::info!(path = %path.display(), "Loaded OBS settings from disk");
            Some(s)
        }
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "Failed to parse OBS settings");
            None
        }
    }
}

fn save_obs_settings_file(path: &Path, settings: &ObsSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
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

    pub async fn set_settings(&self, settings: ObsSettings) {
        *self.settings.lock().await = settings.clone();
        let path = self.persist_path.lock().ok().and_then(|g| g.clone());
        if let Some(path) = path {
            if let Err(e) = save_obs_settings_file(&path, &settings) {
                tracing::warn!(path = %path.display(), error = %e, "Failed to save OBS settings");
            } else {
                tracing::debug!(path = %path.display(), "OBS settings saved");
            }
        }
    }

    /// Switch OBS scene for a camera if mapping exists and OBS is enabled.
    pub async fn on_camera_selected(
        &self,
        camera_id: &str,
        camera_name: &str,
    ) -> Result<(), AppError> {
        let settings = self.settings.lock().await.clone();
        if !settings.enabled {
            return Ok(());
        }

        let scene = settings
            .scene_by_camera
            .get(camera_id)
            .or_else(|| settings.scene_by_camera.get(camera_name))
            .cloned();

        let Some(scene_name) = scene else {
            tracing::debug!(
                camera_id,
                camera_name,
                "OBS: no scene mapping for camera"
            );
            return Ok(());
        };

        set_current_program_scene(&settings, &scene_name).await
    }

    pub async fn test_connection(&self) -> Result<String, AppError> {
        let settings = self.settings.lock().await.clone();
        if settings.host.trim().is_empty() {
            return Err(AppError::Internal("OBS host is empty".into()));
        }
        let resp = obs_request(&settings, "GetVersion", json!({})).await?;
        let name = resp
            .pointer("/responseData/obsVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        Ok(format!("OK — OBS {name}"))
    }
}

async fn set_current_program_scene(
    settings: &ObsSettings,
    scene_name: &str,
) -> Result<(), AppError> {
    obs_request(
        settings,
        "SetCurrentProgramScene",
        json!({ "sceneName": scene_name }),
    )
    .await?;
    tracing::info!(scene = %scene_name, "OBS scene set");
    Ok(())
}

/// One-shot WebSocket request/response for OBS WebSocket 5.
async fn obs_request(
    settings: &ObsSettings,
    request_type: &str,
    request_data: Value,
) -> Result<Value, AppError> {
    let url = format!("ws://{}:{}", settings.host.trim(), settings.port);
    let (ws, _) = connect_async(&url)
        .await
        .map_err(|e| AppError::Internal(format!("OBS WebSocket connect failed: {e}")))?;

    let (mut write, mut read) = ws.split();

    let hello = next_json(&mut read).await?;
    if hello.get("op").and_then(|v| v.as_i64()) != Some(0) {
        return Err(AppError::Internal(format!(
            "Unexpected OBS hello: {hello}"
        )));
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
            return Ok(msg.get("d").cloned().unwrap_or(msg));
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

/// Shared handle type for AppState.
pub type SharedObsService = Arc<ObsService>;

#[cfg(test)]
mod tests {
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
        let err = build_identify(&non_string, "supersecretpassword").expect_err("non-string fields");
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
}
