//! Library & Metadata › Quick Lists (SwiftUI `SettingsView.quickListsTab`): the eight
//! `QuickListType` autocomplete lists in `Lists/quick/<type>.txt`, each with its entry count and
//! an editor (SwiftUI's `KeywordListEditor` sheet, inline here). Files use the approved-list
//! format and the same safe writes as the other list editors: an outside change is never
//! overwritten silently, and an unreadable file is never replaced.

use super::*;
use crate::app_paths::SharedLibrary;
use crate::list_store::{ContentFingerprint, ListFileRead, ListSaveError, write_list_file_checked};

/// SwiftUI `QuickListType`: raw value (the file name) and display name (a catalog key, shown
/// through `tr`).
pub(super) const QUICK_LISTS: [(&str, &str); 8] = [
    ("keywords", "Keywords"),
    ("personShown", "Person Shown"),
    ("copyright", "Copyright"),
    ("creator", "Creator"),
    ("credit", "Credit"),
    ("city", "City"),
    ("country", "Country"),
    ("event", "Event"),
];

/// "1 entry" / "N entries", translated.
fn entries_label(count: usize) -> String {
    if count == 1 { tr!("1 entry").to_string() } else { tr!("%lld entries", count) }
}

fn list_path(raw: &str) -> std::path::PathBuf {
    SharedLibrary::Lists.dir().join("quick").join(format!("{raw}.txt"))
}

/// What reading a quick list found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum QuickListRead {
    Entries(Vec<String>, Option<ContentFingerprint>),
    Unreadable(String),
}

pub(super) fn read_quick_list(path: &std::path::Path) -> QuickListRead {
    match crate::swift_lists::read_managed_list_file(path) {
        ListFileRead::Missing => QuickListRead::Entries(Vec::new(), None),
        ListFileRead::Unreadable(err) => QuickListRead::Unreadable(err),
        ListFileRead::Bytes(bytes) => match crate::swift_lists::decode_managed_text(&bytes) {
            Ok(text) => QuickListRead::Entries(
                crate::swift_lists::parse_approved_list(text),
                Some(ContentFingerprint::of(&bytes)),
            ),
            Err(err) => QuickListRead::Unreadable(err),
        },
    }
}

/// Writes `entries` as SwiftUI does, unless the file changed since `expected` was read.
pub(super) fn save_quick_list(
    path: &std::path::Path,
    entries: &[String],
    expected: Option<ContentFingerprint>,
) -> Result<ContentFingerprint, ListSaveError> {
    let text = crate::swift_lists::encode_approved_list(entries);
    write_list_file_checked(path, text.as_bytes(), expected)
}

/// The list open in the editor.
#[derive(Debug, Clone)]
pub(super) struct QuickListEdit {
    raw: &'static str,
    name: &'static str,
    entries: Vec<String>,
    fingerprint: Option<ContentFingerprint>,
    /// Set when the file can't be read; editing is off.
    read_error: Option<String>,
}

impl QuickListEdit {
    fn open(raw: &'static str, name: &'static str) -> Self {
        let mut edit = Self { raw, name, entries: Vec::new(), fingerprint: None, read_error: None };
        edit.reload();
        edit
    }

    fn reload(&mut self) {
        match read_quick_list(&list_path(self.raw)) {
            QuickListRead::Entries(entries, fp) => {
                self.entries = entries;
                self.fingerprint = fp;
                self.read_error = None;
            }
            QuickListRead::Unreadable(err) => self.read_error = Some(err),
        }
    }
}

impl SettingsWindow {
    pub(super) fn reload_quick_list(&mut self) {
        if let Some(edit) = self.summary_panes.quick_list.as_mut() {
            edit.reload();
        }
    }

    fn open_quick_list(&mut self, raw: &'static str, name: &'static str) {
        self.summary_panes.quick_list = Some(QuickListEdit::open(raw, name));
        self.summary_panes.quick_list_message = None;
        self.summary_panes.quick_list_entry.clear();
        self.active_input = Some(SettingsInputId::SummaryPane(PaneInput::QuickListEntry));
    }

    fn close_quick_list(&mut self) {
        self.summary_panes.quick_list = None;
        self.summary_panes.quick_list_message = None;
        if self.active_input == Some(SettingsInputId::SummaryPane(PaneInput::QuickListEntry)) {
            self.active_input = None;
        }
    }

    /// Saves `entries` for the open list; on a conflict, shows what is on disk instead.
    fn commit_quick_list(&mut self, entries: Vec<String>) {
        let Some(edit) = self.summary_panes.quick_list.as_mut() else {
            return;
        };
        if edit.read_error.is_some() {
            return;
        }
        let entries = crate::swift_lists::normalized_approved_entries(&entries);
        let message = match save_quick_list(&list_path(edit.raw), &entries, edit.fingerprint) {
            Ok(fp) => {
                edit.entries = entries;
                edit.fingerprint = Some(fp);
                None
            }
            Err(ListSaveError::Conflict) => {
                edit.reload();
                Some((false, tr!("%@ changed on disk, so it was reloaded. Make your change again.", tr(edit.name))))
            }
            Err(err) => Some((false, err.message(tr(edit.name)))),
        };
        self.summary_panes.quick_list_message = message;
    }

    pub(super) fn add_quick_list_entry(&mut self) {
        let typed = self.summary_panes.quick_list_entry.value.clone();
        let Some(edit) = self.summary_panes.quick_list.as_ref() else {
            return;
        };
        let mut entries = edit.entries.clone();
        let mut added = false;
        for part in typed.lines().map(str::trim).filter(|s| !s.is_empty()) {
            if !entries.iter().any(|e| e == part) {
                entries.push(part.to_string());
                added = true;
            }
        }
        self.summary_panes.quick_list_entry.clear();
        if added {
            self.commit_quick_list(entries);
        }
    }

    fn remove_quick_list_entry(&mut self, index: usize) {
        let Some(edit) = self.summary_panes.quick_list.as_ref() else {
            return;
        };
        let mut entries = edit.entries.clone();
        if index < entries.len() {
            entries.remove(index);
            self.commit_quick_list(entries);
        }
    }

    fn sort_quick_list(&mut self) {
        let Some(edit) = self.summary_panes.quick_list.as_ref() else {
            return;
        };
        let mut entries = edit.entries.clone();
        entries.sort_by_key(|e| e.to_lowercase());
        self.commit_quick_list(entries);
    }

    fn render_quick_list_editor(&self, edit: &QuickListEdit, cx: &mut Context<Self>) -> Div {
        let mut body = Self::card_body().child(
            div()
                .py_1()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_PRIMARY))
                .child(tr!("%@ Quick List", tr(edit.name))),
        );
        if let Some(err) = &edit.read_error {
            body = body.child(Self::pane_warning(tr!(
                "This list can’t be read (%@), so it can’t be edited. Fix or remove the file, then reopen it.",
                err
            )));
        } else {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(self.render_pane_input(
                        PaneInput::QuickListEntry,
                        tr!("Add an entry and press Return"),
                        cx,
                    )))
                    .child(
                        Self::pane_button("quick-list-add", tr!("Add"))
                            .on_click(cx.listener(|win, _, _, cx| {
                                win.add_quick_list_entry();
                                cx.notify();
                            })),
                    ),
            );
            let mut list = div().id("quick-list-entries").max_h(px(320.0)).overflow_y_scroll().flex().flex_col();
            if edit.entries.is_empty() {
                list = list.child(Self::pane_caption(tr!("No entries yet")));
            }
            for (i, entry) in edit.entries.iter().enumerate() {
                list = list.child(
                    div()
                        .py_1()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .when(i > 0, |d| d.border_t_1().border_color(rgb(BORDER_HAIRLINE)))
                        .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(entry.clone()))
                        .child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!("quick-list-rm-{i}"))))
                                .px_1()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |win, _, _, cx| {
                                    win.remove_quick_list_entry(i);
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                );
            }
            body = body.child(div().pt_1().child(list));
        }
        body = body.children(Self::pane_message(&self.summary_panes.quick_list_message));
        body.child(
            Self::button_row()
                .child(Self::pane_button("quick-list-sort", tr!("Sort A–Z")).on_click(cx.listener(
                    |win, _, _, cx| {
                        win.sort_quick_list();
                        cx.notify();
                    },
                )))
                .child(Self::pane_button("quick-list-done", tr!("Done")).on_click(cx.listener(
                    |win, _, _, cx| {
                        win.close_quick_list();
                        cx.notify();
                    },
                ))),
        )
    }

    pub(in crate::settings_window) fn render_quick_lists_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut body = Self::card_body();
        for (i, (raw, name)) in QUICK_LISTS.into_iter().enumerate() {
            let count = match self.summary_panes.quick_list.as_ref().filter(|e| e.raw == raw) {
                Some(edit) => entries_label(edit.entries.len()),
                None => match read_quick_list(&list_path(raw)) {
                    QuickListRead::Entries(entries, _) => entries_label(entries.len()),
                    QuickListRead::Unreadable(_) => tr!("Can't be read").to_string(),
                },
            };
            body = body.child(
                div()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .gap_3()
                    .when(i > 0, |d| d.border_t_1().border_color(rgb(BORDER_HAIRLINE)))
                    .child(div().flex_1().text_xs().text_color(rgb(TEXT_PRIMARY)).child(tr(name)))
                    .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(count))
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!("quick-list-edit-{raw}"))))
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
                            .on_click(cx.listener(move |win, _, _, cx| {
                                win.open_quick_list(raw, name);
                                cx.notify();
                            }))
                            .child(tr!("Edit…")),
                    ),
            );
        }
        let editor = self
            .summary_panes
            .quick_list
            .clone()
            .map(|edit| self.render_quick_list_editor(&edit, cx));
        let reveal_dir = SharedLibrary::Lists.dir().join("quick");
        Self::pane_stack()
            .child(self.render_group_card(tr!("Quick Lists")).child(body))
            .children(editor)
            .child(
                self.render_group_card(tr!("Import / Export")).child(
                    Self::card_body()
                        .child(Self::pane_caption(
                            tr!("Photo Agent bundles the selected quick lists into a single .zip with a manifest, and can replace or append per list on import. This app doesn't read or write those bundles yet; the lists are plain text files you can copy from their folder."),
                        ))
                        .child(Self::button_row().child(
                            Self::pane_button("quick-lists-reveal", tr!("Show in Finder")).on_click(
                                cx.listener(move |_, _, _, cx| {
                                    let _ = std::fs::create_dir_all(&reveal_dir);
                                    cx.reveal_path(&reveal_dir);
                                }),
                            ),
                        )),
                ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_lists_round_trip_in_swiftui_format_and_refuse_stale_writes() {
        let dir = std::env::temp_dir().join(format!("apa-quick-list-{}", uuid::Uuid::new_v4()));
        let path = dir.join("quick").join("city.txt");
        assert_eq!(read_quick_list(&path), QuickListRead::Entries(Vec::new(), None));

        let fp = save_quick_list(&path, &["Oslo".into(), " Bergen ".into(), "Oslo".into()], None).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "Oslo\nBergen\n");
        let QuickListRead::Entries(entries, read_fp) = read_quick_list(&path) else {
            panic!("unreadable");
        };
        assert_eq!(entries, ["Oslo", "Bergen"]);
        assert_eq!(read_fp, Some(fp));

        // Someone else edits the file: a save from the old read is refused.
        std::fs::write(&path, "Oslo\nBergen\nTromsø\n").unwrap();
        assert!(matches!(
            save_quick_list(&path, &["Oslo".into()], Some(fp)),
            Err(ListSaveError::Conflict)
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "Oslo\nBergen\nTromsø\n");
        let _ = std::fs::remove_dir_all(dir);
    }
}
