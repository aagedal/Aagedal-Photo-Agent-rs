//! The editorial fields as Metadata Review and the inspector show them as one line of text, and
//! how that text goes back into the metadata (SwiftUI `MetadataFieldID.reviewTextValue`,
//! `setReviewTextValue`, `setRepeatableValues`), plus the editorial rules SwiftUI's default
//! validation profile always applies (`MetadataValidationProfile.currentRequirements`).

use crate::metadata::{CvTerm, PhotoMetadata};
use crate::templates::MetadataFieldId;

const MEDIA_TOPIC_SCHEME: &str = "http://cv.iptc.org/newscodes/mediatopic/";
const GENRE_SCHEME: &str = "http://cv.iptc.org/newscodes/genre/";
const SCENE_SCHEME: &str = "http://cv.iptc.org/newscodes/scene/";
const SUBJECT_SCHEME: &str = "http://cv.iptc.org/newscodes/subjectcode/";

/// IPTC Scene NewsCodes (SwiftUI `IPTCSceneCode.all`, the 2025.1 editorial baseline).
pub const SCENE_CODES: [(&str, &str); 24] = [
    ("010100", "Headshot"),
    ("010200", "Half-length"),
    ("010300", "Full-length"),
    ("010400", "Profile"),
    ("010500", "Rear view"),
    ("010600", "Single"),
    ("010700", "Couple"),
    ("010800", "Two"),
    ("010900", "Group"),
    ("011000", "General view"),
    ("011100", "Panoramic view"),
    ("011200", "Aerial view"),
    ("011300", "Under-water"),
    ("011400", "Night scene"),
    ("011500", "Satellite"),
    ("011600", "Exterior view"),
    ("011700", "Interior view"),
    ("011800", "Close-up"),
    ("011900", "Action"),
    ("012000", "Performing"),
    ("012100", "Posing"),
    ("012200", "Symbolic"),
    ("012300", "Off-beat"),
    ("012400", "Movie scene"),
];

/// Current ISO 3166-1 alpha-3 codes (SwiftUI `ISO3166Country.all`; XKX, ANT and SCG excluded).
const ISO_ALPHA3: &str = "AND ARE AFG ATG AIA ALB ARM AGO ATA ARG ASM AUT AUS ABW ALA AZE \
BIH BRB BGD BEL BFA BGR BHR BDI BEN BLM BMU BRN BOL BES BRA BHS BTN BVT BWA BLR BLZ \
CAN CCK COD CAF COG CHE CIV COK CHL CMR CHN COL CRI CUB CPV CUW CXR CYP CZE \
DEU DJI DNK DMA DOM DZA ECU EST EGY ESH ERI ESP ETH FIN FJI FLK FSM FRO FRA \
GAB GBR GRD GEO GUF GGY GHA GIB GRL GMB GIN GLP GNQ GRC SGS GTM GUM GNB GUY \
HKG HMD HND HRV HTI HUN IDN IRL ISR IMN IND IOT IRQ IRN ISL ITA JEY JAM JOR JPN \
KEN KGZ KHM KIR COM KNA PRK KOR KWT CYM KAZ LAO LBN LCA LIE LKA LBR LSO LTU LUX LVA LBY \
MAR MCO MDA MNE MAF MDG MHL MKD MLI MMR MNG MAC MNP MTQ MRT MSR MLT MUS MDV MWI MEX MYS MOZ \
NAM NCL NER NFK NGA NIC NLD NOR NPL NRU NIU NZL OMN PAN PER PYF PNG PHL PAK POL SPM PCN PRI PSE PRT PLW PRY \
QAT REU ROU SRB RUS RWA SAU SLB SYC SDN SWE SGP SHN SVN SJM SVK SLE SMR SEN SOM SUR SSD STP SLV SXM SYR SWZ \
TCA TCD ATF TGO THA TJK TKL TLS TKM TUN TON TUR TTO TUV TWN TZA UKR UGA UMI USA URY UZB \
VAT VCT VEN VGB VIR VNM VUT WLF WSM YEM MYT ZAF ZMB ZWE";

pub fn is_iso_alpha3(code: &str) -> bool {
    ISO_ALPHA3.split_whitespace().any(|c| c == code)
}

fn without_prefix<'a>(value: &'a str, prefixes: &[&str]) -> &'a str {
    prefixes.iter().find_map(|p| value.strip_prefix(p)).unwrap_or(value)
}

fn all_digits(value: &str, count: usize) -> bool {
    value.len() == count && value.bytes().all(|b| b.is_ascii_digit())
}

/// SwiftUI `IPTCSceneCode.normalizedValue`: URI and QCode forms become the six-digit code;
/// anything else stays as typed so validation can report it.
pub fn normalized_scene_code(raw: &str) -> String {
    let value = raw.trim();
    let candidate = without_prefix(value, &[SCENE_SCHEME, "https://cv.iptc.org/newscodes/scene/", "scn:"]);
    if all_digits(candidate, 6) { candidate.to_string() } else { value.to_string() }
}

/// SwiftUI `IPTCSceneCode.normalizedEditorValue`: a "010200 — Half-length" label becomes its code.
fn scene_code_from_editor(raw: &str) -> String {
    let value = raw.trim();
    SCENE_CODES
        .iter()
        .find(|(code, name)| format!("{code} — {name}") == value)
        .map(|(code, _)| code.to_string())
        .unwrap_or_else(|| normalized_scene_code(value))
}

/// SwiftUI `IPTCSubjectCode.normalizedValue`.
fn normalized_subject_code(raw: &str) -> String {
    let value = raw.trim();
    let candidate = if let Some(rest) = value.strip_prefix("IPTC:") {
        rest.split(':').next().unwrap_or(value)
    } else {
        without_prefix(value, &[SUBJECT_SCHEME, "https://cv.iptc.org/newscodes/subjectcode/", "subj:"])
    };
    if all_digits(candidate, 8) { candidate.to_string() } else { value.to_string() }
}

/// SwiftUI `IPTCControlledVocabularyTerm.isURI`: a scheme and no whitespace.
fn is_uri(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    !value.chars().any(char::is_whitespace)
        && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn media_topic_term(raw: &str) -> Option<CvTerm> {
    let value = raw.trim();
    let code = without_prefix(value, &[MEDIA_TOPIC_SCHEME, "https://cv.iptc.org/newscodes/mediatopic/", "medtop:"]);
    all_digits(code, 8).then(|| CvTerm {
        cv_id: MEDIA_TOPIC_SCHEME.to_string(),
        cv_term_id: format!("{MEDIA_TOPIC_SCHEME}{code}"),
        ..CvTerm::default()
    })
}

fn genre_term(raw: &str) -> Option<CvTerm> {
    let value = raw.trim();
    let code = without_prefix(value, &[GENRE_SCHEME, "https://cv.iptc.org/newscodes/genre/", "genre:"]);
    (!code.is_empty() && !code.contains(|c: char| c.is_whitespace() || c == '/')).then(|| CvTerm {
        cv_id: GENRE_SCHEME.to_string(),
        cv_term_id: format!("{GENRE_SCHEME}{code}"),
        ..CvTerm::default()
    })
}

/// SwiftUI `editorValue`: a Media Topic shows its eight-digit code, anything else its identifier.
fn media_topic_text(term: &CvTerm) -> String {
    term.cv_term_id
        .strip_prefix(MEDIA_TOPIC_SCHEME)
        .filter(|code| term.cv_id == MEDIA_TOPIC_SCHEME && all_digits(code, 8))
        .unwrap_or(&term.cv_term_id)
        .to_string()
}

/// SwiftUI `genreCode ?? termIdentifier`.
fn genre_text(term: &CvTerm) -> String {
    term.cv_term_id
        .strip_prefix(GENRE_SCHEME)
        .filter(|code| term.cv_id == GENRE_SCHEME && !code.is_empty())
        .unwrap_or(&term.cv_term_id)
        .to_string()
}

/// Terms typed as text: an existing term is kept as it is (name and all), a NewsCode or QCode
/// becomes a term of its scheme, any other URI a generic term; the rest is dropped.
fn terms_from_text(text: &str, existing: &[CvTerm], parse: fn(&str) -> Option<CvTerm>, shown: fn(&CvTerm) -> String) -> Vec<CvTerm> {
    let mut out: Vec<CvTerm> = Vec::new();
    for value in split_values(text, &[',', ';']) {
        let term = existing
            .iter()
            .find(|t| t.cv_term_id == value || shown(t) == value)
            .cloned()
            .or_else(|| {
                parse(&value).map(|parsed| {
                    existing.iter().find(|t| t.cv_term_id == parsed.cv_term_id).cloned().unwrap_or(parsed)
                })
            })
            .or_else(|| is_uri(&value).then(|| CvTerm { cv_term_id: value.clone(), ..CvTerm::default() }));
        if let Some(term) = term
            && !out.iter().any(|t| t.cv_term_id == term.cv_term_id)
        {
            out.push(term);
        }
    }
    out
}

/// Trimmed, non-empty, de-duplicated values split on any of `separators`.
fn split_values(text: &str, separators: &[char]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split(|c| separators.contains(&c)) {
        let value = part.trim();
        if !value.is_empty() && !out.iter().any(|v| v == value) {
            out.push(value.to_string());
        }
    }
    out
}

/// The text a review cell shows for `field` (SwiftUI `reviewTextValue`): person and organisation
/// names are joined with "; " because a name can hold a comma ("Støre, Jonas Gahr").
pub fn review_text(field: MetadataFieldId, meta: &PhotoMetadata) -> String {
    use MetadataFieldId as F;
    match field {
        F::Headline => meta.headline.clone(),
        F::Description => meta.description.clone(),
        F::ExtendedDescription => meta.extended_description.clone(),
        F::Keywords => meta.keywords.join(", "),
        F::PersonShown => meta.person_shown.join("; "),
        F::OrganisationShownName => meta.organisation_in_image.join("; "),
        F::OrganisationShownCode => meta.organisation_in_image_code.join(", "),
        F::Urgency => meta.urgency.map(|u| u.to_string()).unwrap_or_default(),
        F::SceneCode => meta.scene.join(", "),
        F::SubjectCode => meta.subject_code.join(", "),
        F::MediaTopic => meta.media_topics.iter().map(media_topic_text).collect::<Vec<_>>().join(", "),
        F::Genre => meta.genres.iter().map(genre_text).collect::<Vec<_>>().join(", "),
        F::Creator => meta.creators_semicolon(),
        F::CreatorJobTitle => meta.creator_job_title.clone(),
        F::DescriptionWriter => meta.caption_writer.clone(),
        F::Credit => meta.credit.clone(),
        F::Copyright => meta.copyright.clone(),
        F::RightsUsageTerms => meta.rights_usage_terms.clone(),
        F::WebStatementOfRights => meta.web_statement.clone(),
        F::DigitalImageGuid => meta.digital_image_guid.clone(),
        F::ImageSupplierImageId => meta.image_supplier_image_id.clone(),
        // Readable names rather than SwiftUI's JSON: the cell edits the first supplier's name.
        F::ImageSupplier => meta
            .image_suppliers
            .iter()
            .map(|s| s.name.trim())
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join("; "),
        F::JobId => meta.job_id.clone(),
        F::DateCreated => meta.date_created.clone().unwrap_or_default(),
        F::City => meta.location_created.city.clone(),
        F::Sublocation => meta.location_created.sublocation.clone(),
        F::ProvinceState => meta.location_created.state.clone(),
        F::Country => meta.location_created.country.clone(),
        F::CountryCode => meta.location_created.country_code.clone(),
        F::Event => meta.event.clone(),
        F::Instructions => meta.instructions.clone(),
        F::Source => meta.source.clone(),
    }
}

/// Puts the text of one of the vocabulary list fields back (SwiftUI `setRepeatableValues`):
/// organisation codes split on ",", Scene, Subject, Media Topic and Genre on "," or ";".
/// Unchanged text keeps every stored value exactly as it was.
pub fn set_list_text(field: MetadataFieldId, text: &str, meta: &mut PhotoMetadata) {
    use MetadataFieldId as F;
    if review_text(field, meta) == text {
        return;
    }
    match field {
        F::OrganisationShownCode => meta.organisation_in_image_code = split_values(text, &[',']),
        F::SceneCode => {
            let mut codes: Vec<String> = Vec::new();
            for code in split_values(text, &[',', ';']).iter().map(|v| scene_code_from_editor(v)) {
                if !code.is_empty() && !codes.contains(&code) {
                    codes.push(code);
                }
            }
            meta.scene = codes;
        }
        F::SubjectCode => {
            let existing = meta.subject_code.clone();
            let mut codes: Vec<String> = Vec::new();
            for value in split_values(text, &[',', ';']) {
                let code = normalized_subject_code(&value);
                if (all_digits(&code, 8) || existing.contains(&value)) && !codes.contains(&code) {
                    codes.push(code);
                }
            }
            meta.subject_code = codes;
        }
        F::MediaTopic => {
            meta.media_topics = terms_from_text(text, &meta.media_topics, media_topic_term, media_topic_text);
        }
        F::Genre => meta.genres = terms_from_text(text, &meta.genres, genre_term, genre_text),
        _ => {}
    }
}

/// One of SwiftUI's always-on editorial rules failing for the text of `field`: the message and
/// its technical detail (both shown under the cell, as a blocker).
pub fn editorial_issue(field: MetadataFieldId, text: &str) -> Option<(String, String)> {
    use MetadataFieldId as F;
    let rejected = |count: usize, message: &str| {
        (count > 0).then(|| (message.to_string(), tr!("Rejected canonical value count: %lld.", count)))
    };
    match field {
        F::CountryCode => {
            let value = text.trim();
            let bad = usize::from(!value.is_empty() && !is_iso_alpha3(value));
            rejected(bad, tr!("Country Code must be a current ISO 3166-1 alpha-3 code."))
        }
        F::Urgency => {
            let value = text.trim();
            let bad = usize::from(!value.is_empty() && !matches!(value, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8"));
            rejected(bad, tr!("Urgency must be a value from 1 (most urgent) through 8 (least urgent)."))
        }
        F::SceneCode => {
            let bad = split_values(text, &[',', ';'])
                .iter()
                .filter(|v| {
                    let code = normalized_scene_code(v);
                    !SCENE_CODES.iter().any(|(c, _)| *c == code)
                })
                .count();
            rejected(bad, tr!("Scene Code must be a current six-digit IPTC Scene NewsCode."))
        }
        F::WebStatementOfRights => {
            let value = text.trim();
            let lower = value.to_ascii_lowercase();
            let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"));
            let valid = value.is_empty() || rest.is_some_and(|r| !r.is_empty() && !r.chars().any(char::is_whitespace));
            (!valid).then(|| {
                (
                    tr!("Web Statement of Rights must be an HTTP or HTTPS URL.").to_string(),
                    tr!("Value does not match the configured expression.").to_string(),
                )
            })
        }
        _ => None,
    }
}

/// SwiftUI `reviewNameListHint`: a reminder under a name cell holding a comma but no semicolon.
pub fn name_list_hint(field: MetadataFieldId, text: &str) -> Option<&'static str> {
    if !text.contains(',') || text.contains(';') {
        return None;
    }
    match field {
        MetadataFieldId::PersonShown => Some(tr!("Commas stay inside one name. Separate people with ;")),
        MetadataFieldId::OrganisationShownName => Some(tr!("Commas stay inside one name. Separate organisations with ;")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocabulary_text_round_trips_and_keeps_existing_terms() {
        let mut meta = PhotoMetadata::default();
        set_list_text(MetadataFieldId::MediaTopic, "medtop:20000523; 11000000", &mut meta);
        assert_eq!(meta.media_topics.len(), 2);
        assert_eq!(meta.media_topics[0].cv_term_id, format!("{MEDIA_TOPIC_SCHEME}20000523"));
        assert_eq!(review_text(MetadataFieldId::MediaTopic, &meta), "20000523, 11000000");
        // A named term survives an edit that keeps it.
        meta.media_topics[0].cv_term_name = "climate change".into();
        set_list_text(MetadataFieldId::MediaTopic, "20000523", &mut meta);
        assert_eq!(meta.media_topics.len(), 1);
        assert_eq!(meta.media_topics[0].cv_term_name, "climate change");

        set_list_text(MetadataFieldId::Genre, "Interview, genre:Feature, not a uri", &mut meta);
        assert_eq!(review_text(MetadataFieldId::Genre, &meta), "Interview, Feature");

        set_list_text(MetadataFieldId::SceneCode, "scn:010200, 011800 — Close-up, 999", &mut meta);
        assert_eq!(meta.scene, ["010200", "011800", "999"]);
        set_list_text(MetadataFieldId::SubjectCode, "subj:15054000; IPTC:04000000:::, bogus", &mut meta);
        assert_eq!(meta.subject_code, ["15054000", "04000000"]);
        set_list_text(MetadataFieldId::OrganisationShownCode, "NO-1, NO-2, NO-1", &mut meta);
        assert_eq!(meta.organisation_in_image_code, ["NO-1", "NO-2"]);
    }

    #[test]
    fn editorial_rules_use_swiftui_wording() {
        assert_eq!(editorial_issue(MetadataFieldId::CountryCode, "NOR"), None);
        assert_eq!(editorial_issue(MetadataFieldId::CountryCode, ""), None);
        let (message, detail) = editorial_issue(MetadataFieldId::CountryCode, "NO").unwrap();
        assert_eq!(message, "Country Code must be a current ISO 3166-1 alpha-3 code.");
        assert_eq!(detail, "Rejected canonical value count: 1.");
        assert!(editorial_issue(MetadataFieldId::Urgency, "9").is_some());
        assert_eq!(editorial_issue(MetadataFieldId::Urgency, "8"), None);
        let (_, detail) = editorial_issue(MetadataFieldId::SceneCode, "010200, 999, abc").unwrap();
        assert_eq!(detail, "Rejected canonical value count: 2.");
        assert_eq!(editorial_issue(MetadataFieldId::WebStatementOfRights, "HTTPS://example.com/r"), None);
        assert!(editorial_issue(MetadataFieldId::WebStatementOfRights, "example.com").is_some());
        assert!(is_iso_alpha3("ZWE") && !is_iso_alpha3("XKX"));
        assert_eq!(ISO_ALPHA3.split_whitespace().count(), 249);
    }

    #[test]
    fn name_hints_only_for_comma_lists_without_semicolons() {
        assert!(name_list_hint(MetadataFieldId::PersonShown, "Støre, Jonas Gahr").is_some());
        assert!(name_list_hint(MetadataFieldId::PersonShown, "Støre, Jonas Gahr; Ola").is_none());
        assert!(name_list_hint(MetadataFieldId::Keywords, "a, b").is_none());
    }
}
