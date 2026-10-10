//! `Acknowledgements.txt` for the app bundle: Stargaze's own license, the data it ships
//! and fetches with their licenses and credits, and the license texts of every Rust crate
//! compiled into the app.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use crate::workspace_root;

const APP_PACKAGE: &str = "stargaze";
const TARGET_TRIPLE: &str = "aarch64-apple-darwin";
const LICENSE_FILE_PREFIXES: [&str; 5] = ["LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"];
/// How far above a crate's own directory to look for license files, for crates that live
/// inside a larger repository checkout.
const MAX_ANCESTOR_DEPTH: usize = 3;
/// License files named after the SPDX identifiers they hold.
const LICENSE_FILE_BY_SPDX_ID: [(&str, &str); 4] = [
    ("Apache-2.0", "LICENSE-APACHE"),
    ("MIT", "LICENSE-MIT"),
    ("BSD-3-Clause", "LICENSE-BSD"),
    ("Zlib", "LICENSE-ZLIB"),
];
const RULE: &str =
    "--------------------------------------------------------------------------------";

const RUNTIME_SERVICES: &str = "\
Data fetched while the app runs

Map tiles
  Map data (c) OpenStreetMap contributors, available under the Open Database License
  (https://www.openstreetmap.org/copyright). Vector tiles in the OpenMapTiles schema
  (https://openmaptiles.org), served by OpenFreeMap (https://openfreemap.org).

Terrain
  AWS Terrain Tiles (https://registry.opendata.aws/terrain-tiles/), produced by Mapzen /
  Tilezen Joerd from 3DEP (USGS), ArcticDEM, CDEM, data.gov.uk, DEM of Australia, ETOPO1,
  EU-DEM (produced using Copernicus data and information funded by the European Union),
  GMTED2010, INEGI, Kartverket, LINZ and SRTM. Full attribution:
  https://github.com/tilezen/joerd/blob/master/docs/attribution.md

Satellites
  Orbital elements from CelesTrak (https://celestrak.org), courtesy of T.S. Kelso.
";

const MIT_PERMISSION: &str = "\
Permission is hereby granted, free of charge, to any person obtaining a copy of this software
and associated documentation files (the \"Software\"), to deal in the Software without
restriction, including without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT
OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.";
const BSD_3_CLAUSE_PERMISSION: &str = "\
Redistribution and use in source and binary forms, with or without modification, are permitted
provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of
   conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice, this list of
   conditions and the following disclaimer in the documentation and/or other materials provided
   with the distribution.
3. Neither the name of the copyright holder nor the names of its contributors may be used to
   endorse or promote products derived from this software without specific prior written
   permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS \"AS IS\" AND ANY EXPRESS OR
IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER
IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT
OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.";

struct Package {
    name: String,
    version: String,
    license: String,
    authors: String,
    directory: PathBuf,
}

/// A license notice for a crate that ships no license file: its declared license's
/// standard text under its authors' copyright, taking MIT wherever it is offered.
fn generated_license_text(package: &Package) -> String {
    let permission = if package.license.contains("MIT") {
        MIT_PERMISSION
    } else if package.license.contains("BSD-3-Clause") {
        BSD_3_CLAUSE_PERMISSION
    } else {
        return format!("Licensed under {}.", package.license);
    };

    let holders = if package.authors.is_empty() {
        format!("the {} contributors", package.name)
    } else {
        package.authors.clone()
    };

    format!("Copyright (c) {holders}\n\n{permission}")
}

fn metadata() -> Result<Value> {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--filter-platform",
            TARGET_TRIPLE,
        ])
        .current_dir(workspace_root())
        .output()
        .context("running cargo metadata")?;

    ensure!(output.status.success(), "cargo metadata failed");

    Ok(serde_json::from_slice(&output.stdout)?)
}

fn is_normal_dependency(dependency: &Value) -> bool {
    dependency["dep_kinds"]
        .as_array()
        .is_some_and(|kinds| kinds.iter().any(|kind| kind["kind"].is_null()))
}

/// Packages linked into the app: everything reachable from it through normal dependencies,
/// leaving out build scripts, procedural macros' build-only deps and dev dependencies.
fn shipped_packages(metadata: &Value) -> Result<Vec<Package>> {
    let packages: BTreeMap<&str, &Value> = metadata["packages"]
        .as_array()
        .context("packages")?
        .iter()
        .filter_map(|package| Some((package["id"].as_str()?, package)))
        .collect();
    let nodes: BTreeMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .context("resolve nodes")?
        .iter()
        .filter_map(|node| Some((node["id"].as_str()?, node)))
        .collect();
    let root = packages
        .iter()
        .find(|(_, package)| package["name"] == APP_PACKAGE)
        .map(|(id, _)| *id)
        .context("app package")?;
    let mut reached = BTreeSet::from([root]);
    let mut pending = vec![root];

    while let Some(id) = pending.pop() {
        let dependencies = nodes
            .get(id)
            .and_then(|node| node["deps"].as_array())
            .into_iter()
            .flatten()
            .filter(|dependency| is_normal_dependency(dependency))
            .filter_map(|dependency| dependency["pkg"].as_str());

        for dependency in dependencies {
            if reached.insert(dependency) {
                pending.push(dependency);
            }
        }
    }

    Ok(reached
        .into_iter()
        .filter_map(|id| packages.get(id))
        .filter(|package| package["source"].is_string())
        .filter_map(|package| {
            Some(Package {
                name: package["name"].as_str()?.to_owned(),
                version: package["version"].as_str()?.to_owned(),
                license: package["license"]
                    .as_str()
                    .unwrap_or("see license file")
                    .to_owned(),
                authors: package["authors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                directory: Path::new(package["manifest_path"].as_str()?)
                    .parent()?
                    .to_path_buf(),
            })
        })
        .collect())
}

fn license_files_in(directory: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    LICENSE_FILE_PREFIXES
                        .iter()
                        .any(|prefix| name.to_uppercase().starts_with(prefix))
                })
        })
        .collect();

    files.sort();
    files
}

/// The crate's own license files, or for crates inside a larger checkout, the files named
/// after its declared licenses in the nearest enclosing directory that has them.
fn license_texts(package: &Package) -> Vec<String> {
    let own_files = license_files_in(&package.directory);
    let files = if own_files.is_empty() {
        let wanted: Vec<&str> = LICENSE_FILE_BY_SPDX_ID
            .iter()
            .filter(|(spdx_id, _)| package.license.contains(spdx_id))
            .map(|(_, file_name)| *file_name)
            .collect();

        package
            .directory
            .ancestors()
            .skip(1)
            .take(MAX_ANCESTOR_DEPTH)
            .map(|ancestor| {
                wanted
                    .iter()
                    .map(|file_name| ancestor.join(file_name))
                    .filter(|path| path.is_file())
                    .collect::<Vec<_>>()
            })
            .find(|found| !found.is_empty())
            .unwrap_or_default()
    } else {
        own_files
    };

    files
        .iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .map(|text| text.trim().to_owned())
        .collect()
}

fn section(text: &mut String, title: &str, body: &str) {
    let _ = write!(text, "{RULE}\n{title}\n{RULE}\n\n{}\n\n", body.trim());
}

/// Writes the acknowledgements to `output`.
pub fn write(output: &Path) -> Result<()> {
    let root = workspace_root();
    let read = |relative: &str| {
        fs::read_to_string(root.join(relative)).with_context(|| format!("reading {relative}"))
    };
    let packages = shipped_packages(&metadata()?)?;
    let mut packages_by_text: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for package in &packages {
        let texts = license_texts(package);
        let license_text = if texts.is_empty() {
            generated_license_text(package)
        } else {
            texts.join("\n\n")
        };

        packages_by_text
            .entry(license_text)
            .or_default()
            .push(format!(
                "{} {} ({})",
                package.name, package.version, package.license
            ));
    }

    let mut text = String::from(
        "Stargaze acknowledgements\n\nStargaze is distributed under the MIT License or the \
         Apache License 2.0, at your option. It is built on the data and software below.\n\n",
    );

    section(&mut text, "Stargaze", &read("LICENSE-MIT")?);
    section(&mut text, "Catalogs", &read("assets/catalogs/NOTICE")?);
    section(&mut text, "Textures", &read("assets/textures/NOTICE")?);
    section(
        &mut text,
        "Deep-sky photographs (object: credit (license), source)",
        &read("assets/textures/SPRITE_CREDITS")?,
    );
    section(&mut text, "Services", RUNTIME_SERVICES);

    let _ = write!(
        text,
        "{RULE}\nRust crates ({} compiled into the app)\n{RULE}\n\n",
        packages.len()
    );

    for (license_text, labels) in &packages_by_text {
        let _ = write!(
            text,
            "{}\n\n{license_text}\n\n{RULE}\n\n",
            labels.join("\n")
        );
    }

    fs::write(output, text)?;
    eprintln!("wrote acknowledgements for {} crates", packages.len());

    Ok(())
}
