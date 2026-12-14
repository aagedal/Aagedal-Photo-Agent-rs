use crate::edits::EditSettings;
use serde::{Deserialize, Serialize};

/// Photo Mechanic / Adobe Bridge / Lightroom compatible color labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ColorLabel {
    #[default]
    None,
    Red,
    Orange,
    Yellow,
    Green,
    Cyan,
    Blue,
    Purple,
    Pink,
    Gray,
}

impl ColorLabel {
    pub const ALL: [ColorLabel; 10] = [
        ColorLabel::None,
        ColorLabel::Red,
        ColorLabel::Orange,
        ColorLabel::Yellow,
        ColorLabel::Green,
        ColorLabel::Cyan,
        ColorLabel::Blue,
        ColorLabel::Purple,
        ColorLabel::Pink,
        ColorLabel::Gray,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Cyan => "Cyan",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
            Self::Gray => "Gray",
        }
    }

    pub fn xmp_value(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            other => Some(other.display_name()),
        }
    }

    pub fn from_xmp(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "red" | "winner" | "select" => Self::Red,
            "orange" => Self::Orange,
            "yellow" | "second" => Self::Yellow,
            "green" | "approved" => Self::Green,
            "cyan" | "teal" | "aqua" => Self::Cyan,
            "blue" | "review" => Self::Blue,
            "purple" | "magenta" | "to do" => Self::Purple,
            "pink" | "rose" => Self::Pink,
            "gray" | "grey" => Self::Gray,
            _ => Self::None,
        }
    }

    /// UI display RGB color matching macOS / Aagedal Photo Agent palette.
    pub fn rgb_hex(self) -> u32 {
        match self {
            Self::None => 0x52525b,
            Self::Red => 0xe5484d,
            Self::Orange => 0xf76b15,
            Self::Yellow => 0xeab308,
            Self::Green => 0x30a46c,
            Self::Cyan => 0x2ec4b6,
            Self::Blue => 0x3b82f6,
            Self::Purple => 0x9b5de5,
            Self::Pink => 0xec4899,
            Self::Gray => 0x71717a,
        }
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

/// Complete IPTC Core + IPTC Extension + XMP descriptive metadata for a photo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhotoMetadata {
    pub title: String,
    pub headline: String,
    pub description: String,
    pub keywords: Vec<String>,
    pub person_shown: Vec<String>,
    pub creators: Vec<String>,
    pub copyright: String,
    pub rights_usage_terms: String,
    pub credit: String,
    pub source: String,
    pub contact: CreatorContactInfo,
    pub location_created: LocationInfo,
    pub location_shown: LocationInfo,
    pub digital_source_type: DigitalSourceType,
    pub rating: u8,
    pub rejected: bool,
    pub color_label: ColorLabel,
    pub gps_latitude: Option<f64>,
    pub gps_longitude: Option<f64>,
    pub date_created: Option<String>,
    // Additional IPTC Core + Extension fields (matching SwiftUI Aagedal Photo Agent)
    pub instructions: String,
    pub job_id: String,
    pub caption_writer: String,
    pub creator_job_title: String,
    pub event: String,
    pub intellectual_genre: String,
    pub scene: Vec<String>,
    pub subject_code: Vec<String>,
    pub organisation_in_image: Vec<String>,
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
            || !self.title.trim().is_empty()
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
            || !self.instructions.trim().is_empty()
            || !self.job_id.trim().is_empty()
            || !self.caption_writer.trim().is_empty()
            || !self.creator_job_title.trim().is_empty()
            || !self.event.trim().is_empty()
            || !self.intellectual_genre.trim().is_empty()
            || !self.scene.is_empty()
            || !self.subject_code.is_empty()
            || !self.organisation_in_image.is_empty()
            || !self.web_statement.trim().is_empty()
            || !self.alt_text.trim().is_empty()
            || self.digital_source_type != DigitalSourceType::None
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
        if !overlay.headline.is_empty() {
            self.headline = overlay.headline.clone();
        }
        if !overlay.description.is_empty() {
            self.description = overlay.description.clone();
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
        if overlay.date_created.is_some() {
            self.date_created = overlay.date_created.clone();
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

    pub fn matches_search(&self, file_name: &str, query: &str) -> bool {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return true;
        }
        if file_name.to_ascii_lowercase().contains(&q)
            || self.headline.to_ascii_lowercase().contains(&q)
            || self.description.to_ascii_lowercase().contains(&q)
            || self.title.to_ascii_lowercase().contains(&q)
            || self.copyright.to_ascii_lowercase().contains(&q)
            || self.credit.to_ascii_lowercase().contains(&q)
            || self.source.to_ascii_lowercase().contains(&q)
            || self.event.to_ascii_lowercase().contains(&q)
            || self.job_id.to_ascii_lowercase().contains(&q)
            || self.instructions.to_ascii_lowercase().contains(&q)
            || self.location_created.city.to_ascii_lowercase().contains(&q)
            || self
                .location_created
                .sublocation
                .to_ascii_lowercase()
                .contains(&q)
            || self
                .location_created
                .country
                .to_ascii_lowercase()
                .contains(&q)
            || self.location_shown.city.to_ascii_lowercase().contains(&q)
        {
            return true;
        }
        if self
            .keywords
            .iter()
            .any(|k| k.to_ascii_lowercase().contains(&q))
        {
            return true;
        }
        if self
            .person_shown
            .iter()
            .any(|p| p.to_ascii_lowercase().contains(&q))
        {
            return true;
        }
        if self
            .creators
            .iter()
            .any(|c| c.to_ascii_lowercase().contains(&q))
        {
            return true;
        }
        if self
            .organisation_in_image
            .iter()
            .any(|o| o.to_ascii_lowercase().contains(&q))
        {
            return true;
        }
        false
    }
}

/// Technical camera & file metadata displayed in the left sidebar (matching the SwiftUI inspector).
#[derive(Debug, Clone, Default)]
pub struct TechnicalMeta {
    pub camera: Option<String>,
    pub serial_number: Option<String>,
    pub lens: Option<String>,
    pub captured: Option<String>,
    pub modified: Option<String>,
    pub focal_length: Option<String>,
    pub aperture: Option<String>,
    pub shutter: Option<String>,
    pub iso: Option<u32>,
    pub white_balance: Option<String>,
    pub width: u32,
    pub height: u32,
    pub bit_depth: Option<u8>,
    pub color_space: Option<String>,
    pub file_size_bytes: u64,
    pub orientation: u16,
    pub gps_latitude: Option<f64>,
    pub gps_longitude: Option<f64>,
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
}

/// Everything read from an image file + sidecar in one pass.
#[derive(Debug, Clone, Default)]
pub struct MetadataBundle {
    pub metadata: PhotoMetadata,
    pub technical: TechnicalMeta,
    pub edits: Option<EditSettings>,
}
