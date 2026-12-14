use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};

use crate::{notices, workspace_root};

pub const APP_NAME: &str = "Stargaze";
/// The Icon Composer icon, compiled by `actool` into `Assets.car` (Liquid Glass) and a
/// `.icns` fallback for older systems.
const ICON_SOURCE: &str = "assets/Stargaze.icon";
const ICON_NAME: &str = "Stargaze";
const COPYRIGHT: &str = "Copyright © 2026 Maksimir software lab d.o.o.";
pub const ACKNOWLEDGEMENTS_FILE: &str = "Acknowledgements.txt";
/// Overrides `CFBundleVersion`, for example with a CI build number.
const BUILD_NUMBER_VARIABLE: &str = "STARGAZE_BUILD_NUMBER";
const BUNDLE_IDENTIFIER: &str = "app.stargaze.Stargaze";
const MINIMUM_SYSTEM_VERSION: &str = "13.0";

/// Builds a release binary and wraps it in `target/release/Stargaze.app`, returning its path.
pub fn build() -> Result<PathBuf> {
    let root = workspace_root();
    let status = Command::new(env!("CARGO"))
        .args(["build", "--release", "--package", "stargaze"])
        .current_dir(&root)
        .status()
        .context("running cargo build")?;

    ensure!(status.success(), "release build failed");

    let bundle_path = root.join("target/release").join(format!("{APP_NAME}.app"));
    let contents_path = bundle_path.join("Contents");
    let executable_directory = contents_path.join("MacOS");

    if bundle_path.exists() {
        fs::remove_dir_all(&bundle_path)?;
    }

    fs::create_dir_all(&executable_directory)?;
    fs::create_dir_all(contents_path.join("Resources"))?;
    compile_icon(&root, &contents_path.join("Resources"))?;
    notices::write(&contents_path.join("Resources").join(ACKNOWLEDGEMENTS_FILE))?;
    fs::copy(
        root.join("target/release/stargaze"),
        executable_directory.join("stargaze"),
    )?;
    fs::write(contents_path.join("Info.plist"), info_plist())?;
    eprintln!("wrote {}", display(&bundle_path));

    Ok(bundle_path)
}

fn compile_icon(root: &Path, resources_path: &Path) -> Result<()> {
    let partial_plist = root.join("target/release/icon-partial.plist");
    let status = Command::new("xcrun")
        .arg("actool")
        .arg(root.join(ICON_SOURCE))
        .arg("--compile")
        .arg(resources_path)
        .args([
            "--platform",
            "macosx",
            "--minimum-deployment-target",
            MINIMUM_SYSTEM_VERSION,
            "--app-icon",
            ICON_NAME,
            "--bundle-identifier",
            BUNDLE_IDENTIFIER,
            "--output-partial-info-plist",
        ])
        .arg(&partial_plist)
        .stdout(std::process::Stdio::null())
        .status()
        .context("running actool")?;

    ensure!(status.success(), "actool failed to compile the app icon");
    fs::remove_file(&partial_plist).ok();

    Ok(())
}

fn info_plist() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let build_number = std::env::var(BUILD_NUMBER_VARIABLE).unwrap_or_else(|_| version.to_owned());

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>{APP_NAME}</string>
    <key>CFBundleDisplayName</key>
    <string>{APP_NAME}</string>
    <key>CFBundleIdentifier</key>
    <string>{BUNDLE_IDENTIFIER}</string>
    <key>CFBundleExecutable</key>
    <string>stargaze</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{version}</string>
    <key>CFBundleVersion</key>
    <string>{build_number}</string>
    <key>CFBundleIconFile</key>
    <string>{ICON_NAME}</string>
    <key>CFBundleIconName</key>
    <string>{ICON_NAME}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>NSHumanReadableCopyright</key>
    <string>{COPYRIGHT}</string>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
    <key>LSMinimumSystemVersion</key>
    <string>{MINIMUM_SYSTEM_VERSION}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.education</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
"#
    )
}

pub fn display(path: &Path) -> String {
    path.display().to_string()
}
