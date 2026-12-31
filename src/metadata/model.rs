use crate::edits::EditSettings;
use serde::{Deserialize, Serialize};

/// Colour labels, matching the SwiftUI app's `ColorLabel` (order = shortcut index 0–8).
///
/// `Orange` and `Pink` are legacy labels from earlier Rust builds. They are still read and
/// shown (and kept in the file until the user picks another label) but are never offered in
/// pickers, menus or shortcuts, so new writes only ever use the SwiftUI label set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ColorLabel {
    #[default]
    None,
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
    Cyan,
    Brown,
    /// SwiftUI's "Trash" label (grey). Older Rust builds called it Gray.
    #[serde(alias = "Gray")]
    Trash,
    /// Legacy Rust label; read-only.
    Orange,
    /// Legacy Rust label; read-only.
    Pink,
}

impl ColorLabel {
    /// The assignable labels, in SwiftUI order (index = SwiftUI `shortcutIndex`).
    pub const ALL: [ColorLabel; 9] = [
        ColorLabel::None,
        ColorLabel::Red,
        ColorLabel::Yellow,
        ColorLabel::Green,
        ColorLabel::Blue,
        ColorLabel::Purple,
        ColorLabel::Cyan,
        ColorLabel::Brown,
        ColorLabel::Trash,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Red => "Red",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Cyan => "Cyan",
            Self::Brown => "Brown",
            Self::Trash => "Trash",
            Self::Orange => "Orange",
            Self::Pink => "Pink",
        }
    }

    pub fn is_legacy(self) -> bool {
        matches!(self, Self::Orange | Self::Pink)
    }

    /// The `xmp:Label` value written for this label (SwiftUI `xmpLabelValue`). Legacy labels
    /// write their old value back so an unrelated edit does not erase them.
    pub fn xmp_value(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Red => Some("Select"),
            Self::Yellow => Some("Second"),
            Self::Green => Some("Approved"),
            Self::Blue => Some("Review"),
            Self::Purple => Some("To Do"),
            Self::Cyan => Some("Cyan"),
            Self::Brown => Some("Brown"),
            Self::Trash => Some("Trash"),
            Self::Orange => Some("Orange"),
            Self::Pink => Some("Pink"),
        }
    }

    /// Parse a label name or XMP value. `None` means the string is not a known label.
    ///
    /// Uses SwiftUI's alias table (case-insensitive, whitespace / `-` / `_` ignored), plus the
    /// legacy Rust names. `Gray` reads as Trash, like SwiftUI.
    pub fn parse(s: &str) -> Option<Self> {
        let normalized: String = s
            .trim()
            .to_lowercase()
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
            .collect();
        Some(match normalized.as_str() {
            "" | "none" | "nolabel" | "white" | "whitelabel" => Self::None,
            "red" | "select" | "winner" => Self::Red,
            "yellow" | "second" => Self::Yellow,
            "green" | "approved" => Self::Green,
            "blue" | "review" => Self::Blue,
            "purple" | "todo" | "magenta" => Self::Purple,
            "cyan" | "aqua" | "teal" => Self::Cyan,
            "brown" => Self::Brown,
            "trash" | "gray" | "grey" | "darkgray" | "darkgrey" => Self::Trash,
            "orange" => Self::Orange,
            "pink" | "rose" => Self::Pink,
            _ => return None,
        })
    }

    pub fn from_xmp(s: &str) -> Self {
        Self::parse(s).unwrap_or(Self::None)
    }

    /// SwiftUI `shortcutIndex`: None 0, Red 1 … Trash 8. Legacy labels have none.
    #[allow(dead_code)] // Mirrors SwiftUI's API; only tests read it so far.
    pub fn shortcut_index(self) -> Option<usize> {
        Self::ALL.iter().position(|c| *c == self)
    }

    pub fn from_shortcut_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// UI display RGB colour (macOS system palette, like SwiftUI's `nsColor`).
    pub fn rgb_hex(self) -> u32 {
        match self {
            Self::None => 0x52525b,
            Self::Red => 0xe5484d,
            Self::Yellow => 0xeab308,
            Self::Green => 0x30a46c,
            Self::Blue => 0x3b82f6,
            Self::Purple => 0x9b5de5,
            Self::Cyan => 0x2ec4b6,
            Self::Brown => 0xa2845e,
            Self::Trash => 0x8e8e93,
            Self::Orange => 0xf76b15,
            Self::Pink => 0xec4899,
        }
    }
}

#[cfg(test)]
mod color_label_tests {
    use super::ColorLabel;

    #[test]
    fn writes_swiftui_label_values() {
        let written: Vec<_> = ColorLabel::ALL.iter().map(|c| c.xmp_value()).collect();
        assert_eq!(
            written,
            vec![
                None,
                Some("Select"),
                Some("Second"),
                Some("Approved"),
                Some("Review"),
                Some("To Do"),
                Some("Cyan"),
                Some("Brown"),
                Some("Trash"),
            ]
        );
    }

    #[test]
    fn reads_swiftui_aliases_and_legacy_rust_labels() {
        for c in ColorLabel::ALL {
            assert_eq!(ColorLabel::from_xmp(c.xmp_value().unwrap_or("")), c);
            assert_eq!(ColorLabel::from_xmp(c.display_name()), c);
        }
        assert_eq!(ColorLabel::from_xmp("to-do"), ColorLabel::Purple);
        assert_eq!(ColorLabel::from_xmp(" Dark Grey "), ColorLabel::Trash);
        assert_eq!(ColorLabel::from_xmp("Gray"), ColorLabel::Trash);
        assert_eq!(ColorLabel::from_xmp("Orange"), ColorLabel::Orange);
        assert_eq!(ColorLabel::from_xmp("Pink"), ColorLabel::Pink);
        assert_eq!(ColorLabel::parse("Whatever"), None);
        // Legacy labels survive unrelated writes but are never assignable.
        assert_eq!(ColorLabel::Orange.xmp_value(), Some("Orange"));
        assert!(ColorLabel::ALL.iter().all(|c| !c.is_legacy()));
        let gray: ColorLabel = serde_json::from_str("\"Gray\"").unwrap();
        assert_eq!(gray, ColorLabel::Trash);
    }

    #[test]
    fn shortcut_indices_match_swiftui() {
        assert_eq!(ColorLabel::Red.shortcut_index(), Some(1));
        assert_eq!(ColorLabel::Cyan.shortcut_index(), Some(6));
        assert_eq!(ColorLabel::Trash.shortcut_index(), Some(8));
        assert_eq!(ColorLabel::from_shortcut_index(7), Some(ColorLabel::Brown));
        assert_eq!(ColorLabel::Pink.shortcut_index(), None);
    }
}

/// IPTC NewsCodes Digital Source Type (`Iptc4xmpExt:DigitalSourceType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DigitalSourceType {
    #[default]
    None,
    DigitalCapture,
    NegativeFilm,
    PositiveFilm,
    Print,
    MinorHumanEdits,
    CompositeCapture,
    AlgorithmicMedia,
    TrainedAlgorithmicMedia,
    CompositeWithTrainedAlgorithmicMedia,
    ScreenCapture,
    VirtualRecording,
}

impl DigitalSourceType {
    pub const ALL: [DigitalSourceType; 12] = [
        Self::None,
        Self::DigitalCapture,
        Self::NegativeFilm,
        Self::PositiveFilm,
        Self::Print,
        Self::MinorHumanEdits,
        Self::CompositeCapture,
        Self::AlgorithmicMedia,
        Self::TrainedAlgorithmicMedia,
        Self::CompositeWithTrainedAlgorithmicMedia,
        Self::ScreenCapture,
        Self::VirtualRecording,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Not Specified",
            Self::DigitalCapture => "Digital Capture",
            Self::NegativeFilm => "Digitised Negative Film",
            Self::PositiveFilm => "Digitised Positive Film",
            Self::Print => "Digitised Print",
            Self::MinorHumanEdits => "Minor Human Edits",
            Self::CompositeCapture => "Composite Capture",
            Self::AlgorithmicMedia => "Algorithmic Media",
            Self::TrainedAlgorithmicMedia => "Trained Algorithmic Media",
            Self::CompositeWithTrainedAlgorithmicMedia => "Composite with Trained AI",
            Self::ScreenCapture => "Screen Capture",
            Self::VirtualRecording => "Virtual Recording",
        }
    }

    pub fn uri(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::DigitalCapture => {
                Some("http://cv.iptc.org/newscodes/digitalsourcetype/digitalCapture")
            }
            Self::NegativeFilm => {
                Some("http://cv.iptc.org/newscodes/digitalsourcetype/negativeFilm")
            }
            Self::PositiveFilm => {
                Some("http://cv.iptc.org/newscodes/digitalsourcetype/positiveFilm")
            }
            Self::Print => Some("http://cv.iptc.org/newscodes/digitalsourcetype/print"),
            Self::MinorHumanEdits => {
                Some("http://cv.iptc.org/newscodes/digitalsourcetype/minorHumanEdits")
            }
            Self::CompositeCapture => {
                Some("http://cv.iptc.org/newscodes/digitalsourcetype/compositeCapture")
            }
            Self::AlgorithmicMedia => {
                Some("http://cv.iptc.org/newscodes/digitalsourcetype/algorithmicMedia")
            }
            Self::TrainedAlgorithmicMedia => {
                Some("http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia")
            }
            Self::CompositeWithTrainedAlgorithmicMedia => Some(
                "http://cv.iptc.org/newscodes/digitalsourcetype/compositeWithTrainedAlgorithmicMedia",
            ),
            Self::ScreenCapture => {
                Some("http://cv.iptc.org/newscodes/digitalsourcetype/screenCapture")
            }
            Self::VirtualRecording => {
                Some("http://cv.iptc.org/newscodes/digitalsourcetype/virtualRecording")
            }
        }
    }

    pub fn from_uri_or_label(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return Self::None;
        }
        if lower.contains("digitalcapture") || lower == "digital capture" {
            Self::DigitalCapture
        } else if lower.contains("negativefilm") {
            Self::NegativeFilm
        } else if lower.contains("positivefilm") {
            Self::PositiveFilm
        } else if lower.ends_with("/print") || lower == "print" {
            Self::Print
        } else if lower.contains("minorhumanedits") {
            Self::MinorHumanEdits
        } else if lower.contains("compositewithtrained") {
            Self::CompositeWithTrainedAlgorithmicMedia
        } else if lower.contains("compositecapture") {
            Self::CompositeCapture
        } else if lower.contains("trainedalgorithmic") {
            Self::TrainedAlgorithmicMedia
        } else if lower.contains("algorithmicmedia") {
            Self::AlgorithmicMedia
        } else if lower.contains("screencapture") {
            Self::ScreenCapture
        } else if lower.contains("virtualrecording") {
            Self::VirtualRecording
        } else {
            Self::None
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&v| v == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CreatorContactInfo {
    pub address: String,
    pub city: String,
    pub region: String,
    pub postal_code: String,
    pub country: String,
    pub email: String,
    pub phone: String,
    pub website: String,
}

impl CreatorContactInfo {
    pub fn is_empty(&self) -> bool {
        self.address.trim().is_empty()
            && self.city.trim().is_empty()
            && self.region.trim().is_empty()
            && self.postal_code.trim().is_empty()
            && self.country.trim().is_empty()
            && self.email.trim().is_empty()
            && self.phone.trim().is_empty()
            && self.website.trim().is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocationInfo {
    pub sublocation: String,
    pub city: String,
    pub state: String,
    pub country: String,
    pub country_code: String,
}

impl LocationInfo {
    pub fn is_empty(&self) -> bool {
        self.sublocation.trim().is_empty()
            && self.city.trim().is_empty()
            && self.state.trim().is_empty()
            && self.country.trim().is_empty()
            && self.country_code.trim().is_empty()
    }
}

/// Ordered `rdf:Alt` language-tagged text entry (e.g. `dc:title`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalizedText {
    pub language: String,
    pub value: String,
}

/// IPTC Extension Controlled Vocabulary Term (`Iptc4xmpExt:AboutCvTerm`, `Iptc4xmpExt:Genre`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CvTerm {
    pub cv_id: String,
    pub cv_term_id: String,
    pub cv_term_name: String,
    pub cv_term_refined_about: String,
}

impl CvTerm {
    pub fn is_empty(&self) -> bool {
        self.cv_id.trim().is_empty()
            && self.cv_term_id.trim().is_empty()
            && self.cv_term_name.trim().is_empty()
            && self.cv_term_refined_about.trim().is_empty()
    }
}

/// PLUS Image Supplier entry (`plus:ImageSupplier`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageSupplier {
    pub name: String,
    pub id: String,
}

impl ImageSupplier {
    pub fn is_empty(&self) -> bool {
        self.name.trim().is_empty() && self.id.trim().is_empty()
    }
}

/// Complete IPTC Core + IPTC Extension + PLUS + XMP descriptive metadata for a photo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhotoMetadata {
    /// Dublin Core Title (`dc:title` x-default / IIM 2:05 Object Name). Kept strictly independent of `headline`.
    pub title: String,
    /// Ordered language alternatives for `dc:title` (preserves non-default language tags).
    pub localized_titles: Vec<LocalizedText>,
    pub headline: String,
    pub description: String,
    /// IPTC Core Extended Description for Accessibility (`Iptc4xmpCore:ExtDescrAccessibility`).
    pub extended_description: String,
    pub keywords: Vec<String>,
    pub person_shown: Vec<String>,
    pub creators: Vec<String>,
    pub copyright: String,
    pub rights_usage_terms: String,
    pub credit: String,
    pub source: String,
    pub contact: CreatorContactInfo,
    /// The legacy location fields: `photoshop:City`/`State`/`Country`, `Iptc4xmpCore:Location`
    /// (sublocation) and `Iptc4xmpCore:CountryCode` (SwiftUI `city`, `provinceState`, …).
    pub location_created: LocationInfo,
    pub location_shown: LocationInfo,
    /// Additional `Iptc4xmpExt:LocationShown` entries beyond primary `location_shown`.
    pub extra_locations_shown: Vec<LocationInfo>,
    /// The structured `Iptc4xmpExt:LocationCreated` entries (SwiftUI `locationsCreated`). Kept
    /// apart from the legacy `location_created` fields: SwiftUI never falls back between them.
    pub locations_created: Vec<LocationInfo>,
    pub digital_source_type: DigitalSourceType,
    pub rating: u8,
    pub rejected: bool,
    pub color_label: ColorLabel,
    pub gps_latitude: Option<f64>,
    pub gps_longitude: Option<f64>,
    pub gps_altitude: Option<f64>,
    pub date_created: Option<String>,
    // Additional IPTC Core + Extension + PLUS fields (matching SwiftUI Aagedal Photo Agent 3.0)
    pub urgency: Option<u8>,
    pub instructions: String,
    pub job_id: String,
    pub caption_writer: String,
    pub creator_job_title: String,
    pub event: String,
    pub intellectual_genre: String,
    pub scene: Vec<String>,
    pub subject_code: Vec<String>,
    pub organisation_in_image: Vec<String>,
    pub organisation_in_image_code: Vec<String>,
    pub digital_image_guid: String,
    pub image_supplier_image_id: String,
    pub image_suppliers: Vec<ImageSupplier>,
    pub media_topics: Vec<CvTerm>,
    pub genres: Vec<CvTerm>,
    pub web_statement: String,
    pub alt_text: String,
    /// True if descriptive IPTC/XMP metadata is present.
    #[serde(skip)]
    pub has_saved_metadata: bool,
}

impl PhotoMetadata {
    pub fn has_descriptive_content(&self) -> bool {
        !self.headline.trim().is_empty()
            || !self.description.trim().is_empty()
            || !self.extended_description.trim().is_empty()
            || !self.title.trim().is_empty()
            || !self.localized_titles.is_empty()
            || !self.keywords.is_empty()
            || !self.person_shown.is_empty()
            || !self.creators.is_empty()
            || !self.copyright.trim().is_empty()
            || !self.rights_usage_terms.trim().is_empty()
            || !self.credit.trim().is_empty()
            || !self.source.trim().is_empty()
            || !self.contact.is_empty()
            || !self.location_created.is_empty()
            || !self.location_shown.is_empty()
            || !self.extra_locations_shown.is_empty()
            || self.locations_created.iter().any(|l| !l.is_empty())
            || self.urgency.is_some()
            || !self.instructions.trim().is_empty()
            || !self.job_id.trim().is_empty()
            || !self.caption_writer.trim().is_empty()
            || !self.creator_job_title.trim().is_empty()
            || !self.event.trim().is_empty()
            || !self.intellectual_genre.trim().is_empty()
            || !self.scene.is_empty()
            || !self.subject_code.is_empty()
            || !self.organisation_in_image.is_empty()
            || !self.organisation_in_image_code.is_empty()
            || !self.digital_image_guid.trim().is_empty()
            || !self.image_supplier_image_id.trim().is_empty()
            || !self.image_suppliers.is_empty()
            || !self.media_topics.is_empty()
            || !self.genres.is_empty()
            || !self.web_statement.trim().is_empty()
            || !self.alt_text.trim().is_empty()
            || self.digital_source_type != DigitalSourceType::None
    }

    /// All `LocationShown` entries (primary + extras), filtering empty entries.
    pub fn all_locations_shown(&self) -> Vec<&LocationInfo> {
        let mut out = Vec::new();
        if !self.location_shown.is_empty() {
            out.push(&self.location_shown);
        }
        for loc in &self.extra_locations_shown {
            if !loc.is_empty() {
                out.push(loc);
            }
        }
        out
    }

    /// The structured `LocationCreated` entries, filtering empty entries.
    pub fn non_empty_locations_created(&self) -> Vec<&LocationInfo> {
        self.locations_created.iter().filter(|l| !l.is_empty()).collect()
    }

    pub fn creators_semicolon(&self) -> String {
        self.creators.join("; ")
    }

    pub fn set_creators_semicolon(&mut self, raw: &str) {
        self.creators = raw
            .split(';')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }

    pub fn add_keyword(&mut self, kw: &str) -> bool {
        let trimmed = kw.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self
            .keywords
            .iter()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            return false;
        }
        self.keywords.push(trimmed.to_string());
        true
    }

    /// Adds a keyword read from a file. Only exact duplicates are dropped, like SwiftUI's
    /// `parseStringOrArray(...).uniqued()`: `Sport` next to `sport` is a separate keyword the
    /// user (or another tool) wrote, and dropping it would delete it on the next save.
    pub fn add_keyword_from_file(&mut self, kw: &str) -> bool {
        let trimmed = kw.trim();
        if trimmed.is_empty() || self.keywords.iter().any(|k| k == trimmed) {
            return false;
        }
        self.keywords.push(trimmed.to_string());
        true
    }

    /// Adds a Person Shown name read from a file, dropping exact duplicates only (see
    /// [`Self::add_keyword_from_file`]).
    pub fn add_person_from_file(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() || self.person_shown.iter().any(|p| p == trimmed) {
            return false;
        }
        self.person_shown.push(trimmed.to_string());
        true
    }

    pub fn add_person(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self
            .person_shown
            .iter()
            .any(|p| p.eq_ignore_ascii_case(trimmed))
        {
            return false;
        }
        self.person_shown.push(trimmed.to_string());
        true
    }

    /// Merge non-empty fields from `overlay` onto `self` (used when merging sidecar over embedded).
    pub fn merge_from(&mut self, overlay: &PhotoMetadata) {
        if !overlay.title.is_empty() {
            self.title = overlay.title.clone();
        }
        if !overlay.localized_titles.is_empty() {
            self.localized_titles = overlay.localized_titles.clone();
        }
        if !overlay.headline.is_empty() {
            self.headline = overlay.headline.clone();
        }
        if !overlay.description.is_empty() {
            self.description = overlay.description.clone();
        }
        if !overlay.extended_description.is_empty() {
            self.extended_description = overlay.extended_description.clone();
        }
        if !overlay.keywords.is_empty() {
            self.keywords = overlay.keywords.clone();
        }
        if !overlay.person_shown.is_empty() {
            self.person_shown = overlay.person_shown.clone();
        }
        if !overlay.creators.is_empty() {
            self.creators = overlay.creators.clone();
        }
        if !overlay.copyright.is_empty() {
            self.copyright = overlay.copyright.clone();
        }
        if !overlay.rights_usage_terms.is_empty() {
            self.rights_usage_terms = overlay.rights_usage_terms.clone();
        }
        if !overlay.credit.is_empty() {
            self.credit = overlay.credit.clone();
        }
        if !overlay.source.is_empty() {
            self.source = overlay.source.clone();
        }
        if !overlay.contact.address.is_empty() {
            self.contact.address = overlay.contact.address.clone();
        }
        if !overlay.contact.city.is_empty() {
            self.contact.city = overlay.contact.city.clone();
        }
        if !overlay.contact.region.is_empty() {
            self.contact.region = overlay.contact.region.clone();
        }
        if !overlay.contact.postal_code.is_empty() {
            self.contact.postal_code = overlay.contact.postal_code.clone();
        }
        if !overlay.contact.country.is_empty() {
            self.contact.country = overlay.contact.country.clone();
        }
        if !overlay.contact.email.is_empty() {
            self.contact.email = overlay.contact.email.clone();
        }
        if !overlay.contact.phone.is_empty() {
            self.contact.phone = overlay.contact.phone.clone();
        }
        if !overlay.contact.website.is_empty() {
            self.contact.website = overlay.contact.website.clone();
        }
        if !overlay.location_created.sublocation.is_empty() {
            self.location_created.sublocation = overlay.location_created.sublocation.clone();
        }
        if !overlay.location_created.city.is_empty() {
            self.location_created.city = overlay.location_created.city.clone();
        }
        if !overlay.location_created.state.is_empty() {
            self.location_created.state = overlay.location_created.state.clone();
        }
        if !overlay.location_created.country.is_empty() {
            self.location_created.country = overlay.location_created.country.clone();
        }
        if !overlay.location_created.country_code.is_empty() {
            self.location_created.country_code = overlay.location_created.country_code.clone();
        }
        if !overlay.location_shown.sublocation.is_empty() {
            self.location_shown.sublocation = overlay.location_shown.sublocation.clone();
        }
        if !overlay.location_shown.city.is_empty() {
            self.location_shown.city = overlay.location_shown.city.clone();
        }
        if !overlay.location_shown.state.is_empty() {
            self.location_shown.state = overlay.location_shown.state.clone();
        }
        if !overlay.location_shown.country.is_empty() {
            self.location_shown.country = overlay.location_shown.country.clone();
        }
        if !overlay.location_shown.country_code.is_empty() {
            self.location_shown.country_code = overlay.location_shown.country_code.clone();
        }
        if !overlay.extra_locations_shown.is_empty() {
            self.extra_locations_shown = overlay.extra_locations_shown.clone();
        }
        // SwiftUI `merged(preferring:)`: the structured list is replaced only by a non-empty one.
        if overlay.locations_created.iter().any(|l| !l.is_empty()) {
            self.locations_created = overlay.locations_created.clone();
        }
        if overlay.digital_source_type != DigitalSourceType::None {
            self.digital_source_type = overlay.digital_source_type;
        }
        if overlay.rating > 0 {
            self.rating = overlay.rating.min(5);
        }
        if overlay.rejected {
            self.rejected = true;
        }
        if overlay.color_label != ColorLabel::None {
            self.color_label = overlay.color_label;
        }
        if overlay.gps_latitude.is_some() && overlay.gps_longitude.is_some() {
            self.gps_latitude = overlay.gps_latitude;
            self.gps_longitude = overlay.gps_longitude;
        }
        if overlay.gps_altitude.is_some() {
            self.gps_altitude = overlay.gps_altitude;
        }
        if overlay.date_created.is_some() {
            self.date_created = overlay.date_created.clone();
        }
        if overlay.urgency.is_some() {
            self.urgency = overlay.urgency;
        }
        if !overlay.instructions.is_empty() {
            self.instructions = overlay.instructions.clone();
        }
        if !overlay.job_id.is_empty() {
            self.job_id = overlay.job_id.clone();
        }
        if !overlay.caption_writer.is_empty() {
            self.caption_writer = overlay.caption_writer.clone();
        }
        if !overlay.creator_job_title.is_empty() {
            self.creator_job_title = overlay.creator_job_title.clone();
        }
        if !overlay.event.is_empty() {
            self.event = overlay.event.clone();
        }
        if !overlay.intellectual_genre.is_empty() {
            self.intellectual_genre = overlay.intellectual_genre.clone();
        }
        if !overlay.scene.is_empty() {
            self.scene = overlay.scene.clone();
        }
        if !overlay.subject_code.is_empty() {
            self.subject_code = overlay.subject_code.clone();
        }
        if !overlay.organisation_in_image.is_empty() {
            self.organisation_in_image = overlay.organisation_in_image.clone();
        }
        if !overlay.organisation_in_image_code.is_empty() {
            self.organisation_in_image_code = overlay.organisation_in_image_code.clone();
        }
        if !overlay.digital_image_guid.is_empty() {
            self.digital_image_guid = overlay.digital_image_guid.clone();
        }
        if !overlay.image_supplier_image_id.is_empty() {
            self.image_supplier_image_id = overlay.image_supplier_image_id.clone();
        }
        if !overlay.image_suppliers.is_empty() {
            self.image_suppliers = overlay.image_suppliers.clone();
        }
        if !overlay.media_topics.is_empty() {
            self.media_topics = overlay.media_topics.clone();
        }
        if !overlay.genres.is_empty() {
            self.genres = overlay.genres.clone();
        }
        if !overlay.web_statement.is_empty() {
            self.web_statement = overlay.web_statement.clone();
        }
        if !overlay.alt_text.is_empty() {
            self.alt_text = overlay.alt_text.clone();
        }
        if overlay.has_saved_metadata || overlay.has_descriptive_content() {
            self.has_saved_metadata = true;
        }
    }

    #[allow(dead_code)]
    pub fn matches_search(&self, file_name: &str, query: &str) -> bool {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return true;
        }
        let q = trimmed.to_ascii_lowercase();
        self.matches_search_prepared(file_name, &q)
    }

    /// Zero-allocation (for ASCII) search match against a pre-lowercased, trimmed query string.
    pub fn matches_search_prepared(&self, file_name: &str, query_lower: &str) -> bool {
        if query_lower.is_empty() {
            return true;
        }
        let has = |haystack: &str| contains_ascii_ci(haystack, query_lower);
        if has(file_name)
            || has(&self.headline)
            || has(&self.description)
            || has(&self.extended_description)
            || has(&self.title)
            || has(&self.copyright)
            || has(&self.credit)
            || has(&self.source)
            || has(&self.event)
            || has(&self.job_id)
            || has(&self.instructions)
            || has(&self.digital_image_guid)
            || has(&self.image_supplier_image_id)
            || has(&self.location_created.city)
            || has(&self.location_created.sublocation)
            || has(&self.location_created.country)
            || has(&self.location_shown.city)
        {
            return true;
        }
        if self.keywords.iter().any(|k| has(k))
            || self.person_shown.iter().any(|p| has(p))
            || self.creators.iter().any(|c| has(c))
            || self.organisation_in_image.iter().any(|o| has(o))
            || self.organisation_in_image_code.iter().any(|o| has(o))
            || self
                .image_suppliers
                .iter()
                .any(|s| has(&s.name) || has(&s.id))
        {
            return true;
        }
        false
    }
}

/// Zero-allocation ASCII case-insensitive substring check (`needle_lower` must already be ASCII-lowercased).
#[inline]
fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let n = needle_lower.as_bytes();
    let h = haystack.as_bytes();
    if n.is_empty() {
        return true;
    }
    if h.len() < n.len() {
        return false;
    }
    if !haystack.is_ascii() || !needle_lower.is_ascii() {
        return haystack.to_lowercase().contains(&needle_lower.to_lowercase());
    }
    let first = n[0];
    let limit = h.len() - n.len();
    for i in 0..=limit {
        if h[i].to_ascii_lowercase() == first
            && h[i..i + n.len()]
                .iter()
                .zip(n.iter())
                .all(|(a, b)| a.to_ascii_lowercase() == *b)
        {
            return true;
        }
    }
    false
}

/// Technical camera & file metadata displayed in the left sidebar (matching the SwiftUI inspector).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TechnicalMeta {
    pub make: Option<String>,
    pub model: Option<String>,
    pub camera: Option<String>,
    pub serial_number: Option<String>,
    pub software: Option<String>,
    pub lens: Option<String>,
    pub lens_id: Option<String>,
    pub captured: Option<String>,
    pub offset_time_original: Option<String>,
    pub subsec_time_original: Option<String>,
    pub modified: Option<String>,
    pub focal_length: Option<String>,
    pub focal_length_35mm: Option<String>,
    pub aperture: Option<String>,
    pub shutter: Option<String>,
    pub exposure_bias: Option<String>,
    pub iso: Option<u32>,
    pub white_balance: Option<String>,
    pub metering_mode: Option<String>,
    pub exposure_program: Option<String>,
    pub flash: Option<String>,
    pub shutter_count: Option<u32>,
    pub camera_temperature: Option<i32>,
    pub width: u32,
    pub height: u32,
    pub bit_depth: Option<u8>,
    pub color_space: Option<String>,
    pub file_size_bytes: u64,
    pub orientation: u16,
    pub gps_latitude: Option<f64>,
    pub gps_longitude: Option<f64>,
    pub gps_altitude: Option<f64>,
    // Exact numeric values for lossless EXIF re-serialization on export
    pub exposure_time_secs: Option<f64>,
    pub fnumber: Option<f64>,
    pub focal_length_mm: Option<f64>,
    // Content Credentials (C2PA / JUMBF)
    pub has_c2pa: bool,
    pub c2pa_claim_generator: Option<String>,
    pub c2pa_author: Option<String>,
    pub c2pa_edited: bool,
}

impl TechnicalMeta {
    #[allow(dead_code)]
    pub fn exif_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(fl) = &self.focal_length {
            parts.push(fl.clone());
        }
        if let Some(ap) = &self.aperture {
            parts.push(ap.clone());
        }
        if let Some(sh) = &self.shutter {
            parts.push(sh.clone());
        }
        if let Some(iso) = self.iso {
            parts.push(format!("ISO {iso}"));
        }
        parts.join("  •  ")
    }

    /// Displayed resolution, swapping width/height for transposed EXIF orientations (5..=8)
    /// so rotated frames display their upright dimensions (matching SwiftUI & Photo Mechanic).
    pub fn oriented_resolution(&self, orientation_override: Option<u16>) -> Option<String> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let orient = orientation_override.unwrap_or(self.orientation);
        match orient {
            5..=8 => Some(format!("{} × {}", self.height, self.width)),
            _ => Some(format!("{} × {}", self.width, self.height)),
        }
    }

    /// Fill only missing fields from a secondary/fallback technical metadata source.
    pub fn merge_missing_from(&mut self, fallback: &TechnicalMeta) {
        if self.make.is_none() {
            self.make = fallback.make.clone();
        }
        if self.model.is_none() {
            self.model = fallback.model.clone();
        }
        if self.camera.is_none() {
            self.camera = fallback.camera.clone();
        }
        if self.serial_number.is_none() {
            self.serial_number = fallback.serial_number.clone();
        }
        if self.software.is_none() {
            self.software = fallback.software.clone();
        }
        if self.lens.is_none() {
            self.lens = fallback.lens.clone();
        }
        if self.lens_id.is_none() {
            self.lens_id = fallback.lens_id.clone();
        }
        if self.captured.is_none() {
            self.captured = fallback.captured.clone();
        }
        if self.offset_time_original.is_none() {
            self.offset_time_original = fallback.offset_time_original.clone();
        }
        if self.subsec_time_original.is_none() {
            self.subsec_time_original = fallback.subsec_time_original.clone();
        }
        if self.modified.is_none() {
            self.modified = fallback.modified.clone();
        }
        if self.focal_length.is_none() {
            self.focal_length = fallback.focal_length.clone();
        }
        if self.focal_length_35mm.is_none() {
            self.focal_length_35mm = fallback.focal_length_35mm.clone();
        }
        if self.aperture.is_none() {
            self.aperture = fallback.aperture.clone();
        }
        if self.shutter.is_none() {
            self.shutter = fallback.shutter.clone();
        }
        if self.exposure_bias.is_none() {
            self.exposure_bias = fallback.exposure_bias.clone();
        }
        if self.iso.is_none() {
            self.iso = fallback.iso;
        }
        if self.white_balance.is_none() {
            self.white_balance = fallback.white_balance.clone();
        }
        if self.metering_mode.is_none() {
            self.metering_mode = fallback.metering_mode.clone();
        }
        if self.exposure_program.is_none() {
            self.exposure_program = fallback.exposure_program.clone();
        }
        if self.flash.is_none() {
            self.flash = fallback.flash.clone();
        }
        if self.shutter_count.is_none() {
            self.shutter_count = fallback.shutter_count;
        }
        if self.camera_temperature.is_none() {
            self.camera_temperature = fallback.camera_temperature;
        }
        if self.width == 0 && fallback.width > 0 {
            self.width = fallback.width;
        }
        if self.height == 0 && fallback.height > 0 {
            self.height = fallback.height;
        }
        if self.bit_depth.is_none() {
            self.bit_depth = fallback.bit_depth;
        }
        if self.color_space.is_none() {
            self.color_space = fallback.color_space.clone();
        }
        if self.file_size_bytes == 0 {
            self.file_size_bytes = fallback.file_size_bytes;
        }
        if self.orientation == 0 && fallback.orientation != 0 {
            self.orientation = fallback.orientation;
        }
        if self.gps_latitude.is_none() && fallback.gps_latitude.is_some() {
            self.gps_latitude = fallback.gps_latitude;
            self.gps_longitude = fallback.gps_longitude;
        }
        if self.gps_altitude.is_none() {
            self.gps_altitude = fallback.gps_altitude;
        }
        if self.exposure_time_secs.is_none() {
            self.exposure_time_secs = fallback.exposure_time_secs;
        }
        if self.fnumber.is_none() {
            self.fnumber = fallback.fnumber;
        }
        if self.focal_length_mm.is_none() {
            self.focal_length_mm = fallback.focal_length_mm;
        }
        if !self.has_c2pa && fallback.has_c2pa {
            self.has_c2pa = true;
        }
        if self.c2pa_claim_generator.is_none() {
            self.c2pa_claim_generator = fallback.c2pa_claim_generator.clone();
        }
        if self.c2pa_author.is_none() {
            self.c2pa_author = fallback.c2pa_author.clone();
        }
        if !self.c2pa_edited && fallback.c2pa_edited {
            self.c2pa_edited = true;
        }
    }
}

/// Everything read from an image file + sidecar in one pass.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MetadataBundle {
    pub metadata: PhotoMetadata,
    pub technical: TechnicalMeta,
    pub edits: Option<EditSettings>,
}

impl MetadataBundle {
    /// Pretty-printed JSON view of all parsed descriptive & technical metadata (for Raw Metadata Inspector).
    pub fn to_raw_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn ascii_and_nordic_case_insensitive_search_works() {
        let mut meta = PhotoMetadata::default();
        meta.headline = "Press Conference in Ålesund".to_string();
        meta.keywords = vec!["Østfold".to_string(), "Football".to_string()];
        meta.person_shown = vec!["Erling Braut Haaland".to_string()];

        assert!(meta.matches_search("DSC_0042.NEF", "dsc_0042"));
        assert!(meta.matches_search("DSC_0042.NEF", "FOOTBALL"));
        assert!(meta.matches_search("DSC_0042.NEF", "haaland"));
        assert!(meta.matches_search("DSC_0042.NEF", "ålesund"));
        assert!(meta.matches_search("DSC_0042.NEF", "østfold"));
        assert!(!meta.matches_search("DSC_0042.NEF", "basketball"));
    }
}
