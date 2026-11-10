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

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;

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
