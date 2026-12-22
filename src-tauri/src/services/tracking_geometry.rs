//! Standalone bounding-box math for EPIC-006 multi-person tracking.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Tightest box enclosing every input box; `None` for an empty slice.
pub fn union_box(boxes: &[BoundingBox]) -> Option<BoundingBox> {
    let (first, rest) = boxes.split_first()?;
    let mut min_x = first.x;
    let mut min_y = first.y;
    let mut max_x = first.x + first.w;
    let mut max_y = first.y + first.h;
    for b in rest {
        min_x = min_x.min(b.x);
        min_y = min_y.min(b.y);
        max_x = max_x.max(b.x + b.w);
        max_y = max_y.max(b.y + b.h);
    }
    Some(BoundingBox {
        x: min_x,
        y: min_y,
        w: max_x - min_x,
        h: max_y - min_y,
    })
}

/// Box-center offset from the frame center, normalized to `[-1.0, 1.0]`.
/// Right and down of center are positive. Invalid frame sizes give `(0.0, 0.0)`.
pub fn center_offset(b: BoundingBox, frame_w: f32, frame_h: f32) -> (f32, f32) {
    if frame_w <= 0.0 || frame_h <= 0.0 || !frame_w.is_finite() || !frame_h.is_finite() {
        return (0.0, 0.0);
    }
    let half_w = frame_w * 0.5;
    let half_h = frame_h * 0.5;
    let dx = (b.x + b.w * 0.5 - half_w) / half_w;
    let dy = (b.y + b.h * 0.5 - half_h) / half_h;
    if !dx.is_finite() || !dy.is_finite() {
        return (0.0, 0.0);
    }
    (dx.clamp(-1.0, 1.0), dy.clamp(-1.0, 1.0))
}

// Standalone until EPIC-006 tracking wires it in; keeps the items live without a lint suppression.
const _: fn(&[BoundingBox]) -> Option<BoundingBox> = union_box;
const _: fn(BoundingBox, f32, f32) -> (f32, f32) = center_offset;

#[cfg(test)]
mod tests {
    use super::*;

    fn bb(x: f32, y: f32, w: f32, h: f32) -> BoundingBox {
        BoundingBox { x, y, w, h }
    }

    #[test]
    fn union_of_empty_is_none() {
        assert_eq!(union_box(&[]), None);
    }

    #[test]
    fn union_of_one_box_is_itself() {
        let b = bb(3.0, 4.0, 10.0, 20.0);
        assert_eq!(union_box(&[b]), Some(b));
    }

    #[test]
    fn union_encloses_all_boxes() {
        let u = union_box(&[bb(0.0, 0.0, 10.0, 10.0), bb(20.0, 5.0, 10.0, 30.0), bb(-5.0, 2.0, 3.0, 3.0)]);
        assert_eq!(u, Some(bb(-5.0, 0.0, 35.0, 35.0)));
    }

    #[test]
    fn center_offset_is_zero_when_centered() {
        assert_eq!(center_offset(bb(40.0, 20.0, 20.0, 10.0), 100.0, 50.0), (0.0, 0.0));
    }

    #[test]
    fn center_offset_sign_follows_side() {
        let (rx, _) = center_offset(bb(70.0, 20.0, 10.0, 10.0), 100.0, 50.0);
        let (lx, _) = center_offset(bb(20.0, 20.0, 10.0, 10.0), 100.0, 50.0);
        let (_, dy_down) = center_offset(bb(45.0, 35.0, 10.0, 10.0), 100.0, 50.0);
        let (_, dy_up) = center_offset(bb(45.0, 5.0, 10.0, 10.0), 100.0, 50.0);
        assert!((rx - 0.5).abs() < 1e-6, "rx={rx}");
        assert!((lx + 0.5).abs() < 1e-6, "lx={lx}");
        assert!((dy_down - 0.6).abs() < 1e-6, "dy_down={dy_down}");
        assert!((dy_up + 0.6).abs() < 1e-6, "dy_up={dy_up}");
    }

    #[test]
    fn center_offset_clamps_to_unit_range() {
        assert_eq!(center_offset(bb(200.0, -100.0, 10.0, 10.0), 100.0, 50.0), (1.0, -1.0));
    }

    #[test]
    fn center_offset_non_positive_frame_is_zero() {
        assert_eq!(center_offset(bb(1.0, 1.0, 1.0, 1.0), 0.0, 50.0), (0.0, 0.0));
        assert_eq!(center_offset(bb(1.0, 1.0, 1.0, 1.0), 100.0, -5.0), (0.0, 0.0));
        assert_eq!(center_offset(bb(1.0, 1.0, 1.0, 1.0), f32::NAN, 50.0), (0.0, 0.0));
    }
}
