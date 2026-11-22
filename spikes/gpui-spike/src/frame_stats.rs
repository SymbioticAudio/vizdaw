//! Frame-time statistics: p50, p99 and the share of frames over 16.7 ms.
use std::time::Duration;

pub const BUDGET: Duration = Duration::from_micros(16_667);

#[derive(Debug, Default, Clone)]
pub struct FrameStats {
    samples: Vec<Duration>,
}

impl FrameStats {
    pub fn record(&mut self, dt: Duration) {
        self.samples.push(dt);
    }

    fn percentile(&self, p: f64) -> Duration {
        if self.samples.is_empty() {
            return Duration::ZERO;
        }
        let mut s = self.samples.clone();
        s.sort();
        let i = ((p * s.len() as f64).ceil() as usize).clamp(1, s.len()) - 1;
        s[i]
    }

    pub fn p50(&self) -> Duration {
        self.percentile(0.50)
    }

    pub fn p99(&self) -> Duration {
        self.percentile(0.99)
    }

    pub fn over_budget(&self) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let over = self.samples.iter().filter(|d| **d > BUDGET).count();
        over as f64 / self.samples.len() as f64
    }

    /// Share of frames that missed at least one vsync (interval over 1.5×
    /// the 60 Hz period); jitter around one period is not a drop.
    pub fn dropped(&self) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let limit = BUDGET * 3 / 2;
        let n = self.samples.iter().filter(|d| **d > limit).count();
        n as f64 / self.samples.len() as f64
    }

    pub fn count(&self) -> usize {
        self.samples.len()
    }

    pub fn reset(&mut self) {
        self.samples.clear();
    }
}
