//! ONNX Runtime detector (`ort`, load-dynamic) with execution-provider fallback.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use ort::ep::{ExecutionProvider, ExecutionProviderDispatch};
use ort::session::Session;
use ort::value::Tensor;

use super::decoders::{decode, TensorOut};
use super::descriptor::{resolve_model_path, ModelDescriptor};
use super::preprocess::preprocess;
use super::{detections_match, Detection, Detector, DetectorError, Frame};

static CPU_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);
static ORT_ENV: OnceLock<ort::environment::Environment> = OnceLock::new();

/// Probe used by provider selection. Tests stub this; production asks the runtime.
pub trait ProviderProbe {
    fn is_available(&self, name: &str) -> bool;
}

pub struct RuntimeProviderProbe;

impl ProviderProbe for RuntimeProviderProbe {
    fn is_available(&self, name: &str) -> bool {
        provider_compiled_and_available(name)
    }
}

/// First available provider in `order`, else CPU. Unknown names are skipped.
pub fn select_provider(order: &[String], probe: &dyn ProviderProbe) -> String {
    for name in order {
        if probe.is_available(name) {
            return name.clone();
        }
    }
    "cpu".into()
}

fn provider_compiled_and_available(name: &str) -> bool {
    match name {
        "cpu" => true,
        "cuda" => ort::ep::CUDA::is_available().unwrap_or(false),
        "directml" => {
            #[cfg(windows)]
            {
                ort::ep::DirectML::is_available().unwrap_or(false)
            }
            #[cfg(not(windows))]
            {
                false
            }
        }
        _ => false,
    }
}

fn log_cpu_fallback_once(reason: &str) {
    if !CPU_FALLBACK_LOGGED.swap(true, Ordering::SeqCst) {
        tracing::warn!("tracking detector falling back to CPU: {reason}");
    }
}

pub fn find_ort_dylib() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("ORT_DYLIB_PATH") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let names: &[&str] = if cfg!(windows) {
        &["onnxruntime.dll"]
    } else if cfg!(target_os = "macos") {
        &["libonnxruntime.dylib"]
    } else {
        &["libonnxruntime.so", "libonnxruntime.so.1"]
    };
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    dirs.push(PathBuf::from("."));
    for dir in dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn ensure_ort_env() -> Result<ort::environment::Environment, DetectorError> {
    if let Some(env) = ORT_ENV.get() {
        return Ok(env.clone());
    }
    let path = find_ort_dylib().ok_or_else(|| {
        DetectorError::RuntimeMissing(
            "onnxruntime shared library not found (set ORT_DYLIB_PATH)".into(),
        )
    })?;
    let builder =
        ort::init_from(&path).map_err(|e| DetectorError::RuntimeMissing(e.to_string()))?;
    let env = builder
        .build()
        .map_err(|e| DetectorError::RuntimeMissing(e.to_string()))?;
    let _ = ORT_ENV.set(env.clone());
    Ok(ORT_ENV.get().cloned().unwrap_or(env))
}

fn dispatch_for(name: &str) -> Option<ExecutionProviderDispatch> {
    match name {
        "cpu" => Some(ort::ep::CPU::default().build()),
        "cuda" => Some(ort::ep::CUDA::default().build().error_on_failure()),
        "directml" => {
            #[cfg(windows)]
            {
                Some(ort::ep::DirectML::default().build().error_on_failure())
            }
            #[cfg(not(windows))]
            {
                None
            }
        }
        _ => None,
    }
}

fn build_session(
    env: &ort::environment::Environment,
    model_path: &Path,
    provider: &str,
) -> Result<Session, DetectorError> {
    let mut builder = Session::builder(env).map_err(|e| DetectorError::Inference(e.to_string()))?;
    if let Some(ep) = dispatch_for(provider) {
        builder = builder
            .with_execution_providers([ep])
            .map_err(|e| DetectorError::Inference(e.to_string()))?;
    }
    builder
        .commit_from_file(model_path)
        .map_err(|e| DetectorError::Inference(e.to_string()))
}

pub struct OrtDetector {
    descriptor: ModelDescriptor,
    session: Session,
    input_name: String,
    provider: String,
    gpu_checked: bool,
    env: ort::environment::Environment,
    model_path: PathBuf,
}

impl OrtDetector {
    pub fn load(descriptor: ModelDescriptor, resources_dir: &Path) -> Result<Self, DetectorError> {
        let model_path = resolve_model_path(&descriptor, resources_dir)?;
        let env = ensure_ort_env()?;
        let requested = select_provider(&descriptor.execution_provider, &RuntimeProviderProbe);
        if requested
            != descriptor
                .execution_provider
                .first()
                .map(String::as_str)
                .unwrap_or("cpu")
            && requested == "cpu"
        {
            log_cpu_fallback_once(&format!(
                "requested {:?} but first available is cpu",
                descriptor.execution_provider
            ));
        }
        let (session, provider) = match build_session(&env, &model_path, &requested) {
            Ok(session) => (session, requested),
            Err(e) if requested != "cpu" => {
                log_cpu_fallback_once(&format!("{requested} session failed: {e}"));
                (build_session(&env, &model_path, "cpu")?, "cpu".into())
            }
            Err(e) => return Err(e),
        };
        let input_name = image_input_name(&session)?;
        let mut detector = Self {
            descriptor,
            session,
            input_name,
            provider,
            gpu_checked: false,
            env,
            model_path,
        };
        detector.first_load_gpu_check()?;
        tracing::info!(provider = detector.provider(), "OrtDetector session ready");
        Ok(detector)
    }

    fn first_load_gpu_check(&mut self) -> Result<(), DetectorError> {
        if self.gpu_checked || self.provider == "cpu" {
            self.gpu_checked = true;
            return Ok(());
        }
        self.gpu_checked = true;
        let dummy = Frame::solid(
            self.descriptor.input.width,
            self.descriptor.input.height,
            [114, 114, 114],
        );
        let gpu_boxes = self.detect_with_session(dummy.clone(), false)?;
        let mut cpu_session = match build_session(&self.env, &self.model_path, "cpu") {
            Ok(s) => s,
            Err(e) => {
                log_cpu_fallback_once(&format!("CPU sanity session failed: {e}"));
                return Ok(());
            }
        };
        let cpu_boxes = run_session(&mut cpu_session, &self.input_name, &self.descriptor, &dummy)?;
        if !detections_match(&gpu_boxes, &cpu_boxes, 0.05) {
            log_cpu_fallback_once(&format!(
                "{} output disagreed with CPU on first load",
                self.provider
            ));
            self.session = cpu_session;
            self.provider = "cpu".into();
        }
        Ok(())
    }

    fn detect_with_session(
        &mut self,
        frame: Frame,
        _log: bool,
    ) -> Result<Vec<Detection>, DetectorError> {
        run_session(
            &mut self.session,
            &self.input_name,
            &self.descriptor,
            &frame,
        )
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }
}

fn image_input_name(session: &Session) -> Result<String, DetectorError> {
    session
        .inputs()
        .iter()
        .find(|o| o.name() == "images" || o.name() == "data" || o.name() == "input")
        .or_else(|| session.inputs().first())
        .map(|o| o.name().to_string())
        .ok_or_else(|| DetectorError::Inference("model has no inputs".into()))
}

fn run_session(
    session: &mut Session,
    input_name: &str,
    desc: &ModelDescriptor,
    frame: &Frame,
) -> Result<Vec<Detection>, DetectorError> {
    let prep = preprocess(frame, desc)?;
    let tensor = Tensor::from_array((prep.shape.map(|d| d as i64), prep.tensor.into_boxed_slice()))
        .map_err(|e| DetectorError::Inference(e.to_string()))?;
    let outputs = session
        .run(ort::inputs![input_name => tensor])
        .map_err(|e| DetectorError::Inference(e.to_string()))?;
    let mut extracted = Vec::new();
    for (name, value) in outputs.iter() {
        let (shape, data) = value
            .try_extract_tensor::<f32>()
            .map_err(|e| DetectorError::Inference(e.to_string()))?;
        extracted.push(TensorOut {
            name: name.to_string(),
            shape: shape.iter().copied().collect(),
            data: data.to_vec(),
        });
    }
    let dets = decode(desc, &extracted, prep.meta)?;
    if !dets.is_empty() {
        tracing::debug!(
            count = dets.len(),
            "tracking detector produced bounding boxes"
        );
    }
    Ok(dets)
}

impl Detector for OrtDetector {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, DetectorError> {
        self.detect_with_session(frame.clone(), true)
    }
}

/// Decode path shared with tests that inject tensors (no runtime).
#[cfg(test)]
pub fn decode_with_descriptor(
    desc: &ModelDescriptor,
    frame: &Frame,
    outputs: &[TensorOut],
) -> Result<Vec<Detection>, DetectorError> {
    let prep = preprocess(frame, desc)?;
    decode(desc, outputs, prep.meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubProbe {
        available: &'static [&'static str],
    }

    impl ProviderProbe for StubProbe {
        fn is_available(&self, name: &str) -> bool {
            self.available.contains(&name)
        }
    }

    #[test]
    fn provider_fallback_to_cpu() {
        let order = vec!["directml".into(), "cuda".into(), "cpu".into()];
        let probe = StubProbe {
            available: &["cpu"],
        };
        assert_eq!(select_provider(&order, &probe), "cpu");

        let probe = StubProbe {
            available: &["cuda", "cpu"],
        };
        assert_eq!(select_provider(&order, &probe), "cuda");
    }
}
