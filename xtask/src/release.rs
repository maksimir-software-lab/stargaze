//! A direct-download release: the bundle signed with a Developer ID under the hardened
//! runtime, packed into a DMG, notarized by Apple and stapled. Credentials stay in the
//! keychain; only their names come from the environment.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail, ensure};

use crate::{
    bundle::{self, APP_NAME, display},
    workspace_root,
};

/// The `Developer ID Application: …` identity in the login keychain.
const SIGNING_IDENTITY_VARIABLE: &str = "STARGAZE_SIGNING_IDENTITY";
/// A profile stored with `xcrun notarytool store-credentials`.
const NOTARY_PROFILE_VARIABLE: &str = "STARGAZE_NOTARY_PROFILE";
/// Or an App Store Connect API key: its `.p8` file, key id and issuer id.
const NOTARY_KEY_PATH_VARIABLE: &str = "APPLE_NOTARY_KEY_PATH";
const NOTARY_KEY_ID_VARIABLE: &str = "APPLE_NOTARY_KEY_ID";
const NOTARY_ISSUER_ID_VARIABLE: &str = "APPLE_NOTARY_ISSUER_ID";

/// How `notarytool` authenticates, from the environment.
fn notary_credentials() -> Option<Vec<String>> {
    if let Ok(profile) = env::var(NOTARY_PROFILE_VARIABLE) {
        return Some(vec!["--keychain-profile".to_owned(), profile]);
    }

    let key_path = env::var(NOTARY_KEY_PATH_VARIABLE).ok()?;
    let key_id = env::var(NOTARY_KEY_ID_VARIABLE).ok()?;
    let issuer_id = env::var(NOTARY_ISSUER_ID_VARIABLE).ok()?;

    Some(vec![
        "--key".to_owned(),
        key_path,
        "--key-id".to_owned(),
        key_id,
        "--issuer".to_owned(),
        issuer_id,
    ])
}
const AD_HOC_IDENTITY: &str = "-";

fn run(command: &mut Command) -> Result<()> {
    let description = format!("{command:?}");
    let status = command
        .status()
        .with_context(|| format!("running {description}"))?;

    ensure!(status.success(), "{description} failed with {status}");

    Ok(())
}

fn sign(path: &Path, identity: &str) -> Result<()> {
    let mut command = Command::new("codesign");

    command.args(["--force", "--options", "runtime", "--sign", identity]);

    if identity != AD_HOC_IDENTITY {
        command.arg("--timestamp");
    }

    run(command.arg(path))
}

fn create_dmg(bundle_path: &Path, dmg_path: &Path) -> Result<()> {
    let staging = bundle_path.with_file_name("dmg-staging");

    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }

    fs::create_dir_all(&staging)?;
    run(Command::new("ditto")
        .arg(bundle_path)
        .arg(staging.join(format!("{APP_NAME}.app"))))?;
    std::os::unix::fs::symlink("/Applications", staging.join("Applications"))?;

    if dmg_path.exists() {
        fs::remove_file(dmg_path)?;
    }

    run(Command::new("hdiutil")
        .args([
            "create",
            "-volname",
            APP_NAME,
            "-format",
            "UDZO",
            "-srcfolder",
        ])
        .arg(&staging)
        .arg(dmg_path))?;
    fs::remove_dir_all(&staging)?;

    Ok(())
}

fn notarize(dmg_path: &Path, credentials: &[String]) -> Result<()> {
    run(Command::new("xcrun")
        .args(["notarytool", "submit"])
        .arg(dmg_path)
        .args(credentials)
        .arg("--wait"))?;
    run(Command::new("xcrun")
        .args(["stapler", "staple"])
        .arg(dmg_path))?;
    run(Command::new("xcrun")
        .args(["stapler", "validate"])
        .arg(dmg_path))
}

fn dmg_path() -> PathBuf {
    workspace_root()
        .join("target/release")
        .join(format!("{APP_NAME}-{}.dmg", env!("CARGO_PKG_VERSION")))
}

pub fn run_release(is_unsigned: bool) -> Result<()> {
    let maybe_identity = env::var(SIGNING_IDENTITY_VARIABLE).ok();
    let identity = match (&maybe_identity, is_unsigned) {
        (_, true) => AD_HOC_IDENTITY.to_owned(),
        (Some(identity), false) => identity.clone(),
        (None, false) => bail!(
            "set {SIGNING_IDENTITY_VARIABLE} to your \"Developer ID Application: …\" identity \
             (see `security find-identity -v -p codesigning`), or pass --is-unsigned for a \
             local test build"
        ),
    };
    let bundle_path = bundle::build()?;
    let dmg_path = dmg_path();

    sign(&bundle_path, &identity)?;
    run(Command::new("codesign")
        .args(["--verify", "--deep", "--strict", "--verbose=2"])
        .arg(&bundle_path))?;
    create_dmg(&bundle_path, &dmg_path)?;

    if is_unsigned {
        eprintln!("wrote unsigned {}", display(&dmg_path));

        return Ok(());
    }

    sign(&dmg_path, &identity)?;

    match notary_credentials() {
        Some(credentials) => {
            notarize(&dmg_path, &credentials)?;
            run(Command::new("spctl")
                .args(["--assess", "--type", "open", "--context"])
                .arg("context:primary-signature")
                .arg("--verbose")
                .arg(&dmg_path))?;
            eprintln!("wrote notarized {}", display(&dmg_path));
        }
        None => eprintln!(
            "wrote signed {} without notarization; set {NOTARY_PROFILE_VARIABLE}, or \
             {NOTARY_KEY_PATH_VARIABLE}, {NOTARY_KEY_ID_VARIABLE} and {NOTARY_ISSUER_ID_VARIABLE}, \
             to notarize",
            display(&dmg_path)
        ),
    }

    Ok(())
}
