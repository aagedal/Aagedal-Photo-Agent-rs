//! App state shared by the Teams library sheet, the Person Names team import sheet, Match
//! Setup's inline creator and the Known People ↔ Person Names links (SwiftUI
//! `PersonNamesLinks`, `TeamsLibraryContent`, `PersonNamesTeamImportSheet`, @ 8fce56c6).
//!
//! Everything lives in [`TeamsNamesState`] (`PhotoApp::teams_names`). Its text fields use one
//! nested [`InputFieldId::TeamsNames`] id, and [`PhotoApp::handle_teams_names_key`] is the one
//! routing hook in `input.rs`: it types into these fields and owns the keys of the modal sheets.

use super::*;
use std::time::Duration;
use crate::person_names_links::{
    PersonNamesLinkNote, PersonNamesLinkResolution, PersonNamesLinkResolver,
};
use crate::teams::TeamSport;
use crate::ui::text_input::TextKeyAction;

/// The text fields of this module (`InputFieldId::TeamsNames`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TnField {
    /// "Search teams" in the library's list pane.
    LibrarySearch,
    /// The one library cell being edited (team name, tagging key, a player or staff field).
    Cell,
    /// "Search known people…" in a player's face tile popover.
    FaceSearch,
    /// The import sheet's category path.
    ImportCategory,
    /// "Search categories" in the import sheet's Choose… popover.
    ImportChooserSearch,
    /// Match Setup's inline creator.
    CreatorName,
    CreatorTaggingKey,
    CreatorRoster,
    CreatorStaff,
    /// The colour picker's hex field.
    ColorHex,
}

/// What a library cell edit writes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CellTarget {
    TeamName { team_id: String },
    TaggingKey { team_id: String },
    PlayerNumber { team_id: String, member_id: String },
    PlayerName { team_id: String, member_id: String },
    StaffName { team_id: String, staff_id: String },
    StaffRole { team_id: String, staff_id: String },
}

impl CellTarget {
    pub(crate) fn team_id(&self) -> &str {
        match self {
            Self::TeamName { team_id }
            | Self::TaggingKey { team_id }
            | Self::PlayerNumber { team_id, .. }
            | Self::PlayerName { team_id, .. }
            | Self::StaffName { team_id, .. }
            | Self::StaffRole { team_id, .. } => team_id,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CellEdit {
    pub target: CellTarget,
    pub buf: TextFieldBuffer,
}

/// A player's face tile popover (`KnownPersonPickerPopover`).
#[derive(Debug, Clone)]
pub(crate) struct FacePicker {
    pub team_id: String,
    pub member_id: String,
}

/// The Teams Library sheet (`TeamsLibraryView`).
#[derive(Debug, Clone, Default)]
pub(crate) struct LibrarySheet {
    /// Team ids when the sheet opened from Match Setup (`teamIDsBeforeLibrary`).
    pub ids_before: Option<Vec<String>>,
}

#[derive(Default)]
pub(crate) struct TeamsNamesState {
    // -- Person Names links (PersonNamesLinks) --
    resolver: PersonNamesLinkResolver,
    resolver_revision: Option<u64>,
    /// (Person Names revision, people signature) of the last quiet update pass.
    quiet_pass: Option<(u64, u64)>,

    // -- Teams library --
    pub sheet: Option<LibrarySheet>,
    pub selected_team: Option<String>,
    pub search: TextFieldBuffer,
    pub sport_filter: Option<TeamSport>,
    pub sport_menu_open: bool,
    /// `@AppStorage("teamsListGroupBySport")`, read when the sheet opens.
    pub group_by_sport: bool,
    pub team_sport_menu_open: bool,
    pub confirm_delete_team: Option<String>,
    /// The roster Import or Export menu that is open (`teams_library_transfer`).
    pub roster_menu: Option<super::teams_library_transfer::RosterMenu>,
    pub cell: Option<CellEdit>,
    pub face_picker: Option<FacePicker>,
    pub face_search: TextFieldBuffer,
    pub save_error: Option<String>,
    save_generation: u64,

    // -- Person Names team import sheet --
    pub import: Option<super::ui_person_names_import::ImportSheet>,

    // -- Match Setup inline creator fields --
    pub creator_name: TextFieldBuffer,
    pub creator_key: TextFieldBuffer,
    pub creator_roster: TextFieldBuffer,
    pub creator_staff: TextFieldBuffer,

    // -- Colour picker popover --
    pub color_picker: Option<super::color_picker::ColorPickerState>,

    // -- Team emblems and AI-client imports (SwiftUI ebe7aff1) --
    /// The editor's three emblem colours for a team, kept while switching layouts.
    pub emblem_colors: Option<(String, [crate::teams::KitColor; 3])>,
    /// Pending MCP team imports and the review sheet.
    pub team_imports: super::ui_team_import_review::TeamImportsState,
}

impl TeamsNamesState {
    pub(crate) fn new() -> Self {
        Self {
            creator_roster: TextFieldBuffer::multi_line(""),
            ..Default::default()
        }
    }

    pub(crate) fn buffer_mut(&mut self, field: TnField) -> Option<&mut TextFieldBuffer> {
        Some(match field {
            TnField::LibrarySearch => &mut self.search,
            TnField::Cell => &mut self.cell.as_mut()?.buf,
            TnField::FaceSearch => &mut self.face_search,
            TnField::ImportCategory => &mut self.import.as_mut()?.category,
            TnField::ImportChooserSearch => &mut self.import.as_mut()?.chooser_search,
            TnField::CreatorName => &mut self.creator_name,
            TnField::CreatorTaggingKey => &mut self.creator_key,
            TnField::CreatorRoster => &mut self.creator_roster,
            TnField::CreatorStaff => &mut self.creator_staff,
            TnField::ColorHex => &mut self.color_picker.as_mut()?.hex,
        })
    }
}

const TEAM_SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

impl PhotoApp {
    // ── Person Names links (PersonNamesLinks.swift) ─────────────────────────────────────────

    /// The resolver over the current Person Names, rebuilt when the list's revision changes.
    pub(crate) fn person_names_resolver(&mut self) -> &PersonNamesLinkResolver {
        let revision = self.structured_lists.person_names_revision();
        if self.teams_names.resolver_revision != Some(revision) {
            self.teams_names.resolver = PersonNamesLinkResolver::new(&self.structured_person_shown.nodes);
            self.teams_names.resolver_revision = Some(revision);
        }
        &self.teams_names.resolver
    }

    /// The cached resolver without rebuilding (render paths take `&self`; call
    /// [`Self::refresh_person_names_links`] from a `&mut` path first).
    pub(crate) fn cached_person_names_resolver(&self) -> &PersonNamesLinkResolver {
        &self.teams_names.resolver
    }

    pub(crate) fn person_names_resolver_is_current(&self) -> bool {
        self.teams_names.resolver_revision == Some(self.structured_lists.person_names_revision())
    }

    /// Whether names can be added: the list read from where it lives (an empty list counts).
    pub(crate) fn person_names_can_add(&self) -> bool {
        self.person_names_read_error().is_none()
            && !super::structured_lists::lists_storage_unavailable()
    }

    /// Statuses are shown only when the list read fine and has people in it; otherwise everyone
    /// would read "Not in Person Names".
    pub(crate) fn person_names_links_active(&self) -> bool {
        self.person_names_can_add() && !self.teams_names.resolver.entries.is_empty()
    }

    /// Rebuilds the resolver if the list changed. Returns whether it was rebuilt.
    pub(crate) fn refresh_person_names_links(&mut self) -> bool {
        let stale = !self.person_names_resolver_is_current();
        if stale {
            self.person_names_resolver();
        }
        stale
    }

    pub(crate) fn person_names_note(person: &crate::known_people::KnownPerson) -> Option<PersonNamesLinkNote> {
        person
            .person_names_link
            .clone()
            .and_then(|v| serde_json::from_value(v).ok())
    }

    pub(crate) fn person_names_resolution(
        &self,
        person: &crate::known_people::KnownPerson,
    ) -> Option<PersonNamesLinkResolution> {
        if !self.person_names_links_active() {
            return None;
        }
        let note = Self::person_names_note(person);
        Some(self.teams_names.resolver.resolve_known_person(&person.name, note.as_ref()))
    }

    /// `rememberQuietUpdates`: stores notes that changed on their own (a first match, an
    /// unshared name that moved, a name that became shared). They don't count as edits, so
    /// `updatedAt` stays. Runs once per Person Names revision and set of people.
    pub(crate) fn remember_person_names_quiet_updates(&mut self) {
        self.refresh_person_names_links();
        if !self.person_names_links_active() || self.known_people.read_only_reason().is_some() {
            return;
        }
        let signature = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for p in &self.known_people.people {
                p.id.hash(&mut h);
                p.name.hash(&mut h);
                p.person_names_link.as_ref().map(|v| v.to_string()).hash(&mut h);
            }
            h.finish()
        };
        let pass = (self.structured_lists.person_names_revision(), signature);
        if self.teams_names.quiet_pass == Some(pass) {
            return;
        }
        self.teams_names.quiet_pass = Some(pass);
        let updates: Vec<(crate::face_id::PersonId, serde_json::Value)> = self
            .known_people
            .people
            .iter()
            .filter_map(|p| {
                let note = Self::person_names_note(p);
                let next = self
                    .teams_names
                    .resolver
                    .resolve_known_person(&p.name, note.as_ref())
                    .updated_note?;
                (Some(&next) != note.as_ref())
                    .then(|| serde_json::to_value(&next).ok().map(|v| (p.id, v)))
                    .flatten()
            })
            .collect();
        let mut changed = false;
        for (id, note) in updates {
            changed |= self.known_people.set_person_names_link(id, note, false);
        }
        if changed {
            self.save_known_people_logged();
            // The saved notes change the signature; don't run again for them.
            self.teams_names.quiet_pass = None;
        }
    }

    /// The user picked `entry` for a person ("Which …?", "Same Person", "Choose Entry…"). Counts
    /// as an edit. Returns an error message when the save failed.
    pub(crate) fn confirm_person_names_link(
        &mut self,
        person_id: crate::face_id::PersonId,
        entry: &crate::person_names_links::PersonNamesEntry,
    ) -> Result<(), String> {
        self.refresh_person_names_links();
        let note = self.teams_names.resolver.confirmed_note(entry);
        let value = serde_json::to_value(&note).map_err(|e| e.to_string())?;
        if let Some(reason) = self.known_people.read_only_reason() {
            return Err(reason.to_string());
        }
        if self.known_people.set_person_names_link(person_id, value, true) {
            self.known_people.save().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    // ── Teams library saves ─────────────────────────────────────────────────────────────────

    /// Saves the Teams library 500 ms after the last edit (SwiftUI's editor autosave).
    pub(crate) fn schedule_team_library_save(&mut self, cx: &mut Context<Self>) {
        self.teams_names.save_generation = self.teams_names.save_generation.wrapping_add(1);
        let generation = self.teams_names.save_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TEAM_SAVE_DEBOUNCE).await;
            let _ = this.update(cx, |app, cx| {
                if app.teams_names.save_generation == generation {
                    app.save_team_library_now();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Writes pending Teams library edits now. Returns whether the save worked.
    pub(crate) fn save_team_library_now(&mut self) -> bool {
        self.teams_names.save_generation = self.teams_names.save_generation.wrapping_add(1);
        let root = crate::team_storage::library_root();
        // SwiftUI's save rules (trimmed names, blank players and staff dropped, roster by
        // number) apply to what is written; rows still waiting for a name stay on screen.
        let mut store = self.team_store.clone();
        for team in &mut store.teams {
            *team = team.cleaned_for_save();
        }
        match crate::team_storage::save_team_store_to(&root, &store) {
            Ok(_) => {
                self.teams_names.save_error = None;
                true
            }
            Err(e) => {
                self.teams_names.save_error = Some(tr!(
                    "Your latest team changes couldn't be saved. %@ Edit the team again to retry.",
                    e
                ));
                false
            }
        }
    }

    // ── Keys ────────────────────────────────────────────────────────────────────────────────

    /// The routing hook (runs before Match Setup's keys): typing into this module's fields and
    /// the keys of its sheets. Returns whether the press was used.
    pub(crate) fn handle_teams_names_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(InputFieldId::TeamsNames(field)) = self.active_input {
            return self.teams_names_field_key(field, event, window, cx);
        }
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let command = mods.platform || mods.control;
        // An open popover inside a sheet closes first.
        if key == "escape" && self.close_teams_names_popover() {
            cx.notify();
            return true;
        }
        if self.team_import_review_open() {
            match key {
                "escape" => self.close_team_import_review(cx),
                _ => return !command,
            }
            return true;
        }
        if self.teams_names.import.is_some() {
            match key {
                "escape" => self.close_person_names_import(cx),
                "enter" if !command => self.submit_person_names_import(cx),
                _ => return !command,
            }
            return true;
        }
        if self.teams_names.sheet.is_some() {
            match key {
                "escape" => self.close_teams_library_sheet(cx),
                "enter" if !command => self.close_teams_library_sheet(cx),
                _ => return !command,
            }
            return true;
        }
        false
    }

    fn close_teams_names_popover(&mut self) -> bool {
        let tn = &mut self.teams_names;
        if tn.color_picker.take().is_some()
            || tn.face_picker.take().is_some()
            || std::mem::take(&mut tn.sport_menu_open)
            || std::mem::take(&mut tn.team_sport_menu_open)
            || tn.confirm_delete_team.take().is_some()
        {
            return true;
        }
        if let Some(import) = tn.import.as_mut()
            && (std::mem::take(&mut import.chooser_open) || std::mem::take(&mut import.language_menu_open))
        {
            return true;
        }
        false
    }

    fn teams_names_field_key(
        &mut self,
        field: TnField,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let clip = cx.read_from_clipboard().and_then(|c| c.text());
        let mut to_write = None;
        let action = match self.teams_names.buffer_mut(field) {
            Some(buf) => buf.handle_key(event, clip, |item| to_write = Some(item)),
            None => {
                self.active_input = None;
                return false;
            }
        };
        if let Some(item) = to_write {
            cx.write_to_clipboard(item);
        }
        match action {
            TextKeyAction::Changed => self.teams_names_field_changed(field, cx),
            TextKeyAction::CursorMoved => {}
            TextKeyAction::Cancel => self.teams_names_field_cancel(field),
            TextKeyAction::Submit | TextKeyAction::SubmitAndNext { .. } => {
                self.teams_names_field_submit(field, window, cx)
            }
            TextKeyAction::Tab(_) => self.teams_names_field_commit(field, cx),
            TextKeyAction::Ignored => {
                // ⌘ chords the field doesn't use (⌘W, menus) still reach their commands.
                let mods = &event.keystroke.modifiers;
                if mods.platform || mods.control {
                    return false;
                }
            }
        }
        cx.notify();
        true
    }

    fn teams_names_field_changed(&mut self, field: TnField, cx: &mut Context<Self>) {
        match field {
            TnField::Cell => self.apply_library_cell(cx),
            TnField::CreatorName
            | TnField::CreatorTaggingKey
            | TnField::CreatorRoster
            | TnField::CreatorStaff => self.sync_creator_fields(),
            TnField::ImportCategory => self.person_names_import_category_changed(),
            TnField::ColorHex => self.color_picker_hex_changed(cx),
            TnField::LibrarySearch | TnField::FaceSearch | TnField::ImportChooserSearch => {}
        }
    }

    fn teams_names_field_cancel(&mut self, field: TnField) {
        self.active_input = None;
        match field {
            TnField::Cell => self.teams_names.cell = None,
            TnField::FaceSearch => self.teams_names.face_picker = None,
            TnField::ImportChooserSearch => {
                if let Some(import) = self.teams_names.import.as_mut() {
                    import.chooser_open = false;
                }
            }
            TnField::ColorHex => self.teams_names.color_picker = None,
            _ => {}
        }
    }

    fn teams_names_field_commit(&mut self, field: TnField, cx: &mut Context<Self>) {
        self.active_input = None;
        if field == TnField::Cell {
            self.apply_library_cell(cx);
            self.teams_names.cell = None;
        }
    }

    fn teams_names_field_submit(&mut self, field: TnField, _window: &mut Window, cx: &mut Context<Self>) {
        match field {
            TnField::Cell => self.teams_names_field_commit(field, cx),
            TnField::ImportCategory => {
                self.active_input = None;
                self.submit_person_names_import(cx);
            }
            TnField::ImportChooserSearch => self.pick_first_import_category(),
            TnField::FaceSearch => self.pick_first_face_option(cx),
            TnField::CreatorName | TnField::CreatorTaggingKey | TnField::CreatorStaff => {
                self.active_input = None;
                self.save_match_setup_creator(cx);
            }
            TnField::CreatorRoster => {}
            TnField::ColorHex => {
                self.active_input = None;
                self.color_picker_hex_changed(cx);
            }
            TnField::LibrarySearch => self.active_input = None,
        }
    }
}
