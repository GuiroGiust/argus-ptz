//! Python JSON-RPC stdin/stdout detector used when ONNX Runtime cannot load.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use base64::Engine;
use serde::Deserialize;
use serde_json::json;

use super::descriptor::ModelDescriptor;
use super::{Detection, Detector, DetectorError, Frame, NormalizedBox};

pub struct SidecarDetector {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    descriptor: ModelDescriptor,
    resources_dir: PathBuf,
}

impl SidecarDetector {
    pub fn start(
        descriptor: ModelDescriptor,
        resources_dir: &Path,
        script_path: &Path,
    ) -> Result<Self, DetectorError> {
        if !script_path.is_file() {
            return Err(DetectorError::Sidecar(format!(
                "sidecar script missing: {}",
                script_path.display()
            )));
        }
        let python = find_python().ok_or_else(|| {
            DetectorError::Sidecar("python interpreter not found (python3/python)".into())
        })?;
        let mut child = Command::new(python)
            .arg(script_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| DetectorError::Sidecar(format!("failed to start sidecar: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| DetectorError::Sidecar("sidecar stdin missing".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| DetectorError::Sidecar("sidecar stdout missing".into()))?;
        let mut detector = Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_id: 1,
            descriptor,
            resources_dir: resources_dir.to_path_buf(),
        };
        detector.rpc("ping", json!({}))?;
        Ok(detector)
    }

    fn rpc(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, DetectorError> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stdin, "{req}").map_err(|e| DetectorError::Sidecar(e.to_string()))?;
        self.stdin
            .flush()
            .map_err(|e| DetectorError::Sidecar(e.to_string()))?;
        let mut line = String::new();
        self.stdout
            .read_line(&mut line)
            .map_err(|e| DetectorError::Sidecar(e.to_string()))?;
        parse_rpc_result(&line)
    }
}

impl Drop for SidecarDetector {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Detector for SidecarDetector {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, DetectorError> {
        let rgb_b64 = base64::engine::general_purpose::STANDARD.encode(&frame.rgb);
        let params = json!({
            "width": frame.width,
            "height": frame.height,
            "rgb_b64": rgb_b64,
            "descriptor": self.descriptor,
            "resources_dir": self.resources_dir,
        });
        let result = self.rpc("detect", params)?;
        detections_from_result(&result)
    }
}

fn find_python() -> Option<PathBuf> {
    for name in ["python3", "python"] {
        if Command::new(name)
            .arg("-c")
            .arg("import sys")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            return Some(PathBuf::from(name));
        }
    }
    None
}

/// Parse one JSON-RPC response line into the `result` value.
pub fn parse_rpc_result(line: &str) -> Result<serde_json::Value, DetectorError> {
    let value: serde_json::Value = serde_json::from_str(line.trim())
        .map_err(|e| DetectorError::Sidecar(format!("sidecar JSON parse error: {e}")))?;
    if let Some(err) = value.get("error") {
        let msg = err
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("sidecar error");
        return Err(DetectorError::Sidecar(msg.into()));
    }
    value
        .get("result")
        .cloned()
        .ok_or_else(|| DetectorError::Sidecar("sidecar response missing result".into()))
}

#[derive(Debug, Deserialize)]
struct RpcDetection {
    bbox: RpcBox,
    class_id: u32,
    confidence: f32,
}

#[derive(Debug, Deserialize)]
struct RpcBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

pub fn detections_from_result(result: &serde_json::Value) -> Result<Vec<Detection>, DetectorError> {
    let list = result
        .get("detections")
        .cloned()
        .unwrap_or_else(|| result.clone());
    let parsed: Vec<RpcDetection> = serde_json::from_value(list)
        .map_err(|e| DetectorError::Sidecar(format!("sidecar detections shape: {e}")))?;
    Ok(parsed
        .into_iter()
        .map(|d| Detection {
            bbox: NormalizedBox {
                x: d.bbox.x,
                y: d.bbox.y,
                w: d.bbox.w,
                h: d.bbox.h,
            }
            .clamp(),
            class_id: d.class_id,
            confidence: d.confidence,
        })
        .collect())
}

/// Decode canned JSON-RPC lines (unit test).
#[cfg(test)]
pub fn parse_detection_response(line: &str) -> Result<Vec<Detection>, DetectorError> {
    let result = parse_rpc_result(line)?;
    detections_from_result(&result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_detector_parses_response() {
        let line = r#"{"jsonrpc":"2.0","id":1,"result":{"detections":[{"bbox":{"x":0.1,"y":0.2,"w":0.3,"h":0.4},"class_id":0,"confidence":0.91}]}}"#;
        let dets = parse_detection_response(line).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_id, 0);
        assert!((dets[0].confidence - 0.91).abs() < 1e-6);
        assert!((dets[0].bbox.x - 0.1).abs() < 1e-6);
        assert!((dets[0].bbox.y - 0.2).abs() < 1e-6);
        assert!((dets[0].bbox.w - 0.3).abs() < 1e-6);
        assert!((dets[0].bbox.h - 0.4).abs() < 1e-6);
    }
}
