//! `CelesTrak` general perturbation data, cached on disk to respect `CelesTrak`'s
//! request limits and to work offline.

use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::PathBuf,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result};
use stargaze_astro::satellites::{Satellite, parse_general_perturbations};

const CELESTRAK_URL: &str = "https://celestrak.org/NORAD/elements/gp.php";
const CACHE_FRESHNESS: Duration = Duration::from_hours(6);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_RESPONSE_BYTES: u64 = 64 * 1_024 * 1_024;

pub fn load(groups: &[String], is_offline: bool) -> Vec<Satellite> {
    let mut seen_norad_ids = HashSet::new();

    groups
        .iter()
        .filter_map(|group| match load_group(group, is_offline) {
            Ok(satellites) => Some(satellites),
            Err(error) => {
                log::warn!("satellite group {group} unavailable: {error:#}");
                None
            }
        })
        .flatten()
        .filter(|satellite| seen_norad_ids.insert(satellite.norad_id))
        .collect()
}

fn load_group(group: &str, is_offline: bool) -> Result<Vec<Satellite>> {
    let cache_path = cache_path(group)?;
    let maybe_cached = fs::read_to_string(&cache_path).ok();
    let is_fresh = fs::metadata(&cache_path)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| {
            SystemTime::now()
                .duration_since(modified)
                .is_ok_and(|age| age < CACHE_FRESHNESS)
        });

    let json = match maybe_cached {
        Some(cached) if is_fresh || is_offline => cached,
        None if is_offline => return Ok(Vec::new()),
        maybe_stale => match download(group) {
            Ok(downloaded) => {
                if let Err(error) = write_cache(&cache_path, &downloaded) {
                    log::warn!("could not cache satellites: {error:#}");
                }

                downloaded
            }
            Err(error) => maybe_stale.with_context(|| format!("downloading {group}: {error:#}"))?,
        },
    };

    Ok(parse_general_perturbations(&json)?)
}

fn download(group: &str) -> Result<String> {
    let mut body = String::new();

    ureq::get(CELESTRAK_URL)
        .query("GROUP", group)
        .query("FORMAT", "json")
        .header(
            "User-Agent",
            concat!("stargaze/", env!("CARGO_PKG_VERSION")),
        )
        .config()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .build()
        .call()?
        .into_body()
        .into_reader()
        .take(MAX_RESPONSE_BYTES)
        .read_to_string(&mut body)?;

    Ok(body)
}

fn cache_path(group: &str) -> Result<PathBuf> {
    let sanitized_group: String = group
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '-')
        .collect();

    Ok(dirs::cache_dir()
        .context("no cache directory")?
        .join("stargaze")
        .join(format!("gp-{sanitized_group}.json")))
}

fn write_cache(path: &PathBuf, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    fs::write(path, contents)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_without_cached_satellites_returns_an_empty_group() {
        let group = format!("offline-test-{}", std::process::id());
        assert!(!cache_path(&group).unwrap().exists());
        assert!(load_group(&group, true).unwrap().is_empty());
    }
}
