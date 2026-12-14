use crate::edits::{
    CropRect, DEFAULT_TONE_CURVE, EditSettings, EditVersion, HslAdjustment, RedactRegion,
    HSL_CHANNEL_NAMES,
};
use crate::metadata::model::{ColorLabel, DigitalSourceType, PhotoMetadata};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::BTreeMap;

/// Standard Adobe XMP APP1 header for JPEG segments.
pub const XMP_APP1_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// Result of parsing an XMP packet (both IPTC/XMP metadata and optional `apa:`/`crs:` edits).
#[derive(Debug, Clone, Default)]
pub struct ParsedXmp {
    pub metadata: PhotoMetadata,
    pub edits: Option<EditSettings>,
}

#[derive(Default)]
struct CrsAccumulator {
    has_crs: bool,
    edits: EditSettings,
    crop_top: Option<f32>,
    crop_left: Option<f32>,
    crop_bottom: Option<f32>,
    crop_right: Option<f32>,
    has_crop: bool,
    curve_rgb: Vec<(f32, f32)>,
    curve_r: Vec<(f32, f32)>,
    curve_g: Vec<(f32, f32)>,
    curve_b: Vec<(f32, f32)>,
}

impl CrsAccumulator {
    fn finalize(mut self) -> Option<EditSettings> {
        if !self.has_crs {
            return None;
        }
        if self.has_crop
            || self.crop_top.is_some()
            || self.crop_left.is_some()
            || self.crop_bottom.is_some()
            || self.crop_right.is_some()
        {
            let left = self.crop_left.unwrap_or(0.0).clamp(0.0, 0.98);
            let top = self.crop_top.unwrap_or(0.0).clamp(0.0, 0.98);
            let right = self.crop_right.unwrap_or(1.0).clamp(left + 0.02, 1.0);
            let bottom = self.crop_bottom.unwrap_or(1.0).clamp(top + 0.02, 1.0);
            self.edits.crop = CropRect {
                x: left,
                y: top,
                w: right - left,
                h: bottom - top,
            }
            .sanitized();
        }
        if let Some(c) = sample_crs_curve_points(&self.curve_rgb) {
            self.edits.tone_curve = c;
        }
        if let Some(c) = sample_crs_curve_points(&self.curve_r) {
            self.edits.tone_curve_r = c;
        }
        if let Some(c) = sample_crs_curve_points(&self.curve_g) {
            self.edits.tone_curve_g = c;
        }
        if let Some(c) = sample_crs_curve_points(&self.curve_b) {
            self.edits.tone_curve_b = c;
        }
        if self.edits.is_identity() {
            None
        } else {
            Some(self.edits)
        }
    }
}

/// Convert arbitrary ACR `(x, y)` curve pairs (0..255) into our 5-point `[0, 0.25, 0.5, 0.75, 1.0]` curve.
fn sample_crs_curve_points(pts: &[(f32, f32)]) -> Option<[f32; 5]> {
    if pts.len() < 2 {
        return None;
    }
    let mut norm: Vec<(f32, f32)> = pts
        .iter()
        .map(|&(x, y)| ((x / 255.0).clamp(0.0, 1.0), (y / 255.0).clamp(0.0, 1.0)))
        .collect();
    norm.sort_by(|a, b| a.0.total_cmp(&b.0));

    let sample_at = |tx: f32| -> f32 {
        if tx <= norm[0].0 {
            return norm[0].1;
        }
        if tx >= norm[norm.len() - 1].0 {
            return norm[norm.len() - 1].1;
        }
        for w in norm.windows(2) {
            let (x0, y0) = w[0];
            let (x1, y1) = w[1];
            if tx >= x0 && tx <= x1 {
                let span = (x1 - x0).max(1e-5);
                let t = (tx - x0) / span;
                return (y0 + (y1 - y0) * t).clamp(0.0, 1.0);
            }
        }
        tx
    };

    Some([
        sample_at(0.0),
        sample_at(0.25),
        sample_at(0.5),
        sample_at(0.75),
        sample_at(1.0),
    ])
}

/// Parse an XMP XML string (with or without `<?xpacket ...?>` wrapper) into `ParsedXmp`.
/// Reads IPTC Core, IPTC Extension, DC, Photoshop, XMP, `apa:` edits, and Adobe Camera Raw `crs:` edits.
pub fn parse_xmp(xml: &str) -> ParsedXmp {
    let mut result = ParsedXmp::default();
    let mut edits = EditSettings::default();
    let mut has_apa_edits = false;
    let mut crs = CrsAccumulator::default();

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<String> = Vec::new();
    let mut in_location_shown = false;
    let mut in_contact_info = false;
    let mut text_buf = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = local_name(&name).to_string();
                if local == "LocationShown" {
                    in_location_shown = true;
                } else if local == "CreatorContactInfo" {
                    in_contact_info = true;
                }
                parse_element_attributes(
                    &e,
                    &mut result.metadata,
                    &mut edits,
                    &mut has_apa_edits,
                    &mut crs,
                    in_location_shown,
                    in_contact_info,
                );
                stack.push(name);
                text_buf.clear();
            }
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = local_name(&name);
                let loc_shown = in_location_shown || local == "LocationShown";
                let contact = in_contact_info || local == "CreatorContactInfo";
                parse_element_attributes(
                    &e,
                    &mut result.metadata,
                    &mut edits,
                    &mut has_apa_edits,
                    &mut crs,
                    loc_shown,
                    contact,
                );
            }
            Ok(Event::Text(e)) => {
                if let Ok(decoded) = e.decode() {
                    text_buf.push_str(&decoded);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Ok(Some(ch)) = e.resolve_char_ref() {
                    text_buf.push(ch);
                } else if let Ok(name) = e.decode() {
                    match name.as_ref() {
                        "amp" => text_buf.push('&'),
                        "lt" => text_buf.push('<'),
                        "gt" => text_buf.push('>'),
                        "quot" => text_buf.push('"'),
                        "apos" => text_buf.push('\''),
                        other => {
                            text_buf.push('&');
                            text_buf.push_str(other);
                            text_buf.push(';');
                        }
                    }
                }
            }
            Ok(Event::CData(e)) => {
                text_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = local_name(&name).to_string();
                let text = text_buf.trim().to_string();

                if !text.is_empty() {
                    if local == "li" {
                        let prop = parent_property(&stack);
                        apply_list_item(prop.as_deref(), &text, &mut result.metadata, &mut crs);
                    } else {
                        apply_scalar_property(
                            &name,
                            &text,
                            &mut result.metadata,
                            &mut edits,
                            &mut has_apa_edits,
                            &mut crs,
                            in_location_shown,
                            in_contact_info,
                        );
                    }
                }

                stack.pop();
                if local == "LocationShown" {
                    in_location_shown = false;
                } else if local == "CreatorContactInfo" {
                    in_contact_info = false;
                }
                text_buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    if has_apa_edits {
        result.edits = Some(edits);
    } else if let Some(crs_edits) = crs.finalize() {
        result.edits = Some(crs_edits);
    }

    result.metadata.has_saved_metadata = result.metadata.has_descriptive_content();
    result
}

fn parse_element_attributes(
    e: &BytesStart<'_>,
    meta: &mut PhotoMetadata,
    edits: &mut EditSettings,
    has_apa_edits: &mut bool,
    crs: &mut CrsAccumulator,
    in_location_shown: bool,
    in_contact_info: bool,
) {
    for attr in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
        if key.starts_with("xmlns")
            || key == "rdf:about"
            || key == "xml:lang"
            || key == "rdf:parseType"
        {
            continue;
        }
        let val = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).to_string());
        let trimmed = val.trim();
        if trimmed.is_empty() {
            continue;
        }
        apply_scalar_property(
            &key,
            trimmed,
            meta,
            edits,
            has_apa_edits,
            crs,
            in_location_shown,
            in_contact_info,
        );
    }
}

fn parent_property(stack: &[String]) -> Option<String> {
    for tag in stack.iter().rev() {
        let loc = local_name(tag);
        if !matches!(loc, "li" | "Bag" | "Seq" | "Alt" | "Description") {
            return Some(tag.clone());
        }
    }
    None
}

fn local_name(qname: &str) -> &str {
    qname.rsplit(':').next().unwrap_or(qname)
}

fn parse_curve_pair(text: &str) -> Option<(f32, f32)> {
    let (xs, ys) = text.split_once(',')?;
    let x = xs.trim().parse::<f32>().ok()?;
    let y = ys.trim().parse::<f32>().ok()?;
    Some((x, y))
}

fn apply_list_item(
    prop: Option<&str>,
    text: &str,
    meta: &mut PhotoMetadata,
    crs: &mut CrsAccumulator,
) {
    let Some(prop) = prop else {
        return;
    };
    let prefix = prop.split(':').next().unwrap_or("");
    let loc = local_name(prop);

    if prefix == "crs" {
        if let Some(pair) = parse_curve_pair(text) {
            match loc {
                "ToneCurvePV2012" | "ToneCurve" => {
                    crs.curve_rgb.push(pair);
                    crs.has_crs = true;
                }
                "ToneCurvePV2012Red" | "ToneCurveRed" => {
                    crs.curve_r.push(pair);
                    crs.has_crs = true;
                }
                "ToneCurvePV2012Green" | "ToneCurveGreen" => {
                    crs.curve_g.push(pair);
                    crs.has_crs = true;
                }
                "ToneCurvePV2012Blue" | "ToneCurveBlue" => {
                    crs.curve_b.push(pair);
                    crs.has_crs = true;
                }
                _ => {}
            }
        }
        return;
    }

    match loc {
        "subject" => {
            meta.add_keyword(text);
        }
        "creator" => {
            if !meta.creators.iter().any(|c| c == text) {
                meta.creators.push(text.to_string());
            }
        }
        "description" => {
            if meta.description.is_empty() {
                meta.description = text.to_string();
            }
        }
        "title" => {
            if meta.title.is_empty() {
                meta.title = text.to_string();
            }
        }
        "rights" => {
            if meta.copyright.is_empty() {
                meta.copyright = text.to_string();
            }
        }
        "UsageTerms" => {
            if meta.rights_usage_terms.is_empty() {
                meta.rights_usage_terms = text.to_string();
            }
        }
        "PersonInImage" => {
            meta.add_person(text);
        }
        "Event" => {
            if meta.event.is_empty() {
                meta.event = text.to_string();
            }
        }
        "AltTextAccessibility" => {
            if meta.alt_text.is_empty() {
                meta.alt_text = text.to_string();
            }
        }
        "Scene" => {
            if !meta.scene.iter().any(|s| s == text) {
                meta.scene.push(text.to_string());
            }
        }
        "SubjectCode" => {
            if !meta.subject_code.iter().any(|s| s == text) {
                meta.subject_code.push(text.to_string());
            }
        }
        "OrganisationInImageName" => {
            if !meta.organisation_in_image.iter().any(|s| s == text) {
                meta.organisation_in_image.push(text.to_string());
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_scalar_property(
    qname: &str,
    value: &str,
    meta: &mut PhotoMetadata,
    edits: &mut EditSettings,
    has_apa_edits: &mut bool,
    crs: &mut CrsAccumulator,
    in_location_shown: bool,
    in_contact_info: bool,
) {
    let loc = local_name(qname);
    let prefix = qname.split(':').next().unwrap_or("");

    // Custom Aagedal Photo Agent non-destructive edit namespace (`apa:`)
    if prefix == "apa" {
        match loc {
            "RotationQuarterTurns" => {
                if let Ok(rot) = value.parse::<u8>() {
                    edits.rotation_quarter_turns = rot % 4;
                    *has_apa_edits = true;
                }
                return;
            }
            "FlipH" => {
                edits.flip_horizontal = value.eq_ignore_ascii_case("true") || value == "1";
                *has_apa_edits = true;
                return;
            }
            "FlipV" => {
                edits.flip_vertical = value.eq_ignore_ascii_case("true") || value == "1";
                *has_apa_edits = true;
                return;
            }
            "BlackAndWhite" => {
                edits.black_and_white = value.eq_ignore_ascii_case("true") || value == "1";
                *has_apa_edits = true;
                return;
            }
            "HdrEnabled" => {
                edits.hdr_enabled = value.eq_ignore_ascii_case("true") || value == "1";
                *has_apa_edits = true;
                return;
            }
            "HdrHeadroom" => {
                if let Ok(v) = value.parse::<f32>() {
                    edits.hdr_headroom_stops = v.clamp(0.5, 4.0);
                    *has_apa_edits = true;
                }
                return;
            }
            "Redactions" => {
                let parsed = RedactRegion::parse_list(value);
                if !parsed.is_empty() {
                    edits.redactions = parsed;
                    *has_apa_edits = true;
                }
                return;
            }
            "LayersJson" => {
                if let Ok(parsed) = serde_json::from_str::<Vec<crate::edits::MaskLayer>>(value)
                    && !parsed.is_empty()
                {
                    edits.layers = parsed;
                    *has_apa_edits = true;
                }
                return;
            }
            "HslJson" => {
                if let Ok(parsed) = serde_json::from_str::<[HslAdjustment; 8]>(value) {
                    edits.hsl = parsed;
                    *has_apa_edits = true;
                }
                return;
            }
            "VersionsJson" => {
                if let Ok(parsed) = serde_json::from_str::<Vec<EditVersion>>(value)
                    && !parsed.is_empty()
                {
                    edits.versions = parsed;
                    *has_apa_edits = true;
                }
                return;
            }
            "CurveR" => {
                if let Some(c) = parse_5pt_csv(value) {
                    edits.tone_curve_r = c;
                    *has_apa_edits = true;
                }
                return;
            }
            "CurveG" => {
                if let Some(c) = parse_5pt_csv(value) {
                    edits.tone_curve_g = c;
                    *has_apa_edits = true;
                }
                return;
            }
            "CurveB" => {
                if let Some(c) = parse_5pt_csv(value) {
                    edits.tone_curve_b = c;
                    *has_apa_edits = true;
                }
                return;
            }
            _ => {}
        }
        if let Ok(v) = value.parse::<f32>() {
            match loc {
                "Exposure" => {
                    edits.exposure = v;
                    *has_apa_edits = true;
                }
                "Contrast" => {
                    edits.contrast = v;
                    *has_apa_edits = true;
                }
                "Highlights" => {
                    edits.highlights = v;
                    *has_apa_edits = true;
                }
                "Shadows" => {
                    edits.shadows = v;
                    *has_apa_edits = true;
                }
                "Whites" => {
                    edits.whites = v;
                    *has_apa_edits = true;
                }
                "Blacks" => {
                    edits.blacks = v;
                    *has_apa_edits = true;
                }
                "Temperature" => {
                    edits.temperature = v;
                    *has_apa_edits = true;
                }
                "Tint" => {
                    edits.tint = v;
                    *has_apa_edits = true;
                }
                "Saturation" => {
                    edits.saturation = v;
                    *has_apa_edits = true;
                }
                "Vibrance" => {
                    edits.vibrance = v;
                    *has_apa_edits = true;
                }
                "Density" => {
                    edits.density = v;
                    *has_apa_edits = true;
                }
                "Sharpness" => {
                    edits.sharpness = v;
                    *has_apa_edits = true;
                }
                "Clarity" => {
                    edits.clarity = v;
                    *has_apa_edits = true;
                }
                "Dehaze" => {
                    edits.dehaze = v;
                    *has_apa_edits = true;
                }
                "Straighten" => {
                    edits.straighten_degrees = v.clamp(-45.0, 45.0);
                    *has_apa_edits = true;
                }
                "VignetteAmount" => {
                    edits.vignette_amount = v;
                    *has_apa_edits = true;
                }
                "VignetteMidpoint" => {
                    edits.vignette_midpoint = v;
                    *has_apa_edits = true;
                }
                "VignetteFeather" => {
                    edits.vignette_feather = v;
                    *has_apa_edits = true;
                }
                "GrainAmount" => {
                    edits.grain_amount = v;
                    *has_apa_edits = true;
                }
                "GrainSize" => {
                    edits.grain_size = v;
                    *has_apa_edits = true;
                }
                "Halation" => {
                    edits.halation = v;
                    *has_apa_edits = true;
                }
                "Bloom" => {
                    edits.bloom = v;
                    *has_apa_edits = true;
                }
                "SplitShadowHue" => {
                    edits.split_shadow_hue = v;
                    *has_apa_edits = true;
                }
                "SplitShadowSat" => {
                    edits.split_shadow_sat = v;
                    *has_apa_edits = true;
                }
                "SplitHighlightHue" => {
                    edits.split_highlight_hue = v;
                    *has_apa_edits = true;
                }
                "SplitHighlightSat" => {
                    edits.split_highlight_sat = v;
                    *has_apa_edits = true;
                }
                "SplitBalance" => {
                    edits.split_balance = v;
                    *has_apa_edits = true;
                }
                "CurveBlacks" => {
                    edits.tone_curve[0] = v;
                    *has_apa_edits = true;
                }
                "CurveShadows" => {
                    edits.tone_curve[1] = v;
                    *has_apa_edits = true;
                }
                "CurveMidtones" => {
                    edits.tone_curve[2] = v;
                    *has_apa_edits = true;
                }
                "CurveHighlights" => {
                    edits.tone_curve[3] = v;
                    *has_apa_edits = true;
                }
                "CurveWhites" => {
                    edits.tone_curve[4] = v;
                    *has_apa_edits = true;
                }
                "CropX" => {
                    edits.crop.x = v;
                    *has_apa_edits = true;
                }
                "CropY" => {
                    edits.crop.y = v;
                    *has_apa_edits = true;
                }
                "CropW" => {
                    edits.crop.w = v;
                    *has_apa_edits = true;
                }
                "CropH" => {
                    edits.crop.h = v;
                    *has_apa_edits = true;
                }
                _ => {}
            }
        }
        return;
    }

    // Adobe Camera Raw (`crs:`) interoperability (Lightroom / ACR / SwiftUI Aagedal Photo Agent)
    if prefix == "crs" {
        apply_crs_scalar(loc, value, crs);
        return;
    }

    if in_contact_info || loc.starts_with("Ci") {
        match loc {
            "CiAdrExtadr" => {
                meta.contact.address = value.to_string();
                return;
            }
            "CiAdrCity" => {
                meta.contact.city = value.to_string();
                return;
            }
            "CiAdrRegion" => {
                meta.contact.region = value.to_string();
                return;
            }
            "CiAdrPcode" => {
                meta.contact.postal_code = value.to_string();
                return;
            }
            "CiAdrCtry" => {
                meta.contact.country = value.to_string();
                return;
            }
            "CiEmailWork" => {
                meta.contact.email = value.to_string();
                return;
            }
            "CiTelWork" => {
                meta.contact.phone = value.to_string();
                return;
            }
            "CiUrlWork" => {
                meta.contact.website = value.to_string();
                return;
            }
            _ => {}
        }
    }

    if in_location_shown {
        match loc {
            "Sublocation" => {
                meta.location_shown.sublocation = value.to_string();
                return;
            }
            "City" => {
                meta.location_shown.city = value.to_string();
                return;
            }
            "ProvinceState" => {
                meta.location_shown.state = value.to_string();
                return;
            }
            "CountryName" => {
                meta.location_shown.country = value.to_string();
                return;
            }
            "CountryCode" => {
                meta.location_shown.country_code = value.to_string();
                return;
            }
            _ => {}
        }
    }

    match loc {
        "Headline" => meta.headline = value.to_string(),
        "description" if prefix == "dc" || prefix.is_empty() => {
            meta.description = value.to_string();
        }
        "title" if prefix == "dc" || prefix.is_empty() => {
            meta.title = value.to_string();
        }
        "rights" if prefix == "dc" || prefix.is_empty() => {
            meta.copyright = value.to_string();
        }
        "UsageTerms" => meta.rights_usage_terms = value.to_string(),
        "WebStatement" => meta.web_statement = value.to_string(),
        "Credit" => meta.credit = value.to_string(),
        "Source" if prefix == "photoshop" || prefix.is_empty() => {
            meta.source = value.to_string();
        }
        "Instructions" => meta.instructions = value.to_string(),
        "TransmissionReference" => meta.job_id = value.to_string(),
        "CaptionWriter" => meta.caption_writer = value.to_string(),
        "AuthorsPosition" => meta.creator_job_title = value.to_string(),
        "Event" => meta.event = value.to_string(),
        "IntellectualGenre" => meta.intellectual_genre = value.to_string(),
        "AltTextAccessibility" => meta.alt_text = value.to_string(),
        "City" => meta.location_created.city = value.to_string(),
        "State" => meta.location_created.state = value.to_string(),
        "Country" => meta.location_created.country = value.to_string(),
        "Location" => meta.location_created.sublocation = value.to_string(),
        "CountryCode" => meta.location_created.country_code = value.to_string(),
        "DateCreated" => meta.date_created = Some(value.to_string()),
        "CreateDate" | "DateTimeOriginal" => {
            if meta.date_created.is_none() {
                meta.date_created = Some(value.to_string());
            }
        }
        "DigitalSourceType" => {
            meta.digital_source_type = DigitalSourceType::from_uri_or_label(value);
        }
        "Rating" => {
            if let Ok(r) = value.parse::<i32>() {
                if r < 0 {
                    meta.rejected = true;
                    meta.rating = 0;
                } else {
                    meta.rating = r.clamp(0, 5) as u8;
                    meta.rejected = false;
                }
            }
        }
        "Label" => {
            meta.color_label = ColorLabel::from_xmp(value);
        }
        "GPSLatitude" => {
            meta.gps_latitude = parse_xmp_gps(value);
        }
        "GPSLongitude" => {
            meta.gps_longitude = parse_xmp_gps(value);
        }
        _ => {}
    }
}

fn apply_crs_scalar(loc: &str, value: &str, crs: &mut CrsAccumulator) {
    match loc {
        "HasCrop" => {
            crs.has_crop = value.eq_ignore_ascii_case("true") || value == "1";
            if crs.has_crop {
                crs.has_crs = true;
            }
            return;
        }
        "ConvertToGrayscale" => {
            crs.edits.black_and_white = value.eq_ignore_ascii_case("true") || value == "1";
            if crs.edits.black_and_white {
                crs.has_crs = true;
            }
            return;
        }
        "HDREditMode" => {
            crs.edits.hdr_enabled = value.eq_ignore_ascii_case("true") || value == "1";
            if crs.edits.hdr_enabled {
                crs.has_crs = true;
            }
            return;
        }
        "HDRMaxValue" => {
            if let Ok(v) = value.parse::<f32>() {
                crs.edits.hdr_headroom_stops = v.clamp(0.5, 4.0);
                crs.has_crs = true;
            }
            return;
        }
        _ => {}
    }

    let Ok(v) = value.parse::<f32>() else {
        return;
    };

    match loc {
        "Exposure2012" | "Exposure" => {
            crs.edits.exposure = v.clamp(-5.0, 5.0);
            crs.has_crs = true;
        }
        "Contrast2012" | "Contrast" => {
            crs.edits.contrast = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "Highlights2012" => {
            crs.edits.highlights = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "Shadows2012" => {
            crs.edits.shadows = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "Whites2012" => {
            crs.edits.whites = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "Blacks2012" => {
            crs.edits.blacks = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "Clarity2012" | "Clarity" => {
            crs.edits.clarity = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "Dehaze" => {
            crs.edits.dehaze = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "Vibrance" => {
            crs.edits.vibrance = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "Saturation" => {
            crs.edits.saturation = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "Sharpness" => {
            crs.edits.sharpness = v.clamp(0.0, 100.0);
            crs.has_crs = true;
        }
        "IncrementalTemperature" => {
            crs.edits.temperature = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "IncrementalTint" | "Tint" => {
            crs.edits.tint = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "CropTop" => {
            crs.crop_top = Some(v);
            crs.has_crs = true;
        }
        "CropLeft" => {
            crs.crop_left = Some(v);
            crs.has_crs = true;
        }
        "CropBottom" => {
            crs.crop_bottom = Some(v);
            crs.has_crs = true;
        }
        "CropRight" => {
            crs.crop_right = Some(v);
            crs.has_crs = true;
        }
        "CropAngle" => {
            crs.edits.straighten_degrees = v.clamp(-45.0, 45.0);
            crs.has_crs = true;
        }
        "PostCropVignetteAmount" => {
            crs.edits.vignette_amount = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        "PostCropVignetteMidpoint" => {
            crs.edits.vignette_midpoint = v.clamp(0.0, 100.0);
            crs.has_crs = true;
        }
        "PostCropVignetteFeather" => {
            crs.edits.vignette_feather = v.clamp(0.0, 100.0);
            crs.has_crs = true;
        }
        "GrainAmount" => {
            crs.edits.grain_amount = v.clamp(0.0, 100.0);
            crs.has_crs = true;
        }
        "GrainSize" => {
            crs.edits.grain_size = v.clamp(0.0, 100.0);
            crs.has_crs = true;
        }
        "SplitToningShadowHue" => {
            crs.edits.split_shadow_hue = v.rem_euclid(360.0);
            crs.has_crs = true;
        }
        "SplitToningShadowSaturation" => {
            crs.edits.split_shadow_sat = v.clamp(0.0, 100.0);
            crs.has_crs = true;
        }
        "SplitToningHighlightHue" => {
            crs.edits.split_highlight_hue = v.rem_euclid(360.0);
            crs.has_crs = true;
        }
        "SplitToningHighlightSaturation" => {
            crs.edits.split_highlight_sat = v.clamp(0.0, 100.0);
            crs.has_crs = true;
        }
        "SplitToningBalance" => {
            crs.edits.split_balance = v.clamp(-100.0, 100.0);
            crs.has_crs = true;
        }
        _ => {
            for (idx, name) in HSL_CHANNEL_NAMES.iter().enumerate() {
                if let Some(rest) = loc.strip_prefix("HueAdjustment")
                    && rest == *name
                {
                    crs.edits.hsl[idx].hue = v.clamp(-100.0, 100.0);
                    crs.has_crs = true;
                    return;
                }
                if let Some(rest) = loc.strip_prefix("SaturationAdjustment")
                    && rest == *name
                {
                    crs.edits.hsl[idx].saturation = v.clamp(-100.0, 100.0);
                    crs.has_crs = true;
                    return;
                }
                if let Some(rest) = loc.strip_prefix("LuminanceAdjustment")
                    && rest == *name
                {
                    crs.edits.hsl[idx].luminance = v.clamp(-100.0, 100.0);
                    crs.has_crs = true;
                    return;
                }
            }
        }
    }
}

fn parse_5pt_csv(raw: &str) -> Option<[f32; 5]> {
    let vals: Vec<f32> = raw
        .split(',')
        .filter_map(|p| p.trim().parse::<f32>().ok())
        .collect();
    if vals.len() == 5 {
        Some([vals[0], vals[1], vals[2], vals[3], vals[4]])
    } else {
        None
    }
}

/// Unknown namespaces, attributes, and child subtrees extracted from an existing XMP packet
/// so rewriting XMP never clobbers third-party Lightroom / Photo Mechanic / MWG-RS / XMPMM tags.
#[derive(Default)]
struct PreservedXmp {
    extra_xmlns: BTreeMap<String, String>,
    extra_attrs: Vec<(String, String)>,
    extra_children: Vec<String>,
}

const MANAGED_XMLNS: &[&str] = &[
    "xmlns:dc",
    "xmlns:photoshop",
    "xmlns:xmp",
    "xmlns:xmpRights",
    "xmlns:Iptc4xmpCore",
    "xmlns:Iptc4xmpExt",
    "xmlns:exif",
    "xmlns:crs",
    "xmlns:apa",
];

fn is_managed_attr(qname: &str) -> bool {
    if qname.starts_with("xmlns") || qname == "rdf:about" {
        return true;
    }
    let prefix = qname.split(':').next().unwrap_or("");
    if prefix == "apa" {
        return true;
    }
    let loc = local_name(qname);
    if prefix == "crs" {
        return matches!(
            loc,
            "Version"
                | "ProcessVersion"
                | "HasSettings"
                | "Exposure2012"
                | "Contrast2012"
                | "Highlights2012"
                | "Shadows2012"
                | "Whites2012"
                | "Blacks2012"
                | "Clarity2012"
                | "Dehaze"
                | "Vibrance"
                | "Saturation"
                | "Sharpness"
                | "IncrementalTemperature"
                | "IncrementalTint"
                | "HasCrop"
                | "CropTop"
                | "CropLeft"
                | "CropBottom"
                | "CropRight"
                | "CropAngle"
                | "PostCropVignetteAmount"
                | "PostCropVignetteMidpoint"
                | "PostCropVignetteFeather"
                | "GrainAmount"
                | "GrainSize"
                | "ConvertToGrayscale"
                | "HDREditMode"
                | "HDRMaxValue"
                | "SplitToningShadowHue"
                | "SplitToningShadowSaturation"
                | "SplitToningHighlightHue"
                | "SplitToningHighlightSaturation"
                | "SplitToningBalance"
        ) || loc.starts_with("HueAdjustment")
            || loc.starts_with("SaturationAdjustment")
            || loc.starts_with("LuminanceAdjustment");
    }
    matches!(
        qname,
        "xmp:Rating"
            | "xmp:Label"
            | "photoshop:Headline"
            | "photoshop:Credit"
            | "photoshop:Source"
            | "photoshop:DateCreated"
            | "photoshop:City"
            | "photoshop:State"
            | "photoshop:Country"
            | "photoshop:Instructions"
            | "photoshop:TransmissionReference"
            | "photoshop:CaptionWriter"
            | "photoshop:AuthorsPosition"
            | "Iptc4xmpCore:Location"
            | "Iptc4xmpCore:CountryCode"
            | "Iptc4xmpCore:IntellectualGenre"
            | "Iptc4xmpExt:DigitalSourceType"
            | "Iptc4xmpExt:Event"
            | "xmpRights:WebStatement"
            | "exif:GPSLatitude"
            | "exif:GPSLongitude"
    )
}

fn is_managed_child_tag(qname: &str) -> bool {
    matches!(
        qname,
        "dc:title"
            | "dc:description"
            | "dc:rights"
            | "dc:creator"
            | "dc:subject"
            | "xmpRights:UsageTerms"
            | "Iptc4xmpExt:PersonInImage"
            | "Iptc4xmpExt:LocationShown"
            | "Iptc4xmpExt:Event"
            | "Iptc4xmpExt:OrganisationInImageName"
            | "Iptc4xmpCore:CreatorContactInfo"
            | "Iptc4xmpCore:Scene"
            | "Iptc4xmpCore:SubjectCode"
            | "Iptc4xmpCore:AltTextAccessibility"
            | "crs:ToneCurvePV2012"
            | "crs:ToneCurvePV2012Red"
            | "crs:ToneCurvePV2012Green"
            | "crs:ToneCurvePV2012Blue"
    )
}

fn extract_preserved_xmp(existing_xml: &str) -> PreservedXmp {
    let mut out = PreservedXmp::default();
    let mut reader = Reader::from_str(existing_xml);
    reader.config_mut().trim_text(false);

    let mut buf = Vec::new();
    let mut in_desc = false;
    let mut desc_depth = 0usize;
    let mut capture_depth = 0usize;
    let mut capture_buf = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if !in_desc {
                    // Collect any extra xmlns declarations on outer elements too
                    for attr in e.attributes().flatten() {
                        let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
                        if key.starts_with("xmlns:") && !MANAGED_XMLNS.contains(&key.as_str()) {
                            let val = String::from_utf8_lossy(&attr.value).to_string();
                            if key != "xmlns:x" && key != "xmlns:rdf" {
                                out.extra_xmlns.entry(key).or_insert(val);
                            }
                        }
                    }
                    if local_name(&name) == "Description" {
                        in_desc = true;
                        desc_depth = 1;
                        for attr in e.attributes().flatten() {
                            let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
                            let val = attr
                                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                .map(|c| c.into_owned())
                                .unwrap_or_else(|_| {
                                    String::from_utf8_lossy(&attr.value).to_string()
                                });
                            if key.starts_with("xmlns:") {
                                if !MANAGED_XMLNS.contains(&key.as_str())
                                    && key != "xmlns:x"
                                    && key != "xmlns:rdf"
                                {
                                    out.extra_xmlns.entry(key).or_insert(val);
                                }
                            } else if !is_managed_attr(&key) {
                                out.extra_attrs.push((key, val));
                            }
                        }
                    }
                } else {
                    desc_depth += 1;
                    if capture_depth > 0 {
                        capture_depth += 1;
                        capture_buf.push('<');
                        capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                        capture_buf.push('>');
                    } else if desc_depth == 2 && !is_managed_child_tag(&name) {
                        capture_depth = 1;
                        capture_buf.clear();
                        capture_buf.push('<');
                        capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                        capture_buf.push('>');
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if !in_desc && local_name(&name) == "Description" {
                    for attr in e.attributes().flatten() {
                        let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
                        let val = attr
                            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            .map(|c| c.into_owned())
                            .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).to_string());
                        if key.starts_with("xmlns:") {
                            if !MANAGED_XMLNS.contains(&key.as_str())
                                && key != "xmlns:x"
                                && key != "xmlns:rdf"
                            {
                                out.extra_xmlns.entry(key).or_insert(val);
                            }
                        } else if !is_managed_attr(&key) {
                            out.extra_attrs.push((key, val));
                        }
                    }
                } else if in_desc {
                    if capture_depth > 0 {
                        capture_buf.push('<');
                        capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                        capture_buf.push_str("/>");
                    } else if desc_depth == 1 && !is_managed_child_tag(&name) {
                        out.extra_children
                            .push(format!("<{}/>", String::from_utf8_lossy(e.as_ref())));
                    }
                }
            }
            Ok(Event::Text(e)) if capture_depth > 0 => {
                capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::GeneralRef(e)) if capture_depth > 0 => {
                capture_buf.push('&');
                capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                capture_buf.push(';');
            }
            Ok(Event::CData(e)) if capture_depth > 0 => {
                capture_buf.push_str("<![CDATA[");
                capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                capture_buf.push_str("]]>");
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if in_desc {
                    if capture_depth > 0 {
                        capture_buf.push_str(&format!("</{name}>"));
                        capture_depth -= 1;
                        if capture_depth == 0 {
                            out.extra_children.push(std::mem::take(&mut capture_buf));
                        }
                    }
                    desc_depth = desc_depth.saturating_sub(1);
                    if desc_depth == 0 {
                        in_desc = false;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// Serialize `PhotoMetadata` + optional non-destructive `EditSettings` into a standards-compliant
/// Adobe/IPTC/ACR/Photo Mechanic compatible XMP packet (UTF-8).
#[allow(dead_code)]
pub fn serialize_xmp(meta: &PhotoMetadata, edits: Option<&EditSettings>) -> String {
    serialize_xmp_preserving(None, meta, edits)
}

/// Serialize XMP while preserving any unknown third-party namespaces, attributes, and child elements
/// (such as `mwg-rs:Regions`, `lr:hierarchicalSubject`, `photomechanic:*`, `xmpMM:*`, `plus:*`)
/// from `existing_xml`.
pub fn serialize_xmp_preserving(
    existing_xml: Option<&str>,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> String {
    let preserved = existing_xml
        .map(extract_preserved_xmp)
        .unwrap_or_default();

    let mut xml = String::with_capacity(2800);
    xml.push_str("<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    xml.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Aagedal Photo Agent Rust\">\n");
    xml.push_str(" <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    xml.push_str(
        "  <rdf:Description rdf:about=\"\"\n\
         \x20   xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n\
         \x20   xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\"\n\
         \x20   xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n\
         \x20   xmlns:xmpRights=\"http://ns.adobe.com/xap/1.0/rights/\"\n\
         \x20   xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\"\n\
         \x20   xmlns:Iptc4xmpExt=\"http://iptc.org/std/Iptc4xmpExt/2008-02-29/\"\n\
         \x20   xmlns:exif=\"http://ns.adobe.com/exif/1.0/\"\n\
         \x20   xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n\
         \x20   xmlns:apa=\"https://aagedal.me/ns/photo-agent/1.0/\"",
    );

    for (k, v) in &preserved.extra_xmlns {
        xml.push_str(&format!("\n    {k}=\"{}\"", escape_xml(v)));
    }
    for (k, v) in &preserved.extra_attrs {
        xml.push_str(&format!("\n    {k}=\"{}\"", escape_xml(v)));
    }

    if meta.rejected {
        xml.push_str("\n    xmp:Rating=\"-1\"");
    } else if meta.rating > 0 {
        xml.push_str(&format!("\n    xmp:Rating=\"{}\"", meta.rating.min(5)));
    }
    if let Some(lbl) = meta.color_label.xmp_value() {
        xml.push_str(&format!("\n    xmp:Label=\"{}\"", escape_xml(lbl)));
    }
    if !meta.headline.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:Headline=\"{}\"",
            escape_xml(meta.headline.trim())
        ));
    }
    if !meta.credit.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:Credit=\"{}\"",
            escape_xml(meta.credit.trim())
        ));
    }
    if !meta.source.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:Source=\"{}\"",
            escape_xml(meta.source.trim())
        ));
    }
    if !meta.instructions.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:Instructions=\"{}\"",
            escape_xml(meta.instructions.trim())
        ));
    }
    if !meta.job_id.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:TransmissionReference=\"{}\"",
            escape_xml(meta.job_id.trim())
        ));
    }
    if !meta.caption_writer.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:CaptionWriter=\"{}\"",
            escape_xml(meta.caption_writer.trim())
        ));
    }
    if !meta.creator_job_title.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:AuthorsPosition=\"{}\"",
            escape_xml(meta.creator_job_title.trim())
        ));
    }
    if let Some(dt) = &meta.date_created
        && !dt.trim().is_empty()
    {
        xml.push_str(&format!(
            "\n    photoshop:DateCreated=\"{}\"",
            escape_xml(dt.trim())
        ));
    }
    if !meta.location_created.city.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:City=\"{}\"",
            escape_xml(meta.location_created.city.trim())
        ));
    }
    if !meta.location_created.state.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:State=\"{}\"",
            escape_xml(meta.location_created.state.trim())
        ));
    }
    if !meta.location_created.country.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:Country=\"{}\"",
            escape_xml(meta.location_created.country.trim())
        ));
    }
    if !meta.location_created.sublocation.trim().is_empty() {
        xml.push_str(&format!(
            "\n    Iptc4xmpCore:Location=\"{}\"",
            escape_xml(meta.location_created.sublocation.trim())
        ));
    }
    if !meta.location_created.country_code.trim().is_empty() {
        xml.push_str(&format!(
            "\n    Iptc4xmpCore:CountryCode=\"{}\"",
            escape_xml(meta.location_created.country_code.trim())
        ));
    }
    if !meta.intellectual_genre.trim().is_empty() {
        xml.push_str(&format!(
            "\n    Iptc4xmpCore:IntellectualGenre=\"{}\"",
            escape_xml(meta.intellectual_genre.trim())
        ));
    }
    if !meta.web_statement.trim().is_empty() {
        xml.push_str(&format!(
            "\n    xmpRights:WebStatement=\"{}\"",
            escape_xml(meta.web_statement.trim())
        ));
    }
    if let Some(uri) = meta.digital_source_type.uri() {
        xml.push_str(&format!(
            "\n    Iptc4xmpExt:DigitalSourceType=\"{}\"",
            escape_xml(uri)
        ));
    }
    if let (Some(lat), Some(lon)) = (meta.gps_latitude, meta.gps_longitude) {
        xml.push_str(&format!(
            "\n    exif:GPSLatitude=\"{}\"\n    exif:GPSLongitude=\"{}\"",
            format_xmp_gps(lat, 'N', 'S'),
            format_xmp_gps(lon, 'E', 'W')
        ));
    }

    if let Some(e) = edits
        && !e.is_identity()
    {
        // Standard Adobe Camera Raw `crs:` attributes for round-trip interop with ACR / Lightroom / SwiftUI APA
        xml.push_str(&format!(
            "\n    crs:Version=\"16.0\"\n    crs:ProcessVersion=\"11.0\"\n    crs:HasSettings=\"True\"\n    crs:Exposure2012=\"{:.2}\"\n    crs:Contrast2012=\"{:.0}\"\n    crs:Highlights2012=\"{:.0}\"\n    crs:Shadows2012=\"{:.0}\"\n    crs:Whites2012=\"{:.0}\"\n    crs:Blacks2012=\"{:.0}\"\n    crs:Clarity2012=\"{:.0}\"\n    crs:Dehaze=\"{:.0}\"\n    crs:Vibrance=\"{:.0}\"\n    crs:Saturation=\"{:.0}\"\n    crs:Sharpness=\"{:.0}\"\n    crs:IncrementalTemperature=\"{:.0}\"\n    crs:IncrementalTint=\"{:.0}\"",
            e.exposure,
            e.contrast,
            e.highlights,
            e.shadows,
            e.whites,
            e.blacks,
            e.clarity,
            e.dehaze,
            e.vibrance,
            e.saturation,
            e.sharpness,
            e.temperature,
            e.tint,
        ));
        if e.black_and_white {
            xml.push_str("\n    crs:ConvertToGrayscale=\"True\"");
        }
        if e.hdr_enabled {
            xml.push_str(&format!(
                "\n    crs:HDREditMode=\"1\"\n    crs:HDRMaxValue=\"{:.2}\"",
                e.hdr_headroom_stops.clamp(0.5, 4.0)
            ));
        }
        if !e.crop.is_full() || e.straighten_degrees.abs() >= 0.01 {
            let c = e.crop.sanitized();
            xml.push_str(&format!(
                "\n    crs:HasCrop=\"True\"\n    crs:CropTop=\"{:.6}\"\n    crs:CropLeft=\"{:.6}\"\n    crs:CropBottom=\"{:.6}\"\n    crs:CropRight=\"{:.6}\"\n    crs:CropAngle=\"{:.3}\"",
                c.y,
                c.x,
                (c.y + c.h).min(1.0),
                (c.x + c.w).min(1.0),
                e.straighten_degrees,
            ));
        }
        if e.vignette_amount.abs() > 0.1 {
            xml.push_str(&format!(
                "\n    crs:PostCropVignetteAmount=\"{:.0}\"\n    crs:PostCropVignetteMidpoint=\"{:.0}\"\n    crs:PostCropVignetteFeather=\"{:.0}\"",
                e.vignette_amount, e.vignette_midpoint, e.vignette_feather
            ));
        }
        if e.grain_amount > 0.1 {
            xml.push_str(&format!(
                "\n    crs:GrainAmount=\"{:.0}\"\n    crs:GrainSize=\"{:.0}\"",
                e.grain_amount, e.grain_size
            ));
        }
        if e.has_hsl() {
            for (idx, name) in HSL_CHANNEL_NAMES.iter().enumerate() {
                let adj = e.hsl[idx];
                if adj.hue.abs() > 0.1 {
                    xml.push_str(&format!("\n    crs:HueAdjustment{name}=\"{:.0}\"", adj.hue));
                }
                if adj.saturation.abs() > 0.1 {
                    xml.push_str(&format!(
                        "\n    crs:SaturationAdjustment{name}=\"{:.0}\"",
                        adj.saturation
                    ));
                }
                if adj.luminance.abs() > 0.1 {
                    xml.push_str(&format!(
                        "\n    crs:LuminanceAdjustment{name}=\"{:.0}\"",
                        adj.luminance
                    ));
                }
            }
        }
        if e.has_split_toning() {
            xml.push_str(&format!(
                "\n    crs:SplitToningShadowHue=\"{:.0}\"\n    crs:SplitToningShadowSaturation=\"{:.0}\"\n    crs:SplitToningHighlightHue=\"{:.0}\"\n    crs:SplitToningHighlightSaturation=\"{:.0}\"\n    crs:SplitToningBalance=\"{:.0}\"",
                e.split_shadow_hue,
                e.split_shadow_sat,
                e.split_highlight_hue,
                e.split_highlight_sat,
                e.split_balance,
            ));
        }

        // Full-precision Aagedal Photo Agent (`apa:`) attributes
        xml.push_str(&format!(
            "\n    apa:Exposure=\"{:.3}\"\n    apa:Contrast=\"{:.2}\"\n    apa:Highlights=\"{:.2}\"\n    apa:Shadows=\"{:.2}\"\n    apa:Whites=\"{:.2}\"\n    apa:Blacks=\"{:.2}\"\n    apa:Temperature=\"{:.2}\"\n    apa:Tint=\"{:.2}\"\n    apa:Saturation=\"{:.2}\"\n    apa:Vibrance=\"{:.2}\"\n    apa:Density=\"{:.2}\"\n    apa:Sharpness=\"{:.2}\"\n    apa:Clarity=\"{:.2}\"\n    apa:Dehaze=\"{:.2}\"\n    apa:CurveBlacks=\"{:.3}\"\n    apa:CurveShadows=\"{:.3}\"\n    apa:CurveMidtones=\"{:.3}\"\n    apa:CurveHighlights=\"{:.3}\"\n    apa:CurveWhites=\"{:.3}\"\n    apa:RotationQuarterTurns=\"{}\"",
            e.exposure,
            e.contrast,
            e.highlights,
            e.shadows,
            e.whites,
            e.blacks,
            e.temperature,
            e.tint,
            e.saturation,
            e.vibrance,
            e.density,
            e.sharpness,
            e.clarity,
            e.dehaze,
            e.tone_curve[0],
            e.tone_curve[1],
            e.tone_curve[2],
            e.tone_curve[3],
            e.tone_curve[4],
            e.rotation_quarter_turns,
        ));
        if e.straighten_degrees.abs() >= 0.01 {
            xml.push_str(&format!("\n    apa:Straighten=\"{:.3}\"", e.straighten_degrees));
        }
        if e.flip_horizontal {
            xml.push_str("\n    apa:FlipH=\"True\"");
        }
        if e.flip_vertical {
            xml.push_str("\n    apa:FlipV=\"True\"");
        }
        if e.black_and_white {
            xml.push_str("\n    apa:BlackAndWhite=\"True\"");
        }
        if e.hdr_enabled {
            xml.push_str(&format!(
                "\n    apa:HdrEnabled=\"True\"\n    apa:HdrHeadroom=\"{:.2}\"",
                e.hdr_headroom_stops.clamp(0.5, 4.0)
            ));
        }
        if e.vignette_amount.abs() > 0.1 {
            xml.push_str(&format!(
                "\n    apa:VignetteAmount=\"{:.2}\"\n    apa:VignetteMidpoint=\"{:.2}\"\n    apa:VignetteFeather=\"{:.2}\"",
                e.vignette_amount, e.vignette_midpoint, e.vignette_feather
            ));
        }
        if e.grain_amount > 0.1 {
            xml.push_str(&format!(
                "\n    apa:GrainAmount=\"{:.2}\"\n    apa:GrainSize=\"{:.2}\"",
                e.grain_amount, e.grain_size
            ));
        }
        if e.halation > 0.1 {
            xml.push_str(&format!("\n    apa:Halation=\"{:.2}\"", e.halation));
        }
        if e.bloom > 0.1 {
            xml.push_str(&format!("\n    apa:Bloom=\"{:.2}\"", e.bloom));
        }
        if e.has_split_toning() {
            xml.push_str(&format!(
                "\n    apa:SplitShadowHue=\"{:.1}\"\n    apa:SplitShadowSat=\"{:.1}\"\n    apa:SplitHighlightHue=\"{:.1}\"\n    apa:SplitHighlightSat=\"{:.1}\"\n    apa:SplitBalance=\"{:.1}\"",
                e.split_shadow_hue,
                e.split_shadow_sat,
                e.split_highlight_hue,
                e.split_highlight_sat,
                e.split_balance,
            ));
        }
        if EditSettings::curve_is_modified(&e.tone_curve_r) {
            xml.push_str(&format!(
                "\n    apa:CurveR=\"{:.3},{:.3},{:.3},{:.3},{:.3}\"",
                e.tone_curve_r[0],
                e.tone_curve_r[1],
                e.tone_curve_r[2],
                e.tone_curve_r[3],
                e.tone_curve_r[4]
            ));
        }
        if EditSettings::curve_is_modified(&e.tone_curve_g) {
            xml.push_str(&format!(
                "\n    apa:CurveG=\"{:.3},{:.3},{:.3},{:.3},{:.3}\"",
                e.tone_curve_g[0],
                e.tone_curve_g[1],
                e.tone_curve_g[2],
                e.tone_curve_g[3],
                e.tone_curve_g[4]
            ));
        }
        if EditSettings::curve_is_modified(&e.tone_curve_b) {
            xml.push_str(&format!(
                "\n    apa:CurveB=\"{:.3},{:.3},{:.3},{:.3},{:.3}\"",
                e.tone_curve_b[0],
                e.tone_curve_b[1],
                e.tone_curve_b[2],
                e.tone_curve_b[3],
                e.tone_curve_b[4]
            ));
        }
        if e.has_hsl()
            && let Ok(json) = serde_json::to_string(&e.hsl)
        {
            xml.push_str(&format!("\n    apa:HslJson=\"{}\"", escape_xml(&json)));
        }
        if !e.crop.is_full() {
            let c = e.crop.sanitized();
            xml.push_str(&format!(
                "\n    apa:CropX=\"{:.4}\"\n    apa:CropY=\"{:.4}\"\n    apa:CropW=\"{:.4}\"\n    apa:CropH=\"{:.4}\"",
                c.x, c.y, c.w, c.h
            ));
        }
        if !e.redactions.is_empty() {
            let encoded = RedactRegion::serialize_list(&e.redactions);
            xml.push_str(&format!("\n    apa:Redactions=\"{}\"", escape_xml(&encoded)));
        }
        if !e.layers.is_empty()
            && let Ok(json) = serde_json::to_string(&e.layers)
        {
            xml.push_str(&format!("\n    apa:LayersJson=\"{}\"", escape_xml(&json)));
        }
        if !e.versions.is_empty()
            && let Ok(json) = serde_json::to_string(&e.versions)
        {
            xml.push_str(&format!("\n    apa:VersionsJson=\"{}\"", escape_xml(&json)));
        }
    }

    xml.push_str(">\n");

    if !meta.title.trim().is_empty() {
        write_alt(&mut xml, "dc:title", meta.title.trim());
    }
    if !meta.description.trim().is_empty() {
        write_alt(&mut xml, "dc:description", meta.description.trim());
    }
    if !meta.copyright.trim().is_empty() {
        write_alt(&mut xml, "dc:rights", meta.copyright.trim());
    }
    if !meta.rights_usage_terms.trim().is_empty() {
        write_alt(
            &mut xml,
            "xmpRights:UsageTerms",
            meta.rights_usage_terms.trim(),
        );
    }
    if !meta.event.trim().is_empty() {
        write_alt(&mut xml, "Iptc4xmpExt:Event", meta.event.trim());
    }
    if !meta.alt_text.trim().is_empty() {
        write_alt(
            &mut xml,
            "Iptc4xmpCore:AltTextAccessibility",
            meta.alt_text.trim(),
        );
    }
    if !meta.creators.is_empty() {
        write_seq(&mut xml, "dc:creator", &meta.creators);
    }
    if !meta.keywords.is_empty() {
        write_bag(&mut xml, "dc:subject", &meta.keywords);
    }
    if !meta.person_shown.is_empty() {
        write_bag(&mut xml, "Iptc4xmpExt:PersonInImage", &meta.person_shown);
    }
    if !meta.scene.is_empty() {
        write_bag(&mut xml, "Iptc4xmpCore:Scene", &meta.scene);
    }
    if !meta.subject_code.is_empty() {
        write_bag(&mut xml, "Iptc4xmpCore:SubjectCode", &meta.subject_code);
    }
    if !meta.organisation_in_image.is_empty() {
        write_bag(
            &mut xml,
            "Iptc4xmpExt:OrganisationInImageName",
            &meta.organisation_in_image,
        );
    }
    if !meta.contact.is_empty() {
        xml.push_str("   <Iptc4xmpCore:CreatorContactInfo rdf:parseType=\"Resource\"");
        push_attr(&mut xml, "Iptc4xmpCore:CiAdrExtadr", &meta.contact.address);
        push_attr(&mut xml, "Iptc4xmpCore:CiAdrCity", &meta.contact.city);
        push_attr(&mut xml, "Iptc4xmpCore:CiAdrRegion", &meta.contact.region);
        push_attr(
            &mut xml,
            "Iptc4xmpCore:CiAdrPcode",
            &meta.contact.postal_code,
        );
        push_attr(&mut xml, "Iptc4xmpCore:CiAdrCtry", &meta.contact.country);
        push_attr(&mut xml, "Iptc4xmpCore:CiEmailWork", &meta.contact.email);
        push_attr(&mut xml, "Iptc4xmpCore:CiTelWork", &meta.contact.phone);
        push_attr(&mut xml, "Iptc4xmpCore:CiUrlWork", &meta.contact.website);
        xml.push_str("/>\n");
    }
    if !meta.location_shown.is_empty() {
        xml.push_str("   <Iptc4xmpExt:LocationShown>\n    <rdf:Bag>\n     <rdf:li rdf:parseType=\"Resource\"");
        push_attr(
            &mut xml,
            "Iptc4xmpExt:Sublocation",
            &meta.location_shown.sublocation,
        );
        push_attr(&mut xml, "Iptc4xmpExt:City", &meta.location_shown.city);
        push_attr(
            &mut xml,
            "Iptc4xmpExt:ProvinceState",
            &meta.location_shown.state,
        );
        push_attr(
            &mut xml,
            "Iptc4xmpExt:CountryName",
            &meta.location_shown.country,
        );
        push_attr(
            &mut xml,
            "Iptc4xmpExt:CountryCode",
            &meta.location_shown.country_code,
        );
        xml.push_str("/>\n    </rdf:Bag>\n   </Iptc4xmpExt:LocationShown>\n");
    }

    // Standard ACR Tone Curve sequences
    if let Some(e) = edits {
        if EditSettings::curve_is_modified(&e.tone_curve) {
            write_crs_curve(&mut xml, "crs:ToneCurvePV2012", &e.tone_curve);
        }
        if EditSettings::curve_is_modified(&e.tone_curve_r) {
            write_crs_curve(&mut xml, "crs:ToneCurvePV2012Red", &e.tone_curve_r);
        }
        if EditSettings::curve_is_modified(&e.tone_curve_g) {
            write_crs_curve(&mut xml, "crs:ToneCurvePV2012Green", &e.tone_curve_g);
        }
        if EditSettings::curve_is_modified(&e.tone_curve_b) {
            write_crs_curve(&mut xml, "crs:ToneCurvePV2012Blue", &e.tone_curve_b);
        }
    }

    // Re-emit preserved third-party XMP child subtrees untouched
    for child in &preserved.extra_children {
        xml.push_str("   ");
        xml.push_str(child);
        xml.push('\n');
    }

    xml.push_str("  </rdf:Description>\n");
    xml.push_str(" </rdf:RDF>\n");
    xml.push_str("</x:xmpmeta>\n");
    xml.push_str("<?xpacket end=\"w\"?>\n");
    xml
}

fn write_crs_curve(xml: &mut String, tag: &str, pts: &[f32; 5]) {
    let items: Vec<String> = DEFAULT_TONE_CURVE
        .iter()
        .zip(pts.iter())
        .map(|(&x, &y)| {
            let xi = (x * 255.0).round() as i32;
            let yi = (y.clamp(0.0, 1.0) * 255.0).round() as i32;
            format!("{xi}, {yi}")
        })
        .collect();
    write_seq(xml, tag, &items);
}

fn push_attr(xml: &mut String, name: &str, value: &str) {
    let v = value.trim();
    if !v.is_empty() {
        xml.push_str(&format!("\n     {name}=\"{}\"", escape_xml(v)));
    }
}

fn write_alt(xml: &mut String, tag: &str, value: &str) {
    xml.push_str(&format!(
        "   <{tag}>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n    </rdf:Alt>\n   </{tag}>\n",
        escape_xml(value)
    ));
}

fn write_seq(xml: &mut String, tag: &str, items: &[String]) {
    xml.push_str(&format!("   <{tag}>\n    <rdf:Seq>\n"));
    for item in items {
        if !item.trim().is_empty() {
            xml.push_str(&format!("     <rdf:li>{}</rdf:li>\n", escape_xml(item.trim())));
        }
    }
    xml.push_str(&format!("    </rdf:Seq>\n   </{tag}>\n"));
}

fn write_bag(xml: &mut String, tag: &str, items: &[String]) {
    xml.push_str(&format!("   <{tag}>\n    <rdf:Bag>\n"));
    for item in items {
        if !item.trim().is_empty() {
            xml.push_str(&format!("     <rdf:li>{}</rdf:li>\n", escape_xml(item.trim())));
        }
    }
    xml.push_str(&format!("    </rdf:Bag>\n   </{tag}>\n"));
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn format_xmp_gps(coord: f64, pos_hemi: char, neg_hemi: char) -> String {
    let hemi = if coord < 0.0 { neg_hemi } else { pos_hemi };
    let abs = coord.abs();
    let deg = abs.floor() as u32;
    let mins = (abs - deg as f64) * 60.0;
    format!("{deg},{mins:.6}{hemi}")
}

fn parse_xmp_gps(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(d) = trimmed.parse::<f64>() {
        return Some(d);
    }
    let last = trimmed.chars().last()?;
    let sign = match last {
        'S' | 's' | 'W' | 'w' => -1.0,
        'N' | 'n' | 'E' | 'e' => 1.0,
        _ => return None,
    };
    let body = &trimmed[..trimmed.len() - 1];
    let parts: Vec<&str> = body.split(',').collect();
    if parts.len() == 2 {
        let deg: f64 = parts[0].trim().parse().ok()?;
        let mins: f64 = parts[1].trim().parse().ok()?;
        Some(sign * (deg + mins / 60.0))
    } else if parts.len() == 3 {
        let deg: f64 = parts[0].trim().parse().ok()?;
        let mins: f64 = parts[1].trim().parse().ok()?;
        let secs: f64 = parts[2].trim().parse().ok()?;
        Some(sign * (deg + mins / 60.0 + secs / 3600.0))
    } else {
        None
    }
}
