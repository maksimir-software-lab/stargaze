//! Small animation primitives driven by the frame loop.

use std::time::{Duration, Instant};

const SETTLE_EPSILON: f64 = 1e-4;

/// A value that eases exponentially toward its target, frame-rate independent.
#[derive(Clone, Copy, Debug)]
pub struct Smoothed {
    current: f64,
    target: f64,
    rate_per_second: f64,
}

impl Smoothed {
    pub fn new(value: f64, rate_per_second: f64) -> Self {
        Self {
            current: value,
            target: value,
            rate_per_second,
        }
    }

    pub fn value(&self) -> f64 {
        self.current
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    pub fn set_target(&mut self, target: f64) {
        self.target = target;
    }

    pub fn snap(&mut self, value: f64) {
        self.current = value;
        self.target = value;
    }

    pub fn is_settled(&self) -> bool {
        (self.current - self.target).abs() <= SETTLE_EPSILON * self.target.abs().max(1.0)
    }

    /// Advances by `seconds`; returns whether the value is still moving.
    pub fn step(&mut self, seconds: f64) -> bool {
        if self.is_settled() {
            self.current = self.target;
            return false;
        }

        let blend = 1.0 - (-seconds * self.rate_per_second).exp();

        self.current += (self.target - self.current) * blend;

        true
    }
}

/// A fixed-duration transition from an offset back to zero, eased out.
#[derive(Clone, Copy, Debug)]
pub struct DecayingOffset {
    start: Instant,
    duration: Duration,
    initial: f64,
}

impl DecayingOffset {
    pub fn new(initial: f64, duration: Duration) -> Self {
        Self {
            start: Instant::now(),
            duration,
            initial,
        }
    }

    pub fn value(&self) -> f64 {
        self.initial * (1.0 - ease_out_cubic(self.progress()))
    }

    pub fn is_done(&self) -> bool {
        self.progress() >= 1.0
    }

    fn progress(&self) -> f64 {
        (self.start.elapsed().as_secs_f64() / self.duration.as_secs_f64()).clamp(0.0, 1.0)
    }
}

pub fn ease_out_cubic(progress: f64) -> f64 {
    1.0 - (1.0 - progress).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothed_values_converge() {
        let mut value = Smoothed::new(0.0, 10.0);

        value.set_target(1.0);

        for _ in 0..200 {
            value.step(1.0 / 60.0);
        }

        assert!(value.is_settled());
        assert!(!value.step(1.0 / 60.0));
    }

    #[test]
    fn decaying_offsets_start_at_their_initial_value() {
        let offset = DecayingOffset::new(10.0, Duration::from_secs(10));

        assert!((offset.value() - 10.0).abs() < 0.1);
        assert_eq!(ease_out_cubic(1.0), 1.0);
    }
}
