//! The Known People window's edit sidebar: Name, Role and Save, and the "Person Names" section
//! (SwiftUI `PersonEditSidebar` and `PersonNamesLinkSection` @ 8fce56c6) with its status texts,
//! "Use “X”", "Same Person", entry buttons, "Choose Entry…" picker and "Did you mean:".

use super::{ExpandedKnownPeopleWindow, KpInput};
use crate::app::PhotoApp;
use crate::app::structured_lists::{StructuredListKind, StructuredListRequestKind};
use crate::face_id::PersonId;
use crate::known_people::KnownPerson;
use crate::person_names_links::{
    PersonNamesEntry, PersonNamesLinkStatus, StatusTone, entry_picker_matches, name_key,
    place_label, status_line,
};
use crate::ui::text_input::TextFieldBuffer;
use crate::ui::theme::{
    ACCENT_BLUE, ACCENT_ORANGE, SETTINGS_BG_CARD as BG_CARD, SETTINGS_BG_CARD_HOVER as BG_CARD_HOVER,
    SETTINGS_BG_INPUT as BG_INPUT, SETTINGS_BORDER_HAIRLINE as BORDER_HAIRLINE,
    SETTINGS_TEXT_MUTED as TEXT_MUTED, SETTINGS_TEXT_PRIMARY as TEXT_PRIMARY,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, anchored, deferred, div, px, rgb,
};

const PICKER_LIMIT: usize = 200;

#[derive(Default)]
pub(super) struct SidebarState {
    pub selected: Option<PersonId>,
    pub name: TextFieldBuffer,
    pub role: TextFieldBuffer,
    pub picker_open: bool,
    pub picker_search: TextFieldBuffer,
    pub error: Option<String>,
    pub rename_hint: Option<String>,
}

fn tone_color(tone: StatusTone) -> u32 {
    match tone {
        StatusTone::Secondary => TEXT_MUTED,
        StatusTone::Blue => ACCENT_BLUE,
        StatusTone::Orange => ACCENT_ORANGE,
    }
}

/// What the sidebar shows, read from the app before rendering (the render holds `cx`).
pub(super) struct SidebarData {
    status: Option<PersonNamesLinkStatus>,
    can_add: bool,
    suggestions: Vec<PersonNamesEntry>,
    picker: Vec<PersonNamesEntry>,
}

fn button(id: impl Into<SharedString>, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(ElementId::Name(id.into()))
        .px_2()
        .py(px(3.0))
        .rounded_sm()
        .bg(rgb(BG_CARD))
        .border_1()
        .border_color(rgb(BORDER_HAIRLINE))
        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
        .text_xs()
        .cursor_pointer()
        .child(label.into())
}

impl ExpandedKnownPeopleWindow {
    /// The status line under a person's name in the list (`PersonNamesStatusLine`).
    pub(super) fn render_person_names_status(&self, person: &KnownPerson, app: &PhotoApp) -> Option<AnyElement> {
        let resolution = app.person_names_resolution(person)?;
        let (text, tone, help) = status_line(&person.name, &resolution.status);
        let line = div()
            .id(ElementId::Name(format!("kp-pn-status-{}", person.id).into()))
            .text_size(px(10.5))
            .text_color(rgb(tone_color(tone)))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(text);
        Some(match help {
            Some(help) => line.tooltip(crate::app::make_tooltip(help)).into_any_element(),
            None => line.into_any_element(),
        })
    }

    pub(super) fn sidebar_data(&self, person: &KnownPerson, app: &PhotoApp) -> SidebarData {
        let status = app.person_names_resolution(person).map(|r| r.status);
        let resolver = app.cached_person_names_resolver();
        let suggestions = if matches!(status, Some(PersonNamesLinkStatus::NotFound)) {
            resolver.suggestions(&person.name, PhotoApp::person_names_note(person).as_ref(), person.role.as_deref(), 3)
        } else {
            Vec::new()
        };
        let picker = if self.sidebar.picker_open {
            entry_picker_matches(&resolver.entries, &self.sidebar.picker_search.value, PICKER_LIMIT)
                .into_iter()
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        SidebarData { status, can_add: app.person_names_can_add(), suggestions, picker }
    }

    pub(super) fn select_person(&mut self, person: &KnownPerson) {
        if self.sidebar.selected == Some(person.id) {
            return;
        }
        self.sidebar.selected = Some(person.id);
        self.selected_sample = None;
        self.sidebar.name.set_value(person.name.clone());
        self.sidebar.role.set_value(person.role.clone().unwrap_or_default());
        self.sidebar.picker_open = false;
        self.sidebar.error = None;
        self.sidebar.rename_hint = None;
        if matches!(self.active_input, Some(KpInput::SidebarName | KpInput::SidebarRole | KpInput::EntrySearch)) {
            self.active_input = None;
        }
    }

    /// Save: rename and set the role.
    pub(super) fn save_sidebar(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.sidebar.selected else { return };
        let name = self.sidebar.name.value.trim().to_string();
        let role = self.sidebar.role.value.clone();
        let mut renamed = false;
        self.app.update(cx, |app, cx| {
            let mut changed = false;
            if !name.is_empty() && app.known_people.rename_person(id, &name) {
                changed = true;
                renamed = true;
            }
            changed |= app.known_people.set_role(id, &role);
            if changed {
                app.save_known_people_logged();
                cx.notify();
            }
        });
        if renamed {
            self.set_banner(true, tr!("Renamed identity to '%@'", name));
        }
        self.sidebar.rename_hint = None;
        self.active_input = None;
        cx.notify();
    }

    fn use_name(&mut self, name: &str) {
        self.sidebar.name.set_value(name.to_string());
        self.sidebar.rename_hint = Some(format!("Press Save to rename this person to “{name}”."));
    }

    /// Remembers the chosen entry; a differently named entry also goes into the Name field.
    fn choose_entry(&mut self, person: &KnownPerson, entry: PersonNamesEntry, cx: &mut Context<Self>) {
        self.sidebar.error = None;
        self.sidebar.picker_open = false;
        if self.active_input == Some(KpInput::EntrySearch) {
            self.active_input = None;
        }
        let id = person.id;
        let result = self.app.update(cx, |app, cx| {
            let r = app.confirm_person_names_link(id, &entry);
            cx.notify();
            r
        });
        match result {
            Ok(()) => {
                if name_key(&entry.name) != name_key(&person.name) {
                    self.use_name(&entry.name);
                }
            }
            Err(e) => self.sidebar.error = Some(tr!("Couldn't save the link: %@", e)),
        }
        cx.notify();
    }

    fn request_person_names(&mut self, kind: StructuredListRequestKind, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| app.request_structured_list(StructuredListKind::PersonNames, kind, cx));
    }

    pub(super) fn pick_first_entry(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.sidebar.selected else { return };
        let app = self.app.read(cx);
        let Some(person) = app.known_people.person(id).cloned() else { return };
        let first = entry_picker_matches(&app.cached_person_names_resolver().entries, &self.sidebar.picker_search.value, 1)
            .first()
            .map(|e| (*e).clone());
        if let Some(entry) = first {
            self.choose_entry(&person, entry, cx);
        }
    }

    fn render_field(&self, id: &'static str, input: KpInput, buf: &TextFieldBuffer, placeholder: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.active_input == Some(input);
        div()
            .id(id)
            .w_full()
            .min_h(px(26.0))
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(BG_INPUT))
            .border_1()
            .border_color(if focused { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
            .text_xs()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |w, _, _, cx| {
                    w.active_input = Some(input);
                    cx.notify();
                }),
            )
            .child(if focused {
                div().child(buf.display_with_caret(true)).into_any_element()
            } else if buf.value.is_empty() {
                div().text_color(rgb(TEXT_MUTED)).child(placeholder).into_any_element()
            } else {
                div().child(buf.value.clone()).into_any_element()
            })
            .into_any_element()
    }

    /// The edit sidebar for the selected person.
    pub(super) fn render_person_sidebar(&self, person: &KnownPerson, data: &SidebarData, cx: &mut Context<Self>) -> AnyElement {
        let caption = |text: &'static str| div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(text);
        let section = self.render_person_names_section(person, data, cx);
        div()
            .id("kp-sidebar")
            .w(px(300.0))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .p_4()
            .border_l_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(person.name.clone()))
            .child(div().flex().flex_col().gap_1().child(caption(tr!("Name"))).child(self.render_field(
                "kp-sidebar-name",
                KpInput::SidebarName,
                &self.sidebar.name,
                tr!("Name"),
                cx,
            )))
            .child(div().flex().flex_col().gap_1().child(caption(tr!("Role"))).child(self.render_field(
                "kp-sidebar-role",
                KpInput::SidebarRole,
                &self.sidebar.role,
                tr!("Role"),
                cx,
            )))
            .child(
                div().flex().justify_end().child(
                    button("kp-sidebar-save", tr!("Save"))
                        .bg(rgb(ACCENT_BLUE))
                        .on_click(cx.listener(|w, _, _, cx| w.save_sidebar(cx))),
                ),
            )
            .child(div().h(px(1.0)).bg(rgb(BORDER_HAIRLINE)))
            .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("Person Names")))
            .child(section)
            .child(div().h(px(1.0)).bg(rgb(BORDER_HAIRLINE)))
            .child(self.render_person_galleries(person, cx))
            .into_any_element()
    }

    fn render_person_names_section(&self, person: &KnownPerson, data: &SidebarData, cx: &mut Context<Self>) -> AnyElement {
        let text = |t: String| div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(t);
        let mut col = div().flex().flex_col().gap_2();
        let place_row = |entry: &PersonNamesEntry| div().text_xs().text_color(rgb(TEXT_MUTED)).child(format!("☰ {}", place_label(entry)));
        let name = person.name.clone();

        match data.status.clone() {
            Some(PersonNamesLinkStatus::Linked(entry)) => {
                let show_name = entry.name.clone();
                col = col.child(place_row(&entry)).child(
                    div()
                        .flex()
                        .gap_1p5()
                        .child(button("kp-pn-show", tr!("Show in Person Names")).on_click(cx.listener(move |w, _, _, cx| {
                            w.request_person_names(StructuredListRequestKind::ShowEntry(show_name.clone()), cx)
                        })))
                        .child(self.render_choose_entry_button(tr!("Change…"), person, data, cx)),
                );
            }
            Some(PersonNamesLinkStatus::LinkedViaSynonym(entry)) => {
                let (use_name, show_name) = (entry.name.clone(), entry.name.clone());
                col = col
                    .child(text(tr!(
                        "Listed as “%@” in Person Names, with “%@” kept there as another name.",
                        entry.name,
                        person.name
                    )))
                    .child(place_row(&entry))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(button("kp-pn-use", tr!("Use “%@”", entry.name)).on_click(cx.listener(move |w, _, _, cx| {
                                w.use_name(&use_name);
                                cx.notify();
                            })))
                            .child(button("kp-pn-show", tr!("Show in Person Names")).on_click(cx.listener(move |w, _, _, cx| {
                                w.request_person_names(StructuredListRequestKind::ShowEntry(show_name.clone()), cx)
                            }))),
                    );
            }
            Some(PersonNamesLinkStatus::Moved(entry)) => {
                let place = if entry.path.is_empty() { tr!("the top level").to_string() } else { entry.path_label() };
                let person_c = person.clone();
                let entry_c = entry.clone();
                col = col
                    .child(text(tr!(
                        "Now found under %@. Another person with this name was listed when the link was made, so check that it's the same person.",
                        place
                    )))
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(button("kp-pn-same", tr!("Same Person")).on_click(cx.listener(move |w, _, _, cx| {
                                w.choose_entry(&person_c, entry_c.clone(), cx)
                            })))
                            .child(self.render_choose_entry_button(tr!("Choose Entry…"), person, data, cx)),
                    );
            }
            Some(PersonNamesLinkStatus::Ambiguous(entries)) => {
                col = col
                    .child(text(tr!(
                        "More than one person in Person Names is called %@. Which one is this?",
                        person.name
                    )))
                    .child(self.render_entry_buttons(person, entries, cx))
                    .child(self.render_choose_entry_button(tr!("Choose Entry…"), person, data, cx));
            }
            Some(PersonNamesLinkStatus::NotFound) => {
                let suggestions = data.suggestions.clone();
                let add_name = name.clone();
                col = col.child(text(tr!("Not in Person Names.").into())).child(
                    div()
                        .flex()
                        .gap_1p5()
                        .child(button("kp-pn-add", tr!("Add to Person Names…")).on_click(cx.listener(move |w, _, _, cx| {
                            w.request_person_names(StructuredListRequestKind::Add(add_name.clone()), cx)
                        })))
                        .child(self.render_choose_entry_button(tr!("Choose Entry…"), person, data, cx)),
                );
                if !suggestions.is_empty() {
                    col = col
                        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(tr!("Did you mean:")))
                        .child(self.render_entry_buttons(person, suggestions, cx));
                }
            }
            None => {
                let add_name = name.clone();
                col = col
                    .child(text(
                        tr!("Titles and keywords for this person come from Person Names once they're listed there.").into(),
                    ))
                    .when(data.can_add, |c| {
                        c.child(button("kp-pn-add", tr!("Add to Person Names…")).on_click(cx.listener(move |w, _, _, cx| {
                            w.request_person_names(StructuredListRequestKind::Add(add_name.clone()), cx)
                        })))
                    });
            }
        }
        if let Some(hint) = self.sidebar.rename_hint.clone() {
            col = col.child(div().text_size(px(10.5)).text_color(rgb(TEXT_MUTED)).child(hint));
        }
        if let Some(error) = self.sidebar.error.clone() {
            col = col.child(div().text_size(px(10.5)).text_color(rgb(0xef4444)).child(error));
        }
        col.into_any_element()
    }

    fn render_entry_buttons(&self, person: &KnownPerson, entries: Vec<PersonNamesEntry>, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(entries.into_iter().enumerate().map(|(i, entry)| {
                let person = person.clone();
                let label = place_label(&entry);
                let name = entry.name.clone();
                div()
                    .id(ElementId::Name(format!("kp-pn-entry-{i}").into()))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |w, _, _, cx| w.choose_entry(&person, entry.clone(), cx)))
                    .child(div().text_xs().child(name))
                    .child(div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).overflow_hidden().whitespace_nowrap().child(label))
            }))
            .into_any_element()
    }

    fn render_choose_entry_button(&self, label: &'static str, person: &KnownPerson, data: &SidebarData, cx: &mut Context<Self>) -> AnyElement {
        let open = self.sidebar.picker_open;
        div()
            .child(button(format!("kp-pn-choose-{label}"), label).on_click(cx.listener(|w, _, _, cx| {
                w.sidebar.picker_open = !w.sidebar.picker_open;
                w.sidebar.picker_search.clear();
                w.active_input = w.sidebar.picker_open.then_some(KpInput::EntrySearch);
                cx.notify();
            })))
            .when(open, |d| {
                d.child(
                    deferred(anchored().snap_to_window_with_margin(px(8.0)).child(self.render_entry_picker(person, data, cx)))
                        .with_priority(2),
                )
            })
            .into_any_element()
    }

    fn render_entry_picker(&self, person: &KnownPerson, data: &SidebarData, cx: &mut Context<Self>) -> AnyElement {
        let matches = data.picker.clone();
        let search = self.render_field("kp-pn-picker-search", KpInput::EntrySearch, &self.sidebar.picker_search, tr!("Search Person Names"), cx);
        let list: AnyElement = if matches.is_empty() {
            div().p_4().text_xs().text_color(rgb(TEXT_MUTED)).child(tr!("No matching names")).into_any_element()
        } else {
            div()
                .id("kp-pn-picker-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(matches.into_iter().enumerate().map(|(i, entry)| {
                    let person = person.clone();
                    let label = place_label(&entry);
                    let name = entry.name.clone();
                    div()
                        .id(ElementId::Name(format!("kp-pn-pick-{i}").into()))
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |w, _, _, cx| w.choose_entry(&person, entry.clone(), cx)))
                        .child(div().text_xs().child(name))
                        .child(div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).overflow_hidden().whitespace_nowrap().child(label))
                }))
                .into_any_element()
        };
        div()
            .id("kp-pn-picker")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(320.0))
            .h(px(360.0))
            .p_3()
            .rounded_md()
            .bg(rgb(0x2a2a31))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_2()
            .child(search)
            .child(list)
            .into_any_element()
    }
}
