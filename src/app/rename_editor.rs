//! Batch Rename recipe editor (SwiftUI `BatchRenameSheetSession` + `BatchRenameEditorState`,
//! `Views/Browser/BatchRenameSheet.swift` @ 8fce56c6).
//!
//! State lives in [`RenameEditorState`] (`PhotoApp::rename_editor`); its text fields use one
//! nested [`InputFieldId::RenameRecipe`] id and [`PhotoApp::handle_rename_editor_key`] is its
//! routing hook in `input.rs`. Saved presets go to SwiftUI's shared recipe library through
//! [`RenameRecipeStore`], so both apps see the same recipes and selection.

use super::*;
use crate::rename::{RenameSettings, build_rename_plan};
use crate::rename_recipe_store::{
    CollisionChoice, RecipeLibrary, RecipePreset, RenameRecipeStore, suggested_export_filename,
};
use crate::swift_rename_recipe::{
    BatchRenameRecipe, CaptureFallback, Component, DateSource, DateTokenSpec, MetadataField,
    MissingValuePolicy, SequenceSpec, Token,
};
use crate::ui::text_input::TextKeyAction;

/// The editor's text fields (`InputFieldId::RenameRecipe`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RnField {
    Literal(usize),
    DateFormat(usize),
    SeqStart(usize),
    SeqStep(usize),
    SeqPadding(usize),
    /// The Save / Duplicate / Rename prompt's "Recipe name".
    PresetName,
}

/// `BatchRenameEditorComponentKind`, in SwiftUI's menu order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComponentKind {
    Literal,
    OriginalFilename,
    OriginalStem,
    OriginalExtension,
    Sequence,
    CaptureDate,
    FileCreationDate,
    FileModificationDate,
    Metadata,
    JobTitle,
    ImportTitle,
}

impl ComponentKind {
    pub(crate) const ALL: [Self; 11] = [
        Self::Literal,
        Self::OriginalFilename,
        Self::OriginalStem,
        Self::OriginalExtension,
        Self::Sequence,
        Self::CaptureDate,
        Self::FileCreationDate,
        Self::FileModificationDate,
        Self::Metadata,
        Self::JobTitle,
        Self::ImportTitle,
    ];

    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::Literal => tr!("Text"),
            Self::OriginalFilename => tr!("Original filename"),
            Self::OriginalStem => tr!("Original name"),
            Self::OriginalExtension => tr!("Extension"),
            Self::Sequence => tr!("Sequence"),
            Self::CaptureDate => tr!("Capture date"),
            Self::FileCreationDate => tr!("File creation date"),
            Self::FileModificationDate => tr!("File modification date"),
            Self::Metadata => tr!("Metadata"),
            Self::JobTitle => tr!("Job title"),
            Self::ImportTitle => tr!("Import title"),
        }
    }
}

/// SwiftUI's metadata field picker labels.
pub(crate) fn metadata_field_name(field: MetadataField) -> &'static str {
    match field {
        MetadataField::Title => tr!("Title"),
        MetadataField::Creator => tr!("Creator"),
        MetadataField::CreatorJobTitle => tr!("Creator job title"),
        MetadataField::JobId => tr!("Job ID"),
        MetadataField::Event => tr!("Event"),
        MetadataField::City => tr!("City"),
        MetadataField::Country => tr!("Country"),
        MetadataField::CountryCode => tr!("Country code"),
        MetadataField::CameraMake => tr!("Camera make"),
        MetadataField::CameraModel => tr!("Camera model"),
        MetadataField::CameraSerial => tr!("Camera serial"),
        MetadataField::Rating => tr!("Rating"),
        MetadataField::ColorLabel => tr!("Color label"),
    }
}

pub(crate) fn fallback_name(fallback: CaptureFallback) -> &'static str {
    match fallback {
        CaptureFallback::None => tr!("None"),
        CaptureFallback::FileCreation => tr!("File creation"),
        CaptureFallback::FileModification => tr!("File modification"),
    }
}

/// `BatchRenameEditorComponent`: one editable row with every kind's fields.
#[derive(Debug, Clone)]
pub(crate) struct EditorComponent {
    pub kind: ComponentKind,
    pub literal: TextFieldBuffer,
    pub seq_start: TextFieldBuffer,
    pub seq_step: TextFieldBuffer,
    pub seq_padding: TextFieldBuffer,
    pub date_format: TextFieldBuffer,
    pub capture_fallback: CaptureFallback,
    pub metadata_field: MetadataField,
}

impl EditorComponent {
    pub(crate) fn new(kind: ComponentKind) -> Self {
        Self {
            kind,
            literal: TextFieldBuffer::single_line(""),
            seq_start: TextFieldBuffer::single_line("1"),
            seq_step: TextFieldBuffer::single_line("1"),
            seq_padding: TextFieldBuffer::single_line("3"),
            date_format: TextFieldBuffer::single_line("yyyyMMdd"),
            capture_fallback: CaptureFallback::FileModification,
            metadata_field: MetadataField::Title,
        }
    }

    fn literal(text: &str) -> Self {
        let mut c = Self::new(ComponentKind::Literal);
        c.literal.set_value(text);
        c
    }

    fn from_component(component: &Component) -> Self {
        let token = match component {
            Component::Literal(text) => return Self::literal(text),
            Component::Token(token) => token,
        };
        let mut c = Self::new(match token {
            Token::OriginalFilename => ComponentKind::OriginalFilename,
            Token::OriginalStem => ComponentKind::OriginalStem,
            Token::OriginalExtension => ComponentKind::OriginalExtension,
            Token::Sequence(_) => ComponentKind::Sequence,
            Token::Date(d) => match d.source {
                DateSource::Capture(_) => ComponentKind::CaptureDate,
                DateSource::FileCreation => ComponentKind::FileCreationDate,
                DateSource::FileModification => ComponentKind::FileModificationDate,
            },
            Token::Metadata(_) => ComponentKind::Metadata,
            Token::JobTitle => ComponentKind::JobTitle,
            Token::ImportTitle => ComponentKind::ImportTitle,
        });
        match token {
            Token::Sequence(s) => {
                c.seq_start.set_value(s.start.to_string());
                c.seq_step.set_value(s.step.to_string());
                c.seq_padding.set_value(s.padding.to_string());
            }
            Token::Date(d) => {
                c.date_format.set_value(d.format.clone());
                if let DateSource::Capture(fallback) = d.source {
                    c.capture_fallback = fallback;
                }
            }
            Token::Metadata(field) => c.metadata_field = *field,
            _ => {}
        }
        c
    }

    /// `recipeComponent`. Number fields that don't parse fall back to the defaults.
    pub(crate) fn recipe_component(&self) -> Component {
        let number =
            |buf: &TextFieldBuffer, default: i64| buf.value.trim().parse().unwrap_or(default);
        let date = |source| {
            Component::Token(Token::Date(DateTokenSpec {
                source,
                format: self.date_format.value.clone(),
            }))
        };
        match self.kind {
            ComponentKind::Literal => Component::Literal(self.literal.value.clone()),
            ComponentKind::OriginalFilename => Component::Token(Token::OriginalFilename),
            ComponentKind::OriginalStem => Component::Token(Token::OriginalStem),
            ComponentKind::OriginalExtension => Component::Token(Token::OriginalExtension),
            ComponentKind::Sequence => Component::Token(Token::Sequence(SequenceSpec {
                start: number(&self.seq_start, 1),
                step: number(&self.seq_step, 1),
                padding: number(&self.seq_padding, 3),
            })),
            ComponentKind::CaptureDate => date(DateSource::Capture(self.capture_fallback)),
            ComponentKind::FileCreationDate => date(DateSource::FileCreation),
            ComponentKind::FileModificationDate => date(DateSource::FileModification),
            ComponentKind::Metadata => Component::Token(Token::Metadata(self.metadata_field)),
            ComponentKind::JobTitle => Component::Token(Token::JobTitle),
            ComponentKind::ImportTitle => Component::Token(Token::ImportTitle),
        }
    }
}

/// An editor's components and conflict choice over the recipe they came from
/// (`BatchRenameEditorState`): fields the editor doesn't show (substitutions, case, …) survive.
#[derive(Debug, Clone)]
pub(crate) struct EditorDraft {
    pub components: Vec<EditorComponent>,
    pub collision: CollisionChoice,
    template: BatchRenameRecipe,
}

impl Default for EditorDraft {
    fn default() -> Self {
        Self::for_selection(&[])
    }
}

impl EditorDraft {
    /// `init(sourceFilenames:)`: one file starts as its own name; several start as
    /// `<Original name>-<Sequence>.<Extension>`.
    pub(crate) fn for_selection(filenames: &[String]) -> Self {
        let components = match filenames {
            [only] => vec![EditorComponent::literal(only)],
            _ => BatchRenameRecipe::browser_default()
                .components
                .iter()
                .map(EditorComponent::from_component)
                .collect(),
        };
        let mut template = BatchRenameRecipe::new("Browser rename", Vec::new());
        template.missing_value_policy = MissingValuePolicy::Block;
        let mut draft = Self {
            components,
            collision: CollisionChoice::Block,
            template,
        };
        draft.template.components = draft.recipe().components;
        draft
    }

    fn from_preset(preset: &RecipePreset) -> Self {
        Self {
            components: preset
                .recipe
                .components
                .iter()
                .map(EditorComponent::from_component)
                .collect(),
            collision: preset.collision_choice,
            template: preset.recipe.clone(),
        }
    }

    pub(crate) fn recipe(&self) -> BatchRenameRecipe {
        let mut recipe = self.template.clone();
        recipe.components = self
            .components
            .iter()
            .map(EditorComponent::recipe_component)
            .collect();
        recipe
    }

    fn recipe_named(&self, name: &str) -> BatchRenameRecipe {
        let mut recipe = self.recipe();
        recipe.name = name.to_string();
        recipe
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NamePrompt {
    Save,
    Duplicate,
    Rename,
}

impl NamePrompt {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Save => tr!("Save Rename Recipe"),
            Self::Duplicate => tr!("Duplicate Rename Recipe"),
            Self::Rename => tr!("Rename Recipe"),
        }
    }

    pub(crate) fn action(self) -> &'static str {
        if self == Self::Rename {
            tr!("Rename")
        } else {
            tr!("Save")
        }
    }
}

/// Which inline menu is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RenameMenu {
    Preset,
    Manage,
    AddComponent,
    Kind(usize),
    MetadataField(usize),
    Fallback(usize),
}

pub(crate) struct RenameEditorState {
    pub editor: EditorDraft,
    pub selected_preset_id: Option<String>,
    pub library: RecipeLibrary,
    pub error: Option<String>,
    pub name_prompt: Option<NamePrompt>,
    pub name_buf: TextFieldBuffer,
    pub confirm_delete: bool,
    pub menu: Option<RenameMenu>,
    pub include_linked_pairs: bool,
    /// True while the drawer is open (one SwiftUI sheet session).
    pub session_open: bool,
    ad_hoc: EditorDraft,
    preset_drafts: HashMap<String, EditorDraft>,
    store: RenameRecipeStore,
}

impl RenameEditorState {
    pub(crate) fn new() -> Self {
        Self {
            editor: EditorDraft::default(),
            selected_preset_id: None,
            library: RecipeLibrary::default(),
            error: None,
            name_prompt: None,
            name_buf: TextFieldBuffer::single_line(""),
            confirm_delete: false,
            menu: None,
            include_linked_pairs: true,
            session_open: false,
            ad_hoc: EditorDraft::default(),
            preset_drafts: HashMap::new(),
            store: RenameRecipeStore::shared(),
        }
    }

    pub(crate) fn buffer_mut(&mut self, field: RnField) -> Option<&mut TextFieldBuffer> {
        let components = &mut self.editor.components;
        Some(match field {
            RnField::Literal(i) => &mut components.get_mut(i)?.literal,
            RnField::DateFormat(i) => &mut components.get_mut(i)?.date_format,
            RnField::SeqStart(i) => &mut components.get_mut(i)?.seq_start,
            RnField::SeqStep(i) => &mut components.get_mut(i)?.seq_step,
            RnField::SeqPadding(i) => &mut components.get_mut(i)?.seq_padding,
            RnField::PresetName => &mut self.name_buf,
        })
    }

    pub(crate) fn selected_preset(&self) -> Option<&RecipePreset> {
        self.library.preset(self.selected_preset_id.as_deref()?)
    }

    /// `hasUnsavedPresetChanges`.
    pub(crate) fn has_unsaved_preset_changes(&self) -> bool {
        self.selected_preset().is_some_and(|baseline| {
            self.editor.recipe() != baseline.recipe
                || self.editor.collision != baseline.collision_choice
        })
    }

    pub(crate) fn settings(&self) -> (BatchRenameRecipe, CollisionChoice, bool) {
        (
            self.editor.recipe(),
            self.editor.collision,
            self.include_linked_pairs,
        )
    }

    /// A new sheet session: an ad-hoc recipe for this selection, then the library's persisted
    /// selection when there is one.
    fn begin_session(&mut self, filenames: &[String]) {
        self.session_open = true;
        self.ad_hoc = EditorDraft::for_selection(filenames);
        self.editor = self.ad_hoc.clone();
        self.selected_preset_id = None;
        self.preset_drafts.clear();
        self.name_prompt = None;
        self.confirm_delete = false;
        self.menu = None;
        self.reload_library();
        if let Some(preset) = self.library.selected().cloned() {
            self.show_preset(&preset);
        }
    }

    fn reload_library(&mut self) {
        match self.store.snapshot() {
            Ok(library) => {
                self.library = library;
                self.error = None;
            }
            Err(err) => self.error = Some(format!("{err:#}")),
        }
    }

    fn store_current_draft(&mut self) {
        match &self.selected_preset_id {
            Some(id) => {
                self.preset_drafts.insert(id.clone(), self.editor.clone());
            }
            None => self.ad_hoc = self.editor.clone(),
        }
    }

    /// `selectRecipePreset`.
    fn show_preset(&mut self, preset: &RecipePreset) {
        self.store_current_draft();
        self.selected_preset_id = Some(preset.id.clone());
        self.editor = self
            .preset_drafts
            .get(&preset.id)
            .cloned()
            .unwrap_or_else(|| EditorDraft::from_preset(preset));
    }

    /// `markRecipePresetSaved`.
    fn mark_saved(&mut self, preset: &RecipePreset) {
        self.editor.template.name = preset.name().to_string();
        self.preset_drafts
            .insert(preset.id.clone(), self.editor.clone());
        self.selected_preset_id = Some(preset.id.clone());
    }

    /// Runs a library change, then refreshes the snapshot; errors show in the drawer.
    fn mutate<T>(
        &mut self,
        change: impl FnOnce(&RenameRecipeStore) -> anyhow::Result<T>,
    ) -> Option<T> {
        let result = change(&self.store);
        self.reload_library();
        match result {
            Ok(value) => Some(value),
            Err(err) => {
                self.error = Some(format!("{err:#}"));
                None
            }
        }
    }

    pub(crate) fn select_preset(&mut self, id: Option<&str>) {
        let Some(id) = id else {
            self.store_current_draft();
            self.selected_preset_id = None;
            self.editor = self.ad_hoc.clone();
            return;
        };
        let id = id.to_string();
        if let Some(preset) = self.mutate(|store| {
            store.select(&id)?;
            store
                .snapshot()?
                .selected()
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("missing preset"))
        }) {
            self.show_preset(&preset);
        }
    }

    fn submit_name_prompt(&mut self) {
        let Some(prompt) = self.name_prompt.take() else {
            return;
        };
        let name = self.name_buf.value.clone();
        if crate::swift_text::trim_whitespace(&name).is_empty() {
            return;
        }
        let selected = self.selected_preset_id.clone();
        match prompt {
            NamePrompt::Save => {
                let recipe = self.editor.recipe_named(&name);
                let collision = self.editor.collision;
                if let Some(preset) = self.mutate(|store| {
                    let preset = store.create(recipe, collision)?;
                    store.select(&preset.id)?;
                    Ok(preset)
                }) {
                    self.mark_saved(&preset);
                }
            }
            NamePrompt::Duplicate => {
                let Some(id) = selected else { return };
                if let Some(preset) = self.mutate(|store| {
                    let duplicate = store.duplicate(&id, Some(&name))?;
                    store.select(&duplicate.id)?;
                    Ok(duplicate)
                }) {
                    self.show_preset(&preset);
                }
            }
            NamePrompt::Rename => {
                let Some(id) = selected else { return };
                if let Some(preset) = self.mutate(|store| store.rename(&id, &name)) {
                    self.editor.template.name = preset.name().to_string();
                    self.preset_drafts
                        .insert(preset.id.clone(), self.editor.clone());
                }
            }
        }
    }

    pub(crate) fn update_selected(&mut self) {
        let Some(stored) = self.selected_preset().cloned() else {
            return;
        };
        let recipe = self.editor.recipe_named(stored.name());
        let collision = self.editor.collision;
        if let Some(preset) = self.mutate(|store| store.update(&stored.id, recipe, collision)) {
            self.mark_saved(&preset);
        }
    }

    /// `preserveDeletedPresetAsAdHoc`.
    pub(crate) fn delete_selected(&mut self) {
        self.confirm_delete = false;
        let Some(id) = self.selected_preset_id.clone() else {
            return;
        };
        if self.mutate(|store| store.delete(&id)).is_some() {
            let draft = self.preset_drafts.remove(&id);
            self.ad_hoc = draft.unwrap_or_else(|| self.editor.clone());
            self.selected_preset_id = None;
            self.editor = self.ad_hoc.clone();
        }
    }

    fn import_from(&mut self, path: &Path) {
        if let Some(preset) = self.mutate(|store| {
            let imported = store.import_preset(path)?;
            store.select(&imported.id)?;
            Ok(imported)
        }) {
            self.show_preset(&preset);
        }
    }

    fn export_to(&mut self, id: &str, path: &Path) {
        if let Err(err) = self.store.export_preset(id, path) {
            self.error = Some(format!("{err:#}"));
        }
    }
}

impl PhotoApp {
    /// Opens or closes the drawer's sheet session and rebuilds the preview when it is stale.
    pub(super) fn refresh_rename_plan(&mut self) {
        let indices = self.selected_indices_in_display_order();
        if !self.rename_editor.session_open {
            let names: Vec<String> = indices
                .iter()
                .filter_map(|&i| self.photos.get(i).map(|p| p.file_name.clone()))
                .collect();
            self.rename_editor.begin_session(&names);
        }
        let (recipe, collision, include_linked_pairs) = self.rename_editor.settings();
        self.cached_rename_plan = build_rename_plan(
            &self.photos,
            &indices,
            &self.metadata_map,
            &self.technical_map,
            &RenameSettings {
                recipe: &recipe,
                collision,
                include_linked_pairs,
            },
        );
        self.rename_plan_dirty = false;
    }

    /// Ends the session when the drawer is no longer showing (called every frame).
    pub(super) fn sync_rename_session(&mut self) {
        if self.active_drawer == ActiveDrawer::Rename {
            if self.rename_plan_dirty || !self.rename_editor.session_open {
                self.refresh_rename_plan();
            }
        } else if self.rename_editor.session_open {
            self.rename_editor.session_open = false;
            if matches!(self.active_input, Some(InputFieldId::RenameRecipe(_))) {
                self.active_input = None;
            }
        }
    }

    pub(super) fn rename_editor_changed(&mut self, cx: &mut Context<Self>) {
        self.rename_plan_dirty = true;
        cx.notify();
    }

    pub(super) fn rename_toggle_menu(&mut self, menu: RenameMenu, cx: &mut Context<Self>) {
        let ed = &mut self.rename_editor;
        ed.menu = if ed.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        cx.notify();
    }

    pub(super) fn rename_add_component(&mut self, kind: ComponentKind, cx: &mut Context<Self>) {
        self.rename_editor
            .editor
            .components
            .push(EditorComponent::new(kind));
        self.rename_editor.menu = None;
        self.rename_editor_changed(cx);
    }

    pub(super) fn rename_set_kind(
        &mut self,
        index: usize,
        kind: ComponentKind,
        cx: &mut Context<Self>,
    ) {
        if let Some(c) = self.rename_editor.editor.components.get_mut(index) {
            c.kind = kind;
        }
        self.rename_editor.menu = None;
        self.rename_editor_changed(cx);
    }

    pub(super) fn rename_remove_component(&mut self, index: usize, cx: &mut Context<Self>) {
        let components = &mut self.rename_editor.editor.components;
        if index < components.len() {
            components.remove(index);
        }
        self.drop_rename_field_focus();
        self.rename_editor_changed(cx);
    }

    pub(super) fn rename_move_component(&mut self, index: usize, up: bool, cx: &mut Context<Self>) {
        let components = &mut self.rename_editor.editor.components;
        let other = if up {
            index.checked_sub(1)
        } else {
            Some(index + 1)
        };
        if let Some(other) = other.filter(|&o| o < components.len()) {
            components.swap(index, other);
        }
        self.drop_rename_field_focus();
        self.rename_editor_changed(cx);
    }

    fn drop_rename_field_focus(&mut self) {
        if matches!(self.active_input, Some(InputFieldId::RenameRecipe(f)) if f != RnField::PresetName)
        {
            self.active_input = None;
        }
    }

    pub(super) fn rename_select_preset(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.drop_rename_field_focus();
        self.rename_editor.menu = None;
        self.rename_editor.select_preset(id.as_deref());
        self.rename_editor_changed(cx);
    }

    pub(super) fn rename_open_name_prompt(&mut self, prompt: NamePrompt, cx: &mut Context<Self>) {
        let ed = &mut self.rename_editor;
        let proposed = match prompt {
            NamePrompt::Save => String::new(),
            NamePrompt::Duplicate => ed
                .selected_preset()
                .map(|p| format!("{} Copy", p.name()))
                .unwrap_or_default(),
            NamePrompt::Rename => ed
                .selected_preset()
                .map(|p| p.name().to_string())
                .unwrap_or_default(),
        };
        ed.name_buf.set_value(proposed);
        ed.name_prompt = Some(prompt);
        ed.menu = None;
        self.active_input = Some(InputFieldId::RenameRecipe(RnField::PresetName));
        cx.notify();
    }

    pub(super) fn rename_submit_name_prompt(&mut self, cx: &mut Context<Self>) {
        self.active_input = None;
        self.rename_editor.submit_name_prompt();
        self.rename_editor_changed(cx);
    }

    pub(super) fn rename_cancel_name_prompt(&mut self, cx: &mut Context<Self>) {
        self.active_input = None;
        self.rename_editor.name_prompt = None;
        cx.notify();
    }

    pub(super) fn rename_import_recipe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_editor.menu = None;
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Choose a versioned rename-recipe JSON file.").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |app, cx| {
                    app.rename_editor.import_from(&path);
                    app.rename_editor_changed(cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn rename_export_recipe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_editor.menu = None;
        let Some(preset) = self.rename_editor.selected_preset().cloned() else {
            return;
        };
        let dir = dirs::document_dir().unwrap_or_else(|| PathBuf::from("."));
        let receiver =
            cx.prompt_for_new_path(&dir, Some(&suggested_export_filename(preset.name())));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let _ = this.update(cx, |app, cx| {
                    app.rename_editor.export_to(&preset.id, &path);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Typing into the editor's fields. Returns true when the key was handled.
    pub(crate) fn handle_rename_editor_key(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(InputFieldId::RenameRecipe(field)) = self.active_input else {
            return false;
        };
        let clip = cx.read_from_clipboard().and_then(|c| c.text());
        let mut to_write = None;
        let action = match self.rename_editor.buffer_mut(field) {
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
            TextKeyAction::Changed if field != RnField::PresetName => self.rename_plan_dirty = true,
            TextKeyAction::Changed | TextKeyAction::CursorMoved => {}
            TextKeyAction::Cancel if field == RnField::PresetName => {
                self.rename_cancel_name_prompt(cx);
            }
            TextKeyAction::Submit | TextKeyAction::SubmitAndNext { .. }
                if field == RnField::PresetName =>
            {
                self.rename_submit_name_prompt(cx);
            }
            TextKeyAction::Cancel
            | TextKeyAction::Submit
            | TextKeyAction::SubmitAndNext { .. }
            | TextKeyAction::Tab(_) => self.active_input = None,
            TextKeyAction::Ignored => {
                let mods = &event.keystroke.modifiers;
                if mods.platform || mods.control {
                    return false;
                }
            }
        }
        cx.notify();
        true
    }
}
