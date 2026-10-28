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

#[cfg(test)]
mod tests {
    use super::*;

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
