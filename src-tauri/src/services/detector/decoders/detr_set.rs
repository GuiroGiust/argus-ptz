//! DETR-style set output: boxes, scores, labels (separate tensors or packed rows).

use super::{RawDet, TensorOut};
use crate::services::detector::descriptor::ModelDescriptor;
use crate::services::detector::DetectorError;

pub fn decode(desc: &ModelDescriptor, outputs: &[TensorOut]) -> Result<Vec<RawDet>, DetectorError> {
    if outputs.len() >= 3 {
        return decode_triplet(desc, outputs);
    }
    if outputs.len() == 1 {
        return decode_packed(desc, &outputs[0]);
    }
    Err(DetectorError::Inference(
        "detr_set expects labels/boxes/scores outputs".into(),
    ))
}

fn decode_triplet(
    desc: &ModelDescriptor,
    outputs: &[TensorOut],
) -> Result<Vec<RawDet>, DetectorError> {
    let boxes = find(outputs, &["boxes", "pred_boxes", "dets"]).unwrap_or(&outputs[0]);
    let scores = find(outputs, &["scores", "pred_scores", "logits"]).unwrap_or(&outputs[1]);
    let labels = find(outputs, &["labels", "pred_labels"]).unwrap_or(&outputs[2]);
    let n = num_queries(&boxes.shape)?;
    if scores.data.len() < n || labels.data.len() < n || boxes.data.len() < n * 4 {
        return Err(DetectorError::Inference(
            "detr_set tensor lengths do not match query count".into(),
        ));
    }
    let format = desc.decoder.box_format.as_deref().unwrap_or("cxcywh_norm");
    let mut dets = Vec::new();
    for i in 0..n {
        let score = if desc.decoder.logits {
            super::sigmoid(scores.data[i])
        } else {
            scores.data[i]
        };
        if score < desc.thresholds.confidence {
            continue;
        }
        let b = &boxes.data[i * 4..i * 4 + 4];
        let (x1, y1, x2, y2) = to_xyxy(b, format, desc.input.width, desc.input.height);
        dets.push(RawDet {
            x1,
            y1,
            x2,
            y2,
            class_id: labels.data[i].round().max(0.0) as u32,
            confidence: score,
        });
    }
    Ok(dets)
}

fn decode_packed(desc: &ModelDescriptor, out: &TensorOut) -> Result<Vec<RawDet>, DetectorError> {
    let (n, cols) = match out.shape.as_slice() {
        [n, c] if *n >= 0 && *c >= 0 => (*n as usize, *c as usize),
        [1, n, c] if *n >= 0 && *c >= 0 => (*n as usize, *c as usize),
        other => {
            return Err(DetectorError::Inference(format!(
                "detr_set packed unexpected shape {other:?}"
            )))
        }
    };
    if cols < 6 {
        return Err(DetectorError::Inference(
            "detr_set packed rows need at least 6 values".into(),
        ));
    }
    let format = desc.decoder.box_format.as_deref().unwrap_or("cxcywh_norm");
    let mut dets = Vec::new();
    for i in 0..n {
        let row = &out.data[i * cols..(i + 1) * cols];
        let score = row[4];
        if score < desc.thresholds.confidence {
            continue;
        }
        let (x1, y1, x2, y2) = to_xyxy(&row[0..4], format, desc.input.width, desc.input.height);
        dets.push(RawDet {
            x1,
            y1,
            x2,
            y2,
            class_id: row[5].round().max(0.0) as u32,
            confidence: score,
        });
    }
    Ok(dets)
}

fn find<'a>(outputs: &'a [TensorOut], names: &[&str]) -> Option<&'a TensorOut> {
    outputs.iter().find(|o| {
        names
            .iter()
            .any(|n| o.name.eq_ignore_ascii_case(n) || o.name.to_ascii_lowercase().contains(n))
    })
}

fn num_queries(shape: &[i64]) -> Result<usize, DetectorError> {
    match shape {
        [n, 4] if *n >= 0 => Ok(*n as usize),
        [1, n, 4] if *n >= 0 => Ok(*n as usize),
        other => Err(DetectorError::Inference(format!(
            "detr_set boxes shape {other:?}"
        ))),
    }
}

fn to_xyxy(b: &[f32], format: &str, w: u32, h: u32) -> (f32, f32, f32, f32) {
    match format {
        "xyxy_px" => (b[0], b[1], b[2], b[3]),
        "cxcywh_px" => {
            let (cx, cy, bw, bh) = (b[0], b[1], b[2], b[3]);
            (cx - bw * 0.5, cy - bh * 0.5, cx + bw * 0.5, cy + bh * 0.5)
        }
        _ => {
            // cxcywh normalized to the model input
            let (cx, cy, bw, bh) = (b[0], b[1], b[2], b[3]);
            let pw = w as f32;
            let ph = h as f32;
            (
                (cx - bw * 0.5) * pw,
                (cy - bh * 0.5) * ph,
                (cx + bw * 0.5) * pw,
                (cy + bh * 0.5) * ph,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{decode as decode_all, tensor_from_i64, test_meta, TensorOut};
    use crate::services::detector::descriptor::parse_descriptor;

    #[test]
    fn decode_detr_set_fixed_tensor() {
        let json = r#"{
          "id": "t",
          "backend": "onnx",
          "model_path": "models/x.onnx",
          "input": { "width": 100, "height": 100 },
          "decoder": { "kind": "detr_set", "box_format": "cxcywh_norm" },
          "classes": { "person_ids": [0], "keep_ids": [0, 1], "num_classes": 91 },
          "thresholds": { "confidence": 0.5 },
          "execution_provider": ["cpu"]
        }"#;
        let desc = parse_descriptor(json).unwrap();
        let outputs = [
            TensorOut {
                name: "boxes".into(),
                shape: vec![1, 2, 4],
                data: vec![0.5, 0.5, 0.4, 0.2, 0.1, 0.1, 0.05, 0.05],
            },
            TensorOut {
                name: "scores".into(),
                shape: vec![1, 2],
                data: vec![0.88, 0.2],
            },
            TensorOut {
                name: "labels".into(),
                shape: vec![1, 2],
                data: vec![1.0, 0.0],
            },
        ];
        let dets = decode_all(&desc, &outputs, test_meta(100, 100, 100, 100)).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_id, 1);
        assert!((dets[0].confidence - 0.88).abs() < 1e-5);
        // cxcywh 0.5,0.5,0.4,0.2 → xyxy 0.3,0.4,0.7,0.6
        assert!((dets[0].bbox.x - 0.3).abs() < 1e-5, "{:?}", dets[0].bbox);
        assert!((dets[0].bbox.y - 0.4).abs() < 1e-5);
        assert!((dets[0].bbox.w - 0.4).abs() < 1e-5);
        assert!((dets[0].bbox.h - 0.2).abs() < 1e-5);
    }

    #[test]
    fn detr_set_reads_int64_labels() {
        let json = r#"{
          "id": "t",
          "backend": "onnx",
          "model_path": "models/x.onnx",
          "input": { "width": 100, "height": 100 },
          "decoder": { "kind": "detr_set", "box_format": "cxcywh_norm" },
          "classes": { "person_ids": [0], "keep_ids": [0, 1], "num_classes": 91 },
          "thresholds": { "confidence": 0.5 },
          "execution_provider": ["cpu"]
        }"#;
        let desc = parse_descriptor(json).unwrap();
        let outputs = [
            TensorOut {
                name: "boxes".into(),
                shape: vec![1, 1, 4],
                data: vec![0.5, 0.5, 0.4, 0.2],
            },
            TensorOut {
                name: "scores".into(),
                shape: vec![1, 1],
                data: vec![0.88],
            },
            tensor_from_i64("labels", vec![1, 1], &[1]),
        ];
        let dets = decode_all(&desc, &outputs, test_meta(100, 100, 100, 100)).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_id, 1);
    }
}
