//! YOLOX-style raw head: `[cx, cy, w, h, obj, cls...]` with optional in-model decode.

use super::{first_output, grid_centers, RawDet, TensorOut};
use crate::services::detector::descriptor::ModelDescriptor;
use crate::services::detector::DetectorError;

pub fn decode(desc: &ModelDescriptor, outputs: &[TensorOut]) -> Result<Vec<RawDet>, DetectorError> {
    let out = first_output(outputs)?;
    let (n, stride_c) = rows_cols(&out.shape)?;
    let num_classes = desc
        .decoder
        .num_classes
        .unwrap_or_else(|| desc.class_count()) as usize;
    if stride_c < 5 + num_classes {
        return Err(DetectorError::Inference(format!(
            "yolo_anchor_free expected at least {} channels, got {stride_c}",
            5 + num_classes
        )));
    }
    let decoded = desc.decoder.decoded_in_model;
    let grids = if decoded {
        Vec::new()
    } else {
        grid_centers(
            desc.input.width,
            desc.input.height,
            &desc.decoder.strides,
            false,
        )
    };
    if !decoded && grids.len() != n {
        return Err(DetectorError::Inference(format!(
            "yolo_anchor_free grid count {} != rows {n}",
            grids.len()
        )));
    }
    let mut dets = Vec::new();
    for i in 0..n {
        let row = &out.data[i * stride_c..(i + 1) * stride_c];
        let obj = score_value(row[4], desc.decoder.logits);
        let mut best_id = 0usize;
        let mut best_cls = score_value(row[5], desc.decoder.logits);
        for (c, score) in row[5..5 + num_classes].iter().enumerate().skip(1) {
            let score = score_value(*score, desc.decoder.logits);
            if score > best_cls {
                best_cls = score;
                best_id = c;
            }
        }
        let conf = obj * best_cls;
        if conf < desc.thresholds.confidence {
            continue;
        }
        let (mut cx, mut cy, mut w, mut h) = (row[0], row[1], row[2], row[3]);
        if !decoded {
            let (gx, gy, stride) = grids[i];
            cx = (cx + gx) * stride;
            cy = (cy + gy) * stride;
            w = w.exp() * stride;
            h = h.exp() * stride;
        }
        dets.push(RawDet {
            x1: cx - w * 0.5,
            y1: cy - h * 0.5,
            x2: cx + w * 0.5,
            y2: cy + h * 0.5,
            class_id: best_id as u32,
            confidence: conf,
        });
    }
    Ok(dets)
}

fn score_value(v: f32, logits: bool) -> f32 {
    if logits {
        super::sigmoid(v)
    } else {
        v
    }
}

fn rows_cols(shape: &[i64]) -> Result<(usize, usize), DetectorError> {
    match shape {
        [n, c] if *n >= 0 && *c >= 0 => Ok((*n as usize, *c as usize)),
        [1, n, c] | [n, c, 1] if *n >= 0 && *c >= 0 => Ok((*n as usize, *c as usize)),
        other => Err(DetectorError::Inference(format!(
            "yolo_anchor_free unexpected shape {other:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{decode as decode_all, test_meta, TensorOut};
    use crate::services::detector::descriptor::parse_descriptor;

    fn tiny_desc() -> crate::services::detector::descriptor::ModelDescriptor {
        let json = r#"{
          "id": "t",
          "backend": "onnx",
          "model_path": "models/x.onnx",
          "input": { "width": 32, "height": 32, "layout": "nchw", "color": "bgr", "resize": "stretch", "pad_value": 114, "scale": 1.0, "mean": [0,0,0], "std": [1,1,1] },
          "decoder": { "kind": "yolo_anchor_free", "decoded_in_model": false, "strides": [8, 16, 32], "nms_iou": 0.45, "num_classes": 2 },
          "classes": { "person_ids": [0], "keep_ids": [0, 1], "num_classes": 2 },
          "thresholds": { "confidence": 0.5 },
          "execution_provider": ["cpu"]
        }"#;
        parse_descriptor(json).unwrap()
    }

    #[test]
    fn decode_yolo_anchor_free_fixed_tensor() {
        let desc = tiny_desc();
        // 32x32, strides 8/16/32 → 16+4+1 = 21 rows, 5+2 channels.
        let rows = 21;
        let cols = 7;
        let mut data = vec![0.0f32; rows * cols];
        // First stride-8 cell is (0,0). Put the hit on cell (1,1) → index 1*4+1 = 5.
        let i = 5;
        let row = &mut data[i * cols..(i + 1) * cols];
        // raw: cx=0, cy=0, w=0, h=0 → decoded center (8,8), size (8,8)
        row[0] = 0.0;
        row[1] = 0.0;
        row[2] = 0.0;
        row[3] = 0.0;
        row[4] = 0.9; // obj
        row[5] = 0.8; // class 0
        row[6] = 0.1;
        let outputs = [TensorOut {
            name: "output".into(),
            shape: vec![1, rows as i64, cols as i64],
            data,
        }];
        // stretch 32x32 frame so input pixels == frame pixels
        let meta = test_meta(32, 32, 32, 32);
        let dets = decode_all(&desc, &outputs, meta).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_id, 0);
        assert!((dets[0].confidence - 0.72).abs() < 1e-5);
        // box xyxy (4,4)-(12,12) → normalized 4/32=0.125, size 8/32=0.25
        assert!((dets[0].bbox.x - 0.125).abs() < 1e-4, "{:?}", dets[0].bbox);
        assert!((dets[0].bbox.y - 0.125).abs() < 1e-4);
        assert!((dets[0].bbox.w - 0.25).abs() < 1e-4);
        assert!((dets[0].bbox.h - 0.25).abs() < 1e-4);
    }
}
