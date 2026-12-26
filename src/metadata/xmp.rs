use crate::edits::{
    CropRect, DEFAULT_TONE_CURVE, EditSettings, EditVersion, HSL_CHANNEL_NAMES, HslAdjustment,
    RedactRegion, ToneMappingMode,
};
use crate::metadata::model::{
    ColorLabel, CvTerm, DigitalSourceType, ImageSupplier, LocalizedText, LocationInfo,
    PhotoMetadata,
};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::BTreeMap;

/// Standard Adobe XMP APP1 header for JPEG segments.
pub const XMP_APP1_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
/// Extended XMP APP1 header for JPEG segments exceeding 64 KB.
pub const EXTENDED_XMP_APP1_HEADER: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

const NS_DC: &str = "http://purl.org/dc/elements/1.1/";
const NS_PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
const NS_XMP: &str = "http://ns.adobe.com/xap/1.0/";
const NS_XMP_RIGHTS: &str = "http://ns.adobe.com/xap/1.0/rights/";
const NS_IPTC_CORE: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
const NS_IPTC_EXT: &str = "http://iptc.org/std/Iptc4xmpExt/2008-02-29/";
const NS_PLUS: &str = "http://ns.useplus.org/ldf/xmp/1.0/";
const NS_EXIF: &str = "http://ns.adobe.com/exif/1.0/";
const NS_TIFF: &str = "http://ns.adobe.com/tiff/1.0/";
const NS_CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";
const NS_APA: &str = "https://aagedal.me/ns/photo-agent/1.0/";
const NS_AAPHOTO: &str = "http://aagedal.me/ns/photo/1.0/";
const NS_MWG_RS: &str = "http://www.metadataworkinggroup.com/schemas/regions/";
const NS_MS_PHOTO: &str = "http://ns.microsoft.com/photo/1.2/";
const NS_GIMAGE: &str = "http://ns.google.com/photos/1.0/image/";
const NS_GDEPTH: &str = "http://ns.google.com/photos/1.0/depthmap/";
const NS_XMP_GIMG: &str = "http://ns.adobe.com/xap/1.0/g/img/";
const NS_DCTERMS: &str = "http://purl.org/dc/terms/";

/// Result of parsing an XMP packet (both IPTC/XMP metadata and optional `apa:`/`crs:` edits).
#[derive(Debug, Clone, Default)]
pub struct ParsedXmp {
    pub metadata: PhotoMetadata,
    pub edits: Option<EditSettings>,
}

/// Options for writing XMP into a rendered export file.
#[derive(Debug, Clone, Default)]
pub struct XmpExportOptions<'a> {
    pub creator_tool: Option<&'a str>,
    pub baked_edits: Option<&'a EditSettings>,
    pub strip_redaction_regions: bool,
    pub normalize_orientation: bool,
}

#[derive(Default)]
struct NsStack {
    frames: Vec<Option<BTreeMap<String, String>>>,
}

impl NsStack {
    fn push_from_start(&mut self, e: &BytesStart<'_>) {
        let mut frame: Option<BTreeMap<String, String>> = None;
        for attr in e.attributes().flatten() {
            let key = String::from_utf8_lossy(attr.key.as_ref());
            if let Some(prefix) = key.strip_prefix("xmlns:") {
                let val = String::from_utf8_lossy(&attr.value).into_owned();
                frame
                    .get_or_insert_with(BTreeMap::new)
                    .insert(prefix.to_string(), val);
            }
        }
        self.frames.push(frame);
    }

    fn pop(&mut self) {
        self.frames.pop();
    }

    fn resolve_uri<'a>(&'a self, qname: &'a str) -> (&'a str, &'a str) {
        let Some((prefix, local)) = qname.split_once(':') else {
            return ("", qname);
        };
        for frame in self.frames.iter().rev().flatten() {
            if let Some(uri) = frame.get(prefix) {
                return (uri.as_str(), local);
            }
        }
        // Fallback for fragments or implicit prefixes
        let fallback = match prefix {
            "dc" => NS_DC,
            "photoshop" | "ps" => NS_PHOTOSHOP,
            "xmp" | "xap" => NS_XMP,
            "xmpRights" | "xapRights" => NS_XMP_RIGHTS,
            "Iptc4xmpCore" | "iptcCore" => NS_IPTC_CORE,
            "Iptc4xmpExt" | "iptcExt" => NS_IPTC_EXT,
            "plus" => NS_PLUS,
            "exif" => NS_EXIF,
            "tiff" => NS_TIFF,
            "crs" => NS_CRS,
            "apa" => NS_APA,
            "aaphoto" => NS_AAPHOTO,
            "mwg-rs" => NS_MWG_RS,
            _ => "",
        };
        (fallback, local)
    }
}

#[derive(Default)]
struct CrsAccumulator {
    has_crs: bool,
    already_applied: bool,
    edits: EditSettings,
    white_balance_mode: Option<String>,
    has_incremental_temp: bool,
    has_incremental_tint: bool,
    abs_temperature_k: Option<f32>,
    as_shot_temperature_k: Option<f32>,
    abs_tint: Option<f32>,
    as_shot_tint: Option<f32>,
    crop_top: Option<f32>,
    crop_left: Option<f32>,
    crop_bottom: Option<f32>,
    crop_right: Option<f32>,
    has_crop: Option<bool>,
    curve_rgb: Vec<(f32, f32)>,
    curve_r: Vec<(f32, f32)>,
    curve_g: Vec<(f32, f32)>,
    curve_b: Vec<(f32, f32)>,
}

impl CrsAccumulator {
    fn finalize(mut self) -> Option<EditSettings> {
        if !self.has_crs || self.already_applied {
            return None;
        }
        let wb_is_as_shot = self
            .white_balance_mode
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("as shot"));
        if !self.has_incremental_temp
            && let Some(adj_k) = self.abs_temperature_k
            && adj_k > 500.0
            && (!wb_is_as_shot || self.as_shot_temperature_k.is_some())
        {
            let ref_k = self.as_shot_temperature_k.unwrap_or(5500.0).max(500.0);
            let mired_delta = (1_000_000.0 / adj_k) - (1_000_000.0 / ref_k);
            // Negative mired delta = warmer (higher Kelvin) -> positive temperature slider
            self.edits.temperature = (-mired_delta / 1.5).clamp(-100.0, 100.0);
        }
        if !self.has_incremental_tint
            && let Some(tint_val) = self.abs_tint
            && (!wb_is_as_shot || self.as_shot_tint.is_some())
        {
            let delta = tint_val - self.as_shot_tint.unwrap_or(0.0);
            self.edits.tint = (delta / 1.5).clamp(-100.0, 100.0);
        }
        let apply_crop = match self.has_crop {
            Some(false) => false,
            Some(true) => true,
            None => {
                self.crop_top.is_some()
                    || self.crop_left.is_some()
                    || self.crop_bottom.is_some()
                    || self.crop_right.is_some()
            }
        };
        if apply_crop {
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
        } else if self.has_crop == Some(false) {
            self.edits.crop = CropRect::default();
            self.edits.straighten_degrees = 0.0;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StructContext {
    None,
    ContactInfo,
    LocationCreated,
    LocationShown,
    ImageSupplier,
    AboutCvTerm,
    Genre,
}

/// Parse an XMP XML string (with or without `<?xpacket ...?>` wrapper) into `ParsedXmp`.
/// Resolves XML namespace URIs so any conformant prefix (`xmp:`/`xap:`, `Iptc4xmpExt:`/`iptcExt:`, etc.)
/// parses cleanly. Reads IPTC Core, IPTC Extension, PLUS, DC, Photoshop, XMP, `apa:`, `aaphoto:`, and `crs:`.
pub fn parse_xmp(xml: &str) -> ParsedXmp {
    let mut result = ParsedXmp::default();
    let mut edits = EditSettings::default();
    let mut has_apa_edits = false;
    let mut crs = CrsAccumulator::default();
    let mut gps_alt_ref_below = false;
    let mut gps_alt_raw: Option<f64> = None;

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut ns = NsStack::default();
    let mut stack: Vec<(String, String)> = Vec::new(); // (uri, local)
    let mut ctx_stack: Vec<StructContext> = Vec::new();
    let mut current_lang: Option<String> = None;
    let mut cur_loc_shown: Option<LocationInfo> = None;
    let mut cur_supplier: Option<ImageSupplier> = None;
    let mut cur_cv_term: Option<CvTerm> = None;
    let mut text_buf = String::new();
    let mut buf = Vec::new();

    let mut locations_shown_list: Vec<LocationInfo> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                ns.push_from_start(&e);
                let qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let (uri, local) = {
                    let (u, l) = ns.resolve_uri(&qname);
                    (u.to_string(), l.to_string())
                };

                // Detect xml:lang on `<rdf:li>`
                if local == "li" {
                    current_lang = extract_xml_lang(&e);
                }

                let entered_ctx = struct_context_for(&uri, &local);
                let active_ctx = entered_ctx
                    .or_else(|| ctx_stack.last().copied())
                    .unwrap_or(StructContext::None);
                ctx_stack.push(active_ctx);

                // Start a fresh struct item ONLY when `<rdf:li>` is a direct item of the struct list
                // (not a nested `rdf:Alt` `<rdf:li>` inside e.g. `Iptc4xmpExt:CvTermName`).
                let is_direct_struct_item = local == "li"
                    && is_direct_struct_container(&stack, active_ctx);
                if is_direct_struct_item {
                    match active_ctx {
                        StructContext::LocationShown => cur_loc_shown = Some(LocationInfo::default()),
                        StructContext::ImageSupplier => cur_supplier = Some(ImageSupplier::default()),
                        StructContext::AboutCvTerm | StructContext::Genre => {
                            cur_cv_term = Some(CvTerm::default())
                        }
                        _ => {}
                    }
                }

                parse_element_attributes(
                    &e,
                    &ns,
                    &mut result.metadata,
                    &mut edits,
                    &mut has_apa_edits,
                    &mut crs,
                    active_ctx,
                    &mut cur_loc_shown,
                    &mut cur_supplier,
                    &mut cur_cv_term,
                    &mut gps_alt_raw,
                    &mut gps_alt_ref_below,
                );
                stack.push((uri, local));
                text_buf.clear();
            }
            Ok(Event::Empty(e)) => {
                ns.push_from_start(&e);
                let qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let (uri, local) = {
                    let (u, l) = ns.resolve_uri(&qname);
                    (u.to_string(), l.to_string())
                };
                let active_ctx = struct_context_for(&uri, &local)
                    .or_else(|| ctx_stack.last().copied())
                    .unwrap_or(StructContext::None);

                let is_struct_li = local == "li"
                    && is_direct_struct_container(&stack, active_ctx);
                if is_struct_li {
                    match active_ctx {
                        StructContext::LocationShown => cur_loc_shown = Some(LocationInfo::default()),
                        StructContext::ImageSupplier => cur_supplier = Some(ImageSupplier::default()),
                        StructContext::AboutCvTerm | StructContext::Genre => {
                            cur_cv_term = Some(CvTerm::default())
                        }
                        _ => {}
                    }
                }

                parse_element_attributes(
                    &e,
                    &ns,
                    &mut result.metadata,
                    &mut edits,
                    &mut has_apa_edits,
                    &mut crs,
                    active_ctx,
                    &mut cur_loc_shown,
                    &mut cur_supplier,
                    &mut cur_cv_term,
                    &mut gps_alt_raw,
                    &mut gps_alt_ref_below,
                );

                if is_struct_li {
                    flush_struct_item(
                        active_ctx,
                        &mut cur_loc_shown,
                        &mut cur_supplier,
                        &mut cur_cv_term,
                        &mut locations_shown_list,
                        &mut result.metadata,
                    );
                }
                ns.pop();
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
            Ok(Event::End(_)) => {
                let (uri, local) = stack.pop().unwrap_or_default();
                let active_ctx = ctx_stack.pop().unwrap_or(StructContext::None);
                let text = text_buf.trim().to_string();

                if !text.is_empty() {
                    if local == "li" {
                        let parent = parent_property(&stack);
                        if matches!(
                            parent,
                            Some((NS_IPTC_EXT, "CvTermName") | ("", "CvTermName"))
                        ) {
                            if let Some(term) = cur_cv_term.as_mut()
                                && (term.cv_term_name.is_empty()
                                    || current_lang
                                        .as_deref()
                                        .is_some_and(|l| l.eq_ignore_ascii_case("x-default")))
                            {
                                term.cv_term_name = text.clone();
                            }
                        } else {
                            apply_list_item(
                                parent,
                                &text,
                                current_lang.as_deref(),
                                &mut result.metadata,
                                &mut crs,
                            );
                        }
                    } else {
                        apply_scalar_property(
                            &uri,
                            &local,
                            &text,
                            &mut result.metadata,
                            &mut edits,
                            &mut has_apa_edits,
                            &mut crs,
                            active_ctx,
                            &mut cur_loc_shown,
                            &mut cur_supplier,
                            &mut cur_cv_term,
                            &mut gps_alt_raw,
                            &mut gps_alt_ref_below,
                        );
                    }
                }

                if local == "li" {
                    if is_direct_struct_container(&stack, active_ctx) {
                        flush_struct_item(
                            active_ctx,
                            &mut cur_loc_shown,
                            &mut cur_supplier,
                            &mut cur_cv_term,
                            &mut locations_shown_list,
                            &mut result.metadata,
                        );
                    }
                    current_lang = None;
                }

                ns.pop();
                text_buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    if let Some(alt) = gps_alt_raw {
        result.metadata.gps_altitude = Some(if gps_alt_ref_below { -alt.abs() } else { alt });
    }

    // Populate primary `location_shown` + `extra_locations_shown`
    if !locations_shown_list.is_empty() {
        result.metadata.location_shown = locations_shown_list.remove(0);
        result.metadata.extra_locations_shown = locations_shown_list;
    }

    // Sync `title` from `localized_titles` (`x-default` wins, else first)
    if result.metadata.title.is_empty() && !result.metadata.localized_titles.is_empty() {
        if let Some(def) = result
            .metadata
            .localized_titles
            .iter()
            .find(|lt| lt.language.eq_ignore_ascii_case("x-default"))
        {
            result.metadata.title = def.value.clone();
        } else {
            result.metadata.title = result.metadata.localized_titles[0].value.clone();
        }
    }

    if has_apa_edits {
        result.edits = Some(edits);
    } else if let Some(crs_edits) = crs.finalize() {
        result.edits = Some(crs_edits);
    }

    result.metadata.has_saved_metadata = result.metadata.has_descriptive_content();
    result
}

fn extract_xml_lang(e: &BytesStart<'_>) -> Option<String> {
    for attr in e.attributes().flatten() {
        let k = String::from_utf8_lossy(attr.key.as_ref());
        if k == "xml:lang" {
            let v = String::from_utf8_lossy(&attr.value).trim().to_string();
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

fn struct_context_for(uri: &str, local: &str) -> Option<StructContext> {
    match (uri, local) {
        (_, "CreatorContactInfo") => Some(StructContext::ContactInfo),
        (NS_IPTC_EXT, "LocationCreated") | ("", "LocationCreated") => {
            Some(StructContext::LocationCreated)
        }
        (NS_IPTC_EXT, "LocationShown") | ("", "LocationShown") => Some(StructContext::LocationShown),
        (NS_PLUS, "ImageSupplier") | (NS_IPTC_EXT, "ImageSupplier") | ("", "ImageSupplier") => {
            Some(StructContext::ImageSupplier)
        }
        (NS_IPTC_EXT, "AboutCvTerm") | ("", "AboutCvTerm") => Some(StructContext::AboutCvTerm),
        (NS_IPTC_EXT, "Genre") | ("", "Genre") => Some(StructContext::Genre),
        _ => None,
    }
}

fn is_direct_struct_container(stack: &[(String, String)], ctx: StructContext) -> bool {
    let Some((uri, loc)) = parent_property(stack) else {
        return false;
    };
    struct_context_for(uri, loc) == Some(ctx)
}

fn flush_struct_item(
    ctx: StructContext,
    cur_loc_shown: &mut Option<LocationInfo>,
    cur_supplier: &mut Option<ImageSupplier>,
    cur_cv_term: &mut Option<CvTerm>,
    locations_shown_list: &mut Vec<LocationInfo>,
    meta: &mut PhotoMetadata,
) {
    match ctx {
        StructContext::LocationShown => {
            if let Some(loc) = cur_loc_shown.take()
                && !loc.is_empty()
            {
                locations_shown_list.push(loc);
            }
        }
        StructContext::ImageSupplier => {
            if let Some(sup) = cur_supplier.take()
                && !sup.is_empty()
                && !meta.image_suppliers.contains(&sup)
            {
                meta.image_suppliers.push(sup);
            }
        }
        StructContext::AboutCvTerm => {
            if let Some(term) = cur_cv_term.take()
                && !term.is_empty()
                && !meta.media_topics.contains(&term)
            {
                meta.media_topics.push(term);
            }
        }
        StructContext::Genre => {
            if let Some(term) = cur_cv_term.take()
                && !term.is_empty()
                && !meta.genres.contains(&term)
            {
                meta.genres.push(term);
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_element_attributes(
    e: &BytesStart<'_>,
    ns: &NsStack,
    meta: &mut PhotoMetadata,
    edits: &mut EditSettings,
    has_apa_edits: &mut bool,
    crs: &mut CrsAccumulator,
    ctx: StructContext,
    cur_loc_shown: &mut Option<LocationInfo>,
    cur_supplier: &mut Option<ImageSupplier>,
    cur_cv_term: &mut Option<CvTerm>,
    gps_alt_raw: &mut Option<f64>,
    gps_alt_ref_below: &mut bool,
) {
    for attr in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
        if key == "xmlns"
            || key.starts_with("xmlns:")
            || key == "rdf:about"
            || key == "xml:lang"
            || key == "rdf:parseType"
            || key == "x:xmptk"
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
        let (uri, local) = ns.resolve_uri(&key);
        apply_scalar_property(
            uri,
            local,
            trimmed,
            meta,
            edits,
            has_apa_edits,
            crs,
            ctx,
            cur_loc_shown,
            cur_supplier,
            cur_cv_term,
            gps_alt_raw,
            gps_alt_ref_below,
        );
    }
}

fn parent_property(stack: &[(String, String)]) -> Option<(&str, &str)> {
    for (uri, loc) in stack.iter().rev() {
        if !matches!(loc.as_str(), "li" | "Bag" | "Seq" | "Alt" | "Description") {
            return Some((uri.as_str(), loc.as_str()));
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
    prop: Option<(&str, &str)>,
    text: &str,
    lang: Option<&str>,
    meta: &mut PhotoMetadata,
    crs: &mut CrsAccumulator,
) {
    let Some((uri, loc)) = prop else {
        return;
    };

    if uri == NS_CRS {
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

    match (uri, loc) {
        (NS_DC, "subject") | ("", "subject") => {
            meta.add_keyword(text);
        }
        (NS_DC, "creator") | ("", "creator") => {
            if !meta.creators.iter().any(|c| c == text) {
                meta.creators.push(text.to_string());
            }
        }
        (NS_DC, "description") | ("", "description") => {
            if meta.description.is_empty()
                || lang.is_some_and(|l| l.eq_ignore_ascii_case("x-default"))
            {
                meta.description = text.to_string();
            }
        }
        (NS_DC, "title") | ("", "title") => {
            let tag = lang.unwrap_or("x-default").to_string();
            if !meta
                .localized_titles
                .iter()
                .any(|lt| lt.language == tag && lt.value == text)
            {
                meta.localized_titles.push(LocalizedText {
                    language: tag.clone(),
                    value: text.to_string(),
                });
            }
            if tag.eq_ignore_ascii_case("x-default") || meta.title.is_empty() {
                meta.title = text.to_string();
            }
        }
        (NS_DC, "rights") | ("", "rights") => {
            if meta.copyright.is_empty()
                || lang.is_some_and(|l| l.eq_ignore_ascii_case("x-default"))
            {
                meta.copyright = text.to_string();
            }
        }
        (NS_XMP_RIGHTS, "UsageTerms") | ("", "UsageTerms") => {
            if meta.rights_usage_terms.is_empty()
                || lang.is_some_and(|l| l.eq_ignore_ascii_case("x-default"))
            {
                meta.rights_usage_terms = text.to_string();
            }
        }
        (NS_IPTC_EXT, "PersonInImage") | ("", "PersonInImage") => {
            meta.add_person(text);
        }
        (NS_IPTC_EXT, "Event") | ("", "Event") => {
            if meta.event.is_empty() || lang.is_some_and(|l| l.eq_ignore_ascii_case("x-default")) {
                meta.event = text.to_string();
            }
        }
        (NS_IPTC_CORE, "AltTextAccessibility") | ("", "AltTextAccessibility") => {
            if meta.alt_text.is_empty()
                || lang.is_some_and(|l| l.eq_ignore_ascii_case("x-default"))
            {
                meta.alt_text = text.to_string();
            }
        }
        (NS_IPTC_CORE, "ExtDescrAccessibility") | ("", "ExtDescrAccessibility") => {
            if meta.extended_description.is_empty()
                || lang.is_some_and(|l| l.eq_ignore_ascii_case("x-default"))
            {
                meta.extended_description = text.to_string();
            }
        }
        (NS_IPTC_CORE, "Scene") | ("", "Scene") => {
            if !meta.scene.iter().any(|s| s == text) {
                meta.scene.push(text.to_string());
            }
        }
        (NS_IPTC_CORE, "SubjectCode") | ("", "SubjectCode") => {
            if !meta.subject_code.iter().any(|s| s == text) {
                meta.subject_code.push(text.to_string());
            }
        }
        (NS_IPTC_EXT, "OrganisationInImageName") | ("", "OrganisationInImageName") => {
            if !meta.organisation_in_image.iter().any(|s| s == text) {
                meta.organisation_in_image.push(text.to_string());
            }
        }
        (NS_IPTC_EXT, "OrganisationInImageCode") | ("", "OrganisationInImageCode") => {
            if !meta.organisation_in_image_code.iter().any(|s| s == text) {
                meta.organisation_in_image_code.push(text.to_string());
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_scalar_property(
    uri: &str,
    loc: &str,
    value: &str,
    meta: &mut PhotoMetadata,
    edits: &mut EditSettings,
    has_apa_edits: &mut bool,
    crs: &mut CrsAccumulator,
    ctx: StructContext,
    cur_loc_shown: &mut Option<LocationInfo>,
    cur_supplier: &mut Option<ImageSupplier>,
    cur_cv_term: &mut Option<CvTerm>,
    gps_alt_raw: &mut Option<f64>,
    gps_alt_ref_below: &mut bool,
) {
    // Custom Aagedal Photo Agent Rust non-destructive edit namespace (`apa:`)
    if uri == NS_APA {
        apply_apa_scalar(loc, value, edits, has_apa_edits);
        return;
    }

    // SwiftUI Aagedal Photo Agent app-private develop namespace (`aaphoto:`) interop
    if uri == NS_AAPHOTO {
        if loc == "RAWDecodeProfile" {
            if let Some(profile) = crate::edits::RawDecodeProfile::from_stored_str(value) {
                crs.edits.raw_decode_profile = Some(profile);
                crs.has_crs = true;
            }
            return;
        }
        if let Ok(v) = value.parse::<f32>() {
            match loc {
                "GlobalDensity" => {
                    crs.edits.density = v;
                    crs.has_crs = true;
                }
                "FilmGrain" => {
                    crs.edits.grain_amount = v.clamp(0.0, 100.0);
                    crs.has_crs = true;
                }
                "FilmGrainCoarseness" => {
                    crs.edits.grain_size = v.clamp(0.0, 100.0);
                    crs.has_crs = true;
                }
                "FilmHalation" => {
                    crs.edits.halation = v.clamp(0.0, 100.0);
                    crs.has_crs = true;
                }
                "FilmBloom" => {
                    crs.edits.bloom = v.clamp(0.0, 100.0);
                    crs.has_crs = true;
                }
                "FilmEdgeBlur" | "EdgeBlur" => {
                    crs.edits.edge_blur = v.clamp(0.0, 100.0);
                    crs.has_crs = true;
                }
                "FilmVignette" => {
                    crs.edits.vignette_amount = v.clamp(-100.0, 100.0);
                    crs.has_crs = true;
                }
                _ => {}
            }
        }
        return;
    }

    // Adobe Camera Raw (`crs:`) interoperability (Lightroom / ACR / SwiftUI Aagedal Photo Agent)
    if uri == NS_CRS {
        apply_crs_scalar(loc, value, crs);
        return;
    }

    // Structured sub-objects
    match ctx {
        StructContext::ContactInfo => {
            if apply_contact_field(loc, value, meta) {
                return;
            }
        }
        StructContext::LocationCreated => {
            if apply_location_field(loc, value, &mut meta.location_created) {
                return;
            }
        }
        StructContext::LocationShown => {
            let target = cur_loc_shown.get_or_insert_with(LocationInfo::default);
            if apply_location_field(loc, value, target) {
                return;
            }
        }
        StructContext::ImageSupplier => {
            let sup = cur_supplier.get_or_insert_with(ImageSupplier::default);
            match loc {
                "ImageSupplierName" => {
                    sup.name = value.to_string();
                    return;
                }
                "ImageSupplierID" => {
                    sup.id = value.to_string();
                    return;
                }
                _ => {}
            }
        }
        StructContext::AboutCvTerm | StructContext::Genre => {
            let term = cur_cv_term.get_or_insert_with(CvTerm::default);
            match loc {
                "CvId" => {
                    term.cv_id = value.to_string();
                    return;
                }
                "CvTermId" => {
                    term.cv_term_id = value.to_string();
                    return;
                }
                "CvTermName" => {
                    term.cv_term_name = value.to_string();
                    return;
                }
                "CvTermRefinedAbout" => {
                    term.cv_term_refined_about = value.to_string();
                    return;
                }
                _ => {}
            }
        }
        StructContext::None => {}
    }

    // Also allow flattened `Ci*` attributes on `<rdf:Description>`
    if loc.starts_with("Ci") && apply_contact_field(loc, value, meta) {
        return;
    }

    match (uri, loc) {
        (NS_PHOTOSHOP, "Headline") | ("", "Headline") => meta.headline = value.to_string(),
        (NS_DC, "description") | ("", "description") => meta.description = value.to_string(),
        (NS_DC, "title") | ("", "title") => meta.title = value.to_string(),
        (NS_DC, "rights") | ("", "rights") => meta.copyright = value.to_string(),
        (NS_XMP_RIGHTS, "UsageTerms") | ("", "UsageTerms") => {
            meta.rights_usage_terms = value.to_string();
        }
        (NS_XMP_RIGHTS, "WebStatement") | ("", "WebStatement") => {
            meta.web_statement = value.to_string();
        }
        (NS_PHOTOSHOP, "Credit") | ("", "Credit") => meta.credit = value.to_string(),
        (NS_PHOTOSHOP, "Source") | ("", "Source") => meta.source = value.to_string(),
        (NS_PHOTOSHOP, "Instructions") | ("", "Instructions") => {
            meta.instructions = value.to_string();
        }
        (NS_PHOTOSHOP, "TransmissionReference") | ("", "TransmissionReference") => {
            meta.job_id = value.to_string();
        }
        (NS_PHOTOSHOP, "CaptionWriter") | ("", "CaptionWriter") => {
            meta.caption_writer = value.to_string();
        }
        (NS_PHOTOSHOP, "AuthorsPosition") | ("", "AuthorsPosition") => {
            meta.creator_job_title = value.to_string();
        }
        (NS_PHOTOSHOP, "Urgency") | ("", "Urgency") => {
            if let Ok(v) = value.parse::<u8>()
                && (1..=8).contains(&v)
            {
                meta.urgency = Some(v);
            }
        }
        (NS_IPTC_EXT, "Event") | ("", "Event") => meta.event = value.to_string(),
        (NS_IPTC_CORE, "IntellectualGenre") | ("", "IntellectualGenre") => {
            meta.intellectual_genre = value.to_string();
        }
        (NS_IPTC_CORE, "AltTextAccessibility") | ("", "AltTextAccessibility") => {
            meta.alt_text = value.to_string();
        }
        (NS_IPTC_CORE, "ExtDescrAccessibility") | ("", "ExtDescrAccessibility") => {
            meta.extended_description = value.to_string();
        }
        (NS_IPTC_EXT, "DigImageGUID") | ("", "DigImageGUID") => {
            meta.digital_image_guid = value.to_string();
        }
        (NS_PLUS, "ImageSupplierImageID") => {
            meta.image_supplier_image_id = value.to_string();
        }
        (NS_IPTC_EXT, "ImageSupplierImageID") => {
            if meta.image_supplier_image_id.is_empty() {
                meta.image_supplier_image_id = value.to_string();
            }
        }
        (NS_PHOTOSHOP, "City") | ("", "City") => meta.location_created.city = value.to_string(),
        (NS_PHOTOSHOP, "State") | ("", "State") => meta.location_created.state = value.to_string(),
        (NS_PHOTOSHOP, "Country") | ("", "Country") => {
            meta.location_created.country = value.to_string();
        }
        (NS_IPTC_CORE, "Location") | ("", "Location") => {
            meta.location_created.sublocation = value.to_string();
        }
        (NS_IPTC_CORE, "CountryCode") | ("", "CountryCode") => {
            meta.location_created.country_code = value.to_string();
        }
        (NS_PHOTOSHOP, "DateCreated") | ("", "DateCreated") => {
            meta.date_created = Some(value.to_string());
        }
        (NS_XMP, "CreateDate") | (NS_EXIF, "DateTimeOriginal") => {
            if meta.date_created.is_none() {
                meta.date_created = Some(value.to_string());
            }
        }
        (NS_IPTC_EXT, "DigitalSourceType") | ("", "DigitalSourceType") => {
            meta.digital_source_type = DigitalSourceType::from_uri_or_label(value);
        }
        (NS_XMP, "Rating") | ("", "Rating") => {
            if let Ok(r) = value.parse::<f64>() {
                let ri = r.round() as i32;
                if ri < 0 {
                    meta.rejected = true;
                    meta.rating = 0;
                } else {
                    meta.rating = ri.clamp(0, 5) as u8;
                    meta.rejected = false;
                }
            }
        }
        (NS_XMP, "Label") | ("", "Label") => {
            meta.color_label = ColorLabel::from_xmp(value);
        }
        (NS_EXIF, "GPSLatitude") | ("", "GPSLatitude") => {
            meta.gps_latitude = parse_xmp_gps_coord(value, true);
        }
        (NS_EXIF, "GPSLongitude") | ("", "GPSLongitude") => {
            meta.gps_longitude = parse_xmp_gps_coord(value, false);
        }
        (NS_EXIF, "GPSAltitude") => {
            *gps_alt_raw = parse_xmp_rational_or_float(value);
        }
        (NS_EXIF, "GPSAltitudeRef") => {
            *gps_alt_ref_below = value == "1";
        }
        _ => {}
    }
}

fn apply_contact_field(loc: &str, value: &str, meta: &mut PhotoMetadata) -> bool {
    match loc {
        "CiAdrExtadr" => meta.contact.address = value.to_string(),
        "CiAdrCity" => meta.contact.city = value.to_string(),
        "CiAdrRegion" => meta.contact.region = value.to_string(),
        "CiAdrPcode" => meta.contact.postal_code = value.to_string(),
        "CiAdrCtry" => meta.contact.country = value.to_string(),
        "CiEmailWork" => meta.contact.email = value.to_string(),
        "CiTelWork" => meta.contact.phone = value.to_string(),
        "CiUrlWork" => meta.contact.website = value.to_string(),
        _ => return false,
    }
    true
}

fn apply_location_field(loc: &str, value: &str, target: &mut LocationInfo) -> bool {
    match loc {
        "Sublocation" => target.sublocation = value.to_string(),
        "City" => target.city = value.to_string(),
        "ProvinceState" => target.state = value.to_string(),
        "CountryName" => target.country = value.to_string(),
        "CountryCode" => target.country_code = value.to_string(),
        _ => return false,
    }
    true
}

fn apply_apa_scalar(loc: &str, value: &str, edits: &mut EditSettings, has_apa_edits: &mut bool) {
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
        "ToneMapping" => {
            edits.tone_mapping = ToneMappingMode::from_code(value);
            *has_apa_edits = true;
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
        "WatermarksJson" => {
            if let Ok(parsed) = serde_json::from_str::<Vec<crate::edits::WatermarkLayer>>(value)
                && !parsed.is_empty()
            {
                edits.watermarks = parsed;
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
        "DefaultVersionId" => {
            if let Ok(vid) = value.trim().parse::<u64>() {
                edits.default_version_id = Some(vid);
                *has_apa_edits = true;
            }
            return;
        }
        "RawDecodeProfile" => {
            if let Some(profile) = crate::edits::RawDecodeProfile::from_stored_str(value) {
                edits.raw_decode_profile = Some(profile);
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
            "HighlightRecovery" => {
                edits.highlight_recovery = v.clamp(0.0, 100.0);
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
            "LumaNR" => {
                edits.luma_noise_reduction = v.clamp(0.0, 100.0);
                *has_apa_edits = true;
            }
            "ChromaNR" => {
                edits.chroma_noise_reduction = v.clamp(0.0, 100.0);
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
            "EdgeBlur" => {
                edits.edge_blur = v;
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
}

fn apply_crs_scalar(loc: &str, value: &str, crs: &mut CrsAccumulator) {
    match loc {
        "AlreadyApplied" => {
            crs.already_applied = value.eq_ignore_ascii_case("true") || value == "1";
            return;
        }
        "HasCrop" => {
            let flag = value.eq_ignore_ascii_case("true") || value == "1";
            crs.has_crop = Some(flag);
            if flag {
                crs.has_crs = true;
            }
            return;
        }
        "WhiteBalance" => {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                crs.white_balance_mode = Some(trimmed.to_string());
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
        "LuminanceSmoothing" => {
            crs.edits.luma_noise_reduction = v.clamp(0.0, 100.0);
            crs.has_crs = true;
        }
        "ColorNoiseReduction" => {
            crs.edits.chroma_noise_reduction = v.clamp(0.0, 100.0);
            crs.has_crs = true;
        }
        "IncrementalTemperature" => {
            crs.edits.temperature = v.clamp(-100.0, 100.0);
            crs.has_incremental_temp = true;
            crs.has_crs = true;
        }
        "Temperature" => {
            if v.is_finite() && v > 500.0 {
                crs.abs_temperature_k = Some(v);
                crs.has_crs = true;
            }
        }
        "AsShotTemperature" => {
            if v.is_finite() && v > 500.0 {
                crs.as_shot_temperature_k = Some(v);
            }
        }
        "IncrementalTint" => {
            crs.edits.tint = v.clamp(-100.0, 100.0);
            crs.has_incremental_tint = true;
            crs.has_crs = true;
        }
        "Tint" => {
            if v.is_finite() {
                crs.abs_tint = Some(v);
                crs.has_crs = true;
            }
        }
        "AsShotTint" => {
            if v.is_finite() {
                crs.as_shot_tint = Some(v);
            }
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
    "xmlns:plus",
    "xmlns:exif",
    "xmlns:tiff",
    "xmlns:crs",
    "xmlns:apa",
    "xmlns:aaphoto",
];

fn is_managed_attr_uri(
    uri: &str,
    loc: &str,
    manage_edits: bool,
    export_opts: Option<&XmpExportOptions<'_>>,
) -> bool {
    if uri == NS_APA {
        return manage_edits || export_opts.is_some();
    }
    if uri == NS_AAPHOTO {
        return export_opts.is_some() || (manage_edits && loc == "RAWDecodeProfile");
    }
    if uri == NS_CRS {
        if export_opts.is_some() {
            // Exports replace the entire crs block cleanly (or re-emit AlreadyApplied="True")
            return true;
        }
        if !manage_edits {
            // CRITICAL: descriptive metadata writes MUST preserve existing ACR/Lightroom edits untouched!
            return false;
        }
        return matches!(
            loc,
            "Version"
                | "ProcessVersion"
                | "HasSettings"
                | "AlreadyApplied"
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
                | "LuminanceSmoothing"
                | "ColorNoiseReduction"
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

    if let Some(opts) = export_opts {
        if opts.normalize_orientation && (uri == NS_TIFF || uri == NS_EXIF) && loc == "Orientation"
        {
            return true;
        }
        if opts.creator_tool.is_some() && uri == NS_XMP && loc == "CreatorTool" {
            return true;
        }
        if matches!(uri, NS_GIMAGE | NS_GDEPTH | NS_XMP_GIMG) {
            return true;
        }
        if uri == NS_DCTERMS && loc == "provenance" {
            return true;
        }
    }

    matches!(
        (uri, loc),
        (NS_XMP, "Rating")
            | (NS_XMP, "Label")
            | (NS_DC, "title")
            | (NS_DC, "description")
            | (NS_DC, "rights")
            | (NS_XMP_RIGHTS, "UsageTerms")
            | (NS_IPTC_CORE, "AltTextAccessibility")
            | (NS_IPTC_CORE, "ExtDescrAccessibility")
            | (NS_PHOTOSHOP, "Headline")
            | (NS_PHOTOSHOP, "Credit")
            | (NS_PHOTOSHOP, "Source")
            | (NS_PHOTOSHOP, "DateCreated")
            | (NS_PHOTOSHOP, "City")
            | (NS_PHOTOSHOP, "State")
            | (NS_PHOTOSHOP, "Country")
            | (NS_PHOTOSHOP, "Instructions")
            | (NS_PHOTOSHOP, "TransmissionReference")
            | (NS_PHOTOSHOP, "CaptionWriter")
            | (NS_PHOTOSHOP, "AuthorsPosition")
            | (NS_PHOTOSHOP, "Urgency")
            | (NS_IPTC_CORE, "Location")
            | (NS_IPTC_CORE, "CountryCode")
            | (NS_IPTC_CORE, "IntellectualGenre")
            | (NS_IPTC_EXT, "DigitalSourceType")
            | (NS_IPTC_EXT, "Event")
            | (NS_IPTC_EXT, "DigImageGUID")
            | (NS_IPTC_EXT, "ImageSupplierImageID")
            | (NS_PLUS, "ImageSupplierImageID")
            | (NS_XMP_RIGHTS, "WebStatement")
            | (NS_EXIF, "GPSLatitude")
            | (NS_EXIF, "GPSLongitude")
            | (NS_EXIF, "GPSAltitude")
            | (NS_EXIF, "GPSAltitudeRef")
    )
}

fn is_managed_child_uri(
    uri: &str,
    loc: &str,
    manage_edits: bool,
    export_opts: Option<&XmpExportOptions<'_>>,
) -> bool {
    if uri == NS_CRS {
        if export_opts.is_some() {
            return true;
        }
        if !manage_edits {
            return false;
        }
        return matches!(
            loc,
            "ToneCurvePV2012"
                | "ToneCurvePV2012Red"
                | "ToneCurvePV2012Green"
                | "ToneCurvePV2012Blue"
        );
    }
    if uri == NS_AAPHOTO && export_opts.is_some() {
        return true;
    }

    if let Some(opts) = export_opts {
        if (uri == NS_XMP && loc == "Thumbnails")
            || matches!(uri, NS_GIMAGE | NS_GDEPTH | NS_XMP_GIMG)
            || (uri == NS_DCTERMS && loc == "provenance")
        {
            return true;
        }
        if opts.strip_redaction_regions
            && ((uri == NS_MWG_RS && loc == "Regions")
                || (uri == NS_MS_PHOTO && loc == "RegionInfo")
                || (uri == NS_IPTC_EXT && loc == "ImageRegion"))
        {
            return true;
        }
    }

    // Also match scalar-encoded-as-element properties (e.g. `<photoshop:Headline>...</photoshop:Headline>`)
    if is_managed_attr_uri(uri, loc, manage_edits, export_opts) {
        return true;
    }

    matches!(
        (uri, loc),
        (NS_DC, "title")
            | (NS_DC, "description")
            | (NS_DC, "rights")
            | (NS_DC, "creator")
            | (NS_DC, "subject")
            | (NS_XMP_RIGHTS, "UsageTerms")
            | (NS_IPTC_EXT, "PersonInImage")
            | (NS_IPTC_EXT, "LocationCreated")
            | (NS_IPTC_EXT, "LocationShown")
            | (NS_IPTC_EXT, "Event")
            | (NS_IPTC_EXT, "OrganisationInImageName")
            | (NS_IPTC_EXT, "OrganisationInImageCode")
            | (NS_IPTC_EXT, "AboutCvTerm")
            | (NS_IPTC_EXT, "Genre")
            | (NS_IPTC_EXT, "ImageSupplier")
            | (NS_PLUS, "ImageSupplier")
            | (NS_IPTC_CORE, "CreatorContactInfo")
            | (NS_IPTC_CORE, "Scene")
            | (NS_IPTC_CORE, "SubjectCode")
            | (NS_IPTC_CORE, "AltTextAccessibility")
            | (NS_IPTC_CORE, "ExtDescrAccessibility")
    )
}

fn extract_preserved_xmp(
    existing_xml: &str,
    manage_edits: bool,
    export_opts: Option<&XmpExportOptions<'_>>,
) -> PreservedXmp {
    let mut out = PreservedXmp::default();
    let mut reader = Reader::from_str(existing_xml);
    reader.config_mut().trim_text(false);

    let mut ns = NsStack::default();
    let mut buf = Vec::new();
    let mut in_desc = false;
    let mut desc_depth = 0usize;
    let mut capture_depth = 0usize;
    let mut capture_buf = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                ns.push_from_start(&e);
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if !in_desc {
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
                        collect_desc_attrs(&e, &ns, manage_edits, export_opts, &mut out);
                    }
                } else {
                    desc_depth += 1;
                    if capture_depth > 0 {
                        capture_depth += 1;
                        capture_buf.push('<');
                        capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                        capture_buf.push('>');
                    } else if desc_depth == 2 {
                        let (uri, loc) = ns.resolve_uri(&name);
                        if !is_managed_child_uri(uri, loc, manage_edits, export_opts) {
                            capture_depth = 1;
                            capture_buf.clear();
                            capture_buf.push('<');
                            capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                            capture_buf.push('>');
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                ns.push_from_start(&e);
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if !in_desc && local_name(&name) == "Description" {
                    collect_desc_attrs(&e, &ns, manage_edits, export_opts, &mut out);
                } else if in_desc {
                    if capture_depth > 0 {
                        capture_buf.push('<');
                        capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                        capture_buf.push_str("/>");
                    } else if desc_depth == 1 {
                        let (uri, loc) = ns.resolve_uri(&name);
                        if !is_managed_child_uri(uri, loc, manage_edits, export_opts) {
                            out.extra_children
                                .push(format!("<{}/>", String::from_utf8_lossy(e.as_ref())));
                        }
                    }
                }
                ns.pop();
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
                ns.pop();
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn collect_desc_attrs(
    e: &BytesStart<'_>,
    ns: &NsStack,
    manage_edits: bool,
    export_opts: Option<&XmpExportOptions<'_>>,
    out: &mut PreservedXmp,
) {
    for attr in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
        let val = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).to_string());
        if key == "xmlns" || key.starts_with("xmlns:") {
            if key.starts_with("xmlns:")
                && !MANAGED_XMLNS.contains(&key.as_str())
                && key != "xmlns:x"
                && key != "xmlns:rdf"
            {
                out.extra_xmlns.entry(key).or_insert(val);
            }
        } else if key != "rdf:about" {
            let (uri, loc) = ns.resolve_uri(&key);
            if !is_managed_attr_uri(uri, loc, manage_edits, export_opts) {
                if let Some(existing) = out.extra_attrs.iter_mut().find(|(k, _)| k == &key) {
                    existing.1 = val;
                } else {
                    out.extra_attrs.push((key, val));
                }
            }
        }
    }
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
///
/// When `edits` is `None`, ALL existing `crs:*`, `apa:*`, and `aaphoto:*` develop properties
/// in `existing_xml` are preserved untouched!
pub fn serialize_xmp_preserving(
    existing_xml: Option<&str>,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> String {
    serialize_xmp_internal(existing_xml, meta, edits, None)
}

/// Serialize XMP for a rendered export file: stamps `xmp:CreatorTool`, marks baked edits with
/// `crs:AlreadyApplied="True"`, normalizes orientation to 1, and strips source thumbnails/regions
/// when redactions are active.
pub fn serialize_export_xmp(
    existing_xml: Option<&str>,
    meta: &PhotoMetadata,
    opts: &XmpExportOptions<'_>,
) -> String {
    serialize_xmp_internal(existing_xml, meta, opts.baked_edits, Some(opts))
}

fn serialize_xmp_internal(
    existing_xml: Option<&str>,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    export_opts: Option<&XmpExportOptions<'_>>,
) -> String {
    let manage_edits = edits.is_some();
    let preserved = existing_xml
        .map(|x| extract_preserved_xmp(x, manage_edits, export_opts))
        .unwrap_or_default();

    let mut xml = String::with_capacity(3072);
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
         \x20   xmlns:plus=\"http://ns.useplus.org/ldf/xmp/1.0/\"\n\
         \x20   xmlns:exif=\"http://ns.adobe.com/exif/1.0/\"\n\
         \x20   xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\"\n\
         \x20   xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n\
         \x20   xmlns:apa=\"https://aagedal.me/ns/photo-agent/1.0/\"\n\
         \x20   xmlns:aaphoto=\"http://aagedal.me/ns/photo/1.0/\"",
    );

    for (k, v) in &preserved.extra_xmlns {
        xml.push_str(&format!("\n    {k}=\"{}\"", escape_xml(v)));
    }
    for (k, v) in &preserved.extra_attrs {
        xml.push_str(&format!("\n    {k}=\"{}\"", escape_xml(v)));
    }

    if let Some(opts) = export_opts {
        if let Some(tool) = opts.creator_tool {
            xml.push_str(&format!("\n    xmp:CreatorTool=\"{}\"", escape_xml(tool)));
        }
        if opts.normalize_orientation {
            xml.push_str("\n    tiff:Orientation=\"1\"\n    exif:Orientation=\"1\"");
        }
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
    if let Some(u) = meta.urgency
        && (1..=8).contains(&u)
    {
        xml.push_str(&format!("\n    photoshop:Urgency=\"{u}\""));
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
    if !meta.digital_image_guid.trim().is_empty() {
        xml.push_str(&format!(
            "\n    Iptc4xmpExt:DigImageGUID=\"{}\"",
            escape_xml(meta.digital_image_guid.trim())
        ));
    }
    if !meta.image_supplier_image_id.trim().is_empty() {
        xml.push_str(&format!(
            "\n    plus:ImageSupplierImageID=\"{}\"",
            escape_xml(meta.image_supplier_image_id.trim())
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
    if let Some(alt) = meta.gps_altitude
        && alt.is_finite()
    {
        let num = (alt.abs() * 100.0).round() as u64;
        let alt_ref = if alt < 0.0 { 1 } else { 0 };
        xml.push_str(&format!(
            "\n    exif:GPSAltitude=\"{num}/100\"\n    exif:GPSAltitudeRef=\"{alt_ref}\""
        ));
    }

    if let Some(e) = edits
        && !e.is_identity()
    {
        let already_applied = if export_opts.is_some() {
            "True"
        } else {
            "False"
        };
        // Standard Adobe Camera Raw `crs:` attributes for round-trip interop with ACR / Lightroom / SwiftUI APA
        xml.push_str(&format!(
            "\n    crs:Version=\"16.0\"\n    crs:ProcessVersion=\"11.0\"\n    crs:HasSettings=\"True\"\n    crs:AlreadyApplied=\"{already_applied}\"\n    crs:Exposure2012=\"{:.2}\"\n    crs:Contrast2012=\"{:.0}\"\n    crs:Highlights2012=\"{:.0}\"\n    crs:Shadows2012=\"{:.0}\"\n    crs:Whites2012=\"{:.0}\"\n    crs:Blacks2012=\"{:.0}\"\n    crs:Clarity2012=\"{:.0}\"\n    crs:Dehaze=\"{:.0}\"\n    crs:Vibrance=\"{:.0}\"\n    crs:Saturation=\"{:.0}\"\n    crs:Sharpness=\"{:.0}\"\n    crs:IncrementalTemperature=\"{:.0}\"\n    crs:IncrementalTint=\"{:.0}\"",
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
        if e.luma_noise_reduction > 0.1 {
            xml.push_str(&format!(
                "\n    crs:LuminanceSmoothing=\"{:.0}\"",
                e.luma_noise_reduction
            ));
        }
        if e.chroma_noise_reduction > 0.1 {
            xml.push_str(&format!(
                "\n    crs:ColorNoiseReduction=\"{:.0}\"",
                e.chroma_noise_reduction
            ));
        }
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

        // Only write live `apa:` attributes on non-export saves (exports are already baked)
        if export_opts.is_none() {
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
            if e.highlight_recovery > 0.1 {
                xml.push_str(&format!(
                    "\n    apa:HighlightRecovery=\"{:.2}\"",
                    e.highlight_recovery
                ));
            }
            if e.tone_mapping != ToneMappingMode::Standard {
                xml.push_str(&format!(
                    "\n    apa:ToneMapping=\"{}\"",
                    e.tone_mapping.code()
                ));
            }
            if let Some(profile) = e.raw_decode_profile {
                xml.push_str(&format!(
                    "\n    apa:RawDecodeProfile=\"{}\"\n    aaphoto:RAWDecodeProfile=\"{}\"",
                    profile.as_str(),
                    profile.as_str()
                ));
            }
            if e.luma_noise_reduction > 0.1 {
                xml.push_str(&format!(
                    "\n    apa:LumaNR=\"{:.2}\"",
                    e.luma_noise_reduction
                ));
            }
            if e.chroma_noise_reduction > 0.1 {
                xml.push_str(&format!(
                    "\n    apa:ChromaNR=\"{:.2}\"",
                    e.chroma_noise_reduction
                ));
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
            if e.edge_blur > 0.1 {
                xml.push_str(&format!("\n    apa:EdgeBlur=\"{:.2}\"", e.edge_blur));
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
            if !e.watermarks.is_empty()
                && let Ok(json) = serde_json::to_string(&e.watermarks)
            {
                xml.push_str(&format!("\n    apa:WatermarksJson=\"{}\"", escape_xml(&json)));
            }
            if !e.versions.is_empty()
                && let Ok(json) = serde_json::to_string(&e.versions)
            {
                xml.push_str(&format!("\n    apa:VersionsJson=\"{}\"", escape_xml(&json)));
            }
            if let Some(def_vid) = e.default_version_id {
                xml.push_str(&format!("\n    apa:DefaultVersionId=\"{def_vid}\""));
            }
        }
    }

    xml.push_str(">\n");

    // dc:title — preserve ordered localized language alternatives independently of Headline!
    write_localized_titles(&mut xml, meta);

    if !meta.description.trim().is_empty() {
        write_alt(&mut xml, "dc:description", meta.description.trim());
    }
    if !meta.extended_description.trim().is_empty() {
        write_alt(
            &mut xml,
            "Iptc4xmpCore:ExtDescrAccessibility",
            meta.extended_description.trim(),
        );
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
    if !meta.organisation_in_image_code.is_empty() {
        write_bag(
            &mut xml,
            "Iptc4xmpExt:OrganisationInImageCode",
            &meta.organisation_in_image_code,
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
    if !meta.location_created.is_empty() {
        xml.push_str("   <Iptc4xmpExt:LocationCreated>\n    <rdf:Bag>\n     <rdf:li rdf:parseType=\"Resource\"");
        push_attr(
            &mut xml,
            "Iptc4xmpExt:Sublocation",
            &meta.location_created.sublocation,
        );
        push_attr(&mut xml, "Iptc4xmpExt:City", &meta.location_created.city);
        push_attr(
            &mut xml,
            "Iptc4xmpExt:ProvinceState",
            &meta.location_created.state,
        );
        push_attr(
            &mut xml,
            "Iptc4xmpExt:CountryName",
            &meta.location_created.country,
        );
        push_attr(
            &mut xml,
            "Iptc4xmpExt:CountryCode",
            &meta.location_created.country_code,
        );
        xml.push_str("/>\n    </rdf:Bag>\n   </Iptc4xmpExt:LocationCreated>\n");
    }
    let all_shown = meta.all_locations_shown();
    if !all_shown.is_empty() {
        xml.push_str("   <Iptc4xmpExt:LocationShown>\n    <rdf:Bag>\n");
        for loc in all_shown {
            xml.push_str("     <rdf:li rdf:parseType=\"Resource\"");
            push_attr(&mut xml, "Iptc4xmpExt:Sublocation", &loc.sublocation);
            push_attr(&mut xml, "Iptc4xmpExt:City", &loc.city);
            push_attr(&mut xml, "Iptc4xmpExt:ProvinceState", &loc.state);
            push_attr(&mut xml, "Iptc4xmpExt:CountryName", &loc.country);
            push_attr(&mut xml, "Iptc4xmpExt:CountryCode", &loc.country_code);
            xml.push_str("/>\n");
        }
        xml.push_str("    </rdf:Bag>\n   </Iptc4xmpExt:LocationShown>\n");
    }
    if !meta.image_suppliers.is_empty() {
        let non_empty: Vec<&ImageSupplier> =
            meta.image_suppliers.iter().filter(|s| !s.is_empty()).collect();
        if !non_empty.is_empty() {
            xml.push_str("   <plus:ImageSupplier>\n    <rdf:Seq>\n");
            for sup in non_empty {
                xml.push_str("     <rdf:li rdf:parseType=\"Resource\"");
                push_attr(&mut xml, "plus:ImageSupplierName", &sup.name);
                push_attr(&mut xml, "plus:ImageSupplierID", &sup.id);
                xml.push_str("/>\n");
            }
            xml.push_str("    </rdf:Seq>\n   </plus:ImageSupplier>\n");
        }
    }
    write_cv_terms(&mut xml, "Iptc4xmpExt:AboutCvTerm", &meta.media_topics);
    write_cv_terms(&mut xml, "Iptc4xmpExt:Genre", &meta.genres);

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

fn write_localized_titles(xml: &mut String, meta: &PhotoMetadata) {
    let mut entries: Vec<LocalizedText> = meta
        .localized_titles
        .iter()
        .filter(|lt| !lt.value.trim().is_empty())
        .cloned()
        .collect();
    let title_trimmed = meta.title.trim();
    if !title_trimmed.is_empty() {
        if let Some(existing) = entries
            .iter_mut()
            .find(|lt| lt.language.eq_ignore_ascii_case("x-default"))
        {
            existing.value = title_trimmed.to_string();
        } else {
            entries.insert(
                0,
                LocalizedText {
                    language: "x-default".to_string(),
                    value: title_trimmed.to_string(),
                },
            );
        }
    }
    if entries.is_empty() {
        return;
    }
    xml.push_str("   <dc:title>\n    <rdf:Alt>\n");
    for lt in entries {
        let lang = if lt.language.trim().is_empty() {
            "x-default"
        } else {
            lt.language.trim()
        };
        xml.push_str(&format!(
            "     <rdf:li xml:lang=\"{}\">{}</rdf:li>\n",
            escape_xml(lang),
            escape_xml(lt.value.trim())
        ));
    }
    xml.push_str("    </rdf:Alt>\n   </dc:title>\n");
}

fn write_cv_terms(xml: &mut String, tag: &str, terms: &[CvTerm]) {
    let non_empty: Vec<&CvTerm> = terms.iter().filter(|t| !t.is_empty()).collect();
    if non_empty.is_empty() {
        return;
    }
    xml.push_str(&format!("   <{tag}>\n    <rdf:Bag>\n"));
    for t in non_empty {
        xml.push_str("     <rdf:li rdf:parseType=\"Resource\"");
        push_attr(xml, "Iptc4xmpExt:CvId", &t.cv_id);
        push_attr(xml, "Iptc4xmpExt:CvTermId", &t.cv_term_id);
        push_attr(xml, "Iptc4xmpExt:CvTermRefinedAbout", &t.cv_term_refined_about);
        if t.cv_term_name.trim().is_empty() {
            xml.push_str("/>\n");
        } else {
            xml.push_str(">\n");
            xml.push_str(&format!(
                "      <Iptc4xmpExt:CvTermName>\n       <rdf:Alt>\n        <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n       </rdf:Alt>\n      </Iptc4xmpExt:CvTermName>\n     </rdf:li>\n",
                escape_xml(t.cv_term_name.trim())
            ));
        }
    }
    xml.push_str(&format!("    </rdf:Bag>\n   </{tag}>\n"));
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
            xml.push_str(&format!(
                "     <rdf:li>{}</rdf:li>\n",
                escape_xml(item.trim())
            ));
        }
    }
    xml.push_str(&format!("    </rdf:Seq>\n   </{tag}>\n"));
}

fn write_bag(xml: &mut String, tag: &str, items: &[String]) {
    xml.push_str(&format!("   <{tag}>\n    <rdf:Bag>\n"));
    for item in items {
        if !item.trim().is_empty() {
            xml.push_str(&format!(
                "     <rdf:li>{}</rdf:li>\n",
                escape_xml(item.trim())
            ));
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
            // Strip illegal XML 1.0 control characters so output is always well-formed
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            _ => out.push(ch),
        }
    }
    out
}

fn format_xmp_gps(coord: f64, pos_hemi: char, neg_hemi: char) -> String {
    let hemi = if coord < 0.0 { neg_hemi } else { pos_hemi };
    let abs = coord.abs();
    let mut deg = abs.floor() as u32;
    let mut mins_scaled = ((abs - deg as f64) * 60.0 * 1_000_000.0).round() as u64;
    if mins_scaled >= 60_000_000 {
        deg += 1;
        mins_scaled = 0;
    }
    let mins = mins_scaled as f64 / 1_000_000.0;
    format!("{deg},{mins:.6}{hemi}")
}

/// Parse canonical Adobe/XMP GPS coordinates (`DDD,MM.mmk`, `DDD,MM,SSk`, or signed decimal),
/// rejecting non-finite/out-of-range values and preserving negative zero (`-0,30` / `-0°30'0"`).
pub fn parse_xmp_gps_coord(s: &str, is_latitude: bool) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    let max_abs = if is_latitude { 90.0 } else { 180.0 };
    if let Ok(d) = trimmed.parse::<f64>() {
        return (d.is_finite() && d.abs() <= max_abs).then_some(d);
    }
    let last = trimmed.chars().last()?;
    let (hemi_sign, body) = match last {
        'S' | 's' if is_latitude => (Some(-1.0), &trimmed[..trimmed.len() - 1]),
        'N' | 'n' if is_latitude => (Some(1.0), &trimmed[..trimmed.len() - 1]),
        'W' | 'w' if !is_latitude => (Some(-1.0), &trimmed[..trimmed.len() - 1]),
        'E' | 'e' if !is_latitude => (Some(1.0), &trimmed[..trimmed.len() - 1]),
        'S' | 's' | 'N' | 'n' | 'W' | 'w' | 'E' | 'e' => return None,
        _ => (None, trimmed),
    };
    let parts: Vec<&str> = body.split(',').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let raw_deg_str = parts[0].trim();
    let deg: f64 = raw_deg_str.parse().ok()?;
    let mins: f64 = parts[1].trim().parse().ok()?;
    let secs: f64 = if parts.len() == 3 {
        parts[2].trim().parse().ok()?
    } else {
        0.0
    };
    if !deg.is_finite() || !mins.is_finite() || !secs.is_finite() {
        return None;
    }
    if mins < 0.0 || mins >= 60.0 || secs < 0.0 || secs >= 60.0 {
        return None;
    }
    let explicit_neg = raw_deg_str.starts_with('-') || deg.is_sign_negative();
    let sign = match hemi_sign {
        Some(hs) => {
            if explicit_neg {
                -hs
            } else {
                hs
            }
        }
        None => {
            if explicit_neg {
                -1.0
            } else {
                1.0
            }
        }
    };
    let val = sign * (deg.abs() + mins / 60.0 + secs / 3600.0);
    (val.is_finite() && val.abs() <= max_abs).then_some(val)
}

fn parse_xmp_rational_or_float(s: &str) -> Option<f64> {
    let t = s.trim();
    if let Some((n, d)) = t.split_once('/') {
        let num: f64 = n.trim().parse().ok()?;
        let den: f64 = d.trim().parse().ok()?;
        if den != 0.0 {
            let v = num / den;
            return v.is_finite().then_some(v);
        }
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod raw_decode_xmp_tests {
    use super::*;
    use crate::edits::RawDecodeProfile;

    #[test]
    fn raw_decode_profile_roundtrips_in_aaphoto_and_apa_xmp() {
        let mut edits = EditSettings::default();
        edits.raw_decode_profile = Some(RawDecodeProfile::Linear);
        let xml = serialize_xmp_preserving(None, &PhotoMetadata::default(), Some(&edits));
        assert!(xml.contains("aaphoto:RAWDecodeProfile=\"linear\""));
        assert!(xml.contains("apa:RawDecodeProfile=\"linear\""));

        let parsed = parse_xmp(&xml);
        assert_eq!(
            parsed.edits.unwrap().raw_decode_profile,
            Some(RawDecodeProfile::Linear)
        );

        // Legacy SwiftUI "flat" / "native" values in aaphoto:RAWDecodeProfile also parse cleanly
        let legacy_xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
         <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description rdf:about=""
           xmlns:aaphoto="http://aagedal.me/ns/photo/1.0/"
           aaphoto:RAWDecodeProfile="flat"/>
         </rdf:RDF>
        </x:xmpmeta>"#;
        let parsed_legacy = parse_xmp(legacy_xml);
        assert_eq!(
            parsed_legacy.edits.unwrap().raw_decode_profile,
            Some(RawDecodeProfile::Linear)
        );
    }
}
