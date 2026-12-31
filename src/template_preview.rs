//! Live Metadata Template editor preview (SwiftUI PR #168 `TemplatePreviewEvaluator`).
//!
//! Applies the template being edited to an editable sample photo through the production
//! [`MetadataTemplate::apply_to_with_provenance`] path, so the preview always matches real
//! application semantics: per-field Replace / Keep / Append modes, append-vs-replace list
//! toggles, dependency-ordered resolution (locations, event and job ID before Headline; every
//! other field before Description), conditional prefixes & suffixes, list separators, and
//! `{persons:title*}` titles. Nothing here touches disk or UI state.

use crate::sports_match_variables::SportsMatchVariables;
use crate::teams::TeamCategory;
use crate::metadata::{PhotoMetadata, TechnicalMeta};
use crate::structured_import::canonical_keyword_key;
use crate::templates::{
    FieldApplyMode, MetadataFieldId, MetadataTemplate, VOICE_MEMO_TRANSCRIPT_TOKEN,
    VoiceMemoTranscriptPolicy, unrecognized_variable_tokens,
};
use crate::variable_provenance::{
    MetadataVariableProvenance, VariableAffixRule, VariableListSeparatorSettings,
    VariableProvenanceSpan, VariableSpanResolutionContext, VariableSpanResolver,
};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::PathBuf;

/// Built-in sample photo scenarios for live-previewing a template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TemplatePreviewSamplePreset {
    #[default]
    Typical,
    Sparse,
    Sports,
}

impl TemplatePreviewSamplePreset {
    pub const ALL: [Self; 3] = [Self::Typical, Self::Sparse, Self::Sports];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Typical => tr!("Typical Photo"),
            Self::Sparse => tr!("Minimal / Missing Fields"),
            Self::Sports => tr!("Sports"),
        }
    }

    pub fn short_description(self) -> &'static str {
        match self {
            Self::Typical => tr!("Populated editorial photo with people, location, GPS, and voice memo"),
            Self::Sparse => {
                tr!("Only filename, capture date, and GPS — tests empty variables and conditional affixes")
            }
            Self::Sports => tr!("Match photo with jersey number (9), players, and stadium context"),
        }
    }

    pub fn make_input(self, default_initials: &str) -> TemplatePreviewSampleInput {
        let initials = if default_initials.trim().is_empty() {
            "TA".to_string()
        } else {
            default_initials.trim().to_string()
        };
        let s = |v: &str| v.to_string();
        match self {
            Self::Typical => TemplatePreviewSampleInput {
                filename: s("IMG_4023.ARW"),
                sequence_index: 1,
                initials: initials.clone(),
                headline: s("Press conference at City Hall"),
                description: s("Opening remarks from the podium."),
                person_shown: s("Jonas Gahr Støre, Jørgen Oksvold"),
                keywords: s("politics, press conference, Oslo"),
                city: s("Oslo"),
                sublocation: s("City Hall"),
                state: s("Oslo"),
                country: s("Norway"),
                country_code: s("NOR"),
                event: s("Press Conference"),
                creator: s("Alex Rivera"),
                creator_job_title: s("Staff Photographer"),
                caption_writer: initials,
                credit: s("Photo Agent Press"),
                copyright: s("© 2026 Photo Agent Press"),
                job_id: s("JOB-2026-042"),
                date_created: s("2026-03-15"),
                capture_date: s("2026:03:15 14:30:45"),
                camera: s("Sony ILCE-1"),
                lens: s("FE 24-70mm F2.8 GM II"),
                has_gps: true,
                latitude: 59.9139,
                longitude: 10.7522,
                voice_memo_transcript: s(
                    "The prime minister addresses reporters outside City Hall.",
                ),
                sports_number: s("9"),
                sports_match: SportsMatchVariables::default(),
            },
            Self::Sparse => TemplatePreviewSampleInput {
                filename: s("IMG_4024.ARW"),
                sequence_index: 2,
                initials,
                capture_date: s("2026:03:15 14:35:10"),
                camera: s("Sony ILCE-1"),
                has_gps: true,
                latitude: 59.9139,
                longitude: 10.7522,
                ..TemplatePreviewSampleInput::empty()
            },
            Self::Sports => TemplatePreviewSampleInput {
                filename: s("SPT_0198.ARW"),
                sequence_index: 1,
                initials: initials.clone(),
                person_shown: s("Erling Braut Haaland, Martin Ødegaard"),
                keywords: s("football, match, Norway"),
                city: s("Oslo"),
                sublocation: s("Ullevaal Stadion"),
                state: s("Oslo"),
                country: s("Norway"),
                country_code: s("NOR"),
                event: s("UEFA Nations League"),
                creator: s("Alex Rivera"),
                creator_job_title: s("Sports Photographer"),
                caption_writer: initials,
                credit: s("Photo Agent Sports"),
                copyright: s("© 2026 Photo Agent Sports"),
                job_id: s("SPT-2026-109"),
                date_created: s("2026-09-06"),
                capture_date: s("2026:09:06 20:45:12"),
                camera: s("Sony ILCE-9M3"),
                lens: s("FE 400mm F2.8 GM OSS"),
                has_gps: true,
                latitude: 59.9491,
                longitude: 10.7344,
                voice_memo_transcript: s("Haaland celebrates after scoring in the second half."),
                sports_number: s("9"),
                sports_match: SportsMatchVariables::new("Norway", "Italy", Some(TeamCategory::Men)),
                ..TemplatePreviewSampleInput::empty()
            },
        }
    }
}

/// Editable example photo metadata & context used to preview a template.
#[derive(Debug, Clone, PartialEq)]
pub struct TemplatePreviewSampleInput {
    pub filename: String,
    pub sequence_index: usize,
    pub initials: String,
    /// Pre-existing values (exercise Keep / Append modes).
    pub headline: String,
    pub description: String,
    /// Comma-separated lists.
    pub person_shown: String,
    pub keywords: String,
    pub city: String,
    pub sublocation: String,
    pub state: String,
    pub country: String,
    pub country_code: String,
    pub event: String,
    pub creator: String,
    pub creator_job_title: String,
    pub caption_writer: String,
    pub credit: String,
    pub copyright: String,
    pub job_id: String,
    pub date_created: String,
    pub capture_date: String,
    pub camera: String,
    pub lens: String,
    pub has_gps: bool,
    pub latitude: f64,
    pub longitude: f64,
    pub voice_memo_transcript: String,
    /// Sports jersey number used for `(number)` / `{number}`.
    pub sports_number: String,
    /// Sample match setup for `{team1}`, `{team2}`, `{match}` and `{teamCategory…}` (empty
    /// values resolve the tokens to nothing, as in SwiftUI).
    pub sports_match: SportsMatchVariables,
}

impl TemplatePreviewSampleInput {
    fn empty() -> Self {
        Self {
            filename: String::new(),
            sequence_index: 1,
            initials: String::new(),
            headline: String::new(),
            description: String::new(),
            person_shown: String::new(),
            keywords: String::new(),
            city: String::new(),
            sublocation: String::new(),
            state: String::new(),
            country: String::new(),
            country_code: String::new(),
            event: String::new(),
            creator: String::new(),
            creator_job_title: String::new(),
            caption_writer: String::new(),
            credit: String::new(),
            copyright: String::new(),
            job_id: String::new(),
            date_created: String::new(),
            capture_date: String::new(),
            camera: String::new(),
            lens: String::new(),
            has_gps: false,
            latitude: 0.0,
            longitude: 0.0,
            voice_memo_transcript: String::new(),
            sports_number: String::new(),
            sports_match: SportsMatchVariables::default(),
        }
    }

    /// Fallback titles for `{persons:title*}` when the user's Person Names list doesn't define
    /// titles for the sample names (real titles always win).
    pub fn sample_person_titles() -> HashMap<String, String> {
        [
            ("Jonas Gahr Støre", "statsminister"),
            ("Jørgen Oksvold", "innsatsleder"),
            ("Erling Braut Haaland", "striker"),
            ("Martin Ødegaard", "captain"),
        ]
        .into_iter()
        .map(|(name, title)| (canonical_keyword_key(name), title.to_string()))
        .collect()
    }

    pub fn parsed_person_shown(&self) -> Vec<String> {
        split_comma_list(&self.person_shown)
    }

    pub fn parsed_keywords(&self) -> Vec<String> {
        split_comma_list(&self.keywords)
    }

    /// One-line summary shown while the sample editor is collapsed.
    pub fn compact_summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.filename.trim().is_empty() {
            parts.push(self.filename.trim().to_string());
        }
        let location: Vec<&str> = [self.city.trim(), self.country.trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if !location.is_empty() {
            parts.push(location.join(", "));
        } else if self.has_gps {
            parts.push(format!("GPS {:.4}, {:.4}", self.latitude, self.longitude));
        }
        match self.parsed_person_shown().len() {
            0 => {}
            1 => parts.push(tr!("1 person").to_string()),
            n => parts.push(tr!("%lld people", n as i64)),
        }
        if !self.sports_number.trim().is_empty() {
            parts.push(format!("#{}", self.sports_number.trim()));
        }
        if !self.voice_memo_transcript.trim().is_empty() {
            parts.push(tr!("Voice memo").to_string());
        }
        if parts.is_empty() {
            tr!("Empty sample photo").to_string()
        } else {
            parts.join(" · ")
        }
    }

    pub fn photo_path(&self) -> PathBuf {
        let name = if self.filename.trim().is_empty() {
            "Untitled.jpg"
        } else {
            self.filename.trim()
        };
        PathBuf::from("/Sample Photos").join(name)
    }

    pub fn voice_memo(&self) -> Option<&str> {
        let trimmed = self.voice_memo_transcript.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    pub fn to_photo_metadata(&self) -> PhotoMetadata {
        let mut meta = PhotoMetadata {
            headline: self.headline.clone(),
            description: self.description.clone(),
            keywords: self.parsed_keywords(),
            person_shown: self.parsed_person_shown(),
            creators: split_comma_list(&self.creator),
            copyright: self.copyright.clone(),
            credit: self.credit.clone(),
            event: self.event.clone(),
            job_id: self.job_id.clone(),
            caption_writer: self.caption_writer.clone(),
            creator_job_title: self.creator_job_title.clone(),
            date_created: (!self.date_created.trim().is_empty())
                .then(|| self.date_created.trim().to_string()),
            ..Default::default()
        };
        meta.location_created.city = self.city.clone();
        meta.location_created.sublocation = self.sublocation.clone();
        meta.location_created.state = self.state.clone();
        meta.location_created.country = self.country.clone();
        meta.location_created.country_code = self.country_code.clone();
        if self.has_gps {
            meta.gps_latitude = Some(self.latitude);
            meta.gps_longitude = Some(self.longitude);
        }
        meta.has_saved_metadata = meta.has_descriptive_content();
        meta
    }

    pub fn to_technical(&self) -> TechnicalMeta {
        let non_empty = |v: &str| (!v.trim().is_empty()).then(|| v.trim().to_string());
        TechnicalMeta {
            camera: non_empty(&self.camera),
            model: non_empty(&self.camera),
            lens: non_empty(&self.lens),
            captured: non_empty(&self.capture_date),
            focal_length: Some("35 mm".to_string()),
            aperture: Some("f/2.8".to_string()),
            shutter: Some("1/500 s".to_string()),
            iso: Some(800),
            width: 8640,
            height: 5760,
            ..Default::default()
        }
    }
}

/// Text fields of [`TemplatePreviewSampleInput`] editable from the preview column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TemplatePreviewSampleField {
    Filename,
    Initials,
    Sequence,
    PersonShown,
    Keywords,
    City,
    Country,
    Sublocation,
    Event,
    DateCreated,
    CaptureDate,
    Headline,
    Description,
    VoiceMemo,
    Number,
}

impl TemplatePreviewSampleField {
    pub const ALL: [Self; 15] = [
        Self::Filename,
        Self::Initials,
        Self::Sequence,
        Self::PersonShown,
        Self::Keywords,
        Self::City,
        Self::Country,
        Self::Sublocation,
        Self::Event,
        Self::DateCreated,
        Self::CaptureDate,
        Self::Headline,
        Self::Description,
        Self::VoiceMemo,
        Self::Number,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Filename => tr!("Filename"),
            Self::Initials => tr!("Initials"),
            Self::Sequence => tr!("Seq #"),
            Self::PersonShown => tr!("Person Shown"),
            Self::Keywords => tr!("Keywords"),
            Self::City => tr!("City"),
            Self::Country => tr!("Country"),
            Self::Sublocation => tr!("Sublocation"),
            Self::Event => tr!("Event"),
            Self::DateCreated => tr!("Date Created"),
            Self::CaptureDate => tr!("Capture Date"),
            Self::Headline => tr!("Existing Headline"),
            Self::Description => tr!("Existing Description"),
            Self::VoiceMemo => tr!("Voice Memo"),
            Self::Number => tr!("Number"),
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Self::Filename => "IMG_4023.ARW",
            Self::Initials => "TA",
            Self::Sequence => "1",
            Self::PersonShown => tr!("Comma-separated names"),
            Self::Keywords => tr!("Comma-separated keywords"),
            Self::City => tr!("Oslo"),
            Self::Country => tr!("Norway"),
            Self::Sublocation => tr!("City Hall"),
            Self::Event => tr!("Press Conference"),
            Self::DateCreated => "2026-03-15",
            Self::CaptureDate => "2026:03:15 14:30:45",
            Self::Headline => tr!("Optional pre-existing headline"),
            Self::Description => tr!("Optional pre-existing description"),
            Self::VoiceMemo => tr!("Sample transcript"),
            Self::Number => "9",
        }
    }

    pub fn value(self, input: &TemplatePreviewSampleInput) -> String {
        match self {
            Self::Filename => input.filename.clone(),
            Self::Initials => input.initials.clone(),
            Self::Sequence => input.sequence_index.to_string(),
            Self::PersonShown => input.person_shown.clone(),
            Self::Keywords => input.keywords.clone(),
            Self::City => input.city.clone(),
            Self::Country => input.country.clone(),
            Self::Sublocation => input.sublocation.clone(),
            Self::Event => input.event.clone(),
            Self::DateCreated => input.date_created.clone(),
            Self::CaptureDate => input.capture_date.clone(),
            Self::Headline => input.headline.clone(),
            Self::Description => input.description.clone(),
            Self::VoiceMemo => input.voice_memo_transcript.clone(),
            Self::Number => input.sports_number.clone(),
        }
    }

    pub fn set_value(self, input: &mut TemplatePreviewSampleInput, value: &str) {
        let v = value.to_string();
        match self {
            Self::Filename => input.filename = v,
            Self::Initials => input.initials = v,
            Self::Sequence => {
                input.sequence_index = value.trim().parse::<usize>().unwrap_or(1).max(1);
            }
            Self::PersonShown => input.person_shown = v,
            Self::Keywords => input.keywords = v,
            Self::City => input.city = v,
            Self::Country => input.country = v,
            Self::Sublocation => input.sublocation = v,
            Self::Event => input.event = v,
            Self::DateCreated => input.date_created = v,
            Self::CaptureDate => input.capture_date = v,
            Self::Headline => input.headline = v,
            Self::Description => input.description = v,
            Self::VoiceMemo => input.voice_memo_transcript = v,
            Self::Number => input.sports_number = v,
        }
    }
}

/// Real Variable Settings used by the preview (the same values production application uses).
pub struct TemplatePreviewOptions<'a> {
    /// Resolve `{variables}` even when the template defers them to Process Variables.
    pub resolve_variables: bool,
    pub global_affixes: &'a [VariableAffixRule],
    pub person_titles: &'a HashMap<String, String>,
    pub list_separators: &'a VariableListSeparatorSettings,
    pub custom_vars: &'a BTreeMap<String, String>,
}

/// Preview of one template field applied to the sample.
#[derive(Debug, Clone, PartialEq)]
pub struct TemplatePreviewFieldResult {
    pub field_key: &'static str,
    pub label: &'static str,
    pub template_text: String,
    pub before_text: String,
    pub resolved_text: String,
    /// Resolved variable spans (UTF-8 byte offsets into `resolved_text`, prefixes/suffixes included).
    pub spans: Vec<VariableProvenanceSpan>,
    pub unrecognized_tokens: Vec<String>,
    pub has_incompatible_voice_memo_token: bool,
    /// Keep mode left a non-empty existing value untouched.
    pub kept_existing: bool,
    /// Append mode added to a non-empty existing value.
    pub appended: bool,
    pub uses_custom_affixes: bool,
}

impl TemplatePreviewFieldResult {
    pub fn is_unchanged(&self) -> bool {
        self.before_text == self.resolved_text
    }

    pub fn was_cleared(&self) -> bool {
        !self.before_text.trim().is_empty()
            && self.resolved_text.trim().is_empty()
            && !self.kept_existing
    }

    pub fn is_affix_field(&self) -> bool {
        MetadataVariableProvenance::is_affix_field(self.field_key)
    }

    /// Variables that resolved to nothing for this sample (unique, first-appearance order).
    pub fn empty_variable_tokens(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for span in self.spans.iter().filter(|s| s.is_empty_anchor()) {
            if !out.contains(&span.variable_token) {
                out.push(span.variable_token.clone());
            }
        }
        out
    }

    /// Byte ranges of non-empty variable spans that slice cleanly into `resolved_text`, sorted
    /// and non-overlapping (as required by text highlight runs).
    pub fn highlight_ranges(&self) -> Vec<Range<usize>> {
        let text = &self.resolved_text;
        let mut ranges: Vec<Range<usize>> = self
            .spans
            .iter()
            .filter(|s| !s.is_empty_anchor())
            .map(|s| s.location..s.end_location())
            .filter(|r| {
                r.start < r.end
                    && r.end <= text.len()
                    && text.is_char_boundary(r.start)
                    && text.is_char_boundary(r.end)
            })
            .collect();
        ranges.sort_by_key(|r| (r.start, r.end));
        let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
        for r in ranges {
            if out.last().is_none_or(|last| r.start >= last.end) {
                out.push(r);
            }
        }
        out
    }
}

/// `true` when `{voiceMemoTranscript}` may be used in this template field (editorial prose
/// fields only, matching `VoiceMemoTranscriptPolicy`).
pub fn template_field_supports_voice_memo(field_key: &str) -> bool {
    let id = match field_key {
        "headline" => MetadataFieldId::Headline,
        "description" => MetadataFieldId::Description,
        "instructions" => MetadataFieldId::Instructions,
        "keywords" => MetadataFieldId::Keywords,
        "person_shown" => MetadataFieldId::PersonShown,
        "creators" | "caption_writer" | "creator_job_title" => MetadataFieldId::Creator,
        "copyright" | "rights_usage_terms" => MetadataFieldId::Copyright,
        "credit" => MetadataFieldId::Credit,
        "source" => MetadataFieldId::Source,
        "event" => MetadataFieldId::Event,
        "job_id" => MetadataFieldId::JobId,
        k if k.ends_with("city") => MetadataFieldId::City,
        k if k.ends_with("country") || k.ends_with("country_code") => MetadataFieldId::Country,
        k if k.ends_with("sublocation") || k.ends_with("state") => MetadataFieldId::Sublocation,
        _ => return false,
    };
    VoiceMemoTranscriptPolicy::is_compatible_field(id)
}

struct PreviewFieldSpec {
    key: &'static str,
    label: &'static str,
    /// `None` when the template leaves this field untouched.
    template_text: fn(&MetadataTemplate) -> Option<String>,
    metadata_text: fn(&PhotoMetadata) -> String,
    mode: fn(&MetadataTemplate) -> FieldApplyMode,
    /// Key in `MetadataVariableProvenance` when production tracks spans for this field.
    provenance_key: Option<&'static str>,
    /// Comma-delimited list fields always resolve with default list separators (PR #164).
    comma_list: bool,
}

fn text(v: &str) -> Option<String> {
    (!v.trim().is_empty()).then(|| v.to_string())
}

fn list(v: &[String]) -> Option<String> {
    (!v.is_empty()).then(|| v.join(", "))
}

fn replace_mode(_: &MetadataTemplate) -> FieldApplyMode {
    FieldApplyMode::Replace
}

fn gps_text(lat: Option<f64>, lon: Option<f64>) -> String {
    match (lat, lon) {
        (Some(lat), Some(lon)) => format!("{lat:.6}, {lon:.6}"),
        _ => String::new(),
    }
}

fn rating_text(rating: u8) -> String {
    if rating == 0 {
        tr!("No rating (0)").to_string()
    } else {
        format!("{} ({rating})", "★".repeat(rating.min(5) as usize))
    }
}

/// Template fields in Template Editor order.
fn preview_fields() -> Vec<PreviewFieldSpec> {
    fn tracked(
        key: &'static str,
        label: &'static str,
        template_text: fn(&MetadataTemplate) -> Option<String>,
        metadata_text: fn(&PhotoMetadata) -> String,
    ) -> PreviewFieldSpec {
        PreviewFieldSpec {
            key,
            label,
            template_text,
            metadata_text,
            mode: replace_mode,
            provenance_key: Some(key),
            comma_list: false,
        }
    }
    fn untracked(
        key: &'static str,
        label: &'static str,
        template_text: fn(&MetadataTemplate) -> Option<String>,
        metadata_text: fn(&PhotoMetadata) -> String,
    ) -> PreviewFieldSpec {
        PreviewFieldSpec {
            key,
            label,
            template_text,
            metadata_text,
            mode: replace_mode,
            provenance_key: None,
            comma_list: false,
        }
    }

    vec![
        PreviewFieldSpec {
            mode: |t| t.headline_mode,
            ..tracked(
                "headline",
                tr!("Headline"),
                |t| text(&t.headline),
                |m| m.headline.clone(),
            )
        },
        PreviewFieldSpec {
            mode: |t| t.description_mode,
            ..tracked(
                "description",
                tr!("Description"),
                |t| text(&t.description),
                |m| m.description.clone(),
            )
        },
        tracked("event", tr!("Event"), |t| text(&t.event), |m| m.event.clone()),
        tracked(
            "job_id",
            tr!("Job ID"),
            |t| text(&t.job_id),
            |m| m.job_id.clone(),
        ),
        tracked(
            "instructions",
            tr!("Special Instructions"),
            |t| text(&t.instructions),
            |m| m.instructions.clone(),
        ),
        PreviewFieldSpec {
            mode: |t| {
                if t.append_keywords {
                    FieldApplyMode::Append
                } else {
                    FieldApplyMode::Replace
                }
            },
            comma_list: true,
            ..untracked(
                "keywords",
                tr!("Keywords"),
                |t| list(&t.keywords),
                |m| m.keywords.join(", "),
            )
        },
        PreviewFieldSpec {
            mode: |t| {
                if t.append_persons {
                    FieldApplyMode::Append
                } else {
                    FieldApplyMode::Replace
                }
            },
            comma_list: true,
            ..untracked(
                "person_shown",
                tr!("Person Shown"),
                |t| list(&t.person_shown),
                |m| m.person_shown.join(", "),
            )
        },
        PreviewFieldSpec {
            comma_list: true,
            ..untracked(
                "creators",
                tr!("Creators"),
                |t| list(&t.creators),
                |m| m.creators.join(", "),
            )
        },
        tracked(
            "copyright",
            tr!("Copyright"),
            |t| text(&t.copyright),
            |m| m.copyright.clone(),
        ),
        tracked(
            "credit",
            tr!("Credit"),
            |t| text(&t.credit),
            |m| m.credit.clone(),
        ),
        tracked(
            "source",
            tr!("Source"),
            |t| text(&t.source),
            |m| m.source.clone(),
        ),
        tracked(
            "rights_usage_terms",
            tr!("Rights Usage Terms"),
            |t| text(&t.rights_usage_terms),
            |m| m.rights_usage_terms.clone(),
        ),
        tracked(
            "caption_writer",
            tr!("Caption Writer"),
            |t| text(&t.caption_writer),
            |m| m.caption_writer.clone(),
        ),
        tracked(
            "creator_job_title",
            tr!("Creator Job Title"),
            |t| text(&t.creator_job_title),
            |m| m.creator_job_title.clone(),
        ),
        tracked(
            "sublocation",
            tr!("Sublocation"),
            |t| text(&t.location_created.sublocation),
            |m| m.location_created.sublocation.clone(),
        ),
        tracked(
            "city",
            tr!("City"),
            |t| text(&t.location_created.city),
            |m| m.location_created.city.clone(),
        ),
        tracked(
            "state",
            tr!("State / Province"),
            |t| text(&t.location_created.state),
            |m| m.location_created.state.clone(),
        ),
        tracked(
            "country",
            tr!("Country"),
            |t| text(&t.location_created.country),
            |m| m.location_created.country.clone(),
        ),
        untracked(
            "country_code",
            tr!("Country Code"),
            |t| text(&t.location_created.country_code),
            |m| m.location_created.country_code.clone(),
        ),
        untracked(
            "shown_sublocation",
            tr!("Shown: Sublocation"),
            |t| text(&t.location_shown.sublocation),
            |m| m.location_shown.sublocation.clone(),
        ),
        untracked(
            "shown_city",
            tr!("Shown: City"),
            |t| text(&t.location_shown.city),
            |m| m.location_shown.city.clone(),
        ),
        untracked(
            "shown_state",
            tr!("Shown: State"),
            |t| text(&t.location_shown.state),
            |m| m.location_shown.state.clone(),
        ),
        untracked(
            "shown_country",
            tr!("Shown: Country"),
            |t| text(&t.location_shown.country),
            |m| m.location_shown.country.clone(),
        ),
        untracked(
            "shown_country_code",
            tr!("Shown: Country Code"),
            |t| text(&t.location_shown.country_code),
            |m| m.location_shown.country_code.clone(),
        ),
        untracked(
            "gps",
            tr!("GPS"),
            |t| {
                (t.gps_latitude.is_some() && t.gps_longitude.is_some())
                    .then(|| gps_text(t.gps_latitude, t.gps_longitude))
            },
            |m| gps_text(m.gps_latitude, m.gps_longitude),
        ),
        untracked(
            "digital_source_type",
            tr!("Digital Source Type"),
            |t| {
                (t.digital_source_type != crate::metadata::DigitalSourceType::None)
                    .then(|| t.digital_source_type.localized_label().to_string())
            },
            |m| {
                if m.digital_source_type == crate::metadata::DigitalSourceType::None {
                    String::new()
                } else {
                    m.digital_source_type.localized_label().to_string()
                }
            },
        ),
        untracked(
            "rating",
            tr!("Rating"),
            |t| t.rating.map(rating_text),
            |m| rating_text(m.rating),
        ),
        untracked(
            "color_label",
            tr!("Color Label"),
            |t| t.color_label.map(|c| c.display_name().to_string()),
            |m| m.color_label.display_name().to_string(),
        ),
    ]
}

/// Evaluates `template` against `sample` with production semantics and returns one result per
/// field the template sets, in Template Editor order.
pub fn evaluate_template_preview(
    template: &MetadataTemplate,
    sample: &TemplatePreviewSampleInput,
    opts: &TemplatePreviewOptions<'_>,
) -> Vec<TemplatePreviewFieldResult> {
    let specs: Vec<(PreviewFieldSpec, String)> = preview_fields()
        .into_iter()
        .filter_map(|spec| (spec.template_text)(template).map(|t| (spec, t)))
        .collect();
    if specs.is_empty() {
        return Vec::new();
    }

    let mut effective = template.clone();
    if opts.resolve_variables {
        effective.process_instantly = true;
    }
    let resolving = effective.process_instantly || !effective.has_unresolved_variables();

    let photo_path = sample.photo_path();
    let technical = sample.to_technical();
    let before = sample.to_photo_metadata();
    let mut custom_vars = opts.custom_vars.clone();
    custom_vars.insert(
        "number".to_string(),
        sample.sports_number.trim().to_string(),
    );
    sample.sports_match.insert_into(&mut custom_vars);
    let mut person_titles = TemplatePreviewSampleInput::sample_person_titles();
    person_titles.extend(
        opts.person_titles
            .iter()
            .map(|(k, v)| (k.clone(), v.clone())),
    );
    let sequence_index = sample.sequence_index.max(1);

    let mut after = before.clone();
    let provenance = effective.apply_to_with_provenance(
        &mut after,
        &photo_path,
        &technical,
        &custom_vars,
        sequence_index,
        &sample.initials,
        sample.voice_memo(),
        &person_titles,
        opts.list_separators,
        opts.global_affixes,
        None,
    );

    let default_separators = VariableListSeparatorSettings::default();
    let template_name = (!template.name.trim().is_empty()).then_some(template.name.as_str());

    specs
        .into_iter()
        .map(|(spec, template_text)| {
            let before_text = (spec.metadata_text)(&before);
            let resolved_text = (spec.metadata_text)(&after);
            let mode = (spec.mode)(template);
            let has_existing = !before_text.trim().is_empty();
            let kept_existing = mode == FieldApplyMode::SkipIfEmpty && has_existing;
            let appended = mode == FieldApplyMode::Append && has_existing;

            let spans = if !resolving || kept_existing {
                Vec::new()
            } else if let Some(key) = spec.provenance_key {
                provenance
                    .field_provenance(key)
                    .filter(|fp| fp.is_valid(&resolved_text))
                    .map(|fp| fp.spans.clone())
                    .unwrap_or_default()
            } else if template_text.contains('{') || template_text.contains("(number)") {
                // Untracked fields: re-resolve the template text for display highlighting and keep
                // the spans only when they reproduce exactly what production wrote.
                let ctx = VariableSpanResolutionContext {
                    photo_path: &photo_path,
                    metadata: &after,
                    technical: &technical,
                    custom_vars: &custom_vars,
                    sequence_index,
                    initials: &sample.initials,
                    voice_memo_transcript: sample.voice_memo(),
                    person_titles: &person_titles,
                    list_separators: if spec.comma_list {
                        &default_separators
                    } else {
                        opts.list_separators
                    },
                    global_affixes: &[],
                    field_affix_overrides: None,
                    apply_affixes: false,
                    template_name,
                    recompute_point_in_time_tokens: true,
                };
                let (display, fp) = VariableSpanResolver::resolve_template(&template_text, &ctx);
                if display == resolved_text {
                    fp.spans
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

            let unrecognized_tokens =
                unrecognized_tokens_for(spec.key, template, &template_text, opts);
            let has_incompatible_voice_memo_token = template_text
                .contains(VOICE_MEMO_TRANSCRIPT_TOKEN)
                && !template_field_supports_voice_memo(spec.key);
            let uses_custom_affixes = MetadataVariableProvenance::is_affix_field(spec.key)
                && template
                    .field_affix_overrides
                    .get(spec.key)
                    .is_some_and(|rules| !rules.is_empty());

            TemplatePreviewFieldResult {
                field_key: spec.key,
                label: spec.label,
                template_text,
                before_text,
                resolved_text,
                spans,
                unrecognized_tokens,
                has_incompatible_voice_memo_token,
                kept_existing,
                appended,
                uses_custom_affixes,
            }
        })
        .collect()
}

fn unrecognized_tokens_for(
    key: &str,
    template: &MetadataTemplate,
    template_text: &str,
    opts: &TemplatePreviewOptions<'_>,
) -> Vec<String> {
    // List items are resolved one by one, so check each item on its own.
    let items: Vec<&str> = match key {
        "keywords" => template.keywords.iter().map(String::as_str).collect(),
        "person_shown" => template.person_shown.iter().map(String::as_str).collect(),
        "creators" => template.creators.iter().map(String::as_str).collect(),
        _ => vec![template_text],
    };
    let mut out: Vec<String> = Vec::new();
    for item in items {
        for token in unrecognized_variable_tokens(item, opts.custom_vars) {
            if !out.contains(&token) {
                out.push(token);
            }
        }
    }
    out
}

fn split_comma_list(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !out.iter().any(|v| v.eq_ignore_ascii_case(part)) {
            out.push(part.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::DigitalSourceType;
    use crate::templates::is_recognized_variable_token;

    struct Settings {
        affixes: Vec<VariableAffixRule>,
        titles: HashMap<String, String>,
        seps: VariableListSeparatorSettings,
        custom: BTreeMap<String, String>,
    }

    impl Settings {
        fn new() -> Self {
            Self {
                affixes: Vec::new(),
                titles: HashMap::new(),
                seps: VariableListSeparatorSettings::default(),
                custom: BTreeMap::new(),
            }
        }

        fn eval(
            &self,
            template: &MetadataTemplate,
            sample: &TemplatePreviewSampleInput,
            resolve_variables: bool,
        ) -> Vec<TemplatePreviewFieldResult> {
            evaluate_template_preview(
                template,
                sample,
                &TemplatePreviewOptions {
                    resolve_variables,
                    global_affixes: &self.affixes,
                    person_titles: &self.titles,
                    list_separators: &self.seps,
                    custom_vars: &self.custom,
                },
            )
        }
    }

    fn field<'a>(
        results: &'a [TemplatePreviewFieldResult],
        key: &str,
    ) -> &'a TemplatePreviewFieldResult {
        results
            .iter()
            .find(|r| r.field_key == key)
            .unwrap_or_else(|| panic!("missing preview field {key}"))
    }

    fn named(name: &str) -> MetadataTemplate {
        MetadataTemplate {
            name: name.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn typical_preset_resolves_variables_person_titles_separators_and_spans() {
        let sample = TemplatePreviewSamplePreset::Typical.make_input("TR");
        let mut tpl = named("Editorial");
        tpl.headline = "{event} ({seq:3})".to_string();
        tpl.description =
            "{city}: {persons:titleFirst}. {voiceMemoTranscript} ({filename}/{initials})"
                .to_string();
        tpl.keywords = vec![
            "editorial".to_string(),
            "{initials}{dateCreated:YYYYMMDD}".to_string(),
        ];

        let mut settings = Settings::new();
        settings.seps.person_final_separator = " og ".to_string();
        let results = settings.eval(&tpl, &sample, true);

        // Only fields the template sets, in editor order.
        let keys: Vec<&str> = results.iter().map(|r| r.field_key).collect();
        assert_eq!(keys, vec!["headline", "description", "keywords"]);

        let headline = field(&results, "headline");
        assert_eq!(headline.resolved_text, "Press Conference (001)");
        let tokens: Vec<&str> = headline
            .spans
            .iter()
            .map(|s| s.variable_token.as_str())
            .collect();
        assert_eq!(tokens, vec!["{event}", "{seq:3}"]);

        let desc = field(&results, "description");
        assert_eq!(
            desc.resolved_text,
            "Oslo: statsminister Jonas Gahr Støre og innsatsleder Jørgen Oksvold. \
             The prime minister addresses reporters outside City Hall. (IMG_4023.ARW/TR)"
        );
        assert_eq!(desc.spans.len(), 5);
        assert!(desc.unrecognized_tokens.is_empty());
        assert_eq!(desc.highlight_ranges().len(), 5);
        for r in desc.highlight_ranges() {
            assert!(!desc.resolved_text[r].is_empty());
        }

        // Comma-delimited list fields keep default separators and get display spans.
        let kw = field(&results, "keywords");
        assert_eq!(kw.resolved_text, "editorial, TR20260315");
        assert_eq!(kw.spans.len(), 2);

        for token in [
            "{persons:title}",
            "{persons:titleFirst}",
            "{persons:titleAfter}",
        ] {
            assert!(
                is_recognized_variable_token(token, &settings.custom),
                "{token}"
            );
        }
        assert!(
            unrecognized_variable_tokens(
                "{persons:title} {persons:titleFirst} {persons:titleAfter}",
                &settings.custom
            )
            .is_empty()
        );
    }

    #[test]
    fn every_catalog_variable_is_recognized_and_typos_are_flagged() {
        let custom = BTreeMap::new();
        for doc in crate::templates::VARIABLE_CATALOG {
            assert!(
                is_recognized_variable_token(doc.token, &custom),
                "{}",
                doc.token
            );
        }
        assert_eq!(
            unrecognized_variable_tokens("{flename} {city} {flename} (number)", &custom),
            vec!["{flename}".to_string()]
        );
        assert!(unrecognized_variable_tokens(r#"[{"name":"Agency"}]"#, &custom).is_empty());
    }

    #[test]
    fn conditional_affixes_apply_with_overrides_and_are_omitted_when_empty() {
        let typical = TemplatePreviewSamplePreset::Typical.make_input("");
        let sparse = TemplatePreviewSamplePreset::Sparse.make_input("");
        let mut settings = Settings::new();
        settings.affixes = vec![
            VariableAffixRule::new("{city}", "", ": "),
            VariableAffixRule::new("{persons}", "Pictured: ", "."),
        ];

        let mut custom = named("Custom Affixes");
        custom.description = "{city}{persons}".to_string();
        custom.field_affix_overrides.insert(
            "description".to_string(),
            vec![VariableAffixRule::new("{city}", "[", "] ")],
        );
        let r = settings.eval(&custom, &typical, true);
        let desc = field(&r, "description");
        assert_eq!(
            desc.resolved_text,
            "[Oslo] Pictured: Jonas Gahr Støre, Jørgen Oksvold."
        );
        assert!(desc.uses_custom_affixes);
        assert!(desc.is_affix_field());

        let mut disabled = named("Disabled Override");
        disabled.description = "{city}{persons}".to_string();
        let mut off = VariableAffixRule::new("{city}", "", "");
        off.is_enabled = false;
        disabled
            .field_affix_overrides
            .insert("description".to_string(), vec![off]);
        let r = settings.eval(&disabled, &typical, true);
        assert_eq!(
            field(&r, "description").resolved_text,
            "OsloPictured: Jonas Gahr Støre, Jørgen Oksvold."
        );

        let r = settings.eval(&custom, &sparse, true);
        let desc = field(&r, "description");
        assert_eq!(desc.resolved_text, "");
        assert_eq!(desc.empty_variable_tokens(), vec!["{city}", "{persons}"]);
        assert!(desc.highlight_ranges().is_empty());
    }

    #[test]
    fn dependency_order_lets_headline_see_template_locations() {
        let sparse = TemplatePreviewSamplePreset::Sparse.make_input("");
        let mut tpl = named("Location Cascade");
        tpl.headline = "Shot in {field:city}, {field:country}.".to_string();
        tpl.location_created.city = "Bergen".to_string();
        tpl.location_created.country = "Norway".to_string();

        let r = Settings::new().eval(&tpl, &sparse, true);
        let keys: Vec<&str> = r.iter().map(|x| x.field_key).collect();
        assert_eq!(keys, vec!["headline", "city", "country"]);
        assert_eq!(field(&r, "city").resolved_text, "Bergen");
        assert_eq!(
            field(&r, "headline").resolved_text,
            "Shot in Bergen, Norway."
        );
    }

    #[test]
    fn honors_replace_keep_and_append_modes() {
        let typical = TemplatePreviewSamplePreset::Typical.make_input("");
        let mut tpl = named("Modes");
        tpl.headline = "New Headline".to_string();
        tpl.headline_mode = FieldApplyMode::SkipIfEmpty;
        tpl.description = "Alt text for {city}".to_string();
        tpl.description_mode = FieldApplyMode::Append;
        tpl.keywords = vec!["Oslo".to_string(), "breaking".to_string()];
        tpl.append_keywords = true;

        let r = Settings::new().eval(&tpl, &typical, true);
        let headline = field(&r, "headline");
        assert!(headline.kept_existing);
        assert!(headline.is_unchanged());
        assert_eq!(headline.resolved_text, "Press conference at City Hall");
        assert!(headline.spans.is_empty());

        let desc = field(&r, "description");
        assert!(desc.appended);
        assert_eq!(
            desc.resolved_text,
            "Opening remarks from the podium. Alt text for Oslo"
        );
        // Appended spans are shifted past the existing text and still highlight "Oslo".
        let ranges = desc.highlight_ranges();
        assert_eq!(ranges.len(), 1);
        assert_eq!(&desc.resolved_text[ranges[0].clone()], "Oslo");

        let kw = field(&r, "keywords");
        assert!(kw.appended);
        assert_eq!(
            kw.resolved_text,
            "politics, press conference, Oslo, breaking"
        );

        // Keep applies when the existing value is empty.
        let sparse = TemplatePreviewSamplePreset::Sparse.make_input("");
        let r = Settings::new().eval(&tpl, &sparse, true);
        let headline = field(&r, "headline");
        assert!(!headline.kept_existing);
        assert_eq!(headline.resolved_text, "New Headline");

        // Replace with a variable that resolves to nothing clears the existing value.
        let mut clearing = named("Clear");
        clearing.headline = "{field:extendeddescription}".to_string();
        let r = Settings::new().eval(&clearing, &typical, true);
        let headline = field(&r, "headline");
        assert!(headline.was_cleared());
        assert_eq!(
            headline.empty_variable_tokens(),
            vec!["{field:extendeddescription}"]
        );
    }

    #[test]
    fn raw_mode_sports_number_enum_fields_and_diagnostics() {
        let sports = TemplatePreviewSamplePreset::Sports.make_input("");
        let mut tpl = named("Sports");
        tpl.process_instantly = false;
        tpl.description = "#{number} / (number) — {initals}".to_string();
        tpl.location_created.city = "{voiceMemoTranscript}".to_string();
        tpl.digital_source_type = DigitalSourceType::DigitalCapture;
        tpl.rating = Some(4);

        let settings = Settings::new();
        let resolved = settings.eval(&tpl, &sports, true);
        let desc = field(&resolved, "description");
        assert_eq!(desc.resolved_text, "#9 / 9 — {initals}");
        assert_eq!(desc.unrecognized_tokens, vec!["{initals}"]);
        assert_eq!(desc.spans.len(), 2);
        let city = field(&resolved, "city");
        assert!(city.has_incompatible_voice_memo_token);
        assert!(!field(&resolved, "description").has_incompatible_voice_memo_token);
        assert_eq!(
            field(&resolved, "digital_source_type").resolved_text,
            "Digital Capture"
        );
        assert_eq!(field(&resolved, "rating").resolved_text, "★★★★ (4)");

        // Deferred to Process Variables: production writes tokens verbatim.
        let raw = settings.eval(&tpl, &sports, false);
        let desc = field(&raw, "description");
        assert_eq!(desc.resolved_text, "#{number} / (number) — {initals}");
        assert!(desc.spans.is_empty());
        assert_eq!(desc.unrecognized_tokens, vec!["{initals}"]);
    }

    #[test]
    fn real_person_titles_override_sample_titles_and_empty_template_has_no_rows() {
        let sample = TemplatePreviewSamplePreset::Typical.make_input("");
        let mut settings = Settings::new();
        settings
            .titles
            .insert(canonical_keyword_key("Jonas Gahr Støre"), "PM".to_string());
        let mut tpl = named("Titles");
        tpl.description = "{persons:title}".to_string();
        let r = settings.eval(&tpl, &sample, true);
        assert_eq!(field(&r, "description").resolved_text, "PM, innsatsleder");

        assert!(settings.eval(&named("Empty"), &sample, true).is_empty());
    }

    #[test]
    fn sample_fields_round_trip_and_presets_report_modification() {
        let preset = TemplatePreviewSamplePreset::Typical;
        let mut sample = preset.make_input("TR");
        assert_eq!(sample, preset.make_input("TR"));
        for f in TemplatePreviewSampleField::ALL {
            let v = f.value(&sample);
            f.set_value(&mut sample, &v);
        }
        assert_eq!(sample, preset.make_input("TR"));

        TemplatePreviewSampleField::Sequence.set_value(&mut sample, "abc");
        assert_eq!(sample.sequence_index, 1);
        TemplatePreviewSampleField::City.set_value(&mut sample, "Bergen");
        assert_ne!(sample, preset.make_input("TR"));
        assert!(sample.compact_summary().contains("Bergen, Norway"));
        assert_eq!(
            TemplatePreviewSamplePreset::Sparse
                .make_input("")
                .compact_summary(),
            "IMG_4024.ARW · GPS 59.9139, 10.7522"
        );
    }
}
