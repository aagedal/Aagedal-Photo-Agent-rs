//! Application › Updates (SwiftUI `SettingsView.updatesTab`): the installed version, Sparkle's
//! automatic-check switch and frequency (shared keys, see `crate::updater`), and Check Now.

use super::*;
use crate::updater::{CHECK_INTERVALS, UpdatePrefs, UpdateState};

impl SettingsWindow {
    pub(in crate::settings_window) fn render_updates_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let defaults = crate::swift_defaults::shared();
        let prefs = UpdatePrefs::load(defaults);
        let state = UpdateState::load();
        // The closest of SwiftUI's three choices.
        let interval = CHECK_INTERVALS
            .iter()
            .map(|(secs, _)| *secs)
            .min_by_key(|secs| secs.abs_diff(prefs.interval_secs))
            .unwrap_or(crate::updater::DAY);

        let version = Self::card_body().child(Self::labeled_row(tr!("Installed"), crate::updater::current_version()));

        let mut automatic = Self::card_body()
            .child(self.render_toggle_row(
                "updates-automatic",
                tr!("Automatically check for updates"),
                tr!("Checks when the app starts, at most once a day. A new version is shown with its release notes; nothing is installed for you."),
                prefs.automatic_checks,
                move |win, _cx| {
                    if let Err(err) = UpdatePrefs::set_automatic_checks(
                        crate::swift_defaults::shared(),
                        !prefs.automatic_checks,
                    ) {
                        win.set_banner(false, tr!("Couldn’t save the setting: %@", format!("{err:#}")));
                    }
                },
                cx,
            ));
        if prefs.automatic_checks {
            automatic = automatic.child(Self::form_row(
                tr!("Check frequency"),
                Self::choice_chips(
                    "updates-interval",
                    &CHECK_INTERVALS,
                    interval,
                    |win, secs, _cx| {
                        if let Err(err) = UpdatePrefs::set_interval(crate::swift_defaults::shared(), secs) {
                            win.set_banner(false, tr!("Couldn’t save the setting: %@", format!("{err:#}")));
                        }
                    },
                    cx,
                ),
            ));
        }

        let last_check = state
            .last_check
            .and_then(|secs| chrono::DateTime::from_timestamp(secs as i64, 0))
            .map(|t| crate::locale_format::format_local_date_time(&t, crate::locale_format::TimeStyle::Shortened))
            .unwrap_or_else(|| tr!("Never").to_string());
        let mut check = Self::card_body()
            .child(Self::labeled_row(tr!("Last checked"), last_check));
        if let Some(skipped) = &state.skipped_version {
            check = check.child(Self::labeled_row(tr!("Skipped version"), skipped.clone()));
        }
        check = check
            .child(Self::pane_caption(
                tr!("Updates come from the Aagedal Photo Agent (Rust) releases. Download opens the file for this computer, or the release page, in your browser."),
            ))
            .child(Self::button_row().child(
                Self::pane_button("updates-check-now", tr!("Check Now")).on_click(cx.listener(|_, _, _, cx| {
                    crate::updater::check_for_updates(cx);
                })),
            ));

        Self::pane_stack()
            .child(self.render_group_card(tr!("Current Version")).child(version))
            .child(
                self.render_group_card(tr!("Automatic Updates")).child(automatic),
            )
            .child(self.render_group_card(tr!("Check for Updates")).child(check))
            .into_any_element()
    }
}
