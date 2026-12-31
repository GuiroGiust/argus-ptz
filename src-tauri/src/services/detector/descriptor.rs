//! Model descriptor parse and validation (US-006-1 Task 1.2).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::DetectorError;

pub const DEFAULT_DESCRIPTOR_FILE: &str = "default.json";
pub const FALLBACK_DESCRIPTOR_FILE: &str = "fallback.json";

const KNOWN_DECODERS: &[&str] = &["yolo_anchor_free", "nanodet_gfl", "yolo_e2e", "detr_set"];
const KNOWN_BACKENDS: &[&str] = &["onnx", "sidecar"];
const KNOWN_PROVIDERS: &[&str] = &["cpu", "directml", "cuda"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelDescriptor {
    pub id: String,
    pub backend: String,
    pub model_path: String,
    pub input: InputDesc,
    pub decoder: DecoderDesc,
    pub classes: ClassDesc,
    pub thresholds: ThresholdDesc,
    #[serde(default = "default_providers")]
    pub execution_provider: Vec<String>,
}

fn default_providers() -> Vec<String> {
    vec!["cpu".into()]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InputDesc {
    pub width: u32,
    pub height: u32,
    #[serde(default = "default_layout")]
    pub layout: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default = "default_resize")]
    pub resize: String,
    #[serde(default = "default_pad")]
    pub pad_value: u8,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_mean")]
    pub mean: [f32; 3],
    #[serde(default = "default_std")]
    pub std: [f32; 3],
}

fn default_layout() -> String {
    "nchw".into()
}
fn default_color() -> String {
    "bgr".into()
}
fn default_resize() -> String {
    "letterbox".into()
}
fn default_pad() -> u8 {
    114
}
fn default_scale() -> f32 {
    1.0
}
fn default_mean() -> [f32; 3] {
    [0.0, 0.0, 0.0]
}
fn default_std() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DecoderDesc {
    pub kind: String,
    #[serde(default)]
    pub decoded_in_model: bool,
    #[serde(default)]
    pub strides: Vec<u32>,
    #[serde(default = "default_nms")]
    pub nms_iou: f32,
    #[serde(default)]
    pub num_classes: Option<u32>,
    #[serde(default)]
    pub reg_max: Option<u32>,
    /// `xyxy_px`, `cxcywh_px`, or `cxcywh_norm`. Used by `yolo_e2e` / `detr_set`.
    #[serde(default)]
    pub box_format: Option<String>,
    /// When true, class/objectness scores are logits and decoders apply sigmoid.
    #[serde(default)]
    pub logits: bool,
}

fn default_nms() -> f32 {
    0.45
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClassDesc {
    pub person_ids: Vec<u32>,
    #[serde(default)]
    pub keep_ids: Vec<u32>,
    #[serde(default)]
    pub num_classes: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ThresholdDesc {
    pub confidence: f32,
}

impl ModelDescriptor {
    pub fn class_count(&self) -> u32 {
        self.classes
            .num_classes
            .or(self.decoder.num_classes)
            .unwrap_or(80)
    }

    pub fn keep_ids(&self) -> &[u32] {
        if self.classes.keep_ids.is_empty() {
            &self.classes.person_ids
        } else {
            &self.classes.keep_ids
        }
    }
}

/// Parse JSON and run structural validation. Does not touch the filesystem.
pub fn parse_descriptor(json: &str) -> Result<ModelDescriptor, DetectorError> {
    let desc: ModelDescriptor = serde_json::from_str(json)
        .map_err(|e| DetectorError::Descriptor(format!("descriptor parse error: {e}")))?;
    validate_structure(&desc)?;
    Ok(desc)
}

pub fn validate_structure(desc: &ModelDescriptor) -> Result<(), DetectorError> {
    if desc.id.trim().is_empty() {
        return Err(DetectorError::Descriptor("descriptor id is empty".into()));
    }
    if !descriptor_id_is_safe(&desc.id) {
        return Err(DetectorError::Descriptor(format!(
            "descriptor id '{}' must match [A-Za-z0-9_-]",
            desc.id
        )));
    }
    if !KNOWN_BACKENDS.contains(&desc.backend.as_str()) {
        return Err(DetectorError::Descriptor(format!(
            "unknown backend '{}'",
            desc.backend
        )));
    }
    if desc.model_path.trim().is_empty() {
        return Err(DetectorError::Descriptor("missing model path".into()));
    }
    if desc.input.width == 0 || desc.input.height == 0 {
        return Err(DetectorError::Descriptor("zero input size".into()));
    }
    if !KNOWN_DECODERS.contains(&desc.decoder.kind.as_str()) {
        return Err(DetectorError::Descriptor(format!(
            "unknown decoder '{}'",
            desc.decoder.kind
        )));
    }
    if desc.input.layout != "nchw" && desc.input.layout != "nhwc" {
        return Err(DetectorError::Descriptor(format!(
            "unsupported layout '{}'",
            desc.input.layout
        )));
    }
    if desc.input.color != "bgr" && desc.input.color != "rgb" {
        return Err(DetectorError::Descriptor(format!(
            "unsupported color '{}'",
            desc.input.color
        )));
    }
    if desc.input.resize != "letterbox" && desc.input.resize != "stretch" {
        return Err(DetectorError::Descriptor(format!(
            "unsupported resize '{}'",
            desc.input.resize
        )));
    }
    if desc.input.std.contains(&0.0) {
        return Err(DetectorError::Descriptor("std contains zero".into()));
    }
    if !(0.0..=1.0).contains(&desc.thresholds.confidence) {
        return Err(DetectorError::Descriptor(
            "confidence threshold must be in 0.0-1.0".into(),
        ));
    }
    let n = desc.class_count();
    if desc.classes.person_ids.is_empty() {
        return Err(DetectorError::Descriptor("person_ids is empty".into()));
    }
    for id in desc
        .classes
        .person_ids
        .iter()
        .chain(desc.classes.keep_ids.iter())
    {
        if *id >= n {
            return Err(DetectorError::Descriptor(format!(
                "person id {id} outside class map (num_classes={n})"
            )));
        }
    }
    for ep in &desc.execution_provider {
        if !KNOWN_PROVIDERS.contains(&ep.as_str()) {
            return Err(DetectorError::Descriptor(format!(
                "unknown execution provider '{ep}'"
            )));
        }
    }
    if desc.decoder.kind == "yolo_anchor_free" && desc.decoder.strides.is_empty() {
        return Err(DetectorError::Descriptor(
            "yolo_anchor_free requires strides".into(),
        ));
    }
    if desc.decoder.kind == "nanodet_gfl" && desc.decoder.strides.is_empty() {
        return Err(DetectorError::Descriptor(
            "nanodet_gfl requires strides".into(),
        ));
    }
    Ok(())
}

/// Resolve `model_path` against `resources_dir` and require the file to exist.
pub fn resolve_model_path(
    desc: &ModelDescriptor,
    resources_dir: &Path,
) -> Result<PathBuf, DetectorError> {
    let raw = Path::new(&desc.model_path);
    let path = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        resources_dir.join(raw)
    };
    if !path.is_file() {
        return Err(DetectorError::ModelMissing(path.display().to_string()));
    }
    Ok(path)
}

pub fn load_descriptor_file(path: &Path) -> Result<ModelDescriptor, DetectorError> {
    let json = std::fs::read_to_string(path).map_err(|e| {
        DetectorError::Descriptor(format!("cannot read descriptor {}: {e}", path.display()))
    })?;
    parse_descriptor(&json)
}

/// Descriptor ids from IPC become `{id}.json`. Only `[A-Za-z0-9_-]` is allowed.
pub fn descriptor_id_is_safe(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Load `default` or `fallback` (or any `{id}.json`) from the tracking resources dir.
pub fn load_shipped_descriptor(
    resources_dir: &Path,
    id: &str,
) -> Result<ModelDescriptor, DetectorError> {
    if !descriptor_id_is_safe(id) {
        return Err(DetectorError::Descriptor(format!(
            "descriptor id '{id}' must match [A-Za-z0-9_-]"
        )));
    }
    let file = match id {
        "default" => DEFAULT_DESCRIPTOR_FILE,
        "fallback" => FALLBACK_DESCRIPTOR_FILE,
        other => {
            return load_descriptor_file(&resources_dir.join(format!("{other}.json")));
        }
    };
    let desc = load_descriptor_file(&resources_dir.join(file))?;
    if desc.id != id {
        return Err(DetectorError::Descriptor(format!(
            "descriptor id '{}' does not match requested '{id}'",
            desc.id
        )));
    }
    Ok(desc)
}

pub fn shipped_tracking_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/tracking")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_json() -> String {
        std::fs::read_to_string(shipped_tracking_dir().join("default.json")).expect("default.json")
    }

    #[test]
    fn descriptor_parse_valid() {
        let desc = parse_descriptor(&valid_json()).expect("valid default descriptor");
        assert_eq!(desc.id, "default");
        assert_eq!(desc.decoder.kind, "yolo_anchor_free");
        assert_eq!(desc.input.width, 416);
        let fallback = load_shipped_descriptor(&shipped_tracking_dir(), "fallback").unwrap();
        assert_eq!(fallback.decoder.kind, "nanodet_gfl");
        assert_eq!(fallback.input.resize, "stretch");
    }

    #[test]
    fn descriptor_reject_invalid() {
        let mut v: serde_json::Value = serde_json::from_str(&valid_json()).unwrap();

        v["decoder"]["kind"] = serde_json::json!("not_a_decoder");
        let err = parse_descriptor(&v.to_string()).unwrap_err().to_string();
        assert!(err.contains("unknown decoder"), "{err}");

        let mut v: serde_json::Value = serde_json::from_str(&valid_json()).unwrap();
        v["input"]["width"] = serde_json::json!(0);
        let err = parse_descriptor(&v.to_string()).unwrap_err().to_string();
        assert!(err.contains("zero input size"), "{err}");

        let mut v: serde_json::Value = serde_json::from_str(&valid_json()).unwrap();
        v["classes"]["person_ids"] = serde_json::json!([99]);
        let err = parse_descriptor(&v.to_string()).unwrap_err().to_string();
        assert!(err.contains("outside class map"), "{err}");

        let mut v: serde_json::Value = serde_json::from_str(&valid_json()).unwrap();
        v["model_path"] = serde_json::json!("");
        let err = parse_descriptor(&v.to_string()).unwrap_err().to_string();
        assert!(err.contains("missing model path"), "{err}");

        let desc = parse_descriptor(&valid_json()).unwrap();
        let missing = resolve_model_path(&desc, Path::new("/definitely/missing/tracking"));
        assert!(matches!(missing, Err(DetectorError::ModelMissing(_))));
    }

    #[test]
    fn descriptor_id_rejects_path_chars() {
        for bad in ["../etc", "a/b", "a\\b", "id.json", ""] {
            let err = load_shipped_descriptor(&shipped_tracking_dir(), bad)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("[A-Za-z0-9_-]") || err.contains("empty"),
                "{bad}: {err}"
            );
        }
        assert!(descriptor_id_is_safe("default"));
        assert!(descriptor_id_is_safe("fallback"));
        assert!(descriptor_id_is_safe("my_model-2"));
    }
}
