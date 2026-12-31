//! SwiftUI's batch-rename recipe library (`Services/BatchRenameRecipeRepository.swift`), shared
//! by both apps at `<Application Support>/Aagedal Photo Agent/BatchRenameRecipes/recipes.json`.
//!
//! Document schema 2: `{"schemaVersion": 2, "presets": [{"id", "recipe", "collisionChoice"}],
//! "selectedPresetID"}`. Schema 1 (`{"recipes": [...], "selectedRecipeName"}`) migrates on load
//! and is written back. Saves sort presets by folded name, then name, then lowercase id, and
//! keep keys this app doesn't model. A newer document schema, or a preset whose recipe has a
//! newer schema, opens read-only.
//!
//! Portable preset files (`*.rename-recipe.json`) are `{"schemaVersion": 1, "preset": {...}}`,
//! at most 1 MiB, with sequence bounds enforced.
//!
//! Rust's own `rename_recipes.json` (pattern recipes) is imported once and kept as
//! `rename_recipes.json.pre-swift-compat`.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::atomic_json_store::{AtomicJsonStore, AtomicLoad, AtomicSource};
use crate::swift_codable::{SwiftJsonFormat, new_uuid, normalize_uuid, to_swift_json};
use crate::swift_rename_recipe::{
    self as recipe_model, BatchRenameRecipe, CaptureFallback, CaseConversion, Component,
    DateSource, DateTokenSpec, MetadataField, MissingValuePolicy, RECIPE_SCHEMA_VERSION,
    SequenceSpec, Substitution, Token, WhitespaceRule,
};
use crate::swift_text::{NormalizationForm, fold_case_diacritic_width, normalize, trim_whitespace};

pub const DOCUMENT_SCHEMA: i64 = 2;
const EXPORT_SCHEMA: i64 = 1;
/// `BatchRenameRecipePresetIO.maximumFileSize`.
pub const MAX_PRESET_FILE_BYTES: u64 = 1_048_576;
const MIGRATION_ID: &str = "rename-recipes-swift-v2";

/// `BatchRenameCollisionChoice`: what happens when a new name is taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CollisionChoice {
    #[default]
    Block,
    Skip,
    DeterministicSuffix,
}

impl CollisionChoice {
    pub const ALL: [Self; 3] = [Self::Block, Self::Skip, Self::DeterministicSuffix];

    pub fn raw(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Skip => "skip",
            Self::DeterministicSuffix => "deterministicSuffix",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.raw() == raw)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Block => "Block rename",
            Self::Skip => "Skip conflicts",
            Self::DeterministicSuffix => "Append number",
        }
    }
}

/// `BatchRenameRecipePreset`: a saved recipe with a stable id.
#[derive(Clone, Debug, PartialEq)]
pub struct RecipePreset {
    /// Uppercase UUID (`uuidString`).
    pub id: String,
    pub recipe: BatchRenameRecipe,
    pub collision_choice: CollisionChoice,
    /// Stored keys this app doesn't model, kept on save.
    extra: Map<String, Value>,
    recipe_extra: Map<String, Value>,
}

impl RecipePreset {
    pub fn new(id: String, recipe: BatchRenameRecipe, collision_choice: CollisionChoice) -> Self {
        Self {
            id,
            recipe,
            collision_choice,
            extra: Map::new(),
            recipe_extra: Map::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.recipe.name
    }

    fn to_json(&self) -> Value {
        let mut recipe = self.recipe_extra.clone();
        if let Value::Object(known) = self.recipe.to_json() {
            recipe.extend(known);
        }
        let mut preset = self.extra.clone();
        preset.insert("id".into(), json!(self.id));
        preset.insert("recipe".into(), Value::Object(recipe));
        preset.insert("collisionChoice".into(), json!(self.collision_choice.raw()));
        Value::Object(preset)
    }

    fn from_json(value: &Value) -> Result<Self> {
        let object = value
            .as_object()
            .ok_or_else(|| anyhow!("A rename preset must be a JSON object."))?;
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .and_then(normalize_uuid)
            .ok_or_else(|| anyhow!("A rename preset has no valid ID."))?;
        let recipe_value = object
            .get("recipe")
            .ok_or_else(|| anyhow!("A rename preset has no recipe."))?;
        let recipe = BatchRenameRecipe::from_json(recipe_value)?;
        let collision_choice = object
            .get("collisionChoice")
            .and_then(Value::as_str)
            .and_then(CollisionChoice::from_raw)
            .ok_or_else(|| anyhow!("A rename preset has no valid collision choice."))?;
        let mut extra = object.clone();
        for key in ["id", "recipe", "collisionChoice"] {
            extra.remove(key);
        }
        let mut recipe_extra = recipe_value.as_object().cloned().unwrap_or_default();
        if let Value::Object(known) = recipe.to_json() {
            for key in known.keys() {
                recipe_extra.remove(key);
            }
        }
        Ok(Self {
            id,
            recipe,
            collision_choice,
            extra,
            recipe_extra,
        })
    }
}

/// `BatchRenameRecipeRepositorySnapshot`: presets in display order plus the selection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecipeLibrary {
    pub presets: Vec<RecipePreset>,
    pub selected_preset_id: Option<String>,
}

impl RecipeLibrary {
    pub fn preset(&self, id: &str) -> Option<&RecipePreset> {
        self.presets.iter().find(|p| p.id == id)
    }

    pub fn selected(&self) -> Option<&RecipePreset> {
        self.preset(self.selected_preset_id.as_deref()?)
    }
}

#[derive(Clone, Debug, Default)]
struct Document {
    presets: Vec<RecipePreset>,
    selected_preset_id: Option<String>,
    extra: Map<String, Value>,
    migrated_from: Option<i64>,
}

impl Document {
    fn parse(value: &Value) -> Result<Self> {
        let object = value
            .as_object()
            .ok_or_else(|| anyhow!("The rename recipe library must be a JSON object."))?;
        match crate::atomic_json_store::schema_version(value)? {
            1 => {
                let recipes = object
                    .get("recipes")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("The rename recipe library has no recipes."))?
                    .iter()
                    .map(BatchRenameRecipe::from_json)
                    .collect::<Result<Vec<_>>>()?;
                let presets: Vec<RecipePreset> = recipes
                    .into_iter()
                    .map(|r| RecipePreset::new(new_uuid(), r, CollisionChoice::Block))
                    .collect();
                let selected_name = object.get("selectedRecipeName").and_then(Value::as_str);
                let selected = selected_name
                    .and_then(|name| {
                        presets
                            .iter()
                            .find(|p| canonical_name(p.name()) == canonical_name(name))
                    })
                    .map(|p| p.id.clone())
                    .or_else(|| sorted(presets.clone()).first().map(|p| p.id.clone()));
                Ok(Self {
                    presets,
                    selected_preset_id: selected,
                    extra: Map::new(),
                    migrated_from: Some(1),
                })
            }
            DOCUMENT_SCHEMA => {
                let presets = object
                    .get("presets")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("The rename recipe library has no presets."))?
                    .iter()
                    .map(RecipePreset::from_json)
                    .collect::<Result<Vec<_>>>()?;
                let selected_preset_id = match object.get("selectedPresetID") {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(
                        value
                            .as_str()
                            .and_then(normalize_uuid)
                            .ok_or_else(|| anyhow!("The selected rename preset ID is invalid."))?,
                    ),
                };
                let mut extra = object.clone();
                for key in ["schemaVersion", "presets", "selectedPresetID"] {
                    extra.remove(key);
                }
                Ok(Self {
                    presets,
                    selected_preset_id,
                    extra,
                    migrated_from: None,
                })
            }
            found => bail!(
                "Rename recipe library schema {found} is older than this app supports ({DOCUMENT_SCHEMA})."
            ),
        }
    }

    /// `validateForPersistence`.
    fn validate(&self) -> Result<()> {
        let mut ids = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for preset in &self.presets {
            recipe_model::validate(&preset.recipe, false)?;
            if !ids.insert(preset.id.clone()) {
                bail!("{}", already_exists(&preset.id));
            }
            if !names.insert(canonical_name(preset.name())) {
                bail!("{}", duplicate_name(preset.name()));
            }
        }
        match &self.selected_preset_id {
            Some(id) if !ids.contains(id) => bail!(
                "The selected rename preset {} does not exist.",
                id.to_ascii_lowercase()
            ),
            None if !self.presets.is_empty() => {
                bail!("A non-empty rename recipe library must have a selected preset.")
            }
            _ => Ok(()),
        }
    }

    fn to_json(&self) -> Value {
        let mut object = self.extra.clone();
        object.insert("schemaVersion".into(), json!(DOCUMENT_SCHEMA));
        object.insert(
            "presets".into(),
            Value::Array(
                sorted(self.presets.clone())
                    .iter()
                    .map(RecipePreset::to_json)
                    .collect(),
            ),
        );
        match &self.selected_preset_id {
            Some(id) => object.insert("selectedPresetID".into(), json!(id)),
            None => object.remove("selectedPresetID"),
        };
        Value::Object(object)
    }

    fn snapshot(&self) -> RecipeLibrary {
        RecipeLibrary {
            presets: sorted(self.presets.clone()),
            selected_preset_id: self.selected_preset_id.clone(),
        }
    }

    fn index(&self, id: &str) -> Result<usize> {
        self.presets.iter().position(|p| p.id == id).ok_or_else(|| {
            anyhow!(
                "No rename preset exists with ID {}.",
                id.to_ascii_lowercase()
            )
        })
    }

    fn ensure_new_id(&self, id: &str) -> Result<()> {
        if self.presets.iter().any(|p| p.id == id) {
            bail!("{}", already_exists(id));
        }
        Ok(())
    }

    fn ensure_unique_name(&self, name: &str, excluding: Option<&str>) -> Result<()> {
        let key = canonical_name(name);
        if self
            .presets
            .iter()
            .any(|p| Some(p.id.as_str()) != excluding && canonical_name(p.name()) == key)
        {
            bail!("{}", duplicate_name(name));
        }
        Ok(())
    }

    fn next_copy_name(&self, source: &str) -> String {
        let existing: std::collections::HashSet<String> = self
            .presets
            .iter()
            .map(|p| canonical_name(p.name()))
            .collect();
        let first = format!("{source} Copy");
        if !existing.contains(&canonical_name(&first)) {
            return first;
        }
        let mut suffix = 2;
        while existing.contains(&canonical_name(&format!("{first} {suffix}"))) {
            suffix += 1;
        }
        format!("{first} {suffix}")
    }
}

fn already_exists(id: &str) -> String {
    format!(
        "A rename preset with ID {} already exists.",
        id.to_ascii_lowercase()
    )
}

fn duplicate_name(name: &str) -> String {
    format!("A rename preset named “{name}” already exists.")
}

/// `normalizedRenameRecipeName`.
fn normalized_name(name: &str) -> String {
    trim_whitespace(name).to_string()
}

/// `canonicalRenameRecipeName`: trimmed, then folded (case, diacritics, width).
fn canonical_name(name: &str) -> String {
    fold_case_diacritic_width(trim_whitespace(name))
}

/// Swift `String` ordering: Unicode scalars of the NFC form.
fn swift_string_cmp(a: &str, b: &str) -> Ordering {
    normalize(a, NormalizationForm::Nfc).cmp(&normalize(b, NormalizationForm::Nfc))
}

/// `sortedRenamePresets`.
fn sorted(mut presets: Vec<RecipePreset>) -> Vec<RecipePreset> {
    presets.sort_by(|a, b| {
        swift_string_cmp(&canonical_name(a.name()), &canonical_name(b.name()))
            .then_with(|| swift_string_cmp(a.name(), b.name()))
            .then_with(|| a.id.to_ascii_lowercase().cmp(&b.id.to_ascii_lowercase()))
    });
    presets
}

fn validate_document(value: &Value) -> Result<()> {
    Document::parse(value)?.validate()
}

/// `rejectNewerRecipeSchema`: a preset whose recipe has a newer schema makes the library
/// read-only.
fn reject_newer_recipe_schema(value: &Value) -> Result<()> {
    let Some(presets) = value.get("presets").and_then(Value::as_array) else {
        return Ok(());
    };
    for preset in presets {
        if let Some(version) = preset
            .get("recipe")
            .and_then(|r| r.get("schemaVersion"))
            .and_then(Value::as_i64)
            && version > RECIPE_SCHEMA_VERSION
        {
            bail!(
                "This batch rename recipe uses schema version {version}, newer than this app supports ({RECIPE_SCHEMA_VERSION}). It can only be opened read-only."
            );
        }
    }
    Ok(())
}

/// One read-modify-write at a time in this process (the repository actor's exclusive access).
static ACCESS: Mutex<()> = Mutex::new(());

/// The shared recipe library file.
#[derive(Clone, Debug)]
pub struct RenameRecipeStore {
    pub path: PathBuf,
    legacy_path: PathBuf,
    state_dir: PathBuf,
}

impl RenameRecipeStore {
    /// `AppPaths.applicationSupport/BatchRenameRecipes/recipes.json`.
    pub fn shared() -> Self {
        let state_dir = crate::app_paths::rust_state_dir();
        Self {
            path: crate::app_paths::swift_app_support_dir()
                .join("BatchRenameRecipes")
                .join("recipes.json"),
            legacy_path: state_dir.join("rename_recipes.json"),
            state_dir,
        }
    }

    #[cfg(test)]
    fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join("BatchRenameRecipes").join("recipes.json"),
            legacy_path: dir.join("rust-state").join("rename_recipes.json"),
            state_dir: dir.join("rust-state"),
        }
    }

    fn store(&self) -> AtomicJsonStore {
        AtomicJsonStore::new(&self.path, DOCUMENT_SCHEMA)
            .with_checks(validate_document, Some(reject_newer_recipe_schema))
    }

    fn load_document(&self) -> Result<Document> {
        match self.store().load()? {
            AtomicLoad::Missing => Ok(Document::default()),
            AtomicLoad::NewerSchema { schema_version, .. } => bail!(
                "The rename recipe library uses schema version {schema_version}, newer than this app supports ({DOCUMENT_SCHEMA}). It can only be opened read-only."
            ),
            AtomicLoad::Document { value, source } => {
                let mut document = Document::parse(&value)?;
                if document.migrated_from.is_some() && source == AtomicSource::Primary {
                    document.migrated_from = None;
                    self.save(&document)?;
                }
                document.migrated_from = None;
                Ok(document)
            }
        }
    }

    fn save(&self, document: &Document) -> Result<()> {
        self.store().save(&document.to_json())
    }

    fn transact<T>(&self, change: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        let mut document = self.load_document()?;
        let result = change(&mut document)?;
        self.save(&document)?;
        Ok(result)
    }

    /// Presets in display order and the selection. Imports Rust's legacy recipes first.
    pub fn snapshot(&self) -> Result<RecipeLibrary> {
        self.migrate_legacy_once();
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        Ok(self.load_document()?.snapshot())
    }

    /// Saves `recipe` as a new preset; it becomes the selection when nothing is selected.
    pub fn create(
        &self,
        recipe: BatchRenameRecipe,
        collision_choice: CollisionChoice,
    ) -> Result<RecipePreset> {
        self.create_with_id(new_uuid(), recipe, collision_choice)
    }

    fn create_with_id(
        &self,
        id: String,
        mut recipe: BatchRenameRecipe,
        collision_choice: CollisionChoice,
    ) -> Result<RecipePreset> {
        self.transact(|doc| {
            doc.ensure_new_id(&id)?;
            recipe.name = normalized_name(&recipe.name);
            let preset = RecipePreset::new(id.clone(), recipe, collision_choice);
            doc.ensure_unique_name(preset.name(), None)?;
            recipe_model::validate(&preset.recipe, false)?;
            doc.presets.push(preset.clone());
            doc.selected_preset_id.get_or_insert(id);
            Ok(preset)
        })
    }

    /// Replaces a preset's recipe and collision choice (keeping its id).
    pub fn update(
        &self,
        id: &str,
        mut recipe: BatchRenameRecipe,
        collision_choice: CollisionChoice,
    ) -> Result<RecipePreset> {
        self.transact(|doc| {
            let index = doc.index(id)?;
            recipe.name = normalized_name(&recipe.name);
            doc.ensure_unique_name(&recipe.name, Some(id))?;
            recipe_model::validate(&recipe, false)?;
            let preset = &mut doc.presets[index];
            preset.recipe = recipe;
            preset.collision_choice = collision_choice;
            Ok(preset.clone())
        })
    }

    /// Copies a preset under `new_name`, or "<name> Copy" / "<name> Copy 2" ….
    pub fn duplicate(&self, id: &str, new_name: Option<&str>) -> Result<RecipePreset> {
        self.transact(|doc| {
            let source = doc.presets[doc.index(id)?].clone();
            let name = match new_name {
                Some(name) => {
                    let name = normalized_name(name);
                    doc.ensure_unique_name(&name, None)?;
                    name
                }
                None => doc.next_copy_name(source.name()),
            };
            let mut recipe = source.recipe.clone();
            recipe.name = name;
            let duplicate = RecipePreset {
                id: new_uuid(),
                recipe,
                collision_choice: source.collision_choice,
                extra: source.extra.clone(),
                recipe_extra: source.recipe_extra.clone(),
            };
            recipe_model::validate(&duplicate.recipe, false)?;
            doc.presets.push(duplicate.clone());
            Ok(duplicate)
        })
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<RecipePreset> {
        self.transact(|doc| {
            let index = doc.index(id)?;
            let name = normalized_name(name);
            doc.ensure_unique_name(&name, Some(id))?;
            let preset = &mut doc.presets[index];
            preset.recipe.name = name;
            recipe_model::validate(&preset.recipe, false)?;
            Ok(preset.clone())
        })
    }

    /// Removes a preset. Deleting the selection selects the first remaining preset.
    pub fn delete(&self, id: &str) -> Result<()> {
        self.transact(|doc| {
            doc.index(id)?;
            doc.presets.retain(|p| p.id != id);
            if doc.selected_preset_id.as_deref() == Some(id) {
                doc.selected_preset_id = sorted(doc.presets.clone()).first().map(|p| p.id.clone());
            }
            Ok(())
        })
    }

    pub fn select(&self, id: &str) -> Result<()> {
        self.transact(|doc| {
            doc.index(id)?;
            doc.selected_preset_id = Some(id.to_string());
            Ok(())
        })
    }

    /// Adds the preset in a portable file. Its id and name must be new here.
    pub fn import_preset(&self, source: &Path) -> Result<RecipePreset> {
        let size = std::fs::metadata(source)
            .with_context(|| format!("read {}", source.display()))?
            .len();
        if size > MAX_PRESET_FILE_BYTES {
            bail!(
                "The rename preset file is {size} bytes; the limit is {MAX_PRESET_FILE_BYTES} bytes."
            );
        }
        let imported = decode_preset_file(&std::fs::read(source)?)?;
        self.transact(|doc| {
            doc.ensure_new_id(&imported.id)?;
            doc.ensure_unique_name(imported.name(), None)?;
            doc.presets.push(imported.clone());
            doc.selected_preset_id
                .get_or_insert_with(|| imported.id.clone());
            Ok(imported)
        })
    }

    /// Writes a portable copy of a preset. Never replaces an existing file.
    pub fn export_preset(&self, id: &str, destination: &Path) -> Result<()> {
        let preset = {
            let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
            let document = self.load_document()?;
            document.presets[document.index(id)?].clone()
        };
        if destination.exists() {
            bail!(
                "The export destination already exists: {}",
                destination.display()
            );
        }
        let bytes = encode_preset_file(&preset)?;
        write_new_file(destination, &bytes)
    }

    /// Imports Rust's pattern recipes (`rename_recipes.json`) once, then retires that file.
    pub fn migrate_legacy_once(&self) {
        crate::compat_migrations::run_once_in(&self.state_dir, MIGRATION_ID, || {
            let Ok(bytes) = std::fs::read(&self.legacy_path) else {
                return Ok(0);
            };
            let legacy: Vec<crate::rename::RenameRecipe> = serde_json::from_slice(&bytes)
                .context("rename_recipes.json is not a list of recipes")?;
            let imported = self.import_legacy(&legacy)?;
            crate::compat_migrations::retire_legacy_file(&self.legacy_path)?;
            Ok(imported)
        });
    }

    fn import_legacy(&self, legacy: &[crate::rename::RenameRecipe]) -> Result<usize> {
        let time_zone = crate::swift_tz::local_identifier().unwrap_or_else(|| "UTC".into());
        self.transact(|doc| {
            let mut imported = 0;
            for old in legacy {
                let recipe = recipe_from_legacy(old, &time_zone);
                if recipe.name.is_empty()
                    || doc.ensure_unique_name(&recipe.name, None).is_err()
                    || recipe_model::validate(&recipe, false).is_err()
                {
                    continue;
                }
                let preset =
                    RecipePreset::new(new_uuid(), recipe, CollisionChoice::DeterministicSuffix);
                doc.selected_preset_id
                    .get_or_insert_with(|| preset.id.clone());
                doc.presets.push(preset);
                imported += 1;
            }
            Ok(imported)
        })
    }
}

/// `BatchRenameRecipePresetIO.encode`: pretty, sorted keys, trailing newline.
pub fn encode_preset_file(preset: &RecipePreset) -> Result<Vec<u8>> {
    recipe_model::validate(&preset.recipe, true)?;
    let document = json!({"schemaVersion": EXPORT_SCHEMA, "preset": preset.to_json()});
    let mut bytes = to_swift_json(&document, SwiftJsonFormat::PRETTY_SORTED_UNESCAPED).into_bytes();
    bytes.push(b'\n');
    Ok(bytes)
}

/// `BatchRenameRecipePresetIO.decode`.
pub fn decode_preset_file(bytes: &[u8]) -> Result<RecipePreset> {
    if bytes.len() as u64 > MAX_PRESET_FILE_BYTES {
        bail!(
            "The rename preset file is {} bytes; the limit is {MAX_PRESET_FILE_BYTES} bytes.",
            bytes.len()
        );
    }
    let invalid = || anyhow!("The rename preset file is not a supported JSON document.");
    let value: Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let version = value
        .get("schemaVersion")
        .and_then(Value::as_i64)
        .ok_or_else(invalid)?;
    if version != EXPORT_SCHEMA {
        bail!(
            "Rename preset file schema {version} is not supported; this app supports {EXPORT_SCHEMA}."
        );
    }
    let preset = RecipePreset::from_json(value.get("preset").ok_or_else(invalid)?)?;
    recipe_model::validate(&preset.recipe, true)?;
    Ok(preset)
}

/// `<safe name>.rename-recipe.json`, as the SwiftUI export panel suggests.
pub fn suggested_export_filename(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | ':' | '\\') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let safe = trim_whitespace(&safe);
    let safe = if safe.is_empty() {
        "Rename Recipe"
    } else {
        safe
    };
    format!("{safe}.rename-recipe.json")
}

/// Writes `bytes` to a staging sibling, then links it into place only if `destination` is
/// still free.
pub(crate) fn write_new_file(destination: &Path, bytes: &[u8]) -> Result<()> {
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let name = destination
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let staging = parent.join(format!(".{name}.export-{}", new_uuid()));
    std::fs::write(&staging, bytes).with_context(|| format!("write {}", staging.display()))?;
    let result = match std::fs::hard_link(&staging, destination) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Err(anyhow!(
            "The export destination already exists: {}",
            destination.display()
        )),
        // Filesystems without hard links: check, then move.
        Err(_) if !destination.exists() => std::fs::rename(&staging, destination)
            .with_context(|| format!("write {}", destination.display())),
        Err(err) => Err(err.into()),
    };
    let _ = std::fs::remove_file(&staging);
    result
}

// ---------------------------------------------------------------------------------------------
// Rust pattern recipes → SwiftUI recipes
// ---------------------------------------------------------------------------------------------

/// Converts a Rust pattern recipe (`{dateCaptured:YYYYMMDD}_{event}_{seq:3}`, find/replace,
/// case) to components. Tokens without a SwiftUI equivalent stay as literal text. The result
/// keeps Rust's behavior: original extension, `_` for spaces, empty missing values, local time.
pub fn recipe_from_legacy(old: &crate::rename::RenameRecipe, time_zone: &str) -> BatchRenameRecipe {
    let mut components = Vec::new();
    let mut fallbacks = Vec::new();
    if old.pattern.trim().is_empty() {
        components.push(Component::Token(Token::OriginalStem));
    } else {
        let token_re = regex::Regex::new(r"\{([A-Za-z0-9_]+)(?::([^}|]+))?(?:\|([^}]*))?\}")
            .expect("valid regex");
        let mut last = 0;
        for caps in token_re.captures_iter(&old.pattern) {
            let whole = caps.get(0).expect("match");
            push_literal(&mut components, &old.pattern[last..whole.start()]);
            last = whole.end();
            let name = caps.get(1).map_or("", |m| m.as_str());
            let format = caps.get(2).map(|m| m.as_str());
            match legacy_token(name, format, old.start_seq) {
                Some(token) => {
                    if let Some(fallback) = caps.get(3) {
                        fallbacks.push(fallback.as_str().to_string());
                    }
                    components.push(Component::Token(token));
                }
                None => push_literal(&mut components, whole.as_str()),
            }
        }
        push_literal(&mut components, &old.pattern[last..]);
    }
    components.push(Component::Literal(".".into()));
    components.push(Component::Token(Token::OriginalExtension));

    let mut recipe = BatchRenameRecipe::new(normalized_name(&old.name), components);
    if !old.find.is_empty() {
        recipe.substitutions.push(Substitution::Literal {
            find: old.find.clone(),
            replacement: old.replace.clone(),
            case_sensitive: true,
        });
    }
    recipe.case_conversion = match old.case_mode {
        crate::rename::RenameCase::Keep => CaseConversion::Unchanged,
        crate::rename::RenameCase::Lower => CaseConversion::Lowercase,
        crate::rename::RenameCase::Upper => CaseConversion::Uppercase,
        crate::rename::RenameCase::Title => CaseConversion::TitleCase,
    };
    recipe.whitespace = WhitespaceRule::Replace {
        with: "_".into(),
        collapse_runs: true,
    };
    fallbacks.sort();
    fallbacks.dedup();
    recipe.missing_value_policy = match fallbacks.as_slice() {
        [only] => MissingValuePolicy::Fallback(only.clone()),
        _ => MissingValuePolicy::Empty,
    };
    recipe.time_zone_identifier = time_zone.to_string();
    recipe
}

fn push_literal(components: &mut Vec<Component>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Component::Literal(previous)) = components.last_mut() {
        previous.push_str(text);
    } else {
        components.push(Component::Literal(text.to_string()));
    }
}

fn legacy_token(name: &str, format: Option<&str>, start_seq: usize) -> Option<Token> {
    let capture = |pattern: &str| {
        Token::Date(DateTokenSpec {
            source: DateSource::Capture(CaptureFallback::FileModification),
            format: pattern.to_string(),
        })
    };
    let metadata = |field| Some(Token::Metadata(field));
    match name.to_ascii_lowercase().as_str() {
        "datecreated" | "datecaptured" | "captured" => Some(capture(&icu_from_legacy_date(
            format.unwrap_or("YYYY-MM-DD"),
        ))),
        "timecaptured" | "timecreated" => {
            Some(capture(&icu_from_legacy_date(format.unwrap_or("HH:mm:ss"))))
        }
        "year" => Some(capture("yyyy")),
        "month" => Some(capture("MM")),
        "day" => Some(capture("dd")),
        "hour" => Some(capture("HH")),
        "minute" => Some(capture("mm")),
        "second" => Some(capture("ss")),
        "filename" | "filenamelower" | "filenameupper" => Some(Token::OriginalFilename),
        "filenamenoext" | "stem" => Some(Token::OriginalStem),
        "ext" | "filetype" => Some(Token::OriginalExtension),
        "seq" | "sequence" => Some(Token::Sequence(SequenceSpec {
            start: i64::try_from(start_seq).unwrap_or(1),
            step: 1,
            padding: format
                .and_then(|f| f.trim().parse::<i64>().ok())
                .unwrap_or(1)
                .clamp(0, recipe_model::MAXIMUM_PADDING),
        })),
        "camera" => metadata(MetadataField::CameraModel),
        "serial" => metadata(MetadataField::CameraSerial),
        "city" => metadata(MetadataField::City),
        "country" => metadata(MetadataField::Country),
        "countrycode" => metadata(MetadataField::CountryCode),
        "headline" => metadata(MetadataField::Title),
        "creator" => metadata(MetadataField::Creator),
        "event" => metadata(MetadataField::Event),
        "jobid" => metadata(MetadataField::JobId),
        "rating" => metadata(MetadataField::Rating),
        "label" | "colorlabel" => metadata(MetadataField::ColorLabel),
        "field" => match format.map(|f| f.trim().to_ascii_lowercase()).as_deref() {
            Some("headline") => metadata(MetadataField::Title),
            Some("city") => metadata(MetadataField::City),
            Some("country") => metadata(MetadataField::Country),
            Some("event") => metadata(MetadataField::Event),
            Some("creator" | "creators") => metadata(MetadataField::Creator),
            Some("jobid") => metadata(MetadataField::JobId),
            Some("creatorjobtitle") => metadata(MetadataField::CreatorJobTitle),
            _ => None,
        },
        _ => None,
    }
}

/// Rust's date tokens (`YYYY`, `YY`, `MMMM`, `MMM`, `MM`, `DD`, `HH`, `mm`, `ss`) as an ICU
/// pattern; every other letter is quoted.
fn icu_from_legacy_date(pattern: &str) -> String {
    const TOKENS: [(&str, &str); 13] = [
        ("YYYY", "yyyy"),
        ("yyyy", "yyyy"),
        ("YY", "yy"),
        ("yy", "yy"),
        ("MMMM", "MMMM"),
        ("MMM", "MMM"),
        ("MM", "MM"),
        ("DD", "dd"),
        ("dd", "dd"),
        ("HH", "HH"),
        ("mm", "mm"),
        ("ss", "ss"),
        ("'", "''"),
    ];
    let mut out = String::new();
    let mut quoted = false;
    let mut rest = pattern;
    'outer: while let Some(c) = rest.chars().next() {
        for (from, to) in TOKENS {
            if let Some(after) = rest.strip_prefix(from) {
                if quoted {
                    out.push('\'');
                    quoted = false;
                }
                out.push_str(to);
                rest = after;
                continue 'outer;
            }
        }
        if c.is_ascii_alphabetic() != quoted {
            out.push('\'');
            quoted = !quoted;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    if quoted {
        out.push('\'');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swift_rename_recipe::{RenameContext, evaluate};

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa-rename-recipes-{}", new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn recipe(name: &str) -> BatchRenameRecipe {
        BatchRenameRecipe::new(
            name,
            vec![
                Component::Token(Token::OriginalStem),
                Component::Literal(".".into()),
                Component::Token(Token::OriginalExtension),
            ],
        )
    }

    #[test]
    fn crud_matches_repository_rules() {
        let dir = temp_dir();
        let store = RenameRecipeStore::in_dir(&dir);
        assert!(store.snapshot().unwrap().presets.is_empty());

        let b = store
            .create(recipe("  beta "), CollisionChoice::Skip)
            .unwrap();
        assert_eq!(b.name(), "beta");
        let a = store
            .create(recipe("Alpha"), CollisionChoice::Block)
            .unwrap();
        let library = store.snapshot().unwrap();
        assert_eq!(
            library.selected_preset_id.as_deref(),
            Some(b.id.as_str()),
            "first create selects"
        );
        let names: Vec<_> = library
            .presets
            .iter()
            .map(|p| p.name().to_string())
            .collect();
        assert_eq!(names, ["Alpha", "beta"]);

        assert!(
            store
                .create(recipe("ALPHÁ"), CollisionChoice::Block)
                .is_err(),
            "folded names are unique"
        );
        assert_eq!(store.duplicate(&a.id, None).unwrap().name(), "Alpha Copy");
        assert_eq!(store.duplicate(&a.id, None).unwrap().name(), "Alpha Copy 2");
        assert!(store.rename(&a.id, "beta").is_err());
        store.rename(&a.id, "Gamma").unwrap();
        store.select(&a.id).unwrap();
        store.delete(&a.id).unwrap();
        let library = store.snapshot().unwrap();
        assert_eq!(
            library.selected().unwrap().name(),
            "Alpha Copy",
            "first remaining preset"
        );

        let text = std::fs::read_to_string(&store.path).unwrap();
        assert!(text.contains("\"schemaVersion\" : 2"), "{text}");
        assert!(text.contains("\"collisionChoice\" : \"skip\""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_keys_survive_saves() {
        let dir = temp_dir();
        let store = RenameRecipeStore::in_dir(&dir);
        std::fs::create_dir_all(store.path.parent().unwrap()).unwrap();
        let id = "6F9619FF-8B86-D011-B42D-00C04FC964FF";
        let mut stored_recipe = recipe("Desk").to_json();
        stored_recipe["futureRecipeKey"] = json!({"a": 1});
        let doc = json!({
            "schemaVersion": 2,
            "futureTopLevel": [1, 2],
            "selectedPresetID": id.to_ascii_lowercase(),
            "presets": [{"id": id, "recipe": stored_recipe, "collisionChoice": "block", "futurePresetKey": true}]
        });
        std::fs::write(&store.path, doc.to_string()).unwrap();

        store
            .update(id, recipe("Desk 2"), CollisionChoice::DeterministicSuffix)
            .unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&store.path).unwrap()).unwrap();
        assert_eq!(saved["futureTopLevel"], json!([1, 2]));
        assert_eq!(saved["selectedPresetID"], id);
        let preset = &saved["presets"][0];
        assert_eq!(preset["futurePresetKey"], true);
        assert_eq!(preset["recipe"]["futureRecipeKey"]["a"], 1);
        assert_eq!(preset["recipe"]["name"], "Desk 2");
        assert_eq!(preset["collisionChoice"], "deterministicSuffix");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_one_migrates_and_newer_recipes_are_read_only() {
        let dir = temp_dir();
        let store = RenameRecipeStore::in_dir(&dir);
        std::fs::create_dir_all(store.path.parent().unwrap()).unwrap();
        let doc = json!({
            "schemaVersion": 1,
            "recipes": [recipe("Zulu").to_json(), recipe("Mike").to_json()],
            "selectedRecipeName": "zulu"
        });
        std::fs::write(&store.path, doc.to_string()).unwrap();
        let library = store.snapshot().unwrap();
        assert_eq!(library.presets.len(), 2);
        assert_eq!(library.selected().unwrap().name(), "Zulu");
        let saved: Value = serde_json::from_slice(&std::fs::read(&store.path).unwrap()).unwrap();
        assert_eq!(saved["schemaVersion"], 2, "migration is written back");
        assert!(saved.get("recipes").is_none());

        let mut newer = saved.clone();
        newer["presets"][0]["recipe"]["schemaVersion"] = json!(2);
        let newer_text = newer.to_string();
        std::fs::write(&store.path, &newer_text).unwrap();
        assert!(store.snapshot().is_err());
        assert!(store.create(recipe("New"), CollisionChoice::Block).is_err());
        assert_eq!(
            std::fs::read_to_string(&store.path).unwrap(),
            newer_text,
            "never overwritten"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_files_round_trip_and_never_overwrite() {
        let dir = temp_dir();
        let store = RenameRecipeStore::in_dir(&dir);
        let preset = store.create(recipe("Wire"), CollisionChoice::Skip).unwrap();
        let file = dir.join(suggested_export_filename("Wire/Desk"));
        assert!(file.ends_with("Wire-Desk.rename-recipe.json"));
        store.export_preset(&preset.id, &file).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("{\n  \"preset\" : {"), "{text}");
        assert!(text.ends_with("}\n"));
        assert!(
            store.export_preset(&preset.id, &file).is_err(),
            "existing files are kept"
        );

        // Same id and name: rejected; after deleting, the import restores it.
        assert!(store.import_preset(&file).is_err());
        store.delete(&preset.id).unwrap();
        let imported = store.import_preset(&file).unwrap();
        assert_eq!(imported.id, preset.id);
        assert_eq!(imported.collision_choice, CollisionChoice::Skip);

        let mut bounded = preset.clone();
        bounded.recipe.components = vec![Component::Token(Token::Sequence(SequenceSpec {
            start: 1,
            step: 1,
            padding: 99,
        }))];
        assert!(
            encode_preset_file(&bounded).is_err(),
            "bounds apply to portable files"
        );
        assert!(decode_preset_file(br#"{"schemaVersion": 2, "preset": {}}"#).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_rust_recipes_migrate_once() {
        let dir = temp_dir();
        let store = RenameRecipeStore::in_dir(&dir);
        std::fs::create_dir_all(store.legacy_path.parent().unwrap()).unwrap();
        let legacy = json!([
            {"name": "Date + Event + Seq", "pattern": "{dateCaptured:YYYYMMDD}_{event}_{seq:3}",
             "start_seq": 5, "find": "", "replace": "", "case_mode": "Keep", "include_linked_pairs": true},
            {"name": "Stem", "pattern": "", "start_seq": 1, "find": "IMG", "replace": "DSC",
             "case_mode": "Lower", "include_linked_pairs": false},
            {"name": "Custom", "pattern": "{agency} {city|Oslo} at {time}", "start_seq": 1,
             "find": "", "replace": "", "case_mode": "Keep", "include_linked_pairs": true}
        ]);
        std::fs::write(&store.legacy_path, legacy.to_string()).unwrap();

        let library = store.snapshot().unwrap();
        assert_eq!(library.presets.len(), 3);
        assert!(!store.legacy_path.exists());
        assert!(
            dir.join("rust-state/rename_recipes.json.pre-swift-compat")
                .exists()
        );

        let by_name = |n: &str| {
            library
                .presets
                .iter()
                .find(|p| p.name() == n)
                .unwrap()
                .recipe
                .clone()
        };
        let mut ctx = RenameContext {
            original_filename: "IMG_0001.CR3".into(),
            sequence_index: 2,
            capture_date: chrono::DateTime::from_timestamp(1_783_000_000, 0),
            ..Default::default()
        };
        ctx.metadata
            .insert(MetadataField::Event, "Cup Final".into());
        let mut date_recipe = by_name("Date + Event + Seq");
        date_recipe.time_zone_identifier = "UTC".into();
        assert_eq!(
            evaluate(&date_recipe, &ctx).proposed_filename.as_deref(),
            Some("20260702_Cup_Final_007.CR3")
        );
        assert_eq!(
            evaluate(&by_name("Stem"), &ctx)
                .proposed_filename
                .as_deref(),
            Some("dsc_0001.cr3")
        );
        let custom = by_name("Custom");
        assert_eq!(
            custom.missing_value_policy,
            MissingValuePolicy::Fallback("Oslo".into())
        );
        assert_eq!(
            evaluate(&custom, &ctx).proposed_filename.as_deref(),
            Some("{agency}_Oslo_at_{time}.CR3")
        );

        // A second run (or a restored legacy file) imports nothing more.
        std::fs::write(&store.legacy_path, legacy.to_string()).unwrap();
        assert_eq!(store.snapshot().unwrap().presets.len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_date_patterns_become_icu() {
        assert_eq!(icu_from_legacy_date("YYYYMMDD"), "yyyyMMdd");
        assert_eq!(
            icu_from_legacy_date("YYYY-MM-DD HH:mm:ss"),
            "yyyy-MM-dd HH:mm:ss"
        );
        assert_eq!(icu_from_legacy_date("DD. MMMM 'YY"), "dd. MMMM ''yy");
        assert_eq!(icu_from_legacy_date("Week W"), "'Week' 'W'");
        assert_eq!(icu_from_legacy_date("YYYYTHH"), "yyyy'T'HH");
    }
}
