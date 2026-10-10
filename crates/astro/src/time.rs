use std::time::{SystemTime, UNIX_EPOCH};

pub const SECONDS_PER_DAY: f64 = 86_400.0;
pub const DAYS_PER_JULIAN_CENTURY: f64 = 36_525.0;
pub const DAYS_PER_JULIAN_YEAR: f64 = 365.25;
pub const J2000_JULIAN_DATE: f64 = 2_451_545.0;
const UNIX_EPOCH_JULIAN_DATE: f64 = 2_440_587.5;
const TERRESTRIAL_MINUS_UTC_IN_SECONDS: f64 = 69.184;

/// A moment in time, stored as a UTC Julian date.
///
/// UT1 is approximated by UTC (|DUT1| < 0.9 s) and TT is derived with the
/// leap second count valid since 2017.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Epoch {
    julian_date_utc: f64,
}

impl Epoch {
    pub const J2000: Self = Self {
        julian_date_utc: J2000_JULIAN_DATE - TERRESTRIAL_MINUS_UTC_IN_SECONDS / SECONDS_PER_DAY,
    };

    pub fn now() -> Self {
        let seconds_since_unix_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |duration| duration.as_secs_f64());

        Self::from_unix_seconds(seconds_since_unix_epoch)
    }

    pub fn from_unix_seconds(seconds: f64) -> Self {
        Self {
            julian_date_utc: UNIX_EPOCH_JULIAN_DATE + seconds / SECONDS_PER_DAY,
        }
    }

    pub fn from_julian_date_utc(julian_date_utc: f64) -> Self {
        Self { julian_date_utc }
    }

    pub fn from_julian_date_tt(julian_date_tt: f64) -> Self {
        Self {
            julian_date_utc: julian_date_tt - TERRESTRIAL_MINUS_UTC_IN_SECONDS / SECONDS_PER_DAY,
        }
    }

    pub fn unix_seconds(self) -> f64 {
        (self.julian_date_utc - UNIX_EPOCH_JULIAN_DATE) * SECONDS_PER_DAY
    }

    pub fn julian_date_utc(self) -> f64 {
        self.julian_date_utc
    }

    pub fn julian_date_tt(self) -> f64 {
        self.julian_date_utc + TERRESTRIAL_MINUS_UTC_IN_SECONDS / SECONDS_PER_DAY
    }

    /// Julian centuries of Terrestrial Time since J2000.0.
    pub fn centuries_since_j2000_tt(self) -> f64 {
        (self.julian_date_tt() - J2000_JULIAN_DATE) / DAYS_PER_JULIAN_CENTURY
    }

    /// Julian years of Terrestrial Time since J2000.0.
    pub fn years_since_j2000_tt(self) -> f64 {
        (self.julian_date_tt() - J2000_JULIAN_DATE) / DAYS_PER_JULIAN_YEAR
    }

    #[must_use]
    pub fn offset_by_seconds(self, seconds: f64) -> Self {
        Self {
            julian_date_utc: self.julian_date_utc + seconds / SECONDS_PER_DAY,
        }
    }

    /// Greenwich mean sidereal time (IAU 1982), in radians within `0..TAU`.
    pub fn greenwich_mean_sidereal_time_rad(self) -> f64 {
        let days_since_j2000_ut = self.julian_date_utc - J2000_JULIAN_DATE;
        let centuries_ut = days_since_j2000_ut / DAYS_PER_JULIAN_CENTURY;
        let sidereal_time_deg = 280.460_618_37
            + 360.985_647_366_29 * days_since_j2000_ut
            + 0.000_387_933 * centuries_ut.powi(2)
            - centuries_ut.powi(3) / 38_710_000.0;

        sidereal_time_deg.rem_euclid(360.0).to_radians()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_epoch_round_trips() {
        let epoch = Epoch::from_unix_seconds(1_760_000_000.0);

        assert!((epoch.unix_seconds() - 1_760_000_000.0).abs() < 1e-4);
    }

    #[test]
    fn sidereal_time_matches_meeus_example_12a() {
        let epoch = Epoch::from_julian_date_utc(2_446_895.5);
        let expected_rad = (13.0_f64 + 10.0 / 60.0 + 46.3668 / 3600.0) * 15.0_f64.to_radians();

        assert!((epoch.greenwich_mean_sidereal_time_rad() - expected_rad).abs() < 1e-7);
    }
}
