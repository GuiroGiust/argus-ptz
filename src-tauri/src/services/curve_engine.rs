use crate::models::{BezierParams, CurveType};

pub fn apply_curve(input: f64, curve: CurveType, bezier: BezierParams) -> f64 {
    let input = input.clamp(-1.0, 1.0);
    match curve {
        CurveType::Linear => input,
        CurveType::Exponential => {
            let sign = input.signum();
            sign * input.abs().powf(1.5)
        }
        CurveType::Bezier => {
            let sign = input.signum();
            let t = input.abs();
            let value = evaluate_bezier(t, &bezier);
            sign * value
        }
    }
}

pub fn evaluate_bezier(t: f64, bezier: &BezierParams) -> f64 {
    let t = t.clamp(0.0, 1.0);

    let p0x = 0.0;
    let p0y = 0.0;
    let p1x = bezier.x1;
    let p1y = bezier.y1;
    let p2x = bezier.x2;
    let p2y = bezier.y2;
    let p3x = 1.0;
    let p3y = 1.0;

    let mt = 1.0 - t;
    let mt2 = mt * mt;
    let mt3 = mt2 * mt;
    let t2 = t * t;
    let t3 = t2 * t;

    let x = mt3 * p0x + 3.0 * mt2 * t * p1x + 3.0 * mt * t2 * p2x + t3 * p3x;
    let y = mt3 * p0y + 3.0 * mt2 * t * p1y + 3.0 * mt * t2 * p2y + t3 * p3y;

    if !is_monotonic(bezier) {
        tracing::warn!("Bezier curve is not monotonic — falling back to linear");
        return t;
    }

    if x == 0.0 {
        return 0.0;
    }

    y / x * t
}

fn is_monotonic(bezier: &BezierParams) -> bool {
    let mid_x = (bezier.x1 + bezier.x2) / 2.0;
    (0.0..=1.0).contains(&mid_x)
        && (0.0..=1.0).contains(&bezier.x1)
        && (0.0..=1.0).contains(&bezier.x2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_approx(a: f64, b: f64) {
        assert!(
            (a - b).abs() < 1e-4,
            "expected {b}, got {a}"
        );
    }

    fn default_bezier() -> BezierParams {
        BezierParams::default()
    }

    #[test]
    fn linear_zero() {
        assert_eq!(apply_curve(0.0, CurveType::Linear, default_bezier()), 0.0);
    }

    #[test]
    fn linear_half() {
        assert_eq!(apply_curve(0.5, CurveType::Linear, default_bezier()), 0.5);
    }

    #[test]
    fn linear_neg() {
        assert_eq!(apply_curve(-0.5, CurveType::Linear, default_bezier()), -0.5);
    }

    #[test]
    fn linear_one() {
        assert_eq!(apply_curve(1.0, CurveType::Linear, default_bezier()), 1.0);
    }

    #[test]
    fn linear_neg_one() {
        assert_eq!(apply_curve(-1.0, CurveType::Linear, default_bezier()), -1.0);
    }

    #[test]
    fn exp_zero() {
        assert_eq!(apply_curve(0.0, CurveType::Exponential, default_bezier()), 0.0);
    }

    #[test]
    fn exp_half() {
        let result = apply_curve(0.5, CurveType::Exponential, default_bezier());
        assert_approx(result, 0.5_f64.powf(1.5));
    }

    #[test]
    fn exp_one() {
        assert_eq!(apply_curve(1.0, CurveType::Exponential, default_bezier()), 1.0);
    }

    #[test]
    fn exp_neg() {
        let result = apply_curve(-0.5, CurveType::Exponential, default_bezier());
        assert_approx(result, -(0.5_f64.powf(1.5)));
    }

    #[test]
    fn exp_neg_one() {
        assert_eq!(apply_curve(-1.0, CurveType::Exponential, default_bezier()), -1.0);
    }

    #[test]
    fn bezier_zero() {
        assert_eq!(apply_curve(0.0, CurveType::Bezier, default_bezier()), 0.0);
    }

    #[test]
    fn bezier_one() {
        assert_approx(apply_curve(1.0, CurveType::Bezier, default_bezier()), 1.0);
    }

    #[test]
    fn bezier_neg() {
        assert_approx(apply_curve(-0.8, CurveType::Bezier, default_bezier()), -0.8);
    }

    #[test]
    fn bezier_custom() {
        let bezier = BezierParams { x1: 0.25, y1: 0.1, x2: 0.75, y2: 0.9 };
        let result = apply_curve(0.5, CurveType::Bezier, bezier);
        assert!(result > 0.0 && result < 1.0);
    }

    #[test]
    fn evaluate_bezier_identity() {
        let bezier = BezierParams::default();
        assert_approx(evaluate_bezier(0.0, &bezier), 0.0);
        assert_approx(evaluate_bezier(0.5, &bezier), 0.5);
        assert_approx(evaluate_bezier(1.0, &bezier), 1.0);
    }

    #[test]
    fn evaluate_bezier_clamped() {
        let bezier = BezierParams::default();
        assert_approx(evaluate_bezier(-0.1, &bezier), 0.0);
        assert_approx(evaluate_bezier(1.5, &bezier), 1.0);
    }

    #[test]
    fn bezier_nonmonotonic_falls_back() {
        // Same handles as src/lib/bezier-math.test.ts: x outside [0, 1] is non-monotonic.
        let non_monotonic = BezierParams { x1: -0.1, y1: 0.0, x2: 1.0, y2: 1.0 };
        assert!(!is_monotonic(&non_monotonic));
        assert_approx(evaluate_bezier(0.25, &non_monotonic), 0.25);
        assert_approx(evaluate_bezier(0.5, &non_monotonic), 0.5);
        assert_approx(apply_curve(0.5, CurveType::Bezier, non_monotonic.clone()), 0.5);
        assert_approx(apply_curve(-0.5, CurveType::Bezier, non_monotonic), -0.5);

        let second_non_monotonic = BezierParams { x1: 0.0, y1: 0.0, x2: 1.5, y2: 1.0 };
        assert!(!is_monotonic(&second_non_monotonic));
        assert_approx(evaluate_bezier(0.5, &second_non_monotonic), 0.5);
        assert_approx(apply_curve(0.5, CurveType::Bezier, second_non_monotonic), 0.5);
    }

    #[test]
    fn input_clamped() {
        assert_eq!(apply_curve(2.0, CurveType::Linear, default_bezier()), 1.0);
        assert_eq!(apply_curve(-2.0, CurveType::Linear, default_bezier()), -1.0);
    }

    #[test]
    fn is_monotonic_positive() {
        let bezier = BezierParams::default();
        assert!(is_monotonic(&bezier));
    }

    #[test]
    fn is_monotonic_x1_out_of_range() {
        let bezier = BezierParams { x1: -0.1, y1: 0.0, x2: 1.0, y2: 1.0 };
        assert!(!is_monotonic(&bezier));
    }

    #[test]
    fn is_monotonic_x2_out_of_range() {
        let bezier = BezierParams { x1: 0.0, y1: 0.0, x2: 1.5, y2: 1.0 };
        assert!(!is_monotonic(&bezier));
    }
}
