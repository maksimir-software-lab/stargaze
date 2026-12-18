#![allow(linker_messages)]

//! Developer tasks. `cargo xtask catalogs` regenerates the embedded star and
//! galaxy catalogs from their upstream sources.

mod bundle;
mod deep_sky;
mod earth;
mod gaia;
mod jxl;
mod milky_way;
mod notices;
mod places;
mod planets;
mod release;
mod solar_system;
mod sprites;
mod stars;

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use stargaze_assets::archive::encode_archive;

#[derive(Parser)]
#[command(about = "stargaze developer tasks")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Download upstream catalogs and write the compact binary versions to `assets/catalogs`.
    Catalogs {
        #[arg(long, default_value_t = stars::DEFAULT_LIMITING_MAGNITUDE)]
        star_limiting_magnitude: f32,
    },
    /// Build textures and Earth data in `assets/textures`: Milky Way, planets, Earth, sprites.
    Textures,
    /// Fit and write the moon and minor planet ephemerides only.
    SolarSystem,
    /// Write the `GeoNames` places used to name and label locations.
    Places,
    /// Rebuild only deep-sky objects and their photographs.
    DeepSky,
    /// Rebuild only the star catalog: HYG merged with Gaia DR3.
    Stars {
        #[arg(long, default_value_t = stars::DEFAULT_LIMITING_MAGNITUDE)]
        limiting_magnitude: f32,
    },
    /// Build a release `Stargaze.app` bundle in `target/release`.
    Bundle,
    /// Verify the signed, stapled DMG and print its release version.
    VerifyDownload,
    /// Build, sign, package and notarize a DMG for direct download. Reads the signing
    /// identity from `STARGAZE_SIGNING_IDENTITY`, and notarizes with the notarytool keychain
    /// profile in `STARGAZE_NOTARY_PROFILE` or the App Store Connect API key in
    /// `APPLE_NOTARY_KEY_PATH`, `APPLE_NOTARY_KEY_ID` and (for team keys) `APPLE_NOTARY_ISSUER_ID`.
    /// Set `STARGAZE_APPLE_ID` and `STARGAZE_TEAM_ID` for an interactive password prompt.
    Release {
        /// Build an ad-hoc signed DMG without a Developer ID, for local testing.
        #[arg(long)]
        is_unsigned: bool,
    },
}

fn main() -> Result<()> {
    match Cli::parse().task {
        Task::Catalogs {
            star_limiting_magnitude,
        } => {
            let output_directory = workspace_root().join("assets/catalogs");

            fs::create_dir_all(&output_directory)?;
            stars::build(&output_directory, star_limiting_magnitude)?;
            fs::create_dir_all(workspace_root().join("assets/textures"))?;
            deep_sky::build(&output_directory)?;
            solar_system::build(&output_directory)?;
            places::build(&output_directory)?;

            Ok(())
        }
        Task::Textures => {
            let output_directory = workspace_root().join("assets/textures");

            fs::create_dir_all(&output_directory)?;

            let entries: Vec<(String, Vec<u8>)> = milky_way::build()?
                .into_iter()
                .chain(planets::build()?)
                .chain(earth::build(&workspace_root().join("assets/catalogs"))?)
                .collect();

            write_output(
                &output_directory.join("textures.sgza"),
                &encode_archive(&entries),
            )
        }
        Task::SolarSystem => solar_system::build(&workspace_root().join("assets/catalogs")),
        Task::Places => places::build(&workspace_root().join("assets/catalogs")),
        Task::DeepSky => deep_sky::build(&workspace_root().join("assets/catalogs")),
        Task::Stars { limiting_magnitude } => stars::build(
            &workspace_root().join("assets/catalogs"),
            limiting_magnitude,
        ),
        Task::Bundle => bundle::build().map(|_| ()),
        Task::VerifyDownload => release::verify_download(),
        Task::Release { is_unsigned } => release::run_release(is_unsigned),
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives inside the workspace")
        .to_path_buf()
}

/// Downloads once into `target/xtask-cache`, keyed by URL.
fn download(url: &str) -> Result<Vec<u8>> {
    let cache_directory = workspace_root().join("target/xtask-cache");
    let mut hasher = DefaultHasher::new();

    url.hash(&mut hasher);

    let cache_path = cache_directory.join(format!("{:016x}", hasher.finish()));

    if let Ok(cached) = fs::read(&cache_path) {
        return Ok(cached);
    }

    eprintln!("downloading {url}");

    let mut bytes = Vec::new();

    let mut retries = 0;
    let response = loop {
        match ureq::get(url)
            .header("User-Agent", "Mozilla/5.0 (stargaze-xtask)")
            .call()
        {
            Err(ureq::Error::StatusCode(429 | 503)) if retries < 3 => {
                retries += 1;
                std::thread::sleep(std::time::Duration::from_secs(5 * retries));
            }
            result => break result.with_context(|| format!("requesting {url}"))?,
        }
    };
    response
        .into_body()
        .into_reader()
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading {url}"))?;
    fs::create_dir_all(&cache_directory)?;
    fs::write(&cache_path, &bytes)?;

    Ok(bytes)
}

const ZSTD_LEVEL: i32 = 19;

/// Writes `contents` compressed with Zstandard.
fn write_compressed(path: &Path, contents: &[u8]) -> Result<()> {
    write_output(path, &zstd::bulk::compress(contents, ZSTD_LEVEL)?)
}

fn write_output(path: &Path, contents: &[u8]) -> Result<()> {
    fs::write(path, contents).with_context(|| format!("writing {}", path.display()))?;
    eprintln!("wrote {} ({} KiB)", path.display(), contents.len() / 1_024);

    Ok(())
}
