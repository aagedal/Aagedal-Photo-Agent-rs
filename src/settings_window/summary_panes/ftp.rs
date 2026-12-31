//! Export & Publishing › FTP (SwiftUI `SettingsView.ftpTab`): the FTP servers (SwiftUI's
//! `ftpConnections`, passwords in the keychain, through Rust's Upload store) with Add, Edit and
//! Delete, and "Always render RAW files to JPEG before upload" (`ftpAlwaysRenderRAW`). The
//! server form itself is the Upload drawer's.

use super::*;
use crate::swift_settings::keys;
use crate::upload::{UploadDestination, UploadProtocol};

/// SwiftUI `FTPConnection.transportSecurity.badgeTitle` and whether it is insecure. This app
/// keeps no "verification off" flag, so encrypted servers show their protocol.
pub(super) fn security_badge(protocol: UploadProtocol) -> (&'static str, bool) {
    match protocol {
        UploadProtocol::Sftp => ("SFTP", false),
        UploadProtocol::Ftps => ("FTPS", false),
        _ => (tr!("Insecure FTP"), true),
    }
}

/// `scheme://host:port` for the list, as SwiftUI shows it.
pub(super) fn server_address(d: &UploadDestination) -> String {
    let host_port = d.target.split('/').next().unwrap_or("").trim();
    let default_port = match d.protocol {
        UploadProtocol::Sftp => 22,
        _ => 21,
    };
    let with_port = if host_port.is_empty() {
        tr!("(no host)").to_string()
    } else if host_port.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) {
        host_port.to_string()
    } else {
        format!("{host_port}:{default_port}")
    };
    format!("{}://{with_port}", d.protocol.scheme())
}

impl SettingsWindow {
    fn confirm_delete_ftp_server(&mut self, id: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &tr!("Delete “%@”?", name),
            Some(tr!("The server and its saved password are removed from this Mac. This can't be undone.")),
            &[gpui::PromptButton::new(tr!("Delete")), gpui::PromptButton::cancel(tr!("Cancel"))],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            let _ = this.update(cx, |win, cx| {
                let removed = win
                    .app
                    .update(cx, |a, cx| a.delete_upload_destination_from_settings(&id, cx));
                if !removed {
                    win.set_banner(false, tr!("The last upload destination can't be deleted."));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::settings_window) fn render_ftp_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let servers: Vec<UploadDestination> = self
            .app
            .read(cx)
            .upload_destinations_for_settings()
            .iter()
            .filter(|d| d.protocol != UploadProtocol::LocalFolder)
            .cloned()
            .collect();
        let always_render_raw = crate::swift_settings::bridge().ftp_always_render_raw();

        let mut list = Self::card_body().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pb_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(tr!("FTP Servers")),
                )
                .child(Self::pane_button("ftp-add", tr!("Add FTP Server…")).on_click(cx.listener(
                    |win, _, _, cx| {
                        win.app.update(cx, |a, cx| a.add_ftp_destination_from_settings(cx));
                        PhotoApp::activate_main_window(cx);
                    },
                ))),
        );
        if servers.is_empty() {
            list = list.child(
                div()
                    .py_4()
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("No FTP servers configured")),
            );
        }
        for (i, d) in servers.iter().enumerate() {
            let (badge, insecure) = security_badge(d.protocol);
            let edit_id = d.id.clone();
            let delete_id = d.id.clone();
            let delete_name = d.name.clone();
            list = list.child(
                div()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_t_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(d.name.clone()))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(format!("{} · {}", server_address(d), d.render_mode.label())),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if insecure { rgb(0xf5a524) } else { rgb(ACCENT_GREEN) })
                                    .child(if insecure { format!("⚠ {badge}") } else { format!("✓ {badge}") }),
                            ),
                    )
                    .child(
                        Self::pane_button_dyn(format!("ftp-edit-{i}"), tr!("Edit")).on_click(cx.listener(
                            move |win, _, _, cx| {
                                win.app.update(cx, |a, cx| a.edit_upload_destination_from_settings(&edit_id, cx));
                                PhotoApp::activate_main_window(cx);
                            },
                        )),
                    )
                    .child(
                        Self::pane_button_dyn(format!("ftp-delete-{i}"), tr!("Delete"))
                            .text_color(rgb(ACCENT_RED))
                            .on_click(cx.listener(move |win, _, window, cx| {
                                win.confirm_delete_ftp_server(delete_id.clone(), delete_name.clone(), window, cx)
                            })),
                    ),
            );
        }

        let options = Self::card_body().child(self.render_toggle_row(
            "ftp-always-render-raw",
            tr!("Always render RAW files to JPEG before upload"),
            tr!("When on (default), RAW files render to JPEG automatically. When off, unedited RAW files upload as their original containers (and “Skip Edited” also sends edited RAW files as originals)."),
            always_render_raw,
            move |win, _cx| {
                win.write_swift_pref(
                    keys::FTP_ALWAYS_RENDER_RAW,
                    crate::swift_defaults::DefaultsValue::Bool(!always_render_raw),
                );
            },
            cx,
        ));

        Self::pane_stack()
            .child(self.render_synced_group_card(tr!("FTP"), &[keys::FTP_CONNECTIONS]).child(list))
            .child(self.render_group_card(tr!("Upload")).child(options))
            .child(Self::pane_caption(
                tr!("Shared with Photo Agent: servers and their keychain passwords. Edit opens the server in the Upload drawer, where each server also chooses what to render before upload (RAW & Edited, All, or Skip Edited)."),
            ))
            .into_any_element()
    }

    /// [`Self::pane_button`] with a runtime id.
    fn pane_button_dyn(id: String, label: &'static str) -> gpui::Stateful<Div> {
        div()
            .id(ElementId::Name(SharedString::from(id)))
            .flex_shrink_0()
            .px_2p5()
            .py_1()
            .rounded_md()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            .text_xs()
            .text_color(rgb(TEXT_PRIMARY))
            .cursor_pointer()
            .child(label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dest(protocol: UploadProtocol, target: &str) -> UploadDestination {
        UploadDestination { protocol, target: target.into(), ..UploadDestination::default() }
    }

    #[test]
    fn addresses_and_badges_match_swiftui() {
        assert_eq!(server_address(&dest(UploadProtocol::Ftp, "ftp.example.com/in")), "ftp://ftp.example.com:21");
        assert_eq!(server_address(&dest(UploadProtocol::Ftps, "ftp.example.com:990/in")), "ftps://ftp.example.com:990");
        assert_eq!(server_address(&dest(UploadProtocol::Sftp, "host")), "sftp://host:22");
        assert_eq!(security_badge(UploadProtocol::Ftp), ("Insecure FTP", true));
        assert_eq!(security_badge(UploadProtocol::Ftps), ("FTPS", false));
    }
}
