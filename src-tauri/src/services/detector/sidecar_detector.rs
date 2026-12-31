//! Python JSON-RPC stdin/stdout detector used when OrtDetector cannot load.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use base64::Engine;
use serde::Deserialize;
use serde_json::json;

use super::descriptor::ModelDescriptor;
use super::{Detection, Detector, DetectorError, Frame, NormalizedBox};

const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(8);

/// Shared kill switch so disable/window-close can unblock a stuck sidecar read or write.
#[derive(Clone)]
pub struct SidecarKill {
    child: Arc<Mutex<Child>>,
}

impl SidecarKill {
    pub fn kill(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct WriteReq {
    line: String,
    ack: mpsc::Sender<Result<(), String>>,
}

pub struct SidecarDetector {
    kill: SidecarKill,
    writes: mpsc::Sender<WriteReq>,
    lines: Receiver<Result<String, String>>,
    next_id: u64,
    descriptor: ModelDescriptor,
    resources_dir: PathBuf,
    timeout: Duration,
}

impl SidecarDetector {
    pub fn start(
        descriptor: ModelDescriptor,
        resources_dir: &Path,
        script_path: &Path,
    ) -> Result<Self, DetectorError> {
        Self::start_with_timeout(descriptor, resources_dir, script_path, DEFAULT_READ_TIMEOUT)
    }

    pub fn start_with_timeout(
        descriptor: ModelDescriptor,
        resources_dir: &Path,
        script_path: &Path,
        timeout: Duration,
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
        let kill = SidecarKill {
            child: Arc::new(Mutex::new(child)),
        };
        let lines = spawn_line_reader(stdout);
        let writes = spawn_line_writer(stdin);
        let mut detector = Self {
            kill,
            writes,
            lines,
            next_id: 1,
            descriptor: descriptor.clone(),
            resources_dir: resources_dir.to_path_buf(),
            timeout,
        };
        detector.rpc("ping", json!({}))?;
        detector.rpc(
            "load",
            json!({
                "descriptor": descriptor,
                "resources_dir": resources_dir,
            }),
        )?;
        Ok(detector)
    }

    pub fn kill_handle(&self) -> SidecarKill {
        self.kill.clone()
    }

    fn rpc(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, DetectorError> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.write_line(&req.to_string())?;
        match self.lines.recv_timeout(self.timeout) {
            Ok(Ok(line)) => parse_rpc_result(&line),
            Ok(Err(e)) => Err(DetectorError::Sidecar(e)),
            Err(RecvTimeoutError::Timeout) => {
                self.kill.kill();
                Err(DetectorError::Sidecar(format!(
                    "sidecar read timed out after {} ms",
                    self.timeout.as_millis()
                )))
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(DetectorError::Sidecar("sidecar stdout closed".into()))
            }
        }
    }

    fn write_line(&self, line: &str) -> Result<(), DetectorError> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.writes
            .send(WriteReq {
                line: line.to_string(),
                ack: ack_tx,
            })
            .map_err(|_| DetectorError::Sidecar("sidecar stdin closed".into()))?;
        match ack_rx.recv_timeout(self.timeout) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(DetectorError::Sidecar(e)),
            Err(RecvTimeoutError::Timeout) => {
                self.kill.kill();
                Err(DetectorError::Sidecar(format!(
                    "sidecar write timed out after {} ms",
                    self.timeout.as_millis()
                )))
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(DetectorError::Sidecar("sidecar stdin closed".into()))
            }
        }
    }
}

impl Drop for SidecarDetector {
    fn drop(&mut self) {
        self.kill.kill();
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

    fn provider_name(&self) -> &str {
        "sidecar"
    }
}

fn spawn_line_writer(mut stdin: ChildStdin) -> mpsc::Sender<WriteReq> {
    let (tx, rx) = mpsc::channel::<WriteReq>();
    thread::spawn(move || {
        while let Ok(req) = rx.recv() {
            let result = writeln!(stdin, "{}", req.line)
                .and_then(|_| stdin.flush())
                .map_err(|e| e.to_string());
            let failed = result.is_err();
            let _ = req.ack.send(result);
            if failed {
                break;
            }
        }
    });
    tx
}

fn spawn_line_reader(stdout: ChildStdout) -> Receiver<Result<String, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    break;
                }
            }
        }
    });
    rx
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
    use crate::services::detector::descriptor::parse_descriptor;
    use std::time::Instant;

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

    #[test]
    fn sidecar_read_timeout_kills_child() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("hang.py");
        std::fs::write(
            &script,
            "import sys, time\nfor line in sys.stdin:\n    time.sleep(30)\n",
        )
        .unwrap();
        let desc = parse_descriptor(
            r#"{
              "id": "t",
              "backend": "sidecar",
              "model_path": "models/x.onnx",
              "input": { "width": 8, "height": 8 },
              "decoder": { "kind": "yolo_e2e" },
              "classes": { "person_ids": [0], "keep_ids": [0], "num_classes": 80 },
              "thresholds": { "confidence": 0.5 },
              "execution_provider": ["cpu"]
            }"#,
        )
        .unwrap();
        let started = Instant::now();
        let err = match SidecarDetector::start_with_timeout(
            desc,
            dir.path(),
            &script,
            Duration::from_millis(300),
        ) {
            Ok(_) => panic!("hanging sidecar should time out"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("timed out"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn sidecar_write_timeout_kills_child() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("stall_write.py");
        std::fs::write(
            &script,
            "import sys, json, time\n\
             for i, line in enumerate(sys.stdin):\n\
             \t    req = json.loads(line)\n\
             \t    print(json.dumps({\"jsonrpc\":\"2.0\",\"id\":req[\"id\"],\"result\":{}}), flush=True)\n\
             \t    if i >= 1:\n\
             \t        time.sleep(60)\n\
             \t        break\n\
             time.sleep(60)\n",
        )
        .unwrap();
        let desc = parse_descriptor(
            r#"{
              "id": "t",
              "backend": "sidecar",
              "model_path": "models/x.onnx",
              "input": { "width": 8, "height": 8 },
              "decoder": { "kind": "yolo_e2e" },
              "classes": { "person_ids": [0], "keep_ids": [0], "num_classes": 80 },
              "thresholds": { "confidence": 0.5 },
              "execution_provider": ["cpu"]
            }"#,
        )
        .unwrap();
        let mut detector =
            SidecarDetector::start_with_timeout(desc, dir.path(), &script, Duration::from_secs(2))
                .expect("sidecar should answer ping and load");
        let frame = Frame::solid(640, 640, [9, 8, 7]);
        let started = Instant::now();
        let err = match detector.detect(&frame) {
            Ok(_) => panic!("stalled sidecar write should time out"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("timed out"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
