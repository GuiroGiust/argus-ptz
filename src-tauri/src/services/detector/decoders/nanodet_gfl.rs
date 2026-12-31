//! NanoDet-Plus GFL head: class scores + 4×(reg_max+1) distribution bins.

use super::{first_output, grid_centers, softmax, RawDet, TensorOut};
use crate::services::detector::descriptor::ModelDescriptor;
use crate::services::detector::DetectorError;

pub fn decode(desc: &ModelDescriptor, outputs: &[TensorOut]) -> Result<Vec<RawDet>, DetectorError> {
    let out = first_output(outputs)?;
    let (n, channels) = rows_cols(&out.shape)?;
    let num_classes = desc
        .decoder
        .num_classes
        .unwrap_or_else(|| desc.class_count()) as usize;
    let reg_max = desc.decoder.reg_max.unwrap_or(7) as usize;
    let bins = reg_max + 1;
    if channels < num_classes + 4 * bins {
        return Err(DetectorError::Inference(format!(
            "nanodet_gfl expected {} channels, got {channels}",
            num_classes + 4 * bins
        )));
    }
    let centers = grid_centers(
        desc.input.width,
        desc.input.height,
        &desc.decoder.strides,
        true,
    );
    if centers.len() != n {
        return Err(DetectorError::Inference(format!(
            "nanodet_gfl grid count {} != rows {n}",
            centers.len()
        )));
    }
    let cls_are_probs = if desc.decoder.logits {
        false
    } else {
        class_scores_look_like_probs(&out.data, n, channels, num_classes)
    };
    let mut dets = Vec::new();
    for i in 0..n {
        let row = &out.data[i * channels..(i + 1) * channels];
        let mut best_id = 0usize;
        let mut best = class_score(row[0], cls_are_probs);
        for (c, raw) in row.iter().enumerate().take(num_classes).skip(1) {
            let s = class_score(*raw, cls_are_probs);
            if s > best {
                best = s;
                best_id = c;
            }
        }
        if best < desc.thresholds.confidence {
            continue;
        }
        let mut dist = [0.0f32; 4];
        for (side, slot) in dist.iter_mut().enumerate() {
            let start = num_classes + side * bins;
            let prob = softmax(&row[start..start + bins]);
            *slot = prob
                .iter()
                .enumerate()
                .map(|(b, p)| b as f32 * *p)
                .sum::<f32>();
        }
        let (gx, gy, stride) = centers[i];
        let cx = gx * stride;
        let cy = gy * stride;
        dets.push(RawDet {
            x1: cx - dist[0] * stride,
            y1: cy - dist[1] * stride,
            x2: cx + dist[2] * stride,
            y2: cy + dist[3] * stride,
            class_id: best_id as u32,
            confidence: best,
        });
    }
    Ok(dets)
}

fn class_score(v: f32, already_prob: bool) -> f32 {
    if already_prob {
        v
    } else {
        super::sigmoid(v)
    }
}

fn class_scores_look_like_probs(
    data: &[f32],
    n: usize,
    channels: usize,
    num_classes: usize,
) -> bool {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for i in 0..n {
        for c in 0..num_classes {
            let v = data[i * channels + c];
            min = min.min(v);
            max = max.max(v);
        }
    }
    min >= 0.0 && max <= 1.0
}

fn rows_cols(shape: &[i64]) -> Result<(usize, usize), DetectorError> {
    match shape {
        [n, c] if *n >= 0 && *c >= 0 => Ok((*n as usize, *c as usize)),
        [1, n, c] if *n >= 0 && *c >= 0 => Ok((*n as usize, *c as usize)),
        other => Err(DetectorError::Inference(format!(
            "nanodet_gfl unexpected shape {other:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{decode as decode_all, test_meta, TensorOut};
    use crate::services::detector::descriptor::parse_descriptor;

    #[test]
    fn decode_nanodet_gfl_fixed_tensor() {
        let json = r#"{
          "id": "t",
          "backend": "onnx",
          "model_path": "models/x.onnx",
          "input": { "width": 32, "height": 32, "layout": "nchw", "color": "bgr", "resize": "stretch", "pad_value": 0, "scale": 1.0, "mean": [0,0,0], "std": [1,1,1] },
          "decoder": { "kind": "nanodet_gfl", "strides": [8, 16, 32], "nms_iou": 0.6, "num_classes": 2, "reg_max": 7 },
          "classes": { "person_ids": [0], "keep_ids": [0, 1], "num_classes": 2 },
          "thresholds": { "confidence": 0.5 },
          "execution_provider": ["cpu"]
        }"#;
        let desc = parse_descriptor(json).unwrap();
        // ceil(32/8)+ceil(32/16)+ceil(32/32) = 16+4+1 = 21; channels = 2 + 32 = 34
        let rows = 21;
        let cols = 34;
        let mut data = vec![0.0f32; rows * cols];
        // stride-8 cell (1,1) → index 5; center (8,8)
        let i = 5;
        let row = &mut data[i * cols..(i + 1) * cols];
        row[0] = 0.9;
        row[1] = 0.1;
        // DFL: put all mass on bin 1 for each side → distance 1 * stride 8 = 8
        for side in 0..4 {
            let start = 2 + side * 8;
            row[start + 1] = 40.0;
        }
        let outputs = [TensorOut {
            name: "output".into(),
            shape: vec![1, rows as i64, cols as i64],
            data,
        }];
        let dets = decode_all(&desc, &outputs, test_meta(32, 32, 32, 32)).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_id, 0);
        assert!((dets[0].confidence - 0.9).abs() < 1e-5);
        // xyxy (0,0)-(16,16) → 0,0,0.5,0.5
        assert!((dets[0].bbox.x - 0.0).abs() < 1e-4, "{:?}", dets[0].bbox);
        assert!((dets[0].bbox.w - 0.5).abs() < 1e-4);
        assert!((dets[0].bbox.h - 0.5).abs() < 1e-4);
    }
}
