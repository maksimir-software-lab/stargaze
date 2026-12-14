use std::time::{Duration, Instant};

use gpui::{Context, div, prelude::*, px};
use serde::{Deserialize, Serialize};

use super::SkyView;
use crate::{
    network,
    ui::{Theme, switch},
};

const ENDPOINT: &str = "https://stargaze.maksimir.dev/api/active";
const CHECK_INTERVAL: Duration = Duration::from_secs(300);
const TIMEOUT: Duration = Duration::from_secs(5);
const SECONDS_PER_DAY: i64 = 86_400;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Usage {
    installation: Option<String>,
    last_day: Option<i64>,
}

impl Usage {
    fn toggle(&mut self) {
        self.installation = if self.installation.is_some() {
            None
        } else {
            let mut bytes = [0; 16];

            getrandom::fill(&mut bytes)
                .ok()
                .map(|()| format!("{:032x}", u128::from_be_bytes(bytes)))
        };
        self.last_day = None;
    }

    fn pending(&self, day: i64, is_offline: bool) -> Option<&str> {
        if is_offline || self.last_day == Some(day) {
            return None;
        }

        self.installation.as_deref()
    }
}

fn report(installation: &str) -> bool {
    if network::is_offline() {
        return false;
    }

    ureq::post(ENDPOINT)
        .header("X-Stargaze-Version", env!("CARGO_PKG_VERSION"))
        .header("X-Stargaze-Installation", installation)
        .config()
        .max_redirects(0)
        .timeout_global(Some(TIMEOUT))
        .build()
        .send_empty()
        .is_ok_and(|response| response.status() == 204)
}

impl SkyView {
    pub(super) fn check_usage(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.next_usage_check = now + CHECK_INTERVAL;
        let day = jiff::Timestamp::now()
            .as_second()
            .div_euclid(SECONDS_PER_DAY);
        let Some(installation) = self
            .settings
            .preferences
            .usage
            .pending(day, network::is_offline())
        else {
            return;
        };
        let installation = installation.to_owned();
        let sending =
            cx.background_spawn(async move { report(&installation).then_some(installation) });

        cx.spawn(async move |this, cx| {
            if let Some(sent) = sending.await {
                this.update(cx, |view, _| {
                    let usage = &mut view.settings.preferences.usage;

                    if usage.installation.as_ref() == Some(&sent) {
                        usage.last_day = Some(day);
                        view.settings.save();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn usage_control(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let is_enabled = self.settings.preferences.usage.installation.is_some();
        let toggle = div()
            .id("usage-toggle")
            .flex()
            .gap(px(10.0))
            .items_center()
            .cursor_pointer()
            .child(switch(theme, f64::from(u8::from(is_enabled))))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(theme.primary())
                    .child("Share daily usage"),
            )
            .on_click(cx.listener(|view, _, _, cx| {
                view.settings.preferences.usage.toggle();
                view.settings.save();
                view.next_usage_check = Instant::now();
                cx.notify();
            }));
        let privacy = div()
            .id("usage-privacy")
            .text_size(px(12.0))
            .text_color(theme.accent())
            .cursor_pointer()
            .child("Privacy policy")
            .on_click(|_, _, cx| cx.open_url("https://stargaze.maksimir.dev/privacy"));

        div()
            .id("usage-sharing")
            .flex()
            .flex_col()
            .gap(px(5.0))
            .px(px(8.0))
            .child(div().flex().gap(px(10.0)).items_center().child(toggle).child(privacy))
            .child(div().text_size(px(12.0)).text_color(theme.secondary())
                .child("Send a random installation ID and app version on days you use Stargaze. No location or searches."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharing_requires_consent_and_an_online_new_day() {
        let mut usage = Usage::default();
        assert_eq!(usage.pending(1, false), None);
        usage.toggle();
        let first = usage.pending(1, false).expect("enabled").to_owned();
        assert_eq!(first.len(), 32);
        assert_eq!(usage.pending(1, true), None);
        usage.last_day = Some(1);
        assert_eq!(usage.pending(1, false), None);
        assert_eq!(usage.pending(2, false), Some(first.as_str()));
        usage.toggle();
        assert_eq!(usage, Usage::default());
        usage.toggle();
        assert_ne!(usage.pending(2, false), Some(first.as_str()));
    }
}
