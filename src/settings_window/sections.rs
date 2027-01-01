//! Settings panes, their sidebar groups and Settings search (SwiftUI `SettingsView.SettingsSection`
//! and `sidebarGroups` @ 8fce56c6).
//!
//! SwiftUI has five groups and 24 sections. Rust shows them in the same order with the same
//! titles (Updates drives this app's appcast check, `crate::updater`), and adds two panes of its own: Import & Backup
//! (Lightroom, CSV/TSV/JSON, PM codes, backups) under Library & Metadata, and Keyboard Shortcuts
//! under Application, which points at the Keyboard Shortcuts window (SwiftUI's editor is only a
//! window) so a search for "shortcut" still lands somewhere.
//!
//! Search follows SwiftUI: every whitespace-separated token must appear (ignoring case and
//! diacritics) in the section's title or built-in search terms; a row shows up to two matching
//! terms as hints; the detail keeps the chosen section while it matches, else shows the first
//! matching section, else "No Results". Search only covers built-in labels, never library
//! contents or saved credentials.

use super::{KeywordsSettingsSubtab, MetadataSettingsSubtab};
use crate::l10n::tr;
use crate::ui::icons;

/// A Settings pane. The name stays `SettingsTab` for the callers that open Settings at a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    // General
    General,
    RawDecoding,
    Transcription,
    DescriptionAssistant,
    DescriptionModels,
    Develop,
    // Library & Metadata
    Metadata,
    Keywords,
    StructuredPersonShown,
    QuickLists,
    Templates,
    Watermarks,
    /// Rust only: Lightroom catalogs, CSV/TSV/JSON metadata, PM code replacements and backups.
    StructuredImport,
    // People and Groups
    FaceRecognition,
    KnownPeople,
    Teams,
    // Export & Publishing
    Locations,
    Format,
    Ftp,
    WebDownloads,
    Signing,
    // Application
    Sync,
    /// Automatic update checks and Check Now (`crate::updater`).
    Updates,
    Automation,
    /// Rust only: points at the Keyboard Shortcuts window.
    Shortcuts,
    Licenses,
}

/// The sidebar: SwiftUI's `sidebarGroups`, in order. Group titles are catalog keys (show them
/// through `tr`). New panes (for example a deadline profile
/// editor) go into the group they belong to here, and into `SettingsTab::ALL`.
pub const SETTINGS_GROUPS: [(&str, &[SettingsTab]); 5] = {
    use SettingsTab::*;
    [
        (
            "General",
            &[General, RawDecoding, Transcription, DescriptionAssistant, DescriptionModels, Develop],
        ),
        (
            "Library & Metadata",
            &[Metadata, Keywords, StructuredPersonShown, QuickLists, Templates, Watermarks, StructuredImport],
        ),
        ("People and Groups", &[FaceRecognition, KnownPeople, Teams]),
        ("Export & Publishing", &[Locations, Format, Ftp, WebDownloads, Signing]),
        ("Application", &[Sync, Updates, Automation, Shortcuts, Licenses]),
    ]
};

impl SettingsTab {
    /// SwiftUI's `SettingsSection.allCases` order, which search uses to pick the first match.
    pub const ALL: [Self; 26] = [
        Self::General,
        Self::RawDecoding,
        Self::Transcription,
        Self::DescriptionAssistant,
        Self::DescriptionModels,
        Self::Develop,
        Self::Metadata,
        Self::Keywords,
        Self::StructuredPersonShown,
        Self::QuickLists,
        Self::FaceRecognition,
        Self::KnownPeople,
        Self::Teams,
        Self::Locations,
        Self::Format,
        Self::Templates,
        Self::Watermarks,
        Self::StructuredImport,
        Self::Ftp,
        Self::Signing,
        Self::Sync,
        Self::Updates,
        Self::WebDownloads,
        Self::Automation,
        Self::Shortcuts,
        Self::Licenses,
    ];

    /// False for panes SwiftUI hides in this release: they leave the sidebar and search
    /// (SwiftUI 3.0.0 hides the Description Assistant's two panes until 3.1).
    pub fn is_available(self) -> bool {
        match self {
            Self::DescriptionAssistant | Self::DescriptionModels => crate::ai_assist::DESCRIPTION_ASSISTANT_AVAILABLE,
            _ => true,
        }
    }

    /// SwiftUI's section title, in the UI language.
    pub fn label(self) -> &'static str {
        tr(self.english_label())
    }

    /// The English title: a catalog key, and searchable in every language.
    pub fn english_label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::RawDecoding => "RAW Decoding",
            Self::Transcription => "Transcription",
            Self::DescriptionAssistant => "Description Assistant",
            Self::DescriptionModels => "Description Models",
            Self::Develop => "Develop",
            Self::Metadata => "Metadata",
            Self::Keywords => "Keywords",
            Self::StructuredPersonShown => "Person Names",
            Self::QuickLists => "Quick Lists",
            Self::Templates => "Templates",
            Self::Watermarks => "Watermarks",
            Self::StructuredImport => "Import & Backup",
            Self::FaceRecognition => "Face Recognition",
            Self::KnownPeople => "Known People",
            Self::Teams => "Teams",
            Self::Locations => "Locations",
            Self::Format => "Format",
            Self::Ftp => "FTP",
            Self::WebDownloads => "Web Downloads",
            Self::Signing => "Signing",
            Self::Sync => "iCloud Sync",
            Self::Updates => "Updates",
            Self::Automation => "Automation",
            Self::Shortcuts => "Keyboard Shortcuts",
            Self::Licenses => "Licenses",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::General => tr!("Browser grid, culling workflow, panels and startup"),
            Self::RawDecoding => tr!("The RAW decode profile used when a photo has no override"),
            Self::Transcription => tr!("Voice memo transcription with FFmpeg Whisper and Silero VAD"),
            Self::DescriptionAssistant => tr!("The vision model behind Auto Draft and the Description Assistant"),
            Self::DescriptionModels => tr!("Recommended local description models, and models already on this Mac"),
            Self::Develop => tr!("Develop section order, slider visibility and AI mask model downloads"),
            Self::Metadata => tr!("Default IPTC values, metadata fields and {variables}"),
            Self::Keywords => tr!("Structured keyword lists, the approved keywords list and list backups"),
            Self::StructuredPersonShown => tr!("Photo Mechanic-style person tree with [Categories], {Synonyms} and #keywords"),
            Self::QuickLists => tr!("Autocomplete lists for metadata fields"),
            Self::Templates => tr!("Reusable IPTC/XMP metadata templates"),
            Self::Watermarks => tr!("Image and text watermarks used when exporting"),
            Self::StructuredImport => tr!("Lightroom catalogs (.lrcat), CSV/TSV/JSON metadata, PM codes and backups"),
            Self::FaceRecognition => tr!("Face models, detection and grouping, and sports vision models"),
            Self::KnownPeople => tr!("The Known People database that face groups are matched against"),
            Self::Teams => tr!("Team rosters, kits and jersey numbers for sports tagging"),
            Self::Locations => tr!("Where exports and RAW archives are saved"),
            Self::Format => tr!("Default export formats, quality, colour and size, and export codecs"),
            Self::Ftp => tr!("FTP servers and upload options"),
            Self::WebDownloads => tr!("Tools that import images from web posts"),
            Self::Signing => tr!("C2PA Content Credentials signing"),
            Self::Sync => tr!("What syncs between your Macs"),
            Self::Updates => tr!("Check for new versions of the app"),
            Self::Automation => tr!("The local MCP server, authorized folders, and plans waiting for review"),
            Self::Shortcuts => tr!("Keyboard shortcut profiles and the Control+1–9 template slots"),
            Self::Licenses => tr!("Third-party software used by the app"),
        }
    }

    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::General => icons::SETTINGS,
            Self::RawDecoding => icons::CAMERA,
            Self::Transcription => icons::WAVEFORM,
            Self::DescriptionAssistant => icons::EDIT_SPARK,
            Self::DescriptionModels => icons::ARROW_DOWN,
            Self::Develop => icons::SLIDERS,
            Self::Metadata => icons::META_FILTER_CIRCLE,
            Self::Keywords => icons::TAG_LIST,
            Self::StructuredPersonShown => icons::PERSON_PLUS,
            Self::QuickLists => icons::BOLT,
            Self::Templates => icons::TEMPLATES,
            Self::Watermarks => icons::PHOTO_FRAME,
            Self::StructuredImport => icons::INGEST,
            Self::FaceRecognition => icons::FACE_SCAN,
            Self::KnownPeople => icons::BOOKMARK_STAR,
            Self::Teams => icons::TEAM_USERS,
            Self::Locations => icons::FOLDER,
            Self::Format => icons::EXPORT_PHOTO,
            Self::Ftp => icons::UPLOAD,
            Self::WebDownloads => icons::GLOBE_LOCATE,
            Self::Signing => icons::SHIELD_CHECK,
            Self::Sync => icons::LINK,
            Self::Updates => icons::ROTATE_CW,
            Self::Automation => icons::LINES_BADGE,
            Self::Shortcuts => icons::KEYBOARD,
            Self::Licenses => icons::STRUCTURED_DOC,
        }
    }

    pub(super) const METADATA_FIELDS_SUBTAB_TERMS: &'static [&'static str] = &[
        "Visible and required fields",
        "Metadata Fields",
        "Headline minimum length",
        "Description minimum length",
        "Reset Layout to Defaults",
        "Editorial & Wire Details",
        "Creator Contact Information",
        "Creator Contact Info",
        "Location Created",
        "Location Shown",
        "Headline",
        "Description",
        "Extended Description",
        "Keywords",
        "Person Shown",
        "Creators",
        "Copyright",
        "Rights Usage Terms",
        "Credit",
        "Source",
        "Caption Writer",
        "Job ID",
        "Event",
        "City",
        "State",
        "Country",
        "Sublocation",
        "Digital Source Type",
    ];

    pub(super) const METADATA_VARIABLES_SUBTAB_TERMS: &'static [&'static str] = &[
        "Variables",
        "Variable Processing",
        "Initials",
        "List Variable Separators",
        "Separators",
        "Final separator",
        "Before last item",
        "Conditional Prefixes & Suffixes",
        "Conditional Prefixes",
        "Conditional Suffixes",
        "Affixes",
        "Prefix",
        "Suffix",
        "persons:title",
        "persons:titleFirst",
        "persons:titleAfter",
        "Title After",
        "Left-to-Right Names",
        "From left",
        "Fra venstre",
        "Phrase",
        "Separator",
    ];

    pub(super) const STRUCTURED_KEYWORDS_SUBTAB_TERMS: &'static [&'static str] = &[
        "Structured Keywords",
        "Structured Keyword Lists",
        "IPTC Media Topics",
        "IPTC language",
        "My Keywords",
        "Parent Categories",
        "Synonyms",
        "List & IPTC Options",
        "Active lists",
    ];

    pub(super) const APPROVED_KEYWORDS_SUBTAB_TERMS: &'static [&'static str] = &[
        "Approved Keywords",
        "Approved list",
        "When typing a non-approved keyword",
        "Always allow keywords from a structured list",
    ];

    pub(super) const BACKUP_KEYWORDS_SUBTAB_TERMS: &'static [&'static str] = &[
        "Import & Backup",
        "Import / Export",
        "Export lists",
        "Restore from Backup",
        "Backup",
    ];

    /// Built-in labels search looks at besides the title: SwiftUI's terms, plus the Rust-only
    /// controls each pane shows.
    pub fn search_terms(self) -> Vec<&'static str> {
        match self {
            Self::General => vec![
                "Language",
                "App Language",
                "Browser",
                "Thumbnails",
                "Crop Thumbnails to Fill Square",
                "Show Filenames Below Thumbnails",
                "Format Badge",
                "Always show sub-folders in browser",
                "Sub-folders",
                "Pair RAW + JPEG Files",
                "Auto-Advance",
                "Auto-Save",
                "Sort Order",
                "Reopen Last Folder on Launch",
                "Startup",
                "Sidebar",
                "Inspector",
                "Face Strip",
            ],
            Self::RawDecoding => vec![
                "Decode Profile",
                "Default RAW Decode Profile",
                "RAW",
                "Voice memo",
                "WAV",
            ],
            Self::Transcription => vec![
                "Transcription provider",
                "Voice memo",
                "Whisper model",
                "Custom FFmpeg Whisper",
                "FFmpeg",
                "Silero VAD",
                "Transcription language",
            ],
            Self::DescriptionAssistant => vec![
                "AI caption",
                "Local language model",
                "Description generation",
                "Description Model",
                "Provider",
                "Endpoint",
                "Vision Model",
                "VLM",
                "Ollama",
                "LM Studio",
                "Auto Draft",
                "Caption Style",
                "API Key",
            ],
            Self::DescriptionModels => vec![
                "Download models",
                "Local language model",
                "GGUF",
                "MLX folder",
                "Models Already on This Mac",
                "Recommended",
            ],
            Self::Develop => Self::develop_search_terms(),
            Self::Metadata => {
                let mut terms = vec![
                    "Default Editorial Stamp",
                    "Default Creator",
                    "Copyright",
                    "Custom Variables",
                    "Color Labels",
                    "Label names",
                    "Photo Mechanic",
                    "Adobe Bridge",
                    "Reverse Geocoding",
                    "Place-name language",
                ];
                terms.extend_from_slice(Self::METADATA_FIELDS_SUBTAB_TERMS);
                terms.extend_from_slice(Self::METADATA_VARIABLES_SUBTAB_TERMS);
                terms
            }
            Self::Keywords => {
                let mut terms = Vec::new();
                terms.extend_from_slice(Self::STRUCTURED_KEYWORDS_SUBTAB_TERMS);
                terms.extend_from_slice(Self::APPROVED_KEYWORDS_SUBTAB_TERMS);
                terms.extend_from_slice(Self::BACKUP_KEYWORDS_SUBTAB_TERMS);
                terms
            }
            Self::StructuredPersonShown => vec![
                "Person Names",
                // Legacy name kept as a search alias (PR #168 rename).
                "Structured Person Shown",
                "Person Shown",
                "Title",
                "Add category names as keywords",
                "Alternate spellings",
                "Related keywords",
                "Import from File",
                "Export to File",
                "Clear",
            ],
            Self::QuickLists => vec!["Quick Lists", "Metadata autocomplete", "Import / Export"],
            Self::Templates => vec![
                "Template Type",
                "Metadata templates",
                "Presets",
                "Variables",
                "Import / Export",
            ],
            Self::Watermarks => vec![
                "Watermark image",
                "PNG watermark",
                "Text watermark",
                "Create Text",
                "Default Placement",
                "Dimension",
                "Width",
                "Height",
                "Size",
                "Margin",
                "Percent",
                "Pixels",
            ],
            Self::StructuredImport => vec![
                "Lightroom",
                "lrcat",
                "Structured Metadata Import",
                "CSV",
                "TSV",
                "JSON",
                "Photo Mechanic Code Replacements",
                "Complete Library Backup",
                "Sync Archive",
            ],
            Self::FaceRecognition => vec![
                "AuraFace Model",
                "Download model",
                "SCRFD",
                "Detection",
                "Tiled Detection",
                "Similarity Threshold",
                "Re-cluster",
                "Face Bounding Boxes",
                "Sports Tagging",
                "Jersey",
                "OCR",
            ],
            Self::KnownPeople => vec![
                "Known People Database",
                "People Library",
                "Auto-match Min Confidence",
                "Import / Export",
                "Clear Database",
                "Data Management",
                "Stored size",
                "Privacy",
                "Match Folder",
            ],
            Self::Teams => vec![
                "Sports Tagging",
                "Team roster",
                "Players",
                "Jersey numbers",
                "Team colors",
                "Import / Export",
            ],
            Self::Locations => vec![
                "Export Location",
                "Save Exported Files",
                "Sub-folder Name",
                "RAW Archive Location",
                "Save RAW Archives",
                "Main Ingest Folder",
                "Separate Archive Root",
            ],
            Self::Format => vec![
                "SDR Format",
                "HDR Format",
                "Default Format",
                "Quality",
                "Color Gamut",
                "Output Resolution",
                "Maximum Long Edge",
                "Edit Versions",
                "TIFF Options",
                "Compression",
                "JPEG",
                "HEIF",
                "AVIF",
                "JPEG XL",
                "JXL",
                "TIFF",
                "DNG Converter",
                "Codecs",
            ],
            Self::Ftp => vec![
                "FTP connections",
                "Server",
                "Upload",
                "SFTP",
                "Credentials",
                "Always render RAW files to JPEG before upload",
            ],
            Self::WebDownloads => vec![
                "Web Download Tools",
                "gallery-dl",
                "yt-dlp",
                "Instagram and X post import",
                "Web Import",
            ],
            Self::Updates => vec![
                "Current Version",
                "Automatic Updates",
                "Automatically check for updates",
                "Check frequency",
                "Check for Updates",
                "Check Now",
            ],
            Self::Signing => vec![
                "Signing Certificate",
                "C2PA",
                "Content Credentials",
                "Default Author",
                "PKCS12",
                "p12",
                "pfx",
                "Timestamp",
            ],
            Self::Sync => vec![
                "Sync everything",
                "App preferences",
                "Keyword lists",
                "Templates",
                "Known People database",
                "Teams",
                "iCloud Drive",
                "Cross-Device Sync",
                "Sync folder",
            ],
            Self::Automation => vec![
                "Local MCP Server",
                "Allow team creation",
                "Authorized Folders",
                "Client Setup",
                "Operation History",
                "Plans",
                "Review",
                "Privacy and activity",
            ],
            Self::Shortcuts => vec!["Shortcuts", "Keyboard", "Keybindings", "Profile", "Control+1–9"],
            Self::Licenses => vec!["Third-party licenses", "Open source", "Acknowledgments"],
        }
    }

    fn tokens(query: &str) -> Vec<String> {
        query.split_whitespace().map(fold).collect()
    }

    /// The title in English and in the UI language, folded, for matching.
    fn folded_titles(self) -> String {
        bilingual(self.english_label()).map(fold).collect::<Vec<_>>().join(" ")
    }

    /// Every token appears in the title or the search terms (SwiftUI `matches`), in English
    /// or in the UI language, so an English query keeps working in a localized UI.
    pub fn matches_query(self, query: &str) -> bool {
        if !self.is_available() {
            return false;
        }
        let tokens = Self::tokens(query);
        if tokens.is_empty() {
            return true;
        }
        let mut text = self.folded_titles();
        for term in self.search_terms() {
            for variant in bilingual(term) {
                text.push(' ');
                text.push_str(&fold(variant));
            }
        }
        tokens.iter().all(|t| text.contains(t.as_str()))
    }

    /// The terms that explain a match, for the sidebar hint (SwiftUI `matchingTerms`), in the
    /// UI language: none when the title alone matches.
    pub fn matching_terms(self, query: &str) -> Vec<&'static str> {
        let tokens = Self::tokens(query);
        let title = self.folded_titles();
        if tokens.is_empty() || tokens.iter().all(|t| title.contains(t.as_str())) {
            return Vec::new();
        }
        let mut hints: Vec<&'static str> = Vec::new();
        for term in self.search_terms() {
            let hit = bilingual(term).any(|variant| {
                let variant = fold(variant);
                tokens.iter().any(|t| variant.contains(t.as_str()))
            });
            let shown = tr(term);
            if hit && !hints.contains(&shown) {
                hints.push(shown);
            }
        }
        hints
    }

    /// The pane to show for `query`: the current one while it matches, else the first match
    /// (SwiftUI `searchSelection`), or `None` for "No Results". A pane whose title or a term
    /// contains the whole phrase wins over scattered token matches ("Person Names" vs
    /// Metadata's "Person Shown" + "Left-to-Right Names").
    pub fn search_selection(current: Self, query: &str) -> Option<Self> {
        if query.trim().is_empty() || current.matches_query(query) {
            return Some(current);
        }
        let phrase = fold(query.trim());
        Self::ALL
            .into_iter()
            .filter(|t| t.is_available())
            .find(|t| {
                t.folded_titles().contains(&phrase)
                    || Self::any_term_contains(&t.search_terms(), &phrase)
            })
            .or_else(|| Self::ALL.into_iter().find(|t| t.matches_query(query)))
    }

    pub(super) fn normalized_query_tokens(query: &str, stop_words: &[&str]) -> Vec<String> {
        let raw: Vec<String> = query.split_whitespace().map(fold).collect();
        let filtered: Vec<String> = raw
            .iter()
            .filter(|tok| tok.as_str() != "&" && !stop_words.contains(&tok.as_str()))
            .cloned()
            .collect();
        if filtered.is_empty() { raw } else { filtered }
    }

    /// Whether a term, in English or in the UI language, contains the folded `token`
    /// (SwiftUI `bilingualTerms`).
    pub(super) fn any_term_contains(terms: &[&str], token: &str) -> bool {
        terms
            .iter()
            .any(|term| bilingual(term).any(|variant| fold(variant).contains(token)))
    }

    pub fn recommended_metadata_subtab(query: &str) -> MetadataSettingsSubtab {
        let tokens = Self::normalized_query_tokens(query, &["metadata"]);
        if tokens.is_empty() {
            return MetadataSettingsSubtab::General;
        }
        if tokens
            .iter()
            .all(|tok| Self::any_term_contains(Self::METADATA_VARIABLES_SUBTAB_TERMS, tok))
        {
            return MetadataSettingsSubtab::Variables;
        }
        if tokens
            .iter()
            .all(|tok| Self::any_term_contains(Self::METADATA_FIELDS_SUBTAB_TERMS, tok))
        {
            MetadataSettingsSubtab::Fields
        } else {
            MetadataSettingsSubtab::General
        }
    }

    pub fn recommended_keywords_subtab(query: &str) -> KeywordsSettingsSubtab {
        let tokens = Self::normalized_query_tokens(query, &["keywords", "keyword", "lists", "list"]);
        if tokens.is_empty() {
            return KeywordsSettingsSubtab::Structured;
        }
        let score = |terms: &[&str]| -> usize {
            tokens
                .iter()
                .filter(|tok| Self::any_term_contains(terms, tok))
                .count()
        };
        let approved_score = score(Self::APPROVED_KEYWORDS_SUBTAB_TERMS);
        let backup_score = score(Self::BACKUP_KEYWORDS_SUBTAB_TERMS);
        let structured_score = score(Self::STRUCTURED_KEYWORDS_SUBTAB_TERMS);
        if approved_score == tokens.len() && approved_score > structured_score {
            return KeywordsSettingsSubtab::Approved;
        }
        if backup_score == tokens.len() && backup_score > structured_score {
            return KeywordsSettingsSubtab::Backup;
        }
        if approved_score > structured_score && approved_score >= backup_score {
            return KeywordsSettingsSubtab::Approved;
        }
        if backup_score > structured_score && backup_score > approved_score {
            return KeywordsSettingsSubtab::Backup;
        }
        KeywordsSettingsSubtab::Structured
    }
}

/// An English catalog key and, when the UI language differs, its translation.
pub(super) fn bilingual(key: &str) -> impl Iterator<Item = &str> {
    let translated = tr(key);
    std::iter::once(key).chain((translated != key).then_some(translated))
}

/// Lower-cased with diacritics removed, like `localizedStandardContains`'s comparison.
pub(super) fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
            'ç' | 'č' => 'c',
            'è' | 'é' | 'ê' | 'ë' | 'ē' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            'š' => 's',
            'ž' => 'z',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_matches_swiftui_groups_and_order() {
        let titles: Vec<(&str, Vec<&str>)> = SETTINGS_GROUPS
            .iter()
            .map(|(g, tabs)| (*g, tabs.iter().map(|t| t.label()).collect()))
            .collect();
        assert_eq!(
            titles,
            vec![
                (
                    "General",
                    vec!["General", "RAW Decoding", "Transcription", "Description Assistant", "Description Models", "Develop"]
                ),
                (
                    "Library & Metadata",
                    vec!["Metadata", "Keywords", "Person Names", "Quick Lists", "Templates", "Watermarks", "Import & Backup"]
                ),
                ("People and Groups", vec!["Face Recognition", "Known People", "Teams"]),
                (
                    "Export & Publishing",
                    vec!["Locations", "Format", "FTP", "Web Downloads", "Signing"]
                ),
                (
                    "Application",
                    vec!["iCloud Sync", "Updates", "Automation", "Keyboard Shortcuts", "Licenses"]
                ),
            ]
        );
        // Every pane is in exactly one group, and in the search order.
        let mut grouped: Vec<SettingsTab> =
            SETTINGS_GROUPS.iter().flat_map(|(_, tabs)| tabs.iter().copied()).collect();
        grouped.sort_by_key(|t| SettingsTab::ALL.iter().position(|a| a == t));
        assert_eq!(grouped, SettingsTab::ALL.to_vec());
    }

    #[test]
    fn search_needs_every_token_and_ignores_case_and_diacritics() {
        assert!(SettingsTab::Ftp.matches_query("ftp"));
        assert!(SettingsTab::Ftp.matches_query("render raw"));
        assert!(!SettingsTab::Ftp.matches_query("render watermark"));
        assert!(SettingsTab::Metadata.matches_query("fra venstre"));
        assert!(SettingsTab::Metadata.matches_query("FRÄ VENSTRE"));
        assert!(SettingsTab::General.matches_query(""));
    }

    #[test]
    fn hints_name_matching_terms_unless_the_title_matches() {
        assert!(SettingsTab::Ftp.matching_terms("FTP").is_empty());
        assert_eq!(
            SettingsTab::Ftp.matching_terms("render"),
            vec!["Always render RAW files to JPEG before upload"]
        );
        assert_eq!(
            &SettingsTab::Signing.matching_terms("c2pa")[..1],
            &["C2PA"]
        );
    }

    #[test]
    fn hidden_description_assistant_panes_leave_the_sidebar_and_search() {
        // SwiftUI 3.0.0 hides the Description Assistant until 3.1.
        assert!(!crate::ai_assist::DESCRIPTION_ASSISTANT_AVAILABLE);
        for tab in [SettingsTab::DescriptionAssistant, SettingsTab::DescriptionModels] {
            assert!(!tab.matches_query(""));
            assert!(!tab.matches_query(tab.english_label()));
        }
        assert_ne!(
            SettingsTab::search_selection(SettingsTab::General, "Description Models"),
            Some(SettingsTab::DescriptionModels)
        );
        assert!(SettingsTab::Transcription.matches_query(""));
    }

    /// Titles, group names and search terms are shown through `tr`, so check them here.
    /// Search terms that are names or file types stay English in every language.
    #[test]
    fn titles_groups_and_search_terms_are_translated() {
        const UNTRANSLATED_TERMS: &[&str] = &[
            "RAW", "WAV", "FFmpeg", "Silero VAD", "VLM", "Ollama", "LM Studio", "GGUF",
            "Develop", "lrcat", "CSV", "TSV", "JSON", "SCRFD", "OCR", "JPEG", "HEIF", "AVIF",
            "JPEG XL", "JXL", "TIFF", "SFTP", "gallery-dl", "yt-dlp", "C2PA", "PKCS12", "p12",
            "pfx", "Control+1–9", "persons:title", "persons:titleFirst", "persons:titleAfter",
            "Fra venstre", "Lightroom", "SAM 2.1", "SAM 2.1 Large", "SAM2", "BiRefNet",
            "BiRefNet Lite", "SkySeg", "Keybindings", "iCloud Drive", "Segment Anything",
        ];
        let mut keys: Vec<&str> = SETTINGS_GROUPS.iter().map(|(g, _)| *g).collect();
        for tab in SettingsTab::ALL {
            keys.push(tab.english_label());
            keys.extend(
                tab.search_terms().into_iter().filter(|t| !UNTRANSLATED_TERMS.contains(t)),
            );
        }
        let missing = crate::settings_window::untranslated_keys(keys);
        assert!(missing.is_empty(), "untranslated Settings search keys:\n{}", missing.join("\n"));
    }

    #[test]
    fn search_matches_english_and_translated_terms() {
        // Tests run in English: `bilingual` yields just the key.
        assert_eq!(bilingual("Templates").collect::<Vec<_>>(), vec!["Templates"]);
        assert!(SettingsTab::Templates.matches_query("templates"));
        assert_eq!(SettingsTab::recommended_develop_subtab("sky"), super::super::DevelopSettingsSubtab::MaskingModels);
    }

    #[test]
    fn search_selection_keeps_a_matching_pane_and_reports_no_results() {
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::Signing, "C2PA"),
            Some(SettingsTab::Signing)
        );
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::General, "C2PA"),
            Some(SettingsTab::Signing)
        );
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::General, "iCloud"),
            Some(SettingsTab::Sync)
        );
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::General, "jersey numbers"),
            Some(SettingsTab::Teams)
        );
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::General, "Auto-match Min Confidence"),
            Some(SettingsTab::KnownPeople)
        );
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::General, "lrcat"),
            Some(SettingsTab::StructuredImport)
        );
        assert_eq!(SettingsTab::search_selection(SettingsTab::General, "zzzz qqq"), None);
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::Teams, "  "),
            Some(SettingsTab::Teams)
        );
    }
}
