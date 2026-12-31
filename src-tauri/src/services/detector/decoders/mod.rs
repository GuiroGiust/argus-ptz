//! Pluggable output decoders selected by descriptor `decoder.kind`.

pub mod detr_set;
pub mod nanodet_gfl;
pub mod yolo_anchor_free;
pub mod yolo_e2e;

use super::descriptor::ModelDescriptor;
use super::preprocess::{map_box_to_frame, ResizeMeta};
use super::{Detection, DetectorError};

/// Named tensor extracted from a session or a unit-test fixture.
#[derive(Debug, Clone)]
pub struct TensorOut {
    pub name: String,
    pub shape: Vec<i64>,
    pub data: Vec<f32>,
}

/// Detection in model-input pixel coordinates (xyxy).
#[derive(Debug, Clone, Copy)]
pub struct RawDet {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub class_id: u32,
    pub confidence: f32,
}

const MAX_TENSOR_DIM: i64 = 1_000_000;
const MAX_TENSOR_ELEMS: usize = 16_000_000;

/// Reject negative/huge dims and length mismatches before any decoder slices.
pub fn validate_tensor(t: &TensorOut) -> Result<(), DetectorError> {
    if t.shape.is_empty() {
        return Err(DetectorError::Inference(format!(
            "tensor '{}' has empty shape",
            t.name
        )));
    }
    let mut prod: usize = 1;
    for &dim in &t.shape {
        if dim < 0 {
            return Err(DetectorError::Inference(format!(
                "tensor '{}' has negative dim {dim}",
                t.name
            )));
        }
        if dim > MAX_TENSOR_DIM {
            return Err(DetectorError::Inference(format!(
                "tensor '{}' dim {dim} exceeds {MAX_TENSOR_DIM}",
                t.name
            )));
        }
        prod = prod.checked_mul(dim as usize).ok_or_else(|| {
            DetectorError::Inference(format!("tensor '{}' shape product overflow", t.name))
        })?;
        if prod > MAX_TENSOR_ELEMS {
            return Err(DetectorError::Inference(format!(
                "tensor '{}' has {prod} elements, max {MAX_TENSOR_ELEMS}",
                t.name
            )));
        }
    }
    if t.data.len() != prod {
        return Err(DetectorError::Inference(format!(
            "tensor '{}' len {} != shape product {prod}",
            t.name,
            t.data.len()
        )));
    }
    Ok(())
}

pub fn decode(
    desc: &ModelDescriptor,
    outputs: &[TensorOut],
    meta: ResizeMeta,
) -> Result<Vec<Detection>, DetectorError> {
    for out in outputs {
        validate_tensor(out)?;
    }
    let raw = match desc.decoder.kind.as_str() {
        "yolo_anchor_free" => yolo_anchor_free::decode(desc, outputs)?,
        "nanodet_gfl" => nanodet_gfl::decode(desc, outputs)?,
        "yolo_e2e" => yolo_e2e::decode(desc, outputs)?,
        "detr_set" => detr_set::decode(desc, outputs)?,
        other => {
            return Err(DetectorError::Descriptor(format!(
                "unknown decoder '{other}'"
            )))
        }
    };
    let mut dets: Vec<Detection> = raw
        .into_iter()
        .filter(|d| d.confidence >= desc.thresholds.confidence)
        .filter(|d| desc.keep_ids().contains(&d.class_id))
        .map(|d| Detection {
            bbox: map_box_to_frame(d.x1, d.y1, d.x2, d.y2, meta),
            class_id: d.class_id,
            confidence: d.confidence,
        })
        .collect();
    if needs_nms(&desc.decoder.kind) {
        dets = nms(dets, desc.decoder.nms_iou);
    }
    Ok(dets)
}

fn needs_nms(kind: &str) -> bool {
    matches!(kind, "yolo_anchor_free" | "nanodet_gfl")
}

pub fn nms(mut dets: Vec<Detection>, iou_thr: f32) -> Vec<Detection> {
    dets.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut keep = Vec::new();
    while let Some(best) = dets.first().cloned() {
        dets.remove(0);
        dets.retain(|d| d.class_id != best.class_id || iou(best.bbox, d.bbox) <= iou_thr);
        keep.push(best);
    }
    keep
}

fn iou(a: super::NormalizedBox, b: super::NormalizedBox) -> f32 {
    let ax2 = a.x + a.w;
    let ay2 = a.y + a.h;
    let bx2 = b.x + b.w;
    let by2 = b.y + b.h;
    let ix1 = a.x.max(b.x);
    let iy1 = a.y.max(b.y);
    let ix2 = ax2.min(bx2);
    let iy2 = ay2.min(by2);
    let iw = (ix2 - ix1).max(0.0);
    let ih = (iy2 - iy1).max(0.0);
    let inter = iw * ih;
    let union = a.w * a.h + b.w * b.h - inter;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

pub fn first_output(outputs: &[TensorOut]) -> Result<&TensorOut, DetectorError> {
    outputs
        .first()
        .ok_or_else(|| DetectorError::Inference("model returned no outputs".into()))
}

pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

pub fn softmax(xs: &[f32]) -> Vec<f32> {
    let max = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut ex: Vec<f32> = xs.iter().map(|x| (x - max).exp()).collect();
    let sum: f32 = ex.iter().sum::<f32>().max(1e-12);
    for v in &mut ex {
        *v /= sum;
    }
    ex
}

/// Grid cells for strides, row-major, matching YOLOX / NanoDet export order.
pub fn grid_centers(
    input_w: u32,
    input_h: u32,
    strides: &[u32],
    ceil: bool,
) -> Vec<(f32, f32, f32)> {
    let mut out = Vec::new();
    for &stride in strides {
        if stride == 0 {
            continue;
        }
        let (hs, ws) = if ceil {
            (input_h.div_ceil(stride), input_w.div_ceil(stride))
        } else {
            (input_h / stride, input_w / stride)
        };
        for gy in 0..hs {
            for gx in 0..ws {
                out.push((gx as f32, gy as f32, stride as f32));
            }
        }
    }
    out
}

/// Convert int64 labels (or other integer tensors) into the f32 decoder buffer.
pub fn tensor_from_i64(name: impl Into<String>, shape: Vec<i64>, data: &[i64]) -> TensorOut {
    TensorOut {
        name: name.into(),
        shape,
        data: data.iter().map(|v| *v as f32).collect(),
    }
}

#[cfg(test)]
pub(crate) fn test_meta(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> ResizeMeta {
    ResizeMeta {
        src_w,
        src_h,
        dst_w,
        dst_h,
        scale_x: dst_w as f32 / src_w as f32,
        scale_y: dst_h as f32 / src_h as f32,
        pad_x: 0.0,
        pad_y: 0.0,
    }
}

#[cfg(test)]
mod validate_tests {
    use super::*;
    use crate::services::detector::descriptor::parse_descriptor;

    #[test]
    fn decode_rejects_bad_tensor_shapes() {
        let desc = parse_descriptor(
            r#"{
              "id": "t",
              "backend": "onnx",
              "model_path": "models/x.onnx",
              "input": { "width": 8, "height": 8 },
              "decoder": { "kind": "yolo_e2e" },
              "classes": { "person_ids": [0], "keep_ids": [0], "num_classes": 80 },
              "thresholds": { "confidence": 0.5 },
              "execution_provider": ["cpu"]
            }"#,
        )
        .unwrap();
        let meta = test_meta(8, 8, 8, 8);

        let neg = [TensorOut {
            name: "output".into(),
            shape: vec![1, -1, 6],
            data: vec![0.0; 6],
        }];
        let err = decode(&desc, &neg, meta).unwrap_err().to_string();
        assert!(err.contains("negative"), "{err}");

        let mismatch = [TensorOut {
            name: "output".into(),
            shape: vec![1, 2, 6],
            data: vec![0.0; 6],
        }];
        let err = decode(&desc, &mismatch, meta).unwrap_err().to_string();
        assert!(err.contains("len"), "{err}");

        let huge = [TensorOut {
            name: "output".into(),
            shape: vec![2_000_000, 6],
            data: vec![],
        }];
        let err = decode(&desc, &huge, meta).unwrap_err().to_string();
        assert!(err.contains("exceeds") || err.contains("max"), "{err}");
    }

    #[test]
    fn nms_is_per_class() {
        let a = Detection {
            bbox: crate::services::detector::NormalizedBox {
                x: 0.1,
                y: 0.1,
                w: 0.4,
                h: 0.4,
            },
            class_id: 0,
            confidence: 0.9,
        };
        let b = Detection {
            bbox: a.bbox,
            class_id: 1,
            confidence: 0.8,
        };
        let kept = nms(vec![a.clone(), b.clone()], 0.45);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].class_id, 0);
        assert_eq!(kept[1].class_id, 1);
    }
}
