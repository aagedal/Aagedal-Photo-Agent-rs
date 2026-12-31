//! SwiftUI's `IPTCMetadata` JSON (the `metadata` object in `.photo_metadata/*.meta.json`) and
//! its history entries, mapped to and from [`PhotoMetadata`].
//!
//! Field names follow `IPTCMetadata.CodingKeys` (Models/IPTCMetadata.swift). SwiftUI's `title`
//! is the editorial Headline; `localizedTitles` is `dc:title`.
//!
//! Writing merges into the existing object: a key is rewritten only when this app's value differs
//! from what it reads out of that key, so values it models more coarsely (several contact emails,
//! a Digital Source Type it doesn't know) survive untouched, as do keys it doesn't model at all
//! (`captureDate`, future keys). A rewritten location list keeps each entry's unmodeled keys
//! (`identifiers`, `name`, `worldRegion`, coordinates), like the XMP writer.
//!
//! `locationsCreated` is the structured list ([`PhotoMetadata::locations_created`]); `city`,
//! `provinceState`, … are the legacy fields ([`PhotoMetadata::location_created`]). SwiftUI never
//! falls back between them, so neither does this module.

use serde_json::{Map, Value, json};

use crate::metadata::{
    ColorLabel, CreatorContactInfo, CvTerm, DigitalSourceType, ImageSupplier, LocalizedText,
    LocationInfo, PhotoMetadata,
};

const DST_SCHEME: &str = "http://cv.iptc.org/newscodes/digitalsourcetype/";
const MEDIA_TOPIC_SCHEME: &str = "http://cv.iptc.org/newscodes/mediatopic/";
const GENRE_SCHEME: &str = "http://cv.iptc.org/newscodes/genre/";

/// SwiftUI `DigitalSourceType` raw values. Anything else would make SwiftUI reject the record.
const SWIFT_DST_CODES: &[&str] = &[
    "digitalCapture",
    "computationalCapture",
    "negativeFilm",
    "positiveFilm",
    "print",
    "humanEdits",
    "compositeWithTrainedAlgorithmicMedia",
    "algorithmicallyEnhanced",
    "digitalCreation",
    "dataDrivenMedia",
    "trainedAlgorithmicMedia",
    "algorithmicMedia",
    "screenCapture",
    "virtualRecording",
    "composite",
    "compositeCapture",
    "compositeSynthetic",
];

/// The `IPTCMetadata` keys this module reads and writes.
const MANAGED_KEYS: &[&str] = &[
    "title",
    "localizedTitles",
    "description",
    "extendedDescription",
    "keywords",
    "personShown",
    "organisationsShownNames",
    "organisationsShownCodes",
    "digitalSourceType",
    "urgency",
    "sceneCodes",
    "subjectCodes",
    "mediaTopics",
    "genres",
    "creators",
    "creator",
    "creatorJobTitle",
    "descriptionWriter",
    "credit",
    "copyright",
    "rightsUsageTerms",
    "webStatementOfRights",
    "digitalImageGUID",
    "imageSupplierImageID",
    "imageSuppliers",
    "jobId",
    "dateCreated",
    "city",
    "sublocation",
    "provinceState",
    "country",
    "countryCode",
    "event",
    "instructions",
    "source",
    "creatorContactInfo",
    "locationsCreated",
    "locationsShown",
    "latitude",
    "longitude",
    "rating",
    "label",
];

/// Arrays SwiftUI always encodes (its decoder treats them as optional, but keep the shape).
const ALWAYS_ENCODED_ARRAYS: &[&str] = &[
    "keywords",
    "personShown",
    "organisationsShownNames",
    "organisationsShownCodes",
    "sceneCodes",
    "subjectCodes",
    "mediaTopics",
    "genres",
    "creators",
    "imageSuppliers",
    "locationsCreated",
    "locationsShown",
];

/// `base` with every field SwiftUI's record models replaced by the record's value. Fields the
/// record has no key for are SwiftUI's `nil` (empty here); fields SwiftUI doesn't model at all
/// (alt text, intellectual genre, altitude) keep `base`'s value.
pub fn apply(record: &Value, base: &PhotoMetadata) -> PhotoMetadata {
    let empty = Map::new();
    let obj = record.as_object().unwrap_or(&empty);
    let s = |key: &str| obj.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let list = |key: &str| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for v in obj.get(key).and_then(Value::as_array).into_iter().flatten() {
            if let Some(v) = v.as_str()
                && !out.iter().any(|o| o == v)
            {
                out.push(v.to_string());
            }
        }
        out
    };

    let mut m = base.clone();
    m.headline = s("title");
    m.localized_titles = obj
        .get("localizedTitles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some(LocalizedText {
                language: t.get("languageTag")?.as_str()?.to_string(),
                value: t.get("value")?.as_str()?.to_string(),
            })
        })
        .collect();
    m.title = m
        .localized_titles
        .iter()
        .find(|t| t.language.eq_ignore_ascii_case("x-default"))
        .or(m.localized_titles.first())
        .map(|t| t.value.clone())
        .unwrap_or_default();
    m.description = s("description");
    m.extended_description = s("extendedDescription");
    m.keywords = list("keywords");
    m.person_shown = list("personShown");
    m.organisation_in_image = list("organisationsShownNames");
    m.organisation_in_image_code = list("organisationsShownCodes");
    m.digital_source_type = obj
        .get("digitalSourceType")
        .and_then(Value::as_str)
        .map(|code| DigitalSourceType::from_uri_or_label(&format!("{DST_SCHEME}{code}")))
        .unwrap_or_default();
    m.urgency = obj
        .get("urgency")
        .and_then(Value::as_i64)
        .and_then(|u| u8::try_from(u).ok());
    m.scene = list("sceneCodes");
    m.subject_code = list("subjectCodes");
    m.media_topics = terms(obj.get("mediaTopics"));
    m.genres = terms(obj.get("genres"));
    m.creators = match obj.get("creators").and_then(Value::as_array) {
        Some(_) => list("creators"),
        None => obj
            .get("creator")
            .and_then(Value::as_str)
            .map(|c| vec![c.to_string()])
            .unwrap_or_default(),
    };
    m.creator_job_title = s("creatorJobTitle");
    m.caption_writer = s("descriptionWriter");
    m.credit = s("credit");
    m.copyright = s("copyright");
    m.rights_usage_terms = s("rightsUsageTerms");
    m.web_statement = s("webStatementOfRights");
    m.digital_image_guid = s("digitalImageGUID");
    m.image_supplier_image_id = s("imageSupplierImageID");
    m.image_suppliers = obj
        .get("imageSuppliers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|v| ImageSupplier {
            name: v.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
            id: v.get("identifier").and_then(Value::as_str).unwrap_or("").to_string(),
        })
        .filter(|s| !s.name.is_empty() || !s.id.is_empty())
        .collect();
    m.job_id = s("jobId");
    m.date_created = obj
        .get("dateCreated")
        .and_then(Value::as_str)
        .map(str::to_string);
    m.location_created = LocationInfo {
        sublocation: s("sublocation"),
        city: s("city"),
        state: s("provinceState"),
        country: s("country"),
        country_code: s("countryCode"),
    };
    m.event = s("event");
    m.instructions = s("instructions");
    m.source = s("source");
    m.contact = obj
        .get("creatorContactInfo")
        .map(contact_from)
        .unwrap_or_default();
    m.locations_created = locations_from(obj.get("locationsCreated"));
    let mut shown = locations_from(obj.get("locationsShown"));
    m.location_shown = if shown.is_empty() { LocationInfo::default() } else { shown.remove(0) };
    m.extra_locations_shown = shown;
    m.gps_latitude = obj.get("latitude").and_then(Value::as_f64);
    m.gps_longitude = obj.get("longitude").and_then(Value::as_f64);
    let rating = obj.get("rating").and_then(Value::as_i64);
    m.rejected = rating.is_some_and(|r| r < 0);
    m.rating = rating.map(|r| r.clamp(0, 5) as u8).unwrap_or(0);
    m.color_label = obj
        .get("label")
        .and_then(Value::as_str)
        .map(ColorLabel::from_xmp)
        .unwrap_or(ColorLabel::None);
    m
}

/// The record for `meta`, merged into `existing` (see the module docs).
pub fn to_record(meta: &PhotoMetadata, existing: Option<&Value>) -> Value {
    let mut obj = existing.and_then(Value::as_object).cloned().unwrap_or_default();
    let as_read = apply(&Value::Object(obj.clone()), meta);
    for key in MANAGED_KEYS {
        let new = encode(key, meta);
        if obj.contains_key(*key) && new == encode(key, &as_read) {
            continue;
        }
        let new = match *key {
            "locationsCreated" => Some(merged_locations(
                obj.get(*key),
                &meta.non_empty_locations_created(),
            )),
            "locationsShown" => Some(merged_locations(obj.get(*key), &meta.all_locations_shown())),
            _ => new,
        };
        match new {
            Some(v) => {
                obj.insert(key.to_string(), v);
            }
            None => {
                obj.remove(*key);
            }
        }
    }
    for key in ALWAYS_ENCODED_ARRAYS {
        obj.entry(key.to_string()).or_insert_with(|| json!([]));
    }
    Value::Object(obj)
}

fn non_empty(s: &str) -> Option<Value> {
    (!s.is_empty()).then(|| Value::String(s.to_string()))
}

fn strings(values: &[String]) -> Option<Value> {
    Some(Value::Array(values.iter().map(|v| Value::String(v.clone())).collect()))
}

/// SwiftUI's encoding of one key, `None` when it would be absent.
fn encode(key: &str, m: &PhotoMetadata) -> Option<Value> {
    match key {
        "title" => non_empty(&m.headline),
        "localizedTitles" => {
            let entries = localized_titles(m);
            (!entries.is_empty()).then(|| {
                Value::Array(
                    entries
                        .into_iter()
                        .map(|t| json!({"languageTag": t.language, "value": t.value}))
                        .collect(),
                )
            })
        }
        "description" => non_empty(&m.description),
        "extendedDescription" => non_empty(&m.extended_description),
        "keywords" => strings(&m.keywords),
        "personShown" => strings(&m.person_shown),
        "organisationsShownNames" => strings(&m.organisation_in_image),
        "organisationsShownCodes" => strings(&m.organisation_in_image_code),
        "digitalSourceType" => m
            .digital_source_type
            .uri()
            .and_then(|uri| uri.strip_prefix(DST_SCHEME))
            .filter(|code| SWIFT_DST_CODES.contains(code))
            .map(|code| Value::String(code.to_string())),
        "urgency" => m.urgency.map(|u| json!(u)),
        "sceneCodes" => strings(&m.scene),
        "subjectCodes" => strings(&m.subject_code),
        "mediaTopics" => Some(encode_terms(&m.media_topics, MEDIA_TOPIC_SCHEME)),
        "genres" => Some(encode_terms(&m.genres, GENRE_SCHEME)),
        "creators" => strings(&m.creators),
        "creator" => m.creators.first().map(|c| Value::String(c.clone())),
        "creatorJobTitle" => non_empty(&m.creator_job_title),
        "descriptionWriter" => non_empty(&m.caption_writer),
        "credit" => non_empty(&m.credit),
        "copyright" => non_empty(&m.copyright),
        "rightsUsageTerms" => non_empty(&m.rights_usage_terms),
        "webStatementOfRights" => non_empty(&m.web_statement),
        "digitalImageGUID" => non_empty(&m.digital_image_guid),
        "imageSupplierImageID" => non_empty(&m.image_supplier_image_id),
        "imageSuppliers" => Some(Value::Array(
            m.image_suppliers
                .iter()
                .map(|s| {
                    let mut o = Map::new();
                    if !s.id.is_empty() {
                        o.insert("identifier".into(), Value::String(s.id.clone()));
                    }
                    if !s.name.is_empty() {
                        o.insert("name".into(), Value::String(s.name.clone()));
                    }
                    Value::Object(o)
                })
                .collect(),
        )),
        "jobId" => non_empty(&m.job_id),
        "dateCreated" => m.date_created.as_deref().and_then(non_empty),
        "city" => non_empty(&m.location_created.city),
        "sublocation" => non_empty(&m.location_created.sublocation),
        "provinceState" => non_empty(&m.location_created.state),
        "country" => non_empty(&m.location_created.country),
        "countryCode" => non_empty(&m.location_created.country_code),
        "event" => non_empty(&m.event),
        "instructions" => non_empty(&m.instructions),
        "source" => non_empty(&m.source),
        "creatorContactInfo" => (!m.contact.is_empty()).then(|| contact_to(&m.contact)),
        "locationsCreated" => Some(Value::Array(
            m.non_empty_locations_created().into_iter().map(location_to).collect(),
        )),
        "locationsShown" => Some(Value::Array(
            m.all_locations_shown().into_iter().map(location_to).collect(),
        )),
        "latitude" => m.gps_latitude.map(|v| json!(v)),
        "longitude" => m.gps_longitude.map(|v| json!(v)),
        "rating" => {
            if m.rejected {
                Some(json!(-1))
            } else {
                (m.rating > 0).then(|| json!(m.rating.min(5)))
            }
        }
        "label" => m.color_label.xmp_value().map(|l| Value::String(l.to_string())),
        _ => None,
    }
}

/// `dc:title` entries as the XMP writer emits them (x-default synced to `title`).
fn localized_titles(m: &PhotoMetadata) -> Vec<LocalizedText> {
    let mut entries: Vec<LocalizedText> = m
        .localized_titles
        .iter()
        .filter(|t| !t.value.trim().is_empty())
        .cloned()
        .collect();
    let title = m.title.trim();
    if !title.is_empty() {
        match entries
            .iter_mut()
            .find(|t| t.language.eq_ignore_ascii_case("x-default"))
        {
            Some(existing) => existing.value = title.to_string(),
            None => entries.insert(
                0,
                LocalizedText {
                    language: "x-default".into(),
                    value: title.to_string(),
                },
            ),
        }
    }
    entries
}

fn terms(value: Option<&Value>) -> Vec<CvTerm> {
    let field = |t: &Value, a: &str, b: &str| {
        t.get(a)
            .or_else(|| t.get(b))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| CvTerm {
            cv_id: field(t, "vocabularyIdentifier", "cvId"),
            cv_term_id: field(t, "termIdentifier", "cvTermId"),
            cv_term_name: field(t, "name", "cvTermName"),
            cv_term_refined_about: field(t, "refinedAbout", "cvTermRefinedAbout"),
        })
        .filter(|t| !t.cv_term_id.is_empty())
        .collect()
}

/// SwiftUI `IPTCControlledVocabularyTerm.isURI`: a scheme and no whitespace.
fn is_uri(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else { return false };
    !value.chars().any(char::is_whitespace)
        && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Terms SwiftUI can decode: URI-valued identifiers (a bare NewsCode gets its scheme). Terms
/// that still aren't URIs are left out; SwiftUI would reject the whole record.
fn encode_terms(terms: &[CvTerm], scheme: &str) -> Value {
    let mut out = Vec::new();
    for t in terms {
        let id = t.cv_term_id.trim();
        let (vocabulary, id) = if is_uri(id) {
            (t.cv_id.trim().to_string(), id.to_string())
        } else if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()) {
            (scheme.to_string(), format!("{scheme}{id}"))
        } else {
            continue;
        };
        let mut o = Map::new();
        if !vocabulary.is_empty() && is_uri(&vocabulary) {
            o.insert("vocabularyIdentifier".into(), Value::String(vocabulary));
        }
        o.insert("termIdentifier".into(), Value::String(id));
        if !t.cv_term_name.trim().is_empty() {
            o.insert("name".into(), Value::String(t.cv_term_name.trim().to_string()));
        }
        let refined = t.cv_term_refined_about.trim();
        if !refined.is_empty() && is_uri(refined) {
            o.insert("refinedAbout".into(), Value::String(refined.to_string()));
        }
        out.push(Value::Object(o));
    }
    Value::Array(out)
}

fn contact_from(v: &Value) -> CreatorContactInfo {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let joined = |k: &str, sep: &str| {
        v.get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(sep)
    };
    CreatorContactInfo {
        address: joined("addressLines", "\n"),
        city: s("city"),
        region: s("region"),
        postal_code: s("postalCode"),
        country: s("country"),
        email: joined("emails", ", "),
        phone: joined("phoneNumbers", ", "),
        website: joined("webURLs", ", "),
    }
}

fn contact_to(c: &CreatorContactInfo) -> Value {
    let split = |s: &str, sep: char| -> Value {
        Value::Array(
            s.split(sep)
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(|p| Value::String(p.to_string()))
                .collect(),
        )
    };
    let mut o = Map::new();
    o.insert("addressLines".into(), split(&c.address, '\n'));
    for (key, value) in [
        ("city", &c.city),
        ("region", &c.region),
        ("postalCode", &c.postal_code),
        ("country", &c.country),
    ] {
        if !value.trim().is_empty() {
            o.insert(key.into(), Value::String(value.trim().to_string()));
        }
    }
    o.insert("emails".into(), split(&c.email, ','));
    o.insert("phoneNumbers".into(), split(&c.phone, ','));
    o.insert("webURLs".into(), split(&c.website, ','));
    Value::Object(o)
}

/// The `EditorialLocation` keys this app models, with their [`LocationInfo`] fields.
fn location_fields(l: &LocationInfo) -> [(&'static str, &String); 5] {
    [
        ("sublocation", &l.sublocation),
        ("city", &l.city),
        ("provinceState", &l.state),
        ("countryName", &l.country),
        ("countryCode", &l.country_code),
    ]
}

fn location_from(l: &Value) -> LocationInfo {
    let f = |k: &str| l.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    LocationInfo {
        sublocation: f("sublocation"),
        city: f("city"),
        state: f("provinceState"),
        country: f("countryName"),
        country_code: f("countryCode"),
    }
}

fn locations_from(value: Option<&Value>) -> Vec<LocationInfo> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(location_from)
        .collect()
}

fn location_to(l: &LocationInfo) -> Value {
    let mut o = Map::new();
    o.insert("identifiers".into(), json!([]));
    write_location_fields(&mut o, l);
    Value::Object(o)
}

fn write_location_fields(o: &mut Map<String, Value>, l: &LocationInfo) {
    for (key, value) in location_fields(l) {
        if value.trim().is_empty() {
            o.remove(key);
        } else {
            o.insert(key.into(), Value::String(value.trim().to_string()));
        }
    }
}

/// `locations` as a record list that keeps the unmodeled keys (`identifiers`, `name`,
/// `worldRegion`, coordinates) of the existing entry each one replaces. Existing entries with
/// none of the modeled keys were never read, so they stay where they are.
fn merged_locations(existing: Option<&Value>, locations: &[&LocationInfo]) -> Value {
    let mut model = locations.iter().copied().filter(|l| !l.is_empty());
    let mut out = Vec::new();
    for entry in existing.and_then(Value::as_array).into_iter().flatten() {
        let Some(obj) = entry.as_object() else { continue };
        if location_from(entry).is_empty() {
            let unmodeled = obj
                .iter()
                .any(|(k, v)| !(k == "identifiers" && v.as_array().is_some_and(Vec::is_empty)));
            if unmodeled {
                out.push(entry.clone());
            }
            continue;
        }
        if let Some(loc) = model.next() {
            let mut obj = obj.clone();
            write_location_fields(&mut obj, loc);
            out.push(Value::Object(obj));
        }
    }
    out.extend(model.map(location_to));
    Value::Array(out)
}

// ---------------------------------------------------------------------------------------------
// History (SwiftUI `MetadataHistoryEntry.changes(from:to:timestamp:)`)
// ---------------------------------------------------------------------------------------------

/// `(MetadataFieldID raw value, display name)` in SwiftUI's `allCases` order.
pub(crate) const HISTORY_FIELDS: &[(&str, &str)] = &[
    ("title", "Headline"),
    ("description", "Description"),
    ("extendedDescription", "Extended Description"),
    ("keywords", "Keywords"),
    ("personShown", "Person Shown"),
    ("organisationShownName", "Organisation Shown Name"),
    ("organisationShownCode", "Organisation Shown Code"),
    ("digitalSourceType", "Digital Source Type"),
    ("urgency", "Urgency"),
    ("sceneCode", "Scene Code"),
    ("subjectCode", "Subject Code"),
    ("mediaTopic", "Media Topic"),
    ("genre", "Genre"),
    ("creator", "Creator"),
    ("creatorJobTitle", "Creator Job Title"),
    ("descriptionWriter", "Description Writer"),
    ("credit", "Credit"),
    ("copyright", "Copyright"),
    ("rightsUsageTerms", "Rights Usage Terms"),
    ("webStatementOfRights", "Web Statement of Rights"),
    ("digitalImageGUID", "Digital Image GUID"),
    ("imageSupplierImageID", "Image Supplier Image ID"),
    ("imageSupplier", "Image Supplier"),
    ("jobId", "Job ID"),
    ("dateCreated", "Date Created"),
    ("city", "City"),
    ("sublocation", "Sublocation"),
    ("provinceState", "State / Province"),
    ("country", "Country"),
    ("countryCode", "Country Code"),
    ("event", "Event"),
    ("instructions", "Instructions"),
    ("source", "Source"),
];

/// SwiftUI `MetadataFieldID.historyValue(in:)`: repeatable fields as a JSON array.
fn history_value(field: &str, m: &PhotoMetadata) -> Option<String> {
    let text = |s: &str| (!s.is_empty()).then(|| s.to_string());
    let list = |v: &[String]| (!v.is_empty()).then(|| serde_json::to_string(v).unwrap_or_default());
    let record_key = |key: &str| encode(key, m).filter(|v| v.as_array().is_none_or(|a| !a.is_empty()));
    match field {
        "title" => text(&m.headline),
        "description" => text(&m.description),
        "extendedDescription" => text(&m.extended_description),
        "keywords" => list(&m.keywords),
        "personShown" => list(&m.person_shown),
        "organisationShownName" => list(&m.organisation_in_image),
        "organisationShownCode" => list(&m.organisation_in_image_code),
        "digitalSourceType" => m.digital_source_type.uri().map(str::to_string),
        "urgency" => m.urgency.map(|u| u.to_string()),
        "sceneCode" => list(&m.scene),
        "subjectCode" => list(&m.subject_code),
        "mediaTopic" => record_key("mediaTopics").map(|v| v.to_string()),
        "genre" => record_key("genres").map(|v| v.to_string()),
        "creator" => list(&m.creators),
        "creatorJobTitle" => text(&m.creator_job_title),
        "descriptionWriter" => text(&m.caption_writer),
        "credit" => text(&m.credit),
        "copyright" => text(&m.copyright),
        "rightsUsageTerms" => text(&m.rights_usage_terms),
        "webStatementOfRights" => text(&m.web_statement),
        "digitalImageGUID" => text(&m.digital_image_guid),
        "imageSupplierImageID" => text(&m.image_supplier_image_id),
        "imageSupplier" => record_key("imageSuppliers").map(|v| v.to_string()),
        "jobId" => text(&m.job_id),
        "dateCreated" => m.date_created.as_deref().and_then(text),
        "city" => text(&m.location_created.city),
        "sublocation" => text(&m.location_created.sublocation),
        "provinceState" => text(&m.location_created.state),
        "country" => text(&m.location_created.country),
        "countryCode" => text(&m.location_created.country_code),
        "event" => text(&m.event),
        "instructions" => text(&m.instructions),
        "source" => text(&m.source),
        _ => None,
    }
}

/// SwiftUI `MetadataHistoryEntry.storage(for:oldValue:newValue:)`.
fn storage(field: &str, old: Option<&str>, new: Option<&str>) -> &'static str {
    match field {
        "digitalImageGUID" | "imageSupplierImageID" | "imageSupplier" | "jobId" => "redacted",
        "description" | "extendedDescription" | "rightsUsageTerms" | "instructions" => {
            "summarized"
        }
        _ => {
            let longest = old
                .map(|s| s.chars().count())
                .max(new.map(|s| s.chars().count()))
                .unwrap_or(0);
            if longest > 160 { "summarized" } else { "exact" }
        }
    }
}

fn summary(field: &str, value: Option<&str>) -> Option<String> {
    let value = value.filter(|v| !v.is_empty())?;
    if matches!(
        field,
        "keywords"
            | "personShown"
            | "organisationShownName"
            | "organisationShownCode"
            | "sceneCode"
            | "subjectCode"
            | "mediaTopic"
            | "genre"
    ) {
        let count = serde_json::from_str::<Vec<Value>>(value)
            .map(|v| v.len())
            .unwrap_or_else(|_| value.split(',').filter(|s| !s.is_empty()).count());
        return Some(format!("{count} value{}", if count == 1 { "" } else { "s" }));
    }
    Some(format!("{} characters", value.chars().count()))
}

fn history_entry(
    timestamp: &str,
    field_id: Option<&str>,
    field_name: &str,
    old: Option<String>,
    new: Option<String>,
    storage: &str,
) -> Value {
    let mut o = Map::new();
    o.insert("eventID".into(), Value::String(crate::metadata_sidecar::new_uuid_string()));
    o.insert("timestamp".into(), Value::String(timestamp.to_string()));
    if let Some(id) = field_id {
        o.insert("fieldID".into(), Value::String(id.to_string()));
    }
    o.insert("fieldName".into(), Value::String(field_name.to_string()));
    let (old_key, new_key) = if storage == "exact" {
        ("oldValue", "newValue")
    } else {
        ("oldValueSummary", "newValueSummary")
    };
    if let Some(v) = old {
        o.insert(old_key.into(), Value::String(v));
    }
    if let Some(v) = new {
        o.insert(new_key.into(), Value::String(v));
    }
    o.insert("valueStorage".into(), Value::String(storage.to_string()));
    Value::Object(o)
}

/// History entries for every field that differs between `previous` and `edited`.
pub fn history_changes(previous: &PhotoMetadata, edited: &PhotoMetadata, timestamp: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for (field, name) in HISTORY_FIELDS {
        let old = history_value(field, previous);
        let new = history_value(field, edited);
        if old == new {
            continue;
        }
        let storage = storage(field, old.as_deref(), new.as_deref());
        let (old, new) = match storage {
            "exact" => (old, new),
            "summarized" => (summary(field, old.as_deref()), summary(field, new.as_deref())),
            _ => (
                old.filter(|v| !v.is_empty()).map(|_| "Present (value hidden)".to_string()),
                new.filter(|v| !v.is_empty()).map(|_| "Present (value hidden)".to_string()),
            ),
        };
        out.push(history_entry(timestamp, Some(field), name, old, new, storage));
    }
    let rating = |m: &PhotoMetadata| encode("rating", m).map(|v| v.to_string());
    let label = |m: &PhotoMetadata| m.color_label.xmp_value().map(str::to_string);
    for (name, old, new) in [
        ("Rating", rating(previous), rating(edited)),
        ("Label", label(previous), label(edited)),
    ] {
        if old != new {
            out.push(history_entry(timestamp, None, name, old, new, "exact"));
        }
    }
    let hidden = |present: bool| present.then(|| "Present (value hidden)".to_string());
    for (name, old, new) in [
        ("Localized Titles", encode("localizedTitles", previous), encode("localizedTitles", edited)),
        ("Creator Contact Information", encode("creatorContactInfo", previous), encode("creatorContactInfo", edited)),
        ("Location Created", encode("locationsCreated", previous), encode("locationsCreated", edited)),
        ("Location Shown", encode("locationsShown", previous), encode("locationsShown", edited)),
        (
            "GPS Coordinates",
            encode("latitude", previous).zip(encode("longitude", previous)).map(|p| json!([p.0, p.1])),
            encode("latitude", edited).zip(encode("longitude", edited)).map(|p| json!([p.0, p.1])),
        ),
    ] {
        if old != new {
            let present = |v: &Option<Value>| v.as_ref().is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()));
            out.push(history_entry(
                timestamp,
                None,
                name,
                hidden(present(&old)),
                hidden(present(&new)),
                "redacted",
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swift_record() -> Value {
        json!({
            "title": "Headline from Mac",
            "localizedTitles": [{"languageTag": "x-default", "value": "Object name"}],
            "description": "Caption",
            "keywords": ["a", "b"],
            "personShown": ["Ola Nordmann"],
            "organisationsShownNames": [],
            "organisationsShownCodes": [],
            "digitalSourceType": "humanEdits",
            "sceneCodes": [],
            "subjectCodes": [],
            "mediaTopics": [{"vocabularyIdentifier": MEDIA_TOPIC_SCHEME,
                             "termIdentifier": "http://cv.iptc.org/newscodes/mediatopic/11009000",
                             "name": "parliament"}],
            "genres": [],
            "creators": ["Truls"],
            "creator": "Truls",
            "imageSuppliers": [],
            "captureDate": "2026-06-19T14:30:00",
            "city": "Oslo",
            "creatorContactInfo": {"addressLines": ["Gate 1"], "emails": ["a@example.com", "b@example.com"],
                                   "phoneNumbers": [], "webURLs": []},
            "locationsCreated": [],
            "locationsShown": [{"identifiers": ["http://sws.geonames.org/3143244/"], "city": "Oslo",
                                "worldRegion": "Europe"}],
            "rating": 4,
            "label": "Red",
            "futureKey": {"kept": true}
        })
    }

    #[test]
    fn reads_swiftui_record() {
        let m = apply(&swift_record(), &PhotoMetadata::default());
        assert_eq!(m.headline, "Headline from Mac");
        assert_eq!(m.title, "Object name");
        assert_eq!(m.keywords, vec!["a", "b"]);
        assert_eq!(m.location_created.city, "Oslo");
        assert_eq!(m.location_shown.city, "Oslo");
        assert_eq!(m.contact.email, "a@example.com, b@example.com");
        assert_eq!(m.rating, 4);
        assert_eq!(m.color_label, ColorLabel::Red);
        assert_eq!(m.media_topics[0].cv_term_name, "parliament");
    }

    #[test]
    fn untouched_keys_survive_verbatim_and_edits_are_merged() {
        let record = swift_record();
        let mut m = apply(&record, &PhotoMetadata::default());
        assert_eq!(to_record(&m, Some(&record)), record);

        m.headline = "Edited in Rust".into();
        m.keywords.push("c".into());
        m.rejected = true;
        let out = to_record(&m, Some(&record));
        assert_eq!(out["title"], "Edited in Rust");
        assert_eq!(out["keywords"], json!(["a", "b", "c"]));
        assert_eq!(out["rating"], -1);
        // Unknown and coarsely modelled values are untouched.
        assert_eq!(out["futureKey"], record["futureKey"]);
        assert_eq!(out["digitalSourceType"], "humanEdits");
        assert_eq!(out["locationsShown"], record["locationsShown"]);
        assert_eq!(out["creatorContactInfo"], record["creatorContactInfo"]);
        assert_eq!(out["captureDate"], record["captureDate"]);
    }

    #[test]
    fn only_terms_swiftui_can_decode_are_written() {
        let mut m = PhotoMetadata::default();
        m.media_topics.push(CvTerm {
            cv_term_id: "11009000".into(),
            cv_term_name: "parliament".into(),
            ..Default::default()
        });
        m.media_topics.push(CvTerm {
            cv_term_id: "not a uri".into(),
            ..Default::default()
        });
        m.digital_source_type = DigitalSourceType::MinorHumanEdits;
        let out = to_record(&m, None);
        assert_eq!(
            out["mediaTopics"],
            json!([{"vocabularyIdentifier": MEDIA_TOPIC_SCHEME,
                    "termIdentifier": "http://cv.iptc.org/newscodes/mediatopic/11009000",
                    "name": "parliament"}])
        );
        assert!(out.get("digitalSourceType").is_none());
    }

    #[test]
    fn history_follows_swiftui_storage_policy() {
        let before = PhotoMetadata::default();
        let mut after = before.clone();
        after.headline = "New".into();
        after.description = "Long caption".into();
        after.job_id = "JOB-1".into();
        after.keywords = vec!["x".into(), "y, z".into()];
        after.rating = 3;
        let entries = history_changes(&before, &after, "2026-12-30T10:00:00Z");
        let by_field = |id: &str| {
            entries
                .iter()
                .find(|e| e["fieldID"] == id || e["fieldName"] == id)
                .cloned()
                .unwrap()
        };
        assert_eq!(by_field("title")["newValue"], "New");
        assert_eq!(by_field("title")["valueStorage"], "exact");
        assert_eq!(by_field("description")["newValueSummary"], "12 characters");
        assert_eq!(by_field("jobId")["newValueSummary"], "Present (value hidden)");
        assert_eq!(by_field("keywords")["newValue"], r#"["x","y, z"]"#);
        assert_eq!(by_field("Rating")["newValue"], "3");
    }

    #[test]
    fn locations_created_is_its_own_list() {
        let mut record = swift_record();
        record["locationsCreated"] = json!([{
            "identifiers": ["http://sws.geonames.org/3161732/"],
            "name": [{"languageTag": "x-default", "value": "Bryggen"}],
            "city": "Bergen",
            "countryName": "Norway",
            "worldRegion": "Europe"
        }]);
        let mut m = apply(&record, &PhotoMetadata::default());
        assert_eq!(m.location_created.city, "Oslo", "legacy `city` stays separate");
        assert_eq!(m.locations_created.len(), 1);
        assert_eq!(m.locations_created[0].city, "Bergen");
        assert_eq!(to_record(&m, Some(&record)), record);

        // An edit rewrites the modeled keys and keeps identifiers, name and region.
        m.locations_created[0].sublocation = "Bryggen".into();
        let out = to_record(&m, Some(&record));
        let entry = &out["locationsCreated"][0];
        assert_eq!(entry["sublocation"], "Bryggen");
        assert_eq!(entry["city"], "Bergen");
        assert_eq!(entry["identifiers"], record["locationsCreated"][0]["identifiers"]);
        assert_eq!(entry["name"], record["locationsCreated"][0]["name"]);
        assert_eq!(entry["worldRegion"], "Europe");
        assert_eq!(out["city"], "Oslo");

        let entries = history_changes(&apply(&record, &PhotoMetadata::default()), &m, "t");
        let names: Vec<&str> = entries.iter().filter_map(|e| e["fieldName"].as_str()).collect();
        assert_eq!(names, vec!["Location Created"]);

        // Clearing writes an empty list (SwiftUI always encodes the array).
        m.locations_created.clear();
        assert_eq!(to_record(&m, Some(&record))["locationsCreated"], json!([]));
    }

    #[test]
    fn a_new_structured_location_is_encoded_like_swiftui() {
        let m = PhotoMetadata {
            locations_created: vec![LocationInfo {
                city: "Oslo".into(),
                country: "Norway".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = to_record(&m, None);
        assert_eq!(
            out["locationsCreated"],
            json!([{"identifiers": [], "city": "Oslo", "countryName": "Norway"}])
        );
        assert!(out.get("city").is_none());
    }
}
