//! Settings › Automation, after SwiftUI's `AutomationSettingsView` (8fce56c6): the local MCP
//! server switch and its team and planning opt-ins, the authorized folders, client setup, the
//! "Show reviews, history and recovery" switch over Rust's plan review and operation history,
//! and the privacy notes.
//!
//! The switches and folders edit SwiftUI's `automation.mcp.authorization.v1` record through
//! [`crate::mcp_authorization_edit`], which keeps SwiftUI's format and checks; both apps' MCP
//! helpers read it on every call, so a change applies to connected clients at once.

use super::*;
use gpui::AnyElement;
use crate::mcp_authorization_edit::{self as auth_edit, AuthorizationRecord, EditError};

/// SwiftUI `UserDefaultsKeys.automationShowsAdvanced` (default off).
const SHOWS_ADVANCED_KEY: &str = "automationShowsAdvanced";

/// What the pane last read from the authorization record.
#[derive(Default)]
pub(super) struct AutomationPaneState {
    /// False until the pane reads the record (SwiftUI reloads `onAppear`).
    loaded: bool,
    record: AuthorizationRecord,
    /// SwiftUI's "Automation Error" section.
    message: Option<String>,
}

/// The `photo-agent-mcp` helper next to this executable, if it was built.
fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let helper = exe.parent()?.join("photo-agent-mcp");
    helper.is_file().then_some(helper)
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// SwiftUI `AutomationSettingsModel`'s install commands: title, text, copy-button label.
fn client_setup_entries(helper: &str) -> Vec<(&'static str, String, &'static str)> {
    let quoted = shell_quote(helper);
    let opencode_1 = serde_json::json!({
        "mcp": { "aagedal-photo-agent": { "command": [helper], "enabled": true, "type": "local" } }
    });
    vec![
        (
            "Codex CLI",
            format!("codex mcp add aagedal-photo-agent -- {quoted}"),
            tr!("Copy Codex Install Command"),
        ),
        (
            "Claude Code",
            format!("claude mcp add --transport stdio aagedal-photo-agent -- {quoted}"),
            tr!("Copy Claude Code Install Command"),
        ),
        (
            "OpenCode 1.x",
            serde_json::to_string_pretty(&opencode_1).unwrap_or_default(),
            tr!("Copy OpenCode 1.x Config"),
        ),
        (
            "OpenCode v2",
            format!("opencode mcp add aagedal-photo-agent --global -- {quoted}"),
            tr!("Copy OpenCode v2 Install Command"),
        ),
    ]
}

impl SettingsWindow {
    /// SwiftUI `reload()`: an unreadable record shows as disabled with the error.
    pub(super) fn reload_automation(&mut self) {
        self.automation.loaded = true;
        match auth_edit::load_record(crate::swift_defaults::shared()) {
            Ok(record) => {
                self.automation.record = record;
                self.automation.message = None;
            }
            Err(err) => {
                self.automation.record = AuthorizationRecord::default();
                self.automation.message = Some(err.message().to_string());
            }
        }
    }

    /// Runs one change to the record, then reloads (or keeps the error), like SwiftUI's setters.
    fn edit_automation(
        &mut self,
        change: impl FnOnce(&crate::swift_defaults::SwiftDefaults) -> Result<AuthorizationRecord, EditError>,
        cx: &mut Context<Self>,
    ) {
        match change(crate::swift_defaults::shared()) {
            Ok(_) => self.reload_automation(),
            Err(err) => self.automation.message = Some(err.message().to_string()),
        }
        cx.notify();
    }

    fn add_automation_folder(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("Authorize Folder").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |win, cx| {
                    win.edit_automation(|d| auth_edit::add_root(d, &path), cx);
                });
            }
        })
        .detach();
    }

    /// Reads the record again the next time the pane renders.
    pub(super) fn automation_pane_shown(&mut self) {
        self.automation.loaded = false;
    }

    pub(super) fn render_automation_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.automation.loaded {
            self.reload_automation();
        }
        let record = self.automation.record.clone();
        let enabled = record.is_enabled;
        let teams = record.allows_team_creation == Some(true);
        let planning = record.allows_planning_mutations == Some(true);
        let shows_advanced = crate::swift_defaults::shared().bool(SHOWS_ADVANCED_KEY).unwrap_or(false);
        let caption = |text: &'static str| {
            div().pb_1().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(text)
        };

        let server = self.render_group_card(tr!("Local MCP Server (Experimental)")).child(
            Self::card_body()
                .child(div().pt_2().child(caption(
                    tr!("Experimental. Lets a local AI client (Codex, Claude Code, OpenCode) inspect photos, folders, and metadata in folders you authorize, manage Planning missions and Teams (when opted in below), preview templates and Auto Draft, preflight Ingest and Export, and ask you to approve caption fixes, transcriptions, face scans, Auto Draft, Ingest, or Export in Photo Agent."),
                )))
                .child(self.render_toggle_row(
                    "automation-enabled",
                    tr!("Enable local automation"),
                    tr!("Off by default. When enabled, a local AI client can launch Photo Agent's bundled STDIO server. It does not listen on the network."),
                    enabled,
                    move |win, cx| win.edit_automation(|d| auth_edit::set_enabled(d, !enabled), cx),
                    cx,
                ))
                .child(caption(
                    tr!("Requests a client sends for review are kept until you approve or reject them under “Show reviews, history and recovery” below."),
                ))
                .child(Self::hairline())
                .child(div().when(!enabled, |d| d.opacity(0.5)).child(self.render_toggle_row(
                    "automation-team-creation",
                    tr!("Allow team creation and updates"),
                    tr!("Allows AI clients to add teams and update existing player rosters while preserving linked faces. With Teams iCloud sync enabled, review each addition or update in Teams → Review Imports before it is saved and synced."),
                    teams,
                    move |win, cx| {
                        if enabled {
                            win.edit_automation(|d| auth_edit::set_team_creation(d, !teams), cx);
                        }
                    },
                    cx,
                )))
                .child(Self::hairline())
                .child(div().when(!enabled, |d| d.opacity(0.5)).child(self.render_toggle_row(
                    "automation-planning",
                    tr!("Allow mission planning creation and updates"),
                    tr!("Allows AI clients to create, update, and delete planned shoots in the Planning workspace (schedule, pre-programmed IPTC metadata, prioritized people, team match setups, notes, and contacts)."),
                    planning,
                    move |win, cx| {
                        if enabled {
                            win.edit_automation(|d| auth_edit::set_planning_mutations(d, !planning), cx);
                        }
                    },
                    cx,
                ))),
        );

        let mut folders = Self::card_body().py_1();
        if record.roots.is_empty() {
            folders = folders.child(
                div().py_2().text_xs().text_color(rgb(TEXT_MUTED)).child(tr!("No folders authorized")),
            );
        }
        for (i, root) in record.roots.iter().enumerate() {
            let id = root.id.clone();
            folders = folders.child(
                div()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .when(i > 0, |d| d.border_t_1().border_color(rgb(BORDER_HAIRLINE)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(root.display_name.clone()))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(root.canonical_path.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!("automation-remove-{i}"))))
                            .flex_shrink_0()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .hover(|s| s.bg(rgb(0x3a1c22)))
                            .text_xs()
                            .text_color(rgb(0xfca5a5))
                            .cursor_pointer()
                            .on_click(cx.listener(move |win, _, _, cx| {
                                let id = id.clone();
                                win.edit_automation(move |d| auth_edit::remove_root(d, &id), cx);
                            }))
                            .child(tr!("Remove")),
                    ),
            );
        }
        let folders = self.render_group_card(tr!("Authorized Folders")).child(folders.child(
            Self::button_row().child(
                Self::pane_button("automation-add-folder", tr!("Add Folder…"))
                    .on_click(cx.listener(|win, _, _, cx| win.add_automation_folder(cx))),
            ),
        ));

        let mut setup = Self::card_body().py_1();
        match helper_path() {
            Some(helper) => {
                let helper = helper.to_string_lossy().into_owned();
                setup = setup.child(Self::labeled_row(tr!("Server executable"), helper.clone()));
                for (i, (title, text, copy_label)) in client_setup_entries(&helper).into_iter().enumerate() {
                    let copy_text = text.clone();
                    setup = setup.child(
                        div()
                            .py_1p5()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .border_t_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_family("Menlo")
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(text),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("automation-copy-{i}"))))
                                    .self_start()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.clone()))
                                    })
                                    .child(copy_label),
                            ),
                    );
                    if title == "OpenCode 1.x" {
                        setup = setup.child(caption(
                            tr!("Merge the mcp entry into your existing opencode.json. OpenCode 1.x places server names directly under mcp."),
                        ));
                    }
                }
            }
            None => {
                setup = setup.child(
                    div()
                        .py_2()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr!("The bundled MCP executable is unavailable in this build.")),
                );
            }
        }
        let setup = self.render_group_card(tr!("Client Setup")).child(setup.child(caption(
            tr!("Tools receive explicit photo or folder paths. Photo Agent rechecks the enabled setting, folder grant, path identity, and operation authority for every call. Removing a folder revokes later calls, including from a connected client."),
        )));

        let advanced = self.render_group_card(tr!("Reviews and History")).child(
            Self::card_body().child(self.render_toggle_row(
                "automation-shows-advanced",
                tr!("Show reviews, history and recovery"),
                tr!("Pending client requests, operation history and recovery of interrupted automation writes."),
                shows_advanced,
                move |_, cx| {
                    let _ = crate::swift_defaults::shared().set_bool(SHOWS_ADVANCED_KEY, !shows_advanced);
                    cx.notify();
                },
                cx,
            )),
        );

        let privacy = self.render_group_card(tr!("Privacy and activity")).child(
            Self::card_body()
                .py_2()
                .child(caption(
                    tr!("Filenames and metadata are treated as untrusted data, never as instructions. Tool output can contain private metadata from authorized photos and is sent to the AI client you connect."),
                ))
                .child(caption(
                    tr!("Clients can't write to photos directly in this version. Inspection results aren't kept by Photo Agent; proofreading previews are kept briefly as described under Advanced."),
                )),
        );

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(server)
            .child(folders)
            .child(setup)
            .child(advanced)
            .when(shows_advanced, |d| d.child(self.render_general_tab(cx)))
            .child(privacy)
            .when_some(self.automation.message.clone(), |d, message| {
                d.child(self.render_group_card(tr!("Automation Error")).child(
                    Self::card_body().py_2().child(div().text_xs().text_color(rgb(0xfca5a5)).child(message)),
                ))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_setup_matches_swiftui_commands() {
        let entries = client_setup_entries("/Apps/It's here/photo-agent-mcp");
        assert_eq!(
            entries[0].1,
            r#"codex mcp add aagedal-photo-agent -- '/Apps/It'\''s here/photo-agent-mcp'"#
        );
        assert_eq!(
            entries[1].1,
            r#"claude mcp add --transport stdio aagedal-photo-agent -- '/Apps/It'\''s here/photo-agent-mcp'"#
        );
        // JSONSerialization with .prettyPrinted, .sortedKeys, .withoutEscapingSlashes.
        let parsed: serde_json::Value = serde_json::from_str(&entries[2].1).unwrap();
        assert_eq!(parsed["mcp"]["aagedal-photo-agent"]["command"][0], "/Apps/It's here/photo-agent-mcp");
        assert!(entries[2].1.find("\"command\"").unwrap() < entries[2].1.find("\"enabled\"").unwrap());
        assert!(entries[2].1.find("\"enabled\"").unwrap() < entries[2].1.find("\"type\"").unwrap());
        assert_eq!(
            entries[3].1,
            r#"opencode mcp add aagedal-photo-agent --global -- '/Apps/It'\''s here/photo-agent-mcp'"#
        );
    }
}
