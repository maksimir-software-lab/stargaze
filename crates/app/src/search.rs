//! Name lookup across Solar System bodies, stars, deep-sky objects and satellites.

use stargaze_astro::{
    satellites::Satellite,
    solar_system::{Body, BodyId},
};

use crate::{catalogs::Catalogs, scene::SkyObject};

const STAR_RANK_OFFSET: u32 = 1_000;
const SATELLITE_RANK: u32 = 500_000;
const DEEP_SKY_RANK_OFFSET: u32 = 600_000;

struct Entry {
    key: String,
    object: SkyObject,
    rank: u32,
}

pub struct SearchIndex {
    entries: Vec<Entry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum MatchQuality {
    Exact,
    Prefix,
    WordPrefix,
    Substring,
}

impl SearchIndex {
    pub fn new(catalogs: &Catalogs) -> Self {
        let solar_system = &catalogs.solar_system;
        let body_ids = Body::ALL
            .iter()
            .map(|&body| BodyId::Major(body))
            .chain(
                (0..solar_system.moons.len())
                    .filter_map(|index| u16::try_from(index).ok().map(BodyId::Moon)),
            )
            .chain(
                (0..solar_system.minor_planets.len())
                    .filter_map(|index| u16::try_from(index).ok().map(BodyId::MinorPlanet)),
            );
        let body_entries = body_ids.zip(0_u32..).map(|(id, rank)| Entry {
            key: normalize(id.name(solar_system)),
            object: SkyObject::Body(id),
            rank,
        });
        let star_entries = catalogs.star_names.iter().flat_map(|(index, names)| {
            names
                .common_name
                .iter()
                .chain(&names.designations)
                .map(move |name| Entry {
                    key: normalize(name),
                    object: SkyObject::Star(index),
                    rank: STAR_RANK_OFFSET
                        + catalogs
                            .stars
                            .get(index as usize)
                            .map_or(u32::from(u16::MAX), |star| {
                                u32::from(star.magnitude_millimag.abs_diff(i16::MIN))
                            }),
                })
        });
        let deep_sky_entries = catalogs.deep_sky_names.iter().flat_map(|(index, names)| {
            names
                .common_name
                .iter()
                .chain(&names.designations)
                .map(move |name| Entry {
                    key: normalize(name),
                    object: SkyObject::DeepSky(index),
                    rank: DEEP_SKY_RANK_OFFSET + index,
                })
        });

        Self {
            entries: body_entries
                .chain(star_entries)
                .chain(deep_sky_entries)
                .collect(),
        }
    }

    pub fn find(
        &self,
        query: &str,
        catalogs: &Catalogs,
        satellites: &[Satellite],
    ) -> Option<SkyObject> {
        let normalized_query = normalize_query(query);

        if normalized_query.is_empty() {
            return None;
        }

        if let Some(hipparcos_object) = find_hipparcos(&normalized_query, catalogs) {
            return Some(hipparcos_object);
        }

        let satellite_entries: Vec<Entry> = satellites
            .iter()
            .map(|satellite| Entry {
                key: normalize(&satellite.name),
                object: SkyObject::Satellite(satellite.norad_id),
                rank: SATELLITE_RANK,
            })
            .collect();

        self.entries
            .iter()
            .chain(&satellite_entries)
            .filter_map(|entry| {
                match_quality(&entry.key, &normalized_query)
                    .map(|quality| (quality, entry.rank, entry.object))
            })
            .min_by_key(|(quality, rank, _)| (*quality, *rank))
            .map(|(_, _, object)| object)
    }
}

fn normalize_query(query: &str) -> String {
    let normalized = normalize(query);
    for (prefix, short) in [
        ("messier", "m"),
        ("caldwell", "c"),
        ("m", "m"),
        ("c", "c"),
        ("ngc", "ngc"),
        ("ic", "ic"),
    ] {
        if let Some(number) = normalized
            .strip_prefix(prefix)
            .and_then(|digits| digits.parse::<u32>().ok())
        {
            return format!("{short}{number}");
        }
    }

    normalized
}

fn find_hipparcos(normalized_query: &str, catalogs: &Catalogs) -> Option<SkyObject> {
    let hipparcos_id: u32 = normalized_query.strip_prefix("hip")?.parse().ok()?;

    catalogs.hipparcos_index(hipparcos_id).map(SkyObject::Star)
}

fn match_quality(key: &str, query: &str) -> Option<MatchQuality> {
    if key == query {
        Some(MatchQuality::Exact)
    } else if key.starts_with(query) {
        Some(MatchQuality::Prefix)
    } else if key
        .match_indices(query)
        .any(|(index, _)| !key[..index].ends_with(char::is_alphanumeric))
    {
        Some(MatchQuality::WordPrefix)
    } else if key.contains(query) {
        Some(MatchQuality::Substring)
    } else {
        None
    }
}

/// Lowercases and removes whitespace, so `M 31`, `m31` and `NGC 224` / `ngc224` compare equal.
fn normalize(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use stargaze_astro::catalog::DeepSkyKind;

    #[test]
    fn messier_and_caldwell_numbers_resolve_to_distinct_exact_entries() {
        let catalogs = Catalogs::load().expect("embedded catalogs");
        let index = SearchIndex::new(&catalogs);

        for (prefix, count) in [("M", 110), ("C", 109)] {
            let mut found = std::collections::HashSet::new();
            for number in 1..=count {
                let query = format!("{prefix}{number}");
                let Some(SkyObject::DeepSky(id)) = index.find(&query, &catalogs, &[]) else {
                    panic!("missing {query}");
                };
                assert!(found.insert(id), "duplicate {query}");
                let object = &catalogs.deep_sky[id as usize];
                if object.kind().has_diffuse_emission()
                    || matches!(
                        object.kind(),
                        DeepSkyKind::Galaxy | DeepSkyKind::GlobularCluster
                    )
                {
                    let image = catalogs
                        .sprites
                        .get(object.sprite_layer as usize)
                        .unwrap_or_else(|| panic!("missing image for {query}"));
                    assert!(image.mean_luminance > 0.0, "empty image for {query}");
                    assert!(
                        crate::image_credits::sprite_credit(image.layer).is_some(),
                        "uncredited {query}"
                    );
                }
                assert!(
                    catalogs
                        .deep_sky_names
                        .get(id)
                        .is_some_and(|names| names.designations.contains(&query)),
                    "wrong match for {query}"
                );
            }
        }

        for (name, designation) in [
            ("Messier 013", "NGC 6205"),
            ("Hercules Cluster", "M13"),
            ("Caldwell 14", "Double Cluster"),
            ("C041", "Hyades"),
            ("C80", "Omega Centauri"),
            ("M102", "NGC5866"),
            ("M44", "Praesepe Cluster"),
            ("Horsehead Nebula", "IC 434"),
            ("Barnard 33", "IC 434"),
            ("Flame Nebula", "NGC 2024"),
            ("Pinwheel Galaxy", "M101"),
            ("Sculptor Galaxy", "NGC 253"),
        ] {
            assert_eq!(
                index.find(name, &catalogs, &[]),
                index.find(designation, &catalogs, &[]),
                "{name}"
            );
        }
    }

    #[test]
    fn pleiades_search_points_to_the_photographed_cluster() {
        let catalogs = Catalogs::load().expect("embedded catalogs");
        let index = SearchIndex::new(&catalogs);
        let Some(SkyObject::DeepSky(cluster)) = index.find("M45", &catalogs, &[]) else {
            panic!("missing Pleiades");
        };

        for name in ["Pleiades", "Mel 22"] {
            assert_eq!(
                index.find(name, &catalogs, &[]),
                Some(SkyObject::DeepSky(cluster))
            );
        }

        assert_eq!(
            catalogs.deep_sky[cluster as usize].kind(),
            stargaze_astro::catalog::DeepSkyKind::OpenCluster
        );
        assert!(
            catalogs
                .sprites
                .iter()
                .any(|sprite| sprite.deep_sky_index == cluster)
        );
    }

    #[test]
    fn finds_objects_by_common_names_and_designations() {
        let catalogs = Catalogs::load().expect("embedded catalogs");
        let index = SearchIndex::new(&catalogs);

        assert_eq!(
            index.find("jupiter", &catalogs, &[]),
            Some(SkyObject::Body(BodyId::Major(Body::Jupiter)))
        );
        assert_eq!(
            index.find("Sirius", &catalogs, &[]),
            Some(SkyObject::Star(0))
        );
        assert!(matches!(
            index.find("m 31", &catalogs, &[]),
            Some(SkyObject::DeepSky(_))
        ));
        assert!(matches!(
            index.find("andromeda", &catalogs, &[]),
            Some(SkyObject::DeepSky(_))
        ));
        assert!(matches!(
            index.find("HIP 32349", &catalogs, &[]),
            Some(SkyObject::Star(0))
        ));
        assert_eq!(index.find("zzzz", &catalogs, &[]), None);
    }
}
