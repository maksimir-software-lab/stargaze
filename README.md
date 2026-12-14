<p align="center">
  <img src="site/public/icon.png" width="112" height="112" alt="Stargaze app icon" />
</p>

<h1 align="center">Stargaze</h1>

<p align="center">
  The night sky, live. A fast, native planetarium for macOS.
</p>

<p align="center">
  <img src="site/public/shots/sky-1280.webp" alt="Stargaze showing the Milky Way rising over the mountains around Sarajevo at dusk" />
</p>

Stargaze renders the sky above you in real time: every star, planet and galaxy, seen from where you stand, with the mountains on your horizon and the light pollution over your city. It is written in Rust, draws with Metal through wgpu, and stays out of the way, idling around 1% CPU.

Looking for satellite tracking? That lives in its sibling app, [Groundstation](https://github.com/maksimir-software-lab/groundstation).

## Features

- **2.3 million stars**: HYG for the bright and named stars, ESA Gaia DR3 down to magnitude 12, revealed as you zoom
- **Deep sky up close**: galaxies and nebulae from OpenNGC, with real photographs of 45 of them placed exactly where they are
- **Your sky, your horizon**: a skyline traced from elevation data around your location, and your height above the ground (rooftops, towers, summits)
- **Honest skies**: twilight, atmosphere, refraction and per-direction light pollution that washes out the Milky Way where your city glows
- **Sun, Moon and planets**, with the Moon's phase and the planets' moons
- **Bright satellites** like the ISS crossing your sky, with fading trails
- **Plan the night**: travel in time, set an observing window and scrub through it
- **Pick your spot** on a 3D globe with OpenStreetMap detail and searchable places
- Night vision, a linear compass, search, and a calm first-run welcome

## Install

Download the latest DMG from the [releases](https://github.com/maksimir-software-lab/stargaze/releases), open it and drag Stargaze to Applications.

Requires macOS 13 or later on Apple silicon.

## Controls

| Input | Action |
| --- | --- |
| Drag | Look around |
| Scroll or pinch | Zoom toward the pointer |
| Click | Identify a star, planet, galaxy or satellite |
| `F` | Follow the selection |
| `/` | Search |
| `T` | Time controls |
| `W` | Location |
| `L` | Layers |
| `Space` | Pause time |
| `?` | All shortcuts |

## Build from source

You need Xcode's command line tools and [rustup](https://rustup.rs). The toolchain is pinned in `rust-toolchain.toml` and installs itself on first build.

```sh
cargo run --release
```

Useful options:

```sh
cargo run --release -- --latitude 43.86 --longitude 18.41 --target M31 --field-of-view 4
cargo run --release -- --help
```

Before committing, run the same checks CI would:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
```

## Data and assets

The catalogs and textures in `assets/` are generated, compact binaries, and are checked in so a build needs no downloads. `cargo xtask` rebuilds them from their upstream sources:

| Command | What it builds |
| --- | --- |
| `cargo xtask catalogs` | Every catalog in `assets/catalogs` |
| `cargo xtask stars` | Stars only: HYG merged with Gaia DR3 (downloads in about two minutes, then cached) |
| `cargo xtask deep-sky` | Galaxies, nebulae and their cleaned photographs |
| `cargo xtask textures` | Milky Way, planets, Earth and photographs in `assets/textures` |
| `cargo xtask solar-system` | Moon and minor planet ephemerides |
| `cargo xtask places` | GeoNames places for the location picker |

Downloads are cached in `target/xtask-cache`.

## Releasing

```sh
cargo xtask bundle
```

builds `target/release/Stargaze.app`. For a signed, notarized DMG:

```sh
STARGAZE_SIGNING_IDENTITY="Developer ID Application: …" \
STARGAZE_NOTARY_PROFILE=<notarytool keychain profile> \
cargo xtask release
```

Instead of a keychain profile, notarization can use an App Store Connect API key through `APPLE_NOTARY_KEY_PATH`, `APPLE_NOTARY_KEY_ID` and `APPLE_NOTARY_ISSUER_ID`. Without notarization credentials the DMG is signed but not notarized; `--is-unsigned` builds an ad-hoc signed DMG for local testing. Credentials stay in your keychain; only their names come from the environment.

The bundle step compiles the app icon from `assets/Stargaze.icon` with `actool` and writes `Acknowledgements.txt`, with every data license and the license of every Rust crate compiled in.

## Project layout

| Path | Contents |
| --- | --- |
| `crates/app` | The macOS app: GPUI interface, scene building, picking, settings |
| `crates/render` | wgpu renderer and WGSL shaders: sky, stars, deep sky, bodies, bloom, globe |
| `crates/astro` | Astronomy: time scales, frames, Solar System, satellites, catalogs |
| `crates/assets` | Texture and catalog formats, compression, transcoding |
| `xtask` | Asset builders, bundling and releases |
| `site` | Landing page (SolidJS 2, Vite): `pnpm --dir site dev` |

## Credits

Stars from the HYG database and ESA's Gaia mission (DPAC). Deep-sky objects from OpenNGC, with photographs by ESO, ESA/Hubble, ESA/Webb and NOIRLab, each credited in the app. Milky Way from ESA/Gaia/DPAC. Planet textures from Solar System Scope. Night lights from NASA's Black Marble. Places from GeoNames. Maps © OpenStreetMap contributors, via OpenMapTiles and OpenFreeMap. Terrain from AWS Terrain Tiles. Satellites from CelesTrak. Full notices are in `assets/catalogs/NOTICE`, `assets/textures/NOTICE` and the app's Acknowledgements.

## License

Stargaze is available under either the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option. Data derived from CC BY-SA sources (HYG, OpenNGC, Gaia) is distributed under CC BY-SA, as noted in the asset notices.
