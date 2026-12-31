//! Match Setup's inline "New…" creator (SwiftUI `MatchSetupView.inlineTeamCreator` @ 8fce56c6):
//! name, sport, kit colour, tagging key, the roster text (or an imported .txt) and coaches. Its
//! Save button writes the team to the library and puts it in the slot.

use super::color_picker::ColorTarget;
use super::teams_names::TnField;
use super::ui_match_setup::{small_button, sport_glyph};
use super::*;
use crate::l10n::tr;
use gpui::{anchored, deferred};
use crate::match_setup::{MatchSetupDraft, Slot, TaggingKeyPreview};
use crate::teams::TeamSport;

impl PhotoApp {
    /// "New…", "Create First Team" / "Create Startlist".
    pub(crate) fn start_match_setup_creator(&mut self, slot: Slot) {
        let store = &self.team_store;
        let Some(d) = self.sports.match_setup.as_mut() else { return };
        d.start_creating(store, slot);
        let tn = &mut self.teams_names;
        tn.creator_name.clear();
        tn.creator_key.clear();
        tn.creator_roster.clear();
        tn.creator_staff.clear();
        tn.color_picker = None;
        self.active_input = Some(InputFieldId::TeamsNames(TnField::CreatorName));
    }

    fn cancel_match_setup_creator(&mut self) {
        if let Some(d) = self.sports.match_setup.as_mut() {
            d.creator = None;
        }
        self.teams_names.color_picker = None;
        if matches!(self.active_input, Some(InputFieldId::TeamsNames(_))) {
            self.active_input = None;
        }
    }

    /// Copies the creator's text fields into the draft.
    pub(super) fn sync_creator_fields(&mut self) {
        let tn = &self.teams_names;
        let (name, key, roster, staff) = (
            tn.creator_name.value.clone(),
            tn.creator_key.value.clone(),
            tn.creator_roster.value.clone(),
            tn.creator_staff.value.clone(),
        );
        if let Some(c) = self.sports.match_setup.as_mut().and_then(|d| d.creator.as_mut()) {
            c.name = name;
            c.tagging_key = key;
            c.roster_text = roster;
            c.staff_text = staff;
        }
    }

    /// The creator's Save button: library first, then the slot.
    pub(crate) fn save_match_setup_creator(&mut self, cx: &mut Context<Self>) {
        self.sync_creator_fields();
        let Some(creator) = self.sports.match_setup.as_ref().and_then(|d| d.creator.clone()) else { return };
        if !creator.can_save() {
            return;
        }
        let team = creator.make_team();
        let before = self.team_store.clone();
        let id = self.team_store.upsert_team(team);
        let root = crate::team_storage::library_root();
        if let Err(e) = crate::team_storage::save_team_store_to(&root, &self.team_store) {
            self.team_store = before;
            if let Some(c) = self.sports.match_setup.as_mut().and_then(|d| d.creator.as_mut()) {
                c.error = Some(c.save_error(&e.to_string()));
            }
            cx.notify();
            return;
        }
        self.teams_names.color_picker = None;
        if matches!(self.active_input, Some(InputFieldId::TeamsNames(_))) {
            self.active_input = None;
        }
        let store = self.team_store.clone();
        if let Some(d) = self.sports.match_setup.as_mut() {
            d.finish_creating(&store, &id);
        }
        cx.notify();
    }

    fn import_creator_roster_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Import Roster Text").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let text = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned());
                let _ = this.update_in(cx, |app, _window, cx| {
                    let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("the file").to_string();
                    let Some(c) = app.sports.match_setup.as_mut().and_then(|d| d.creator.as_mut()) else { return };
                    match text {
                        Ok(text) => {
                            if c.merge_imported_text(&text) {
                                c.error = None;
                                let merged = c.roster_text.clone();
                                app.teams_names.creator_roster.set_value(merged);
                            } else {
                                c.error = Some(tr!(
                                    "No valid rows found in %@. Expected one entry per line (number then name).",
                                    file
                                ));
                            }
                        }
                        Err(e) => c.error = Some(e.to_string()),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// "New…" next to a slot's picker ("Creating…" while its creator is open).
    pub(super) fn render_match_setup_new_button(&self, slot: Slot, creating_here: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let help = if slot == Slot::Event {
            tr!("Create a new startlist and assign it to %@", tr(slot.title()))
        } else {
            tr!("Create a new team and assign it to %@", tr(slot.title()))
        };
        small_button(
            SharedString::from(format!("ms-new-{}", slot.title())),
            if creating_here { tr!("Creating…") } else { tr!("New…") },
            !creating_here,
        )
        .tooltip(make_tooltip(help))
        .when(!creating_here, |b| {
            b.on_click(cx.listener(move |app, _, _, cx| {
                app.start_match_setup_creator(slot);
                cx.notify();
            }))
        })
        .into_any_element()
    }

    pub(super) fn render_match_setup_creator(&self, draft: &MatchSetupDraft, slot: Slot, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(creator) = draft.creator.as_ref() else { return div().into_any_element() };
        let library_empty = self.team_store.teams.is_empty();
        let is_event = slot == Slot::Event;
        let tn = &self.teams_names;
        let caption = |text: &'static str| {
            div().text_size(px(11.0)).font_weight(gpui::FontWeight::MEDIUM).text_color(rgb(TEXT_SECONDARY)).child(text)
        };

        let header = div()
            .flex()
            .items_center()
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(format!("{} {}", if is_event { "☰" } else { "👕" }, tr(slot.editor_title()))),
            )
            .child(div().flex_1())
            .when(!library_empty, |d| {
                d.child(small_button("ms-creator-cancel", tr!("Cancel"), true).on_click(cx.listener(|app, _, _, cx| {
                    app.cancel_match_setup_creator();
                    cx.notify();
                })))
            });

        let mut col = div().flex().flex_col().gap(px(10.0)).child(header);
        if library_empty {
            col = col.child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(if is_event {
                tr!("Step 1: Add your startlist below. It will be saved and selected for this event automatically.")
            } else {
                tr!("Step 1: Add a team below. It will be saved to your library and added to this match automatically.")
            }));
        }
        col = col.child(
            div().flex().flex_col().gap_1().child(caption(tr!("Name"))).child(self.render_text_box(
                InputFieldId::TeamsNames(TnField::CreatorName),
                &tn.creator_name,
                tr(slot.name_placeholder()),
                false,
                cx,
            )),
        );

        if !is_event {
            let sport = creator.sport;
            let sport_menu = self.teams_names.team_sport_menu_open.then(|| {
                div()
                    .id("ms-creator-sport-menu")
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .min_w(px(180.0))
                    .p(px(4.0))
                    .rounded(px(6.0))
                    .bg(rgb(0x2a2a31))
                    .border_1()
                    .border_color(rgb(0x44444c))
                    .shadow_lg()
                    .children(TeamSport::ALL.iter().map(|s| {
                        let s = *s;
                        div()
                            .id(ElementId::Name(format!("ms-creator-sport-{}", s.raw_value()).into()))
                            .px_2()
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .text_size(px(12.0))
                            .cursor_pointer()
                            .hover(|st| st.bg(rgba(0x3b82f633)))
                            .child(format!("{}{} {}", if s == sport { "✓ " } else { "   " }, sport_glyph(s), tr(s.display_name())))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if let Some(c) = app.sports.match_setup.as_mut().and_then(|d| d.creator.as_mut()) {
                                    c.sport = s;
                                }
                                app.teams_names.team_sport_menu_open = false;
                                cx.notify();
                            }))
                    }))
            });
            col = col.child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(12.0))
                    .child(
                        div().flex_1().flex().flex_col().gap_1().child(caption(tr!("Sport"))).child(
                            div()
                                .child(
                                    small_button("ms-creator-sport", format!("{} {} ▾", sport_glyph(sport), sport.display_name()), true)
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.teams_names.team_sport_menu_open = !app.teams_names.team_sport_menu_open;
                                            cx.notify();
                                        })),
                                )
                                .when_some(sport_menu, |d, menu| {
                                    d.child(deferred(anchored().snap_to_window_with_margin(px(8.0)).child(menu)).with_priority(2))
                                }),
                        ),
                    )
                    .child(div().flex().flex_col().gap_1().child(caption(tr!("Kit colour"))).child(self.render_color_well(
                        "ms-creator-kit",
                        ColorTarget::Creator,
                        creator.primary_color,
                        22.0,
                        None,
                        cx,
                    ))),
            );
            let preview = match creator.tagging_key_preview() {
                TaggingKeyPreview::Example(text) => Some((text, ACCENT_BLUE)),
                TaggingKeyPreview::Invalid => Some((tr!("2–4 letters").to_string(), ACCENT_ORANGE)),
                TaggingKeyPreview::None => None,
            };
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(caption(tr!("Tagging key (optional)")))
                            .child(div().flex_1())
                            .when_some(preview, |d, (text, color)| {
                                d.child(div().text_size(px(10.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(color)).child(text))
                            }),
                    )
                    .child(self.render_text_box(
                        InputFieldId::TeamsNames(TnField::CreatorTaggingKey),
                        &tn.creator_key,
                        tr!("e.g. vg (2–4 letters for @vg7)"),
                        false,
                        cx,
                    )),
            );
        }

        let count_text = creator.parsed_count_text();
        let has_rows = !creator.parsed_roster().is_empty();
        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(caption(if is_event { tr!("Bib numbers & athletes") } else { tr!("Jersey numbers & players") }))
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(if has_rows { TEXT_SECONDARY } else { TEXT_MUTED }))
                                .child(count_text),
                        )
                        .child(small_button("ms-creator-import", tr!("Import .txt…"), true).on_click(cx.listener(
                            |app, _, window, cx| app.import_creator_roster_text(window, cx),
                        ))),
                )
                .child(self.render_text_box(
                    InputFieldId::TeamsNames(TnField::CreatorRoster),
                    &tn.creator_roster,
                    if is_event {
                        tr!("One per line, e.g.\n101 Jakob Ingebrigtsen\n102 Karsten Warholm")
                    } else {
                        tr!("One per line, e.g.\n9 Erling Haaland\n10 Martin Ødegaard")
                    },
                    true,
                    cx,
                )),
        );
        if !is_event {
            col = col.child(div().flex().flex_col().gap_1().child(caption(tr!("Coaches (optional, comma-separated)"))).child(
                self.render_text_box(
                    InputFieldId::TeamsNames(TnField::CreatorStaff),
                    &tn.creator_staff,
                    tr!("Head coach, assistant coach"),
                    false,
                    cx,
                ),
            ));
        }
        if let Some(error) = creator.error.clone() {
            col = col.child(div().text_size(px(11.0)).text_color(rgb(0xef4444)).child(error));
        }
        let can_save = creator.can_save();
        col.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .when(library_empty, |d| {
                    d.child(div().text_size(px(10.5)).text_color(rgb(TEXT_MUTED)).child(if is_event {
                        tr!("You can also add athletes later in Teams Library.")
                    } else {
                        tr!("You can also add players later in Teams Library.")
                    }))
                })
                .child(div().flex_1())
                .child(
                    div()
                        .id("ms-creator-save")
                        .px_3()
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .text_size(px(11.0))
                        .bg(rgb(if can_save { ACCENT_BLUE } else { 0x2a2a30 }))
                        .text_color(rgb(if can_save { 0xffffff } else { TEXT_MUTED }))
                        .when(can_save, |d| {
                            d.cursor_pointer().on_click(cx.listener(|app, _, _, cx| app.save_match_setup_creator(cx)))
                        })
                        .child(tr(slot.save_button_title())),
                ),
        )
        .into_any_element()
    }
}
