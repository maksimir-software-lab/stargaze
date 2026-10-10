//! Coarse satellite categories for filtering, inferred from `CelesTrak` object names.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Stations,
    Navigation,
    Weather,
    Communications,
    Science,
    Starlink,
    Other,
}

const STATION_NAMES: [&str; 5] = ["ISS", "TIANGONG", "CSS (", "TIANHE", "WENTIAN"];
const NAVIGATION_NAMES: [&str; 7] = [
    "GPS", "NAVSTAR", "GLONASS", "GALILEO", "GSAT0", "BEIDOU", "IRNSS",
];
const WEATHER_NAMES: [&str; 8] = [
    "NOAA", "GOES", "METEOSAT", "METOP", "METEOR", "FENGYUN", "HIMAWARI", "DMSP",
];
const COMMUNICATION_NAMES: [&str; 9] = [
    "ONEWEB",
    "IRIDIUM",
    "INTELSAT",
    "SES",
    "ORBCOMM",
    "GLOBALSTAR",
    "EUTELSAT",
    "INMARSAT",
    "VIASAT",
];
const SCIENCE_NAMES: [&str; 9] = [
    "HUBBLE", "HST", "TESS", "SWIFT", "FERMI", "CHANDRA", "AQUA", "TERRA", "LANDSAT",
];

impl Category {
    pub const FILTERS: [Self; 6] = [
        Self::Stations,
        Self::Navigation,
        Self::Weather,
        Self::Communications,
        Self::Science,
        Self::Starlink,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Stations => "Stations",
            Self::Navigation => "Navigation",
            Self::Weather => "Weather",
            Self::Communications => "Comms",
            Self::Science => "Science",
            Self::Starlink => "Starlink",
            Self::Other => "Satellite",
        }
    }

    pub fn of(name: &str) -> Self {
        let upper = name.to_uppercase();
        let matches_any = |prefixes: &[&str]| prefixes.iter().any(|prefix| upper.contains(prefix));

        if upper.starts_with("STARLINK") {
            Self::Starlink
        } else if matches_any(&STATION_NAMES) {
            Self::Stations
        } else if matches_any(&NAVIGATION_NAMES) {
            Self::Navigation
        } else if matches_any(&WEATHER_NAMES) {
            Self::Weather
        } else if matches_any(&COMMUNICATION_NAMES) {
            Self::Communications
        } else if matches_any(&SCIENCE_NAMES) {
            Self::Science
        } else {
            Self::Other
        }
    }
}

/// Satellites of the selected category drawn in gold, optionally hiding all others.
#[derive(Clone, Copy, Debug, Default)]
pub struct SatelliteHighlight<'a> {
    /// Category of every satellite, in catalog order.
    pub categories: &'a [Category],
    pub maybe_category: Option<Category>,
    pub is_exclusive: bool,
}

impl SatelliteHighlight<'_> {
    pub fn is_highlighted(&self, satellite_index: usize) -> bool {
        self.maybe_category.is_some()
            && self.categories.get(satellite_index).copied() == self.maybe_category
    }

    pub fn is_hidden(&self, satellite_index: usize) -> bool {
        self.is_exclusive && self.maybe_category.is_some() && !self.is_highlighted(satellite_index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categorizes_by_name() {
        assert_eq!(Category::of("ISS (ZARYA)"), Category::Stations);
        assert_eq!(Category::of("STARLINK-1234"), Category::Starlink);
        assert_eq!(Category::of("GPS BIIF-3 (PRN 24)"), Category::Navigation);
        assert_eq!(Category::of("NOAA 19"), Category::Weather);
        assert_eq!(Category::of("ONEWEB-0012"), Category::Communications);
        assert_eq!(Category::of("HST"), Category::Science);
        assert_eq!(Category::of("COSMOS 2251 DEB"), Category::Other);
    }
}
