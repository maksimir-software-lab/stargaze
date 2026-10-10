use std::time::Instant;

use stargaze_astro::Epoch;

const RATE_STEPS: [f64; 15] = [
    -604_800.0,
    -86_400.0,
    -3_600.0,
    -600.0,
    -60.0,
    -10.0,
    -1.0,
    1.0,
    10.0,
    60.0,
    600.0,
    3_600.0,
    86_400.0,
    604_800.0,
    2_592_000.0,
];
const REAL_TIME_RATE: f64 = 1.0;

/// Simulation time, anchored to the wall clock and advancing at an adjustable rate.
#[derive(Clone, Copy, Debug)]
pub struct SimulationClock {
    anchor_instant: Instant,
    anchor_epoch: Epoch,
    rate: f64,
    is_paused: bool,
}

impl SimulationClock {
    pub fn real_time() -> Self {
        Self {
            anchor_instant: Instant::now(),
            anchor_epoch: Epoch::now(),
            rate: REAL_TIME_RATE,
            is_paused: false,
        }
    }

    pub fn starting_at(epoch: Epoch) -> Self {
        Self {
            anchor_epoch: epoch,
            ..Self::real_time()
        }
    }

    pub fn now(&self) -> Epoch {
        if self.is_paused {
            return self.anchor_epoch;
        }

        self.anchor_epoch
            .offset_by_seconds(self.anchor_instant.elapsed().as_secs_f64() * self.rate)
    }

    pub fn rate(&self) -> f64 {
        if self.is_paused { 0.0 } else { self.rate }
    }

    pub fn is_paused(&self) -> bool {
        self.is_paused
    }

    pub fn toggle_pause(&mut self) {
        self.reanchor();
        self.is_paused = !self.is_paused;
    }

    pub fn faster(&mut self) {
        let maybe_next = RATE_STEPS.iter().copied().find(|&rate| rate > self.rate);

        if let Some(next_rate) = maybe_next {
            self.set_rate(next_rate);
        }
    }

    pub fn slower(&mut self) {
        let maybe_previous = RATE_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&rate| rate < self.rate);

        if let Some(previous_rate) = maybe_previous {
            self.set_rate(previous_rate);
        }
    }

    pub fn offset_by_seconds(&mut self, seconds: f64) {
        self.reanchor();
        self.anchor_epoch = self.anchor_epoch.offset_by_seconds(seconds);
    }

    pub fn reset(&mut self) {
        *self = Self::real_time();
    }

    /// The selected rate, even while paused.
    pub fn rate_setting(&self) -> f64 {
        self.rate
    }

    pub fn set_rate(&mut self, rate: f64) {
        self.reanchor();
        self.rate = rate;
        self.is_paused = false;
    }

    fn reanchor(&mut self) {
        self.anchor_epoch = self.now();
        self.anchor_instant = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_steps_skip_zero_and_saturate() {
        let mut clock = SimulationClock::real_time();

        clock.slower();
        assert_eq!(clock.rate(), -1.0);

        for _ in 0..32 {
            clock.faster();
        }

        assert_eq!(clock.rate(), 2_592_000.0);
    }

    #[test]
    fn pausing_freezes_time() {
        let mut clock = SimulationClock::real_time();

        clock.toggle_pause();

        let frozen = clock.now();

        assert_eq!(clock.now(), frozen);
        assert!(clock.is_paused());
    }
}
