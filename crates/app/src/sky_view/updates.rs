use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use gpui::{Context, div, prelude::*, px};
use semver::Version;
use serde::Deserialize;

use super::SkyView;
use crate::{
    network,
    ui::{Theme, chip, panel},
};

const LATEST: &str = "https://api.github.com/repos/maksimir-software-lab/stargaze/releases/latest";
const INSTALLED: &str = env!("CARGO_PKG_VERSION");
const MAX_RESPONSE_BYTES: u64 = 256 * 1024;

#[derive(Debug, PartialEq)]
pub(super) enum Update {
    Idle,
    Checking,
    Offline,
    Failed,
    Current,
    Available { version: Version, show_notice: bool },
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

fn compare_release(json: &str, installed: &str) -> Result<Update> {
    let release: Release = serde_json::from_str(json)?;
    let version = Version::parse(
        release
            .tag_name
            .strip_prefix('v')
            .context("missing v prefix")?,
    )?;
    ensure!(
        !release.draft && !release.prerelease && version.pre.is_empty() && version.build.is_empty(),
        "expected a stable release"
    );
    if version.cmp_precedence(&Version::parse(installed)?).is_gt() {
        return Ok(Update::Available {
            version,
            show_notice: true,
        });
    }
    Ok(Update::Current)
}

fn latest_release() -> Result<Update> {
    network::ensure_online(LATEST)?;
    let json = ureq::get(LATEST)
        .header("User-Agent", "Stargaze")
        .config()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .call()?
        .into_body()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_string()?;
    compare_release(&json, INSTALLED)
}

impl Update {
    fn dismiss(&mut self) {
        if let Self::Available { show_notice, .. } = self {
            *show_notice = false;
        }
    }
}

impl SkyView {
    pub(super) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if network::is_offline() {
            self.update = Update::Offline;
            return;
        }
        if self.update == Update::Checking {
            return;
        }
        self.update = Update::Checking;
        cx.notify();
        let request = cx.background_spawn(async { latest_release() });
        cx.spawn(async move |this, cx| {
            let result = request.await.unwrap_or(Update::Failed);
            this.update(cx, |view, cx| {
                view.update = result;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn download_button(
        theme: Theme,
        version: &Version,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let url = format!("https://stargaze.maksimir.dev/downloads/Stargaze-{version}.dmg");
        chip(theme, format!("Download {version}"), true)
            .id("download-update")
            .on_click(cx.listener(move |view, _, _, cx| {
                view.update.dismiss();
                cx.open_url(&url);
                cx.notify();
            }))
    }

    pub(super) fn update_controls(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let status = match &self.update {
            Update::Idle | Update::Available { .. } => None,
            Update::Checking => Some("Checking for updates…"),
            Update::Offline => Some("Updates are disabled in offline mode."),
            Update::Failed => Some("Couldn’t check for updates. Try again."),
            Update::Current => Some("Stargaze is up to date."),
        };
        let row = div().flex().items_center().justify_between().child(
            div()
                .text_size(px(12.5))
                .text_color(theme.primary())
                .child(format!("Stargaze {INSTALLED}")),
        );
        let row = match &self.update {
            Update::Checking | Update::Offline => row,
            _ => row.child(
                chip(theme, "Check for Updates", true)
                    .id("check-updates")
                    .on_click(cx.listener(|view, _, _, cx| view.check_for_updates(cx))),
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(row)
            .when_some(
                match &self.update {
                    Update::Available { version, .. } => Some(version),
                    _ => None,
                },
                |controls, version| {
                    controls.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(11.5))
                            .text_color(theme.primary())
                            .child("Update available")
                            .child(Self::download_button(theme, version, cx)),
                    )
                },
            )
            .children(status.map(|message| {
                div()
                    .text_size(px(11.5))
                    .text_color(theme.secondary())
                    .child(message)
            }))
    }

    pub(super) fn update_notice(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let Update::Available {
            version,
            show_notice: true,
        } = &self.update
        else {
            return None;
        };
        if self.onboarding.is_active() || self.globe.is_open() || self.panels.settings.value() > 0.0
        {
            return None;
        }
        Some(
            panel(theme, 1.0)
                .id("update-notice")
                .occlude()
                .absolute()
                .top(px(48.0))
                .right(px(12.0))
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(theme.primary())
                        .child(format!("Stargaze {version} is available")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(Self::download_button(theme, version, cx))
                        .child(chip(theme, "Later", false).id("dismiss-update").on_click(
                            cx.listener(|view, _, _, cx| {
                                view.update.dismiss();
                                cx.notify();
                            }),
                        )),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_numeric_versions_and_never_downgrades() {
        let release = r#"{"tag_name":"v0.10.0","draft":false,"prerelease":false}"#;
        assert_eq!(
            compare_release(release, "0.2.9").unwrap(),
            Update::Available {
                version: Version::new(0, 10, 0),
                show_notice: true
            }
        );
        for installed in ["0.10.0", "0.10.0+local", "1.0.0"] {
            assert_eq!(
                compare_release(release, installed).unwrap(),
                Update::Current
            );
        }
    }

    #[test]
    fn dismissing_the_notice_keeps_the_download_available() {
        let mut update = compare_release(
            r#"{"tag_name":"v0.2.1","draft":false,"prerelease":false}"#,
            "0.2.0",
        )
        .unwrap();
        update.dismiss();
        assert_eq!(
            update,
            Update::Available {
                version: Version::new(0, 2, 1),
                show_notice: false,
            }
        );
    }

    #[test]
    fn rejects_unpublished_or_invalid_releases() {
        for release in [
            "{}",
            r#"{"tag_name":"v1.0.0","draft":true,"prerelease":false}"#,
            r#"{"tag_name":"v1.0.0","draft":false,"prerelease":true}"#,
            r#"{"tag_name":"v1.0.0-beta","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v1.0.0/other","draft":false,"prerelease":false}"#,
        ] {
            assert!(compare_release(release, "0.2.0").is_err());
        }
    }

    #[test]
    #[ignore = "contacts GitHub"]
    fn reads_live_release() {
        latest_release().unwrap();
    }
}
