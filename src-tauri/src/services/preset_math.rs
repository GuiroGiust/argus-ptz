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

/// One recall rule for every path (UI Go, controller Preset Load N, patrol): a stored
/// preset is relative to the center, so the target is `stored + offset` (clamped), and a
/// software preset row is always sent as absolute pan/tilt/zoom. On OBSBOT a focus of 1..8
/// means "hardware Tiny slot" (TriggerPreset), which ignores the center, so it is zeroed.
/// Returns (pan, tilt, zoom, focus) for `CameraTransport::recall_preset`.
pub fn recall_command(
    stored: (f64, f64, f64),
    focus: f64,
    offset: (f64, f64, f64),
    obsbot: bool,
) -> (f64, f64, f64, f64) {
    let (pan, tilt, zoom) = apply_preset_offset(stored.0, stored.1, stored.2, offset);
    (pan, tilt, zoom, if obsbot { 0.0 } else { focus })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;

    fn close(a: (f64, f64, f64), b: (f64, f64, f64)) -> bool {
        (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() < EPS && (a.2 - b.2).abs() < EPS
    }

    /// PRESET-CENTER-MODEL: presets move with the center. Save P at C1, New Center to C2:
    /// target = P_rel + C2 (moved by C2 - C1). Reset: target = P_rel.
    #[test]
    fn presets_move_with_center_on_new_center_and_reset() {
        let q = (0.2, -0.1, 0.3);
        let c1 = (0.1, 0.05, 0.0);
        let rel = preset_from_pose(q.0, q.1, q.2, c1);
        let c2 = (-0.3, 0.2, 0.1);
        let (p, t, z, _) = recall_command(rel, 0.0, c2, true);
        assert!(close((p, t, z), (rel.0 + c2.0, rel.1 + c2.1, rel.2 + c2.2)));
        assert!(close(
            (p - q.0, t - q.1, z - q.2),
            (c2.0 - c1.0, c2.1 - c1.1, c2.2 - c1.2)
        ));
        let (p, t, z, _) = recall_command(rel, 0.0, (0.0, 0.0, 0.0), true);
        assert!(close((p, t, z), rel));
    }

    /// PRESET-CONTROLLER-VS-UI: an OBSBOT software row never recalls as a hw slot, at any
    /// offset (zero offset was the bug: TriggerPreset slot N-1 instead of stored + offset).
    #[test]
    fn obsbot_software_row_never_uses_hw_slot() {
        for offset in [(0.0, 0.0, 0.0), (0.2, 0.1, 0.0)] {
            for focus in [0.0, 1.0, 3.0, 8.0] {
                assert_eq!(recall_command((0.1, 0.1, 0.1), focus, offset, true).3, 0.0);
            }
        }
        assert_eq!(
            recall_command((0.1, 0.1, 0.1), 3.0, (0.0, 0.0, 0.0), false).3,
            3.0
        );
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
