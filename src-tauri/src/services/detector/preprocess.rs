//! Letterbox / stretch, color conversion, and normalization from a descriptor.

use super::descriptor::ModelDescriptor;
use super::{DetectorError, Frame, NormalizedBox};

/// How a source frame was fitted into the model input.
#[derive(Debug, Clone, Copy)]
pub struct ResizeMeta {
    pub src_w: u32,
    pub src_h: u32,
    pub dst_w: u32,
    pub dst_h: u32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub pad_x: f32,
    pub pad_y: f32,
}

#[derive(Debug, Clone)]
pub struct PreprocessOut {
    pub tensor: Vec<f32>,
    pub shape: [usize; 4],
    pub meta: ResizeMeta,
}

pub fn preprocess(frame: &Frame, desc: &ModelDescriptor) -> Result<PreprocessOut, DetectorError> {
    let dst_w = desc.input.width;
    let dst_h = desc.input.height;
    let (fitted, meta) = if desc.input.resize == "stretch" {
        stretch(frame, dst_w, dst_h)
    } else {
        letterbox(frame, dst_w, dst_h, desc.input.pad_value)
    };
    let mut pixels = fitted;
    if desc.input.color == "bgr" {
        for px in pixels.chunks_exact_mut(3) {
            px.swap(0, 2);
        }
    }
    let tensor = to_tensor(&pixels, dst_w, dst_h, desc);
    let shape = if desc.input.layout == "nhwc" {
        [1, dst_h as usize, dst_w as usize, 3]
    } else {
        [1, 3, dst_h as usize, dst_w as usize]
    };
    Ok(PreprocessOut {
        tensor,
        shape,
        meta,
    })
}

fn letterbox(frame: &Frame, dst_w: u32, dst_h: u32, pad: u8) -> (Vec<u8>, ResizeMeta) {
    let scale = (dst_w as f32 / frame.width as f32).min(dst_h as f32 / frame.height as f32);
    let new_w = ((frame.width as f32) * scale).round().max(1.0) as u32;
    let new_h = ((frame.height as f32) * scale).round().max(1.0) as u32;
    let resized = resize_rgb(&frame.rgb, frame.width, frame.height, new_w, new_h);
    let mut out = vec![pad; (dst_w * dst_h * 3) as usize];
    // YOLOX-style: content at the top-left, pad on the right/bottom.
    for y in 0..new_h.min(dst_h) {
        for x in 0..new_w.min(dst_w) {
            let si = ((y * new_w + x) * 3) as usize;
            let di = ((y * dst_w + x) * 3) as usize;
            out[di..di + 3].copy_from_slice(&resized[si..si + 3]);
        }
    }
    (
        out,
        ResizeMeta {
            src_w: frame.width,
            src_h: frame.height,
            dst_w,
            dst_h,
            scale_x: scale,
            scale_y: scale,
            pad_x: 0.0,
            pad_y: 0.0,
        },
    )
}

fn stretch(frame: &Frame, dst_w: u32, dst_h: u32) -> (Vec<u8>, ResizeMeta) {
    let resized = resize_rgb(&frame.rgb, frame.width, frame.height, dst_w, dst_h);
    (
        resized,
        ResizeMeta {
            src_w: frame.width,
            src_h: frame.height,
            dst_w,
            dst_h,
            scale_x: dst_w as f32 / frame.width as f32,
            scale_y: dst_h as f32 / frame.height as f32,
            pad_x: 0.0,
            pad_y: 0.0,
        },
    )
}

fn resize_rgb(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let mut dst = vec![0u8; (dw * dh * 3) as usize];
    for y in 0..dh {
        let fy = (y as f32 + 0.5) * (sh as f32 / dh as f32) - 0.5;
        let y0 = fy.floor().clamp(0.0, (sh - 1) as f32) as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = (fy - y0 as f32).clamp(0.0, 1.0);
        for x in 0..dw {
            let fx = (x as f32 + 0.5) * (sw as f32 / dw as f32) - 0.5;
            let x0 = fx.floor().clamp(0.0, (sw - 1) as f32) as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = (fx - x0 as f32).clamp(0.0, 1.0);
            for c in 0..3 {
                let p = |xx: u32, yy: u32| src[((yy * sw + xx) * 3 + c) as usize] as f32;
                let v = p(x0, y0) * (1.0 - wx) * (1.0 - wy)
                    + p(x1, y0) * wx * (1.0 - wy)
                    + p(x0, y1) * (1.0 - wx) * wy
                    + p(x1, y1) * wx * wy;
                dst[((y * dw + x) * 3 + c) as usize] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    dst
}

fn to_tensor(pixels: &[u8], w: u32, h: u32, desc: &ModelDescriptor) -> Vec<f32> {
    let mut out = vec![0.0f32; (w * h * 3) as usize];
    let scale = desc.input.scale;
    if desc.input.layout == "nhwc" {
        for i in 0..(w * h) as usize {
            for c in 0..3 {
                let v = pixels[i * 3 + c] as f32 * scale;
                out[i * 3 + c] = (v - desc.input.mean[c]) / desc.input.std[c];
            }
        }
    } else {
        let plane = (w * h) as usize;
        for y in 0..h as usize {
            for x in 0..w as usize {
                let i = y * w as usize + x;
                for c in 0..3 {
                    let v = pixels[i * 3 + c] as f32 * scale;
                    out[c * plane + i] = (v - desc.input.mean[c]) / desc.input.std[c];
                }
            }
        }
    }
    out
}

/// Map an input-pixel xyxy box back to a normalized source-frame box.
pub fn map_box_to_frame(x1: f32, y1: f32, x2: f32, y2: f32, meta: ResizeMeta) -> NormalizedBox {
    let sx = if meta.scale_x == 0.0 {
        1.0
    } else {
        meta.scale_x
    };
    let sy = if meta.scale_y == 0.0 {
        1.0
    } else {
        meta.scale_y
    };
    let fx1 = (x1 - meta.pad_x) / sx;
    let fy1 = (y1 - meta.pad_y) / sy;
    let fx2 = (x2 - meta.pad_x) / sx;
    let fy2 = (y2 - meta.pad_y) / sy;
    debug_assert!(meta.dst_w > 0 && meta.dst_h > 0);
    let fw = meta.src_w.max(1) as f32;
    let fh = meta.src_h.max(1) as f32;
    NormalizedBox {
        x: fx1 / fw,
        y: fy1 / fh,
        w: (fx2 - fx1) / fw,
        h: (fy2 - fy1) / fh,
    }
    .clamp()
}

/// Inverse of [`map_box_to_frame`] for tests that encode a known scene box.
#[cfg(test)]
pub fn map_box_to_input(bbox: NormalizedBox, meta: ResizeMeta) -> (f32, f32, f32, f32) {
    let fw = meta.src_w as f32;
    let fh = meta.src_h as f32;
    let x1 = bbox.x * fw * meta.scale_x + meta.pad_x;
    let y1 = bbox.y * fh * meta.scale_y + meta.pad_y;
    let x2 = (bbox.x + bbox.w) * fw * meta.scale_x + meta.pad_x;
    let y2 = (bbox.y + bbox.h) * fh * meta.scale_y + meta.pad_y;
    (x1, y1, x2, y2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::detector::descriptor::parse_descriptor;

    #[test]
    fn letterbox_maps_boxes_back_to_frame() {
        let json = std::fs::read_to_string(
            crate::services::detector::descriptor::shipped_tracking_dir().join("default.json"),
        )
        .unwrap();
        let mut desc = parse_descriptor(&json).unwrap();
        desc.input.width = 50;
        desc.input.height = 50;
        let frame = Frame::solid(100, 50, [10, 20, 30]);
        let prep = preprocess(&frame, &desc).unwrap();
        // 100x50 into 50x50: scale 0.5, content 50x25 at top-left.
        assert!((prep.meta.scale_x - 0.5).abs() < 1e-5);
        let mapped = map_box_to_frame(10.0, 5.0, 30.0, 15.0, prep.meta);
        assert!((mapped.x - 0.2).abs() < 1e-4, "x={}", mapped.x);
        assert!((mapped.y - 0.2).abs() < 1e-4, "y={}", mapped.y);
        assert!((mapped.w - 0.4).abs() < 1e-4, "w={}", mapped.w);
        assert!((mapped.h - 0.4).abs() < 1e-4, "h={}", mapped.h);

        let (x1, y1, x2, y2) = map_box_to_input(mapped, prep.meta);
        let back = map_box_to_frame(x1, y1, x2, y2, prep.meta);
        assert!((back.x - mapped.x).abs() < 1e-5);
        assert!((back.y - mapped.y).abs() < 1e-5);
        assert!((back.w - mapped.w).abs() < 1e-5);
        assert!((back.h - mapped.h).abs() < 1e-5);
    }
}
