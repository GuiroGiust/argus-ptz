//! ONNX Runtime detector (`ort`, load-dynamic) with execution-provider fallback.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use ort::ep::{ExecutionProvider, ExecutionProviderDispatch};
use ort::session::Session;
use ort::value::{Tensor, TensorElementType, ValueType};

use super::decoders::{decode, tensor_from_i64, TensorOut};
use super::descriptor::{resolve_model_path, ModelDescriptor};
use super::preprocess::preprocess;
use super::{Detection, Detector, DetectorError, Frame};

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

/// Available providers in descriptor order, then CPU if it was not already listed.
pub fn provider_fallback_order(order: &[String], probe: &dyn ProviderProbe) -> Vec<String> {
    let mut out = Vec::new();
    for name in order {
        if probe.is_available(name) && !out.iter().any(|n| n == name) {
            out.push(name.clone());
        }
    }
    if !out.iter().any(|n| n == "cpu") {
        out.push("cpu".into());
    }
    out
}

/// First available provider in `order`, else CPU. Unknown names are skipped.
#[cfg(test)]
pub fn select_provider(order: &[String], probe: &dyn ProviderProbe) -> String {
    provider_fallback_order(order, probe)
        .into_iter()
        .next()
        .unwrap_or_else(|| "cpu".into())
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
    env: ort::environment::Environment,
    model_path: PathBuf,
}

impl OrtDetector {
    pub fn load(descriptor: ModelDescriptor, resources_dir: &Path) -> Result<Self, DetectorError> {
        let model_path = resolve_model_path(&descriptor, resources_dir)?;
        let env = ensure_ort_env()?;
        let order = provider_fallback_order(&descriptor.execution_provider, &RuntimeProviderProbe);
        let mut last_err = None;
        for (idx, provider) in order.iter().enumerate() {
            match build_session(&env, &model_path, provider) {
                Ok(session) => {
                    let input_name = image_input_name(&session)?;
                    let mut detector = Self {
                        descriptor: descriptor.clone(),
                        session,
                        input_name,
                        provider: provider.clone(),
                        env: env.clone(),
                        model_path: model_path.clone(),
                    };
                    if provider != "cpu" {
                        match detector.gpu_matches_cpu() {
                            Ok(true) => {}
                            Ok(false) => {
                                log_cpu_fallback_once(&format!(
                                    "{provider} raw outputs disagreed with CPU"
                                ));
                                last_err = Some(DetectorError::Inference(format!(
                                    "{provider} parity check failed"
                                )));
                                continue;
                            }
                            Err(e) => {
                                log_cpu_fallback_once(&format!(
                                    "{provider} parity check failed: {e}"
                                ));
                                last_err = Some(e);
                                continue;
                            }
                        }
                    }
                    if idx > 0
                        || provider == "cpu" && order.first().map(String::as_str) != Some("cpu")
                    {
                        tracing::info!(
                            provider = provider.as_str(),
                            "OrtDetector selected provider"
                        );
                    }
                    tracing::info!(provider = detector.provider(), "OrtDetector session ready");
                    return Ok(detector);
                }
                Err(e) => {
                    if provider != "cpu" {
                        log_cpu_fallback_once(&format!("{provider} session failed: {e}"));
                    }
                    last_err = Some(e);
                }
            }
        }
        Err(last_err
            .unwrap_or_else(|| DetectorError::Inference("no execution provider succeeded".into())))
    }

    fn gpu_matches_cpu(&mut self) -> Result<bool, DetectorError> {
        let probe =
            synthetic_probe_frame(self.descriptor.input.width, self.descriptor.input.height);
        let gpu = run_session_tensors(
            &mut self.session,
            &self.input_name,
            &self.descriptor,
            &probe,
        )?;
        let mut cpu_session = build_session(&self.env, &self.model_path, "cpu")?;
        let cpu =
            run_session_tensors(&mut cpu_session, &self.input_name, &self.descriptor, &probe)?;
        Ok(tensors_match(&gpu, &cpu))
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }
}

/// Non-blank checker so GPU/CPU parity is not a trivial empty-score match.
pub fn synthetic_probe_frame(width: u32, height: u32) -> Frame {
    let w = width.max(8);
    let h = height.max(8);
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 3) as usize;
            let on = ((x / 4) + (y / 4)) % 2 == 0;
            rgb[i] = if on { 220 } else { 20 };
            rgb[i + 1] = ((x * 13 + y * 7) % 256) as u8;
            rgb[i + 2] = if on { 40 } else { 200 };
        }
    }
    Frame {
        width: w,
        height: h,
        rgb,
    }
}

/// Relative parity: `abs(gpu - cpu) <= 1e-2 + 1e-2 * |cpu|`.
/// Pixel-coordinate outputs would false-fail a fixed absolute tolerance.
pub fn tensors_match(gpu: &[TensorOut], cpu: &[TensorOut]) -> bool {
    if gpu.len() != cpu.len() {
        return false;
    }
    for (left, right) in gpu.iter().zip(cpu.iter()) {
        if left.shape != right.shape || left.data.len() != right.data.len() {
            return false;
        }
        for (g, c) in left.data.iter().zip(right.data.iter()) {
            let limit = 1e-2 + 1e-2 * c.abs();
            if (g - c).abs() > limit {
                return false;
            }
        }
    }
    true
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

fn extract_output(name: &str, value: &ort::value::DynValue) -> Result<TensorOut, DetectorError> {
    match value.dtype() {
        ValueType::Tensor {
            ty: TensorElementType::Float32,
            ..
        } => {
            let (shape, data) = value
                .try_extract_tensor::<f32>()
                .map_err(|e| DetectorError::Inference(e.to_string()))?;
            Ok(TensorOut {
                name: name.to_string(),
                shape: shape.iter().copied().collect(),
                data: data.to_vec(),
            })
        }
        ValueType::Tensor {
            ty: TensorElementType::Int64,
            ..
        } => {
            let (shape, data) = value
                .try_extract_tensor::<i64>()
                .map_err(|e| DetectorError::Inference(e.to_string()))?;
            Ok(tensor_from_i64(name, shape.iter().copied().collect(), data))
        }
        ValueType::Tensor {
            ty: TensorElementType::Int32,
            ..
        } => {
            let (shape, data) = value
                .try_extract_tensor::<i32>()
                .map_err(|e| DetectorError::Inference(e.to_string()))?;
            let widened: Vec<i64> = data.iter().map(|v| i64::from(*v)).collect();
            Ok(tensor_from_i64(
                name,
                shape.iter().copied().collect(),
                &widened,
            ))
        }
        other => Err(DetectorError::Inference(format!(
            "unsupported output dtype for '{name}': {other:?}"
        ))),
    }
}

fn run_session_tensors(
    session: &mut Session,
    input_name: &str,
    desc: &ModelDescriptor,
    frame: &Frame,
) -> Result<Vec<TensorOut>, DetectorError> {
    let prep = preprocess(frame, desc)?;
    let tensor = Tensor::from_array((prep.shape.map(|d| d as i64), prep.tensor.into_boxed_slice()))
        .map_err(|e| DetectorError::Inference(e.to_string()))?;
    let outputs = session
        .run(ort::inputs![input_name => tensor])
        .map_err(|e| DetectorError::Inference(e.to_string()))?;
    let mut extracted = Vec::new();
    for (name, value) in outputs {
        extracted.push(extract_output(name, &value)?);
    }
    Ok(extracted)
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
    for (name, value) in outputs {
        extracted.push(extract_output(name, &value)?);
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
        run_session(&mut self.session, &self.input_name, &self.descriptor, frame)
    }

    fn provider_name(&self) -> &str {
        self.provider()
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

/// Stubbed provider walk used by tests: session/parity failures advance to the next provider.
#[cfg(test)]
pub fn simulate_provider_fallback(
    order: &[String],
    probe: &dyn ProviderProbe,
    mut attempt: impl FnMut(&str) -> Result<(), &'static str>,
) -> String {
    for name in provider_fallback_order(order, probe) {
        if attempt(&name).is_ok() {
            return name;
        }
    }
    "cpu".into()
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

    #[test]
    fn provider_fallback_order_tries_remaining_then_cpu() {
        let order = vec!["directml".into(), "cuda".into(), "cpu".into()];
        let probe = StubProbe {
            available: &["directml", "cuda", "cpu"],
        };
        assert_eq!(
            provider_fallback_order(&order, &probe),
            vec!["directml", "cuda", "cpu"]
        );

        let chosen = simulate_provider_fallback(&order, &probe, |name| match name {
            "directml" => Err("session failed"),
            "cuda" => Err("parity failed"),
            _ => Ok(()),
        });
        assert_eq!(chosen, "cpu");

        let chosen = simulate_provider_fallback(&order, &probe, |name| match name {
            "directml" => Err("parity failed"),
            _ => Ok(()),
        });
        assert_eq!(chosen, "cuda");
    }

    #[test]
    fn synthetic_probe_is_not_blank_and_tensors_compare() {
        let frame = synthetic_probe_frame(16, 16);
        assert!(frame.rgb.iter().any(|v| *v != frame.rgb[0]));
        let a = [TensorOut {
            name: "out".into(),
            shape: vec![1, 2],
            data: vec![0.1, 0.2],
        }];
        let b = [TensorOut {
            name: "out".into(),
            shape: vec![1, 2],
            data: vec![0.11, 0.2],
        }];
        assert!(tensors_match(&b, &a));
        let far = [TensorOut {
            name: "out".into(),
            shape: vec![1, 2],
            data: vec![0.5, 0.2],
        }];
        assert!(!tensors_match(&far, &a));
        let cpu_px = [TensorOut {
            name: "boxes".into(),
            shape: vec![1, 1],
            data: vec![320.0],
        }];
        let gpu_px = [TensorOut {
            name: "boxes".into(),
            shape: vec![1, 1],
            data: vec![322.0],
        }];
        assert!(
            tensors_match(&gpu_px, &cpu_px),
            "pixel-coordinate drift within 1% must pass"
        );
        let gpu_px_far = [TensorOut {
            name: "boxes".into(),
            shape: vec![1, 1],
            data: vec![330.0],
        }];
        assert!(!tensors_match(&gpu_px_far, &cpu_px));
    }
}
