//! Per-frame satellite states without per-frame SGP4: states are sampled on a fixed
//! two-minute grid by background threads and interpolated in between.

use std::sync::{Arc, Mutex, PoisonError};

use rayon::prelude::*;
use stargaze_astro::{
    Epoch,
    satellites::{Satellite, SatelliteState, interpolate_state},
};

const GRID_SPACING_SECONDS: f64 = 120.0;
/// Grid samples kept around the current one: enough history to interpolate the
/// six-minute trail behind every satellite, and two ahead for time-lapse.
const SAMPLES_BEHIND: i64 = 4;
const SAMPLES_AHEAD: i64 = 2;

type GridStates = Arc<Vec<Option<SatelliteState>>>;

pub struct SatelliteTracks {
    satellites: Arc<Vec<Satellite>>,
    samples: Vec<(i64, GridStates)>,
    pending_indices: Vec<i64>,
    delivered: Arc<Mutex<Vec<(i64, GridStates)>>>,
    frame_states: Vec<Option<SatelliteState>>,
}

fn grid_epoch(index: i64) -> Epoch {
    Epoch::from_unix_seconds(index as f64 * GRID_SPACING_SECONDS)
}

impl SatelliteTracks {
    pub fn new(satellites: Arc<Vec<Satellite>>) -> Self {
        Self {
            satellites,
            samples: Vec::new(),
            pending_indices: Vec::new(),
            delivered: Arc::new(Mutex::new(Vec::new())),
            frame_states: Vec::new(),
        }
    }

    fn sample(&self, index: i64) -> Option<&GridStates> {
        self.samples
            .iter()
            .find(|(sample_index, _)| *sample_index == index)
            .map(|(_, states)| states)
    }

    fn request(&mut self, index: i64) {
        let is_known = self.pending_indices.contains(&index) || self.sample(index).is_some();

        if is_known {
            return;
        }

        let satellites = self.satellites.clone();
        let delivered = self.delivered.clone();

        self.pending_indices.push(index);
        rayon::spawn(move || {
            let epoch = grid_epoch(index);
            let states: Vec<Option<SatelliteState>> = satellites
                .par_iter()
                .map(|satellite| satellite.state_at(epoch))
                .collect();

            delivered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((index, Arc::new(states)));
        });
    }

    fn collect_delivered(&mut self) {
        let delivered: Vec<(i64, GridStates)> = self
            .delivered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect();

        for (index, states) in delivered {
            self.pending_indices
                .retain(|pending_index| *pending_index != index);
            self.samples.push((index, states));
        }
    }

    /// Brings every satellite's state to `epoch`; read them with [`Self::frame_states`].
    pub fn update(&mut self, epoch: Epoch) {
        self.collect_delivered();

        let index = grid_index(epoch);
        let wanted_indices = (index - SAMPLES_BEHIND)..=(index + 1 + SAMPLES_AHEAD);

        self.samples
            .retain(|(sample_index, _)| wanted_indices.contains(sample_index));

        for wanted_index in wanted_indices {
            self.request(wanted_index);
        }

        self.frame_states = match self.interpolated(index, epoch) {
            Some(states) => states,
            None => self
                .satellites
                .par_iter()
                .map(|satellite| satellite.state_at(epoch))
                .collect(),
        };
    }

    /// The TEME state of every satellite at the last updated epoch, in catalog order.
    pub fn frame_states(&self) -> &[Option<SatelliteState>] {
        &self.frame_states
    }

    pub fn satellites(&self) -> &[Satellite] {
        &self.satellites
    }

    /// One satellite's state at a nearby epoch, from the grid when possible.
    pub fn state_at(&self, satellite_index: usize, epoch: Epoch) -> Option<SatelliteState> {
        let index = grid_index(epoch);
        let interpolated = self.sample(index).zip(self.sample(index + 1)).and_then(
            |(start_states, end_states)| {
                let start = start_states.get(satellite_index).copied().flatten()?;
                let end = end_states.get(satellite_index).copied().flatten()?;

                Some(interpolate_state(
                    &start,
                    &end,
                    GRID_SPACING_SECONDS,
                    epoch.unix_seconds() - index as f64 * GRID_SPACING_SECONDS,
                ))
            },
        );

        interpolated.or_else(|| {
            self.satellites
                .get(satellite_index)
                .and_then(|satellite| satellite.state_at(epoch))
        })
    }

    fn interpolated(&self, index: i64, epoch: Epoch) -> Option<Vec<Option<SatelliteState>>> {
        let start_states = self.sample(index)?;
        let end_states = self.sample(index + 1)?;
        let seconds_since_start = epoch.unix_seconds() - index as f64 * GRID_SPACING_SECONDS;

        Some(
            start_states
                .iter()
                .zip(end_states.iter())
                .map(|pair| match pair {
                    (Some(start), Some(end)) => Some(interpolate_state(
                        start,
                        end,
                        GRID_SPACING_SECONDS,
                        seconds_since_start,
                    )),
                    _ => None,
                })
                .collect(),
        )
    }
}

fn grid_index(epoch: Epoch) -> i64 {
    (epoch.unix_seconds() / GRID_SPACING_SECONDS).floor() as i64
}
