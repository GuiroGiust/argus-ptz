//! Preset coordinate helpers: apply global pan/tilt/zoom offsets before dispatch.

/// Apply calibration offset to a stored preset position.
/// Values are clamped to [-1.0, 1.0] so transport absolute mapping stays valid.
pub fn apply_preset_offset(
    pan: f64,
    tilt: f64,
    zoom: f64,
    offset: (f64, f64, f64),
) -> (f64, f64, f64) {
    let (op, ot, oz) = offset;
    (
        (pan + op).clamp(-1.0, 1.0),
        (tilt + ot).clamp(-1.0, 1.0),
        (zoom + oz).clamp(-1.0, 1.0),
    )
}

/// Inverse of [`apply_preset_offset`] for saving: store a live absolute pose in the
/// offset frame, so recall (`stored + offset`) returns to the saved pose. Not clamped:
/// a pose near a limit with an opposite offset stores outside [-1, 1] and still recalls exactly.
pub fn preset_from_pose(
    pan: f64,
    tilt: f64,
    zoom: f64,
    offset: (f64, f64, f64),
) -> (f64, f64, f64) {
    let (op, ot, oz) = offset;
    (pan - op, tilt - ot, zoom - oz)
}

/// Offset change C_old -> C_new: rewrite a stored preset so it recalls to the same
/// physical spot (`stored + offset`). Equivalent to p + C_old - C_new, except the
/// physical spot is the clamped recall target. Returns (new stored, clamped) where
/// `clamped` is true if the old recall target was outside [-1, 1] on any axis.
pub fn rebase_preset(
    pan: f64,
    tilt: f64,
    zoom: f64,
    old: (f64, f64, f64),
    new: (f64, f64, f64),
) -> ((f64, f64, f64), bool) {
    let raw = (pan + old.0, tilt + old.1, zoom + old.2);
    let (ap, at, az) = apply_preset_offset(pan, tilt, zoom, old);
    let clamped = raw.0 != ap || raw.1 != at || raw.2 != az;
    let stored = preset_from_pose(ap, at, az, new);
    (stored, clamped)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;

    fn close(a: (f64, f64, f64), b: (f64, f64, f64)) -> bool {
        (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() < EPS && (a.2 - b.2).abs() < EPS
    }

    #[test]
    fn new_center_then_reset_recalls_saved_spot() {
        let q = (0.5, -0.2, 0.3);
        let c1 = (0.1, 0.05, 0.0);
        let s = preset_from_pose(q.0, q.1, q.2, c1);

        let c2 = (-0.3, 0.2, 0.1);
        let s2 = rebase_preset(s.0, s.1, s.2, c1, c2).0;
        assert!(close(apply_preset_offset(s2.0, s2.1, s2.2, c2), q));

        let s3 = rebase_preset(s2.0, s2.1, s2.2, c2, (0.0, 0.0, 0.0)).0;
        assert!(close(
            apply_preset_offset(s3.0, s3.1, s3.2, (0.0, 0.0, 0.0)),
            q
        ));
    }

    #[test]
    fn repeated_new_center_never_compounds() {
        let q = (0.5, -0.2, 0.3);
        let mut offset = (0.1, 0.05, 0.0);
        let mut stored = preset_from_pose(q.0, q.1, q.2, offset);

        let offsets = [
            (0.2, 0.1, 0.0),
            (-0.4, 0.3, 0.2),
            (0.25, -0.1, 0.0),
            (0.2, 0.1, 0.0),
        ];
        for next in offsets {
            stored = rebase_preset(stored.0, stored.1, stored.2, offset, next).0;
            assert!(close(
                apply_preset_offset(stored.0, stored.1, stored.2, next),
                q
            ));
            offset = next;
        }

        assert!(close(stored, preset_from_pose(q.0, q.1, q.2, offset)));
    }

    #[test]
    fn reset_at_zero_is_noop() {
        let s = (0.3, -0.4, 0.2);
        let (stored, clamped) = rebase_preset(s.0, s.1, s.2, (0.0, 0.0, 0.0), (0.0, 0.0, 0.0));
        assert_eq!(stored, s);
        assert!(!clamped);
    }

    #[test]
    fn rebase_clamps_out_of_range_recall() {
        let (stored, clamped) = rebase_preset(0.9, 0.0, 0.0, (0.5, 0.0, 0.0), (0.0, 0.0, 0.0));
        assert!((stored.0 - 1.0).abs() < EPS);
        assert!(clamped);
    }

    /// B-032: New Center at one pose, then 3 presets saved at different poses
    /// (one far from center). Every recall must land where its preset was saved,
    /// i.e. every preset gets the same offset back out.
    #[test]
    fn presets_saved_after_new_center_recall_where_saved() {
        let offset = (0.4, 0.1, 0.2); // New Center pose
        let saved_at = [(0.0, 0.0, 0.0), (-0.3, 0.25, 0.5), (0.95, -0.9, 0.9)];
        for (p, t, z) in saved_at {
            let (sp, st, sz) = preset_from_pose(p, t, z, offset);
            let (rp, rt, rz) = apply_preset_offset(sp, st, sz, offset);
            assert!((rp - p).abs() < EPS, "pan {p} recalled at {rp}");
            assert!((rt - t).abs() < EPS, "tilt {t} recalled at {rt}");
            assert!((rz - z).abs() < EPS, "zoom {z} recalled at {rz}");
        }
    }

    /// Presets saved before New Center all shift by the same offset (within range).
    #[test]
    fn new_center_shifts_every_preset_equally() {
        let saved = [(0.0, 0.0), (-0.3, 0.25), (0.5, -0.6)];
        let offset = (0.2, 0.1, 0.0);
        for (p, t) in saved {
            let (sp, st, _) = preset_from_pose(p, t, 0.0, (0.0, 0.0, 0.0));
            let (rp, rt, _) = apply_preset_offset(sp, st, 0.0, offset);
            assert!((rp - p - offset.0).abs() < EPS);
            assert!((rt - t - offset.1).abs() < EPS);
        }
    }

    #[test]
    fn offset_shifts_coordinates() {
        let (p, t, z) = apply_preset_offset(0.1, -0.2, 0.0, (0.05, 0.1, 0.2));
        assert!((p - 0.15).abs() < 1e-9);
        assert!((t - (-0.1)).abs() < 1e-9);
        assert!((z - 0.2).abs() < 1e-9);
    }

    #[test]
    fn offset_clamps_to_unit_range() {
        let (p, t, z) = apply_preset_offset(0.9, -0.9, 0.8, (0.5, -0.5, 0.5));
        assert!((p - 1.0).abs() < 1e-9);
        assert!((t - (-1.0)).abs() < 1e-9);
        assert!((z - 1.0).abs() < 1e-9);
    }

    #[test]
    fn zero_offset_is_identity() {
        let (p, t, z) = apply_preset_offset(0.3, 0.4, -0.5, (0.0, 0.0, 0.0));
        assert!((p - 0.3).abs() < 1e-9);
        assert!((t - 0.4).abs() < 1e-9);
        assert!((z - (-0.5)).abs() < 1e-9);
    }
}
