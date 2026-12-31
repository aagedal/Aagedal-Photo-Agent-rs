//! Export & Publishing › Web Downloads (SwiftUI `WebDownloadsSettingsView`). SwiftUI bundles
//! gallery-dl and yt-dlp in a private Python runtime, with Check for Updates, Update Packages
//! and Restore Bundled Versions. This app has no such runtime: its Web Import reads image links
//! from a page itself. The pane shows the same rows, says what this app does instead, and
//! reports the tools if they happen to be installed on the PATH.

use super::*;

/// The installed version of a command-line tool on the PATH, if any.
fn tool_version(name: &str) -> Option<String> {
    let out = std::process::Command::new(name).arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().map(|l| l.trim().to_string()).filter(|l| !l.is_empty())
}

impl SettingsWindow {
    pub(in crate::settings_window) fn render_web_downloads_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let history = crate::web_import::load_web_import_history();
        let mut tools = Self::card_body();
        for name in ["gallery-dl", "yt-dlp"] {
            tools = tools.child(Self::labeled_row(
                name,
                tool_version(name)
                    .map(|v| tr!("%@ (on PATH, not used by this app)", v))
                    .unwrap_or_else(|| tr!("Unavailable").to_string()),
            ));
        }
        tools = tools
            .child(Self::pane_caption(
                tr!("Photo Agent runs both tools in its private Python runtime and updates them separately from the app. This app doesn't bundle them, so Instagram and X post import and video downloads stay in Photo Agent."),
            ))
            .child(Self::hairline())
            .child(Self::labeled_row(tr!("Web Import"), tr!("Built in")))
            .child(Self::labeled_row(
                tr!("Downloaded so far"),
                match history.records.len() {
                    1 => tr!("1 image").to_string(),
                    n => tr!("%lld images", n),
                },
            ))
            .child(Self::pane_caption(
                tr!("Web Import finds the images on a web page and downloads the ones you pick into the open folder."),
            ))
            .child(Self::button_row().child(
                Self::pane_button("web-downloads-open", tr!("Open Web Import…")).on_click(cx.listener(
                    |win, _, _, cx| {
                        win.app.update(cx, |a, cx| a.open_web_import_modal(cx));
                        PhotoApp::activate_main_window(cx);
                    },
                )),
            ));
        Self::pane_stack()
            .child(self.render_group_card(tr!("Web Download Tools")).child(tools))
            .into_any_element()
    }
}
