//! Standalone PID controller for axis error correction.

#[derive(Debug, Clone, PartialEq)]
pub struct PidController {
    pub kp: f64,
    pub ki: f64,
    pub kd: f64,
    pub dead_band: f64,
    pub min_output: f64,
    pub max_output: f64,
    integral: f64,
    last_error: Option<f64>,
}

impl Default for PidController {
    fn default() -> Self {
        Self {
            kp: 1.0,
            ki: 0.0,
            kd: 0.0,
            dead_band: 0.2,
            min_output: -1.0,
            max_output: 1.0,
            integral: 0.0,
            last_error: None,
        }
    }
}

impl PidController {
    pub fn new(kp: f64, ki: f64, kd: f64, dead_band: f64, min_output: f64, max_output: f64) -> Self {
        let (min_output, max_output) = if min_output > max_output {
            (max_output, min_output)
        } else {
            (min_output, max_output)
        };
        Self {
            kp,
            ki,
            kd,
            dead_band: dead_band.abs(),
            min_output,
            max_output,
            integral: 0.0,
            last_error: None,
        }
    }

    pub fn update(&mut self, error: f64, dt: f64) -> f64 {
        if !error.is_finite() || !dt.is_finite() || dt <= 0.0 {
            return 0.0;
        }
        if error.abs() <= self.dead_band {
            self.last_error = None;
            return 0.0;
        }

        let p = self.kp * error;
        self.integral += error * dt;
        let i = self.ki * self.integral;
        let d = match self.last_error {
            Some(prev) => self.kd * (error - prev) / dt,
            None => 0.0,
        };
        self.last_error = Some(error);
        let out = (p + i + d).clamp(self.min_output, self.max_output);
        if !out.is_finite() {
            return 0.0;
        }
        out
    }

    pub fn reset(&mut self) {
        self.integral = 0.0;
        self.last_error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::PidController;

    #[test]
    fn zero_error_gives_zero_output() {
        let mut pid = PidController::default();
        assert!((pid.update(0.0, 0.1) - 0.0).abs() < 1e-9);
    }

    #[test]
    fn error_inside_dead_band_gives_zero() {
        let mut pid = PidController::default();
        assert!((pid.update(0.15, 0.1) - 0.0).abs() < 1e-9);
        assert!((pid.update(-0.2, 0.1) - 0.0).abs() < 1e-9);
    }

    #[test]
    fn proportional_output_scales_with_error() {
        let mut pid = PidController::new(0.5, 0.0, 0.0, 0.0, -1.0, 1.0);
        assert!((pid.update(0.6, 0.1) - 0.3).abs() < 1e-9);
        assert!((pid.update(-0.4, 0.1) - (-0.2)).abs() < 1e-9);
    }

    #[test]
    fn integral_accumulates_over_time() {
        let mut pid = PidController::new(0.0, 1.0, 0.0, 0.0, -10.0, 10.0);
        let o1 = pid.update(0.5, 0.1);
        let o2 = pid.update(0.5, 0.1);
        let o3 = pid.update(0.5, 0.1);
        assert!((o1 - 0.05).abs() < 1e-9);
        assert!((o2 - 0.10).abs() < 1e-9);
        assert!((o3 - 0.15).abs() < 1e-9);
        assert!(o1 < o2 && o2 < o3);
    }

    #[test]
    fn derivative_damps_fast_change() {
        let mut pid = PidController::new(1.0, 0.0, 0.1, 0.0, -10.0, 10.0);
        let first = pid.update(0.8, 0.1);
        assert!((first - 0.8).abs() < 1e-9);
        let second = pid.update(0.5, 0.1);
        assert!((second - 0.2).abs() < 1e-9);
        assert!(second < 0.5);

        let mut pid2 = PidController::new(1.0, 0.0, 0.1, 0.3, -10.0, 10.0);
        let a = pid2.update(0.8, 0.1);
        assert!((a - 0.8).abs() < 1e-9);
        let in_band = pid2.update(0.1, 0.1);
        assert!((in_band - 0.0).abs() < 1e-9);
        let after_band = pid2.update(0.8, 0.1);
        assert!((after_band - 0.8).abs() < 1e-9);
    }

    #[test]
    fn output_is_clamped() {
        let mut pid = PidController::new(10.0, 0.0, 0.0, 0.0, -1.0, 1.0);
        assert!((pid.update(0.9, 0.1) - 1.0).abs() < 1e-9);
        assert!((pid.update(-0.9, 0.1) - (-1.0)).abs() < 1e-9);
    }

    #[test]
    fn reset_clears_integral_and_last_error() {
        let mut pid = PidController::new(0.0, 1.0, 0.1, 0.0, -10.0, 10.0);
        pid.update(0.5, 0.1);
        pid.update(0.5, 0.1);
        pid.reset();

        let mut fresh = PidController::new(0.0, 1.0, 0.1, 0.0, -10.0, 10.0);
        let after_reset = pid.update(0.5, 0.1);
        let fresh_first = fresh.update(0.5, 0.1);
        assert!((after_reset - fresh_first).abs() < 1e-9);

        let mut pid_d = PidController::new(1.0, 0.0, 0.5, 0.0, -10.0, 10.0);
        pid_d.update(1.0, 0.1);
        pid_d.reset();
        let out = pid_d.update(0.5, 0.1);
        assert!((out - 0.5).abs() < 1e-9);
    }

    #[test]
    fn invalid_inputs_return_zero() {
        let mut pid = PidController::new(1.0, 1.0, 1.0, 0.0, -10.0, 10.0);
        pid.update(0.5, 0.1);
        let before_integral = pid.integral;
        let before_last = pid.last_error;

        assert!((pid.update(0.5, 0.0) - 0.0).abs() < 1e-9);
        assert!((pid.update(0.5, -1.0) - 0.0).abs() < 1e-9);
        assert!((pid.update(f64::NAN, 0.1) - 0.0).abs() < 1e-9);
        assert!((pid.update(0.5, f64::INFINITY) - 0.0).abs() < 1e-9);

        assert!((pid.integral - before_integral).abs() < 1e-9);
        assert_eq!(pid.last_error, before_last);

        let mut fresh = PidController::new(1.0, 1.0, 1.0, 0.0, -10.0, 10.0);
        fresh.update(0.5, 0.1);
        let mut after = PidController::new(1.0, 1.0, 1.0, 0.0, -10.0, 10.0);
        after.update(0.5, 0.1);
        after.update(0.5, 0.0);
        after.update(f64::NAN, 0.1);
        let fresh_next = fresh.update(0.4, 0.1);
        let after_next = after.update(0.4, 0.1);
        assert!((fresh_next - after_next).abs() < 1e-9);
    }
}
