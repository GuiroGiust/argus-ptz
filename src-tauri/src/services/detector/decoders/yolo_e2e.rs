//! NMS-free YOLO export: rows of `(x1, y1, x2, y2, score, class)`.

use super::{first_output, RawDet, TensorOut};
use crate::services::detector::descriptor::ModelDescriptor;
use crate::services::detector::DetectorError;

pub fn decode(desc: &ModelDescriptor, outputs: &[TensorOut]) -> Result<Vec<RawDet>, DetectorError> {
    let out = first_output(outputs)?;
    let (n, cols) = match out.shape.as_slice() {
        [n, c] if *n >= 0 && *c >= 0 => (*n as usize, *c as usize),
        [1, n, c] if *n >= 0 && *c >= 0 => (*n as usize, *c as usize),
        [n, c, _] if *n >= 0 && *c == 6 => (*n as usize, 6),
        other => {
            return Err(DetectorError::Inference(format!(
                "yolo_e2e unexpected shape {other:?}"
            )))
        }
    };
    if cols < 6 {
        return Err(DetectorError::Inference(format!(
            "yolo_e2e expected 6 columns, got {cols}"
        )));
    }
    let mut dets = Vec::new();
    for i in 0..n {
        let row = &out.data[i * cols..i * cols + 6];
        let score = if desc.decoder.logits {
            super::sigmoid(row[4])
        } else {
            row[4]
        };
        if score < desc.thresholds.confidence {
            continue;
        }
        let format = desc.decoder.box_format.as_deref().unwrap_or("xyxy_px");
        let (x1, y1, x2, y2) = box_to_xyxy(row, format, desc.input.width, desc.input.height);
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

fn box_to_xyxy(row: &[f32], format: &str, w: u32, h: u32) -> (f32, f32, f32, f32) {
    match format {
        "cxcywh_px" => {
            let (cx, cy, bw, bh) = (row[0], row[1], row[2], row[3]);
            (cx - bw * 0.5, cy - bh * 0.5, cx + bw * 0.5, cy + bh * 0.5)
        }
        "cxcywh_norm" => {
            let (cx, cy, bw, bh) = (row[0], row[1], row[2], row[3]);
            let pw = w as f32;
            let ph = h as f32;
            (
                (cx - bw * 0.5) * pw,
                (cy - bh * 0.5) * ph,
                (cx + bw * 0.5) * pw,
                (cy + bh * 0.5) * ph,
            )
        }
        _ => (row[0], row[1], row[2], row[3]),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{decode as decode_all, test_meta, TensorOut};
    use crate::services::detector::descriptor::parse_descriptor;

    #[test]
    fn decode_yolo_e2e_fixed_tensor() {
        let json = r#"{
          "id": "t",
          "backend": "onnx",
          "model_path": "models/x.onnx",
          "input": { "width": 64, "height": 64 },
          "decoder": { "kind": "yolo_e2e" },
          "classes": { "person_ids": [0], "keep_ids": [0], "num_classes": 80 },
          "thresholds": { "confidence": 0.5 },
          "execution_provider": ["cpu"]
        }"#;
        let desc = parse_descriptor(json).unwrap();
        let outputs = [TensorOut {
            name: "output".into(),
            shape: vec![1, 2, 6],
            data: vec![
                16.0, 8.0, 48.0, 40.0, 0.91, 0.0, // keep
                0.0, 0.0, 4.0, 4.0, 0.10, 0.0, // below threshold
            ],
        }];
        let dets = decode_all(&desc, &outputs, test_meta(64, 64, 64, 64)).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_id, 0);
        assert!((dets[0].confidence - 0.91).abs() < 1e-5);
        assert!((dets[0].bbox.x - 0.25).abs() < 1e-5);
        assert!((dets[0].bbox.y - 0.125).abs() < 1e-5);
        assert!((dets[0].bbox.w - 0.5).abs() < 1e-5);
        assert!((dets[0].bbox.h - 0.5).abs() < 1e-5);
    }
}
