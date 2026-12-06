//! Rolling latency window (p50/p95) for PTZ round-trip instrumentation. std-only.

use std::collections::VecDeque;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencySummary {
    pub n: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
}

#[derive(Debug, Clone)]
pub struct LatencyWindow {
    samples: VecDeque<f64>,
    cap: usize,
    total: u64,
}

impl LatencyWindow {
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            samples: VecDeque::with_capacity(cap),
            cap,
            total: 0,
        }
    }

    pub fn record(&mut self, d: Duration) {
        self.record_ms(d.as_secs_f64() * 1000.0);
    }

    pub fn record_ms(&mut self, ms: f64) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        if self.samples.len() == self.cap {
            self.samples.pop_front();
        }
        self.samples.push_back(ms);
        self.total += 1;
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn percentile(&self, p: f64) -> Option<f64> {
        if self.samples.is_empty() {
            return None;
        }
        let p = p.clamp(0.0, 100.0);
        let n = self.samples.len();
        let rank = (p / 100.0 * n as f64).ceil().max(1.0) as usize;
        let mut sorted: Vec<f64> = self.samples.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        sorted.get(rank.min(n) - 1).copied()
    }

    pub fn summary(&self) -> Option<LatencySummary> {
        if self.samples.is_empty() {
            return None;
        }
        // Samples are finite and non-negative (see record_ms).
        let max_ms = self.samples.iter().copied().fold(0.0, f64::max);
        Some(LatencySummary {
            n: self.samples.len(),
            p50_ms: self.percentile(50.0)?,
            p95_ms: self.percentile(95.0)?,
            max_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_has_no_summary() {
        let w = LatencyWindow::new(10);
        assert!(w.is_empty());
        assert_eq!(w.len(), 0);
        assert_eq!(w.total(), 0);
        assert_eq!(w.percentile(50.0), None);
        assert_eq!(w.summary(), None);
    }

    #[test]
    fn single_sample() {
        let mut w = LatencyWindow::new(10);
        w.record_ms(42.0);
        let s = w.summary().unwrap();
        assert_eq!(s.n, 1);
        assert_eq!(s.p50_ms, 42.0);
        assert_eq!(s.p95_ms, 42.0);
        assert_eq!(s.max_ms, 42.0);
    }

    #[test]
    fn one_to_hundred_percentiles() {
        let mut w = LatencyWindow::new(100);
        for ms in 1..=100 {
            w.record_ms(ms as f64);
        }
        let s = w.summary().unwrap();
        assert_eq!(s.n, 100);
        assert_eq!(s.p50_ms, 50.0);
        assert_eq!(s.p95_ms, 95.0);
        assert_eq!(s.max_ms, 100.0);
    }

    #[test]
    fn cap_evicts_oldest() {
        let mut w = LatencyWindow::new(3);
        for ms in [1.0, 2.0, 3.0, 4.0] {
            w.record_ms(ms);
        }
        assert_eq!(w.len(), 3);
        assert_eq!(w.total(), 4);
        let s = w.summary().unwrap();
        assert_eq!(s.max_ms, 4.0);
        assert_eq!(s.p50_ms, 3.0);
    }

    #[test]
    fn ignores_invalid_samples() {
        let mut w = LatencyWindow::new(10);
        w.record_ms(f64::NAN);
        w.record_ms(f64::INFINITY);
        w.record_ms(-1.0);
        assert!(w.is_empty());
        assert_eq!(w.total(), 0);
    }

    #[test]
    fn records_duration() {
        let mut w = LatencyWindow::new(10);
        w.record(Duration::from_millis(10));
        let s = w.summary().unwrap();
        assert_eq!(s.p50_ms, 10.0);
        assert_eq!(s.p95_ms, 10.0);
        assert_eq!(s.max_ms, 10.0);
    }
}
