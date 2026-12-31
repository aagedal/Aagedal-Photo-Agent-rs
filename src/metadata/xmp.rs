use crate::edits::{
    CropRect, EditSettings, EditVersion, HSL_CHANNEL_NAMES, HslAdjustment,
    RedactRegion, ToneMappingMode,
};
use crate::metadata::model::{
    ColorLabel, CvTerm, DigitalSourceType, ImageSupplier, LocalizedText, LocationInfo,
    PhotoMetadata,
};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::BTreeMap;

mod locations;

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
    /// `tiff:Orientation` (or `exif:Orientation`): how SwiftUI shows a photo with this sidecar.
    pub orientation: Option<u16>,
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
    incremental_temp: Option<f32>,
    incremental_tint: Option<f32>,
    abs_temperature_k: Option<f32>,
    as_shot_temperature_k: Option<f32>,
    abs_tint: Option<f32>,
    as_shot_tint: Option<f32>,
    crop_top: Option<f32>,
    crop_left: Option<f32>,
    crop_bottom: Option<f32>,
    crop_right: Option<f32>,
    has_crop: Option<bool>,
    crop_angle: Option<f32>,
    // SwiftUI `aaphoto:Film*` take precedence over the `crs:` Grain/PostCropVignette values,
    // which SwiftUI never updates.
    aa_grain: Option<f32>,
    aa_grain_size: Option<f32>,
    aa_vignette: Option<f32>,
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
        // White balance, as SwiftUI resolves it: "As Shot" wins, then absolute Kelvin/Tint,
        // then the incremental (non-RAW) values.
        let wb_is_as_shot = self
            .white_balance_mode
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("as shot"));
        if wb_is_as_shot {
            self.edits.temperature = 0.0;
            self.edits.tint = 0.0;
        } else {
            if let Some(adj_k) = self.abs_temperature_k.filter(|k| *k > 500.0) {
                let ref_k = self
                    .as_shot_temperature_k
                    .unwrap_or(crate::edits::DEFAULT_REFERENCE_KELVIN)
                    .max(500.0);
                let mired_delta = (1_000_000.0 / adj_k) - (1_000_000.0 / ref_k);
                // Negative mired delta = warmer (higher Kelvin) -> positive temperature slider
                self.edits.temperature = (-mired_delta / 1.5).clamp(-100.0, 100.0);
            } else if let Some(t) = self.incremental_temp {
                self.edits.temperature = t;
            }
            if let Some(tint_val) = self.abs_tint {
                let delta = tint_val - self.as_shot_tint.unwrap_or(0.0);
                self.edits.tint = (delta / 1.5).clamp(-100.0, 100.0);
            } else if let Some(t) = self.incremental_tint {
                self.edits.tint = t;
            }
        }
        if let Some(v) = self.aa_grain {
            self.edits.grain_amount = v;
        }
        if let Some(v) = self.aa_grain_size {
            self.edits.grain_size = v;
        }
        if let Some(v) = self.aa_vignette {
            self.edits.vignette_amount = v;
        }
        let has_edges = self.crop_top.is_some()
            || self.crop_left.is_some()
            || self.crop_bottom.is_some()
            || self.crop_right.is_some();
        let angle = self.crop_angle.unwrap_or(0.0).clamp(-45.0, 45.0);
        let apply_crop = match self.has_crop {
            Some(false) => false,
            Some(true) => true,
            None => has_edges || angle.abs() > 0.0001,
        };
        if apply_crop {
            // ACR un-rotated corners. Resolved against the image geometry by `read_metadata`
            // (`develop_xmp::attach_read_context`); until then an axis-aligned approximation.
            let acr = super::develop_xmp::AcrCrop {
                rect: super::develop_xmp::EdgeRect {
                    top: self.crop_top.unwrap_or(0.0) as f64,
                    left: self.crop_left.unwrap_or(0.0) as f64,
                    bottom: self.crop_bottom.unwrap_or(1.0) as f64,
                    right: self.crop_right.unwrap_or(1.0) as f64,
                },
                angle: angle as f64,
            };
            self.edits.crop = super::develop_xmp::crop_rect_from_edges(acr.rect);
            // SwiftUI/ACR positive angles turn content counter-clockwise; Rust's clockwise.
            self.edits.straighten_degrees = -angle;
            self.edits
                .xmp_provenance
                .set_data(super::develop_xmp::ProvenanceData {
                    acr_crop: Some(acr),
                    ..Default::default()
                });
        } else if self.has_crop == Some(false) {
            self.edits.crop = CropRect::default();
            self.edits.straighten_degrees = 0.0;
        }
        // Curves keep every point; the editor's five-point curve is their sample.
        let mut points = crate::tone_points::ToneCurvePoints::default();
        for (pairs, ch) in [
            (&self.curve_rgb, crate::edits::CurveChannel::Rgb),
            (&self.curve_r, crate::edits::CurveChannel::Red),
            (&self.curve_g, crate::edits::CurveChannel::Green),
            (&self.curve_b, crate::edits::CurveChannel::Blue),
        ] {
            if let Some(p) = crate::tone_points::from_acr(pairs) {
                *self.edits.curve_for_channel_mut(ch) = crate::tone_points::sample_five(&p);
                *points.channel_mut(ch) = Some(p);
            }
        }
        if !points.is_empty() {
            self.edits.tone_curve_points = Some(points);
        }
        if self.edits.is_identity() {
            None
        } else {
            Some(self.edits)
        }
    }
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
    let mut cur_loc: Option<LocationInfo> = None;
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
                        StructContext::LocationCreated | StructContext::LocationShown => {
                            cur_loc = Some(LocationInfo::default())
                        }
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
                    &mut cur_loc,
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
                        StructContext::LocationCreated | StructContext::LocationShown => {
                            cur_loc = Some(LocationInfo::default())
                        }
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
                    &mut cur_loc,
                    &mut cur_supplier,
                    &mut cur_cv_term,
                    &mut gps_alt_raw,
                    &mut gps_alt_ref_below,
                );

                if is_struct_li {
                    flush_struct_item(
                        active_ctx,
                        &mut cur_loc,
                        &mut cur_supplier,
                        &mut cur_cv_term,
                        &mut locations_shown_list,
                        &mut result.metadata,
                    );
                }
                flush_single_location_struct(
                    &uri,
                    &local,
                    &mut cur_loc,
                    &mut locations_shown_list,
                    &mut result.metadata,
                );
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
                            &mut cur_loc,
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
                            &mut cur_loc,
                            &mut cur_supplier,
                            &mut cur_cv_term,
                            &mut locations_shown_list,
                            &mut result.metadata,
                        );
                    }
                    current_lang = None;
                }
                // A single struct (no `rdf:Bag`) closes with its property element.
                flush_single_location_struct(
                    &uri,
                    &local,
                    &mut cur_loc,
                    &mut locations_shown_list,
                    &mut result.metadata,
                );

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

    // `crs:` + `aaphoto:` are the source of truth for shared parameters; `apa:` adds only what
    // SwiftUI has no field for (or, in an older Rust build's untouched packet, everything).
    let scan = super::develop_xmp::scan_packet(xml);
    result.orientation = scan.orientation();
    result.edits = super::develop_xmp::resolve_parsed_develop(
        has_apa_edits.then_some(edits),
        crs.finalize(),
        &scan,
        crate::swift_layers::read_packet(xml),
    );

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
    cur_loc: &mut Option<LocationInfo>,
    cur_supplier: &mut Option<ImageSupplier>,
    cur_cv_term: &mut Option<CvTerm>,
    locations_shown_list: &mut Vec<LocationInfo>,
    meta: &mut PhotoMetadata,
) {
    match ctx {
        StructContext::LocationCreated => {
            if let Some(loc) = cur_loc.take()
                && !loc.is_empty()
            {
                meta.locations_created.push(loc);
            }
        }
        StructContext::LocationShown => {
            if let Some(loc) = cur_loc.take()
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

/// Flush a location struct written without an `rdf:Bag` (`<Iptc4xmpExt:LocationCreated
/// rdf:parseType="Resource">…`), which SwiftUI reads as a one-item list. A Bag's items have
/// already been flushed by their `rdf:li`, so this is a no-op for the list form.
fn flush_single_location_struct(
    uri: &str,
    local: &str,
    cur_loc: &mut Option<LocationInfo>,
    locations_shown_list: &mut Vec<LocationInfo>,
    meta: &mut PhotoMetadata,
) {
    if cur_loc.is_none() {
        return;
    }
    if let Some(ctx @ (StructContext::LocationCreated | StructContext::LocationShown)) =
        struct_context_for(uri, local)
    {
        let mut none_supplier = None;
        let mut none_term = None;
        flush_struct_item(
            ctx,
            cur_loc,
            &mut none_supplier,
            &mut none_term,
            locations_shown_list,
            meta,
        );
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
    cur_loc: &mut Option<LocationInfo>,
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
            cur_loc,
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
            meta.add_keyword_from_file(text);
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
            meta.add_person_from_file(text);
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
    cur_loc: &mut Option<LocationInfo>,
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
                "HighlightReconstruction" => {
                    crs.edits.highlight_recovery = v.clamp(0.0, 100.0);
                    crs.has_crs = true;
                }
                "FilmGrain" => {
                    crs.aa_grain = Some(v.clamp(0.0, 100.0));
                    crs.has_crs = true;
                }
                "FilmGrainCoarseness" => {
                    crs.aa_grain_size = Some(v.clamp(0.0, 100.0));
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
                    crs.aa_vignette = Some(v.clamp(-100.0, 100.0));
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
        StructContext::LocationCreated | StructContext::LocationShown => {
            // A location struct's fields (including any `exif:GPS*` inside it) never leak into
            // the top-level legacy location or GPS properties.
            let target = cur_loc.get_or_insert_with(LocationInfo::default);
            apply_location_field(loc, value, target);
            return;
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
        // SwiftUI's only Date Created fallback; `exif:DateTimeOriginal` is its capture date.
        (NS_XMP, "CreateDate") => {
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
            crs.incremental_temp = Some(v.clamp(-100.0, 100.0));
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
            crs.incremental_tint = Some(v.clamp(-100.0, 100.0));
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
            crs.crop_angle = Some(v);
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

/// Which develop properties a serialization rewrites: the write plan's groups, plus older Rust
/// `apa:` mirrors once they may be stale. Everything else in `crs:`/`aaphoto:`/`apa:` survives.
struct DevelopMgmt<'a> {
    plan: Option<&'a super::develop_xmp::WritePlan>,
    existing: &'a super::develop_xmp::PacketScan,
}

impl DevelopMgmt<'_> {
    fn manages(&self, uri: &str, loc: &str) -> bool {
        match self.plan {
            Some(plan) => plan.manages(uri, loc, self.existing),
            None => uri == NS_APA && self.existing.drops_legacy_apa(loc),
        }
    }
}

fn is_managed_attr_uri(
    uri: &str,
    loc: &str,
    dev: &DevelopMgmt<'_>,
    export_opts: Option<&XmpExportOptions<'_>>,
) -> bool {
    if uri == NS_APA || uri == NS_AAPHOTO || uri == NS_CRS {
        return dev.manages(uri, loc);
    }
    if (uri == NS_TIFF || uri == NS_EXIF)
        && loc == "Orientation"
        && dev.plan.is_some_and(|p| p.orientation.is_some())
    {
        return true;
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
    dev: &DevelopMgmt<'_>,
    export_opts: Option<&XmpExportOptions<'_>>,
) -> bool {
    if uri == NS_APA || uri == NS_AAPHOTO || uri == NS_CRS {
        return dev.manages(uri, loc);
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
    if is_managed_attr_uri(uri, loc, dev, export_opts) {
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
    dev: &DevelopMgmt<'_>,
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
                        collect_desc_attrs(&e, &ns, dev, export_opts, &mut out);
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
                        if !is_managed_child_uri(uri, loc, dev, export_opts) {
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
                    collect_desc_attrs(&e, &ns, dev, export_opts, &mut out);
                } else if in_desc {
                    if capture_depth > 0 {
                        capture_buf.push('<');
                        capture_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
                        capture_buf.push_str("/>");
                    } else if desc_depth == 1 {
                        let (uri, loc) = ns.resolve_uri(&name);
                        if !is_managed_child_uri(uri, loc, dev, export_opts) {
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
    dev: &DevelopMgmt<'_>,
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
            if !is_managed_attr_uri(uri, loc, dev, export_opts) {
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
    serialize_xmp_internal(existing_xml, meta, edits, None, None)
}

/// Serialize XMP for a rendered export file: stamps `xmp:CreatorTool`, marks baked edits with
/// `crs:AlreadyApplied="True"`, normalizes orientation to 1, and strips source thumbnails/regions
/// when redactions are active.
pub fn serialize_export_xmp(
    existing_xml: Option<&str>,
    meta: &PhotoMetadata,
    opts: &XmpExportOptions<'_>,
) -> String {
    serialize_xmp_internal(existing_xml, meta, opts.baked_edits, Some(opts), None)
}

/// `xml` without its develop block (`crs:`, `aaphoto:` and `apa:`), descriptive metadata and
/// other namespaces kept. `None` when it has no develop settings. SwiftUI's
/// `XMPSidecarService.removingDevelopBlock`, for a RAW+JPEG pair's shared sidecar that a rename
/// leaves beside only the JPEG.
pub fn xmp_without_develop(xml: &str) -> Option<String> {
    let parsed = parse_xmp(xml);
    parsed.edits.as_ref()?;
    Some(serialize_xmp_internal(
        Some(xml),
        &parsed.metadata,
        None,
        None,
        Some(super::develop_xmp::WritePlan::export()),
    ))
}

fn serialize_xmp_internal(
    existing_xml: Option<&str>,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    export_opts: Option<&XmpExportOptions<'_>>,
    strip_plan: Option<super::develop_xmp::WritePlan>,
) -> String {
    let existing_scan = existing_xml
        .map(super::develop_xmp::scan_packet)
        .unwrap_or_default();
    // Exports replace the whole develop block; a save follows the plan the writer attached
    // (`develop_xmp::edits_for_carrier`), defaulting to a full write of every group this app models.
    let plan = if strip_plan.is_some() {
        strip_plan
    } else if export_opts.is_some() {
        Some(super::develop_xmp::WritePlan::export())
    } else {
        edits.map(|e| {
            e.xmp_provenance.plan().cloned().unwrap_or_else(|| {
                let mut plan = super::develop_xmp::WritePlan::full(
                    false,
                    e.xmp_provenance.data().and_then(|d| d.geometry),
                );
                plan.restrict_to_carried(e);
                plan
            })
        })
    };
    let dev = DevelopMgmt {
        plan: plan.as_ref(),
        existing: &existing_scan,
    };
    let preserved = existing_xml
        .map(|x| extract_preserved_xmp(x, &dev, export_opts))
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
    if let Some(o) = plan.as_ref().and_then(|p| p.orientation)
        && !export_opts.is_some_and(|opts| opts.normalize_orientation)
    {
        xml.push_str(&format!("\n    tiff:Orientation=\"{o}\"\n    exif:Orientation=\"{o}\""));
    }

    // Always written, `0` included, like Photo Mechanic (which writes `xmp:Rating="0"` for an
    // unrated or cleared photo, even in a new sidecar).
    if meta.rejected {
        xml.push_str("\n    xmp:Rating=\"-1\"");
    } else {
        xml.push_str(&format!("\n    xmp:Rating=\"{}\"", meta.rating.min(5)));
    }
    if let Some(lbl) = meta.color_label.xmp_value() {
        xml.push_str(&format!("\n    xmp:Label=\"{}\"", escape_xml(&lbl)));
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
        && !existing_xml.is_some_and(|x| date_is_the_packets_create_date(x, dt))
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
        let (lat, lon) = gps_coordinate_attrs(lat, lon, existing_xml);
        xml.push_str(&format!(
            "\n    exif:GPSLatitude=\"{}\"\n    exif:GPSLongitude=\"{}\"",
            escape_xml(&lat),
            escape_xml(&lon)
        ));
    }
    if let Some(alt) = meta.gps_altitude
        && alt.is_finite()
    {
        let (value, alt_ref) = gps_altitude_attrs(alt, existing_xml);
        xml.push_str(&format!(
            "\n    exif:GPSAltitude=\"{}\"\n    exif:GPSAltitudeRef=\"{}\"",
            escape_xml(&value),
            escape_xml(&alt_ref)
        ));
    }

    let layer_write = match (edits, plan.as_ref()) {
        (Some(e), Some(plan)) => super::develop_xmp::layer_write(e, plan, existing_xml),
        _ => Default::default(),
    };
    if let (Some(e), Some(plan)) = (edits, plan.as_ref()) {
        for (name, value) in super::develop_xmp::develop_attrs(e, plan, &existing_scan) {
            xml.push_str(&format!("\n    {name}=\"{}\"", escape_xml(&value)));
        }
        for (name, value) in &layer_write.attrs {
            xml.push_str(&format!("\n    {name}=\"{}\"", escape_xml(value)));
        }
        if plan.manage_apa && !plan.export {
            for (name, value) in super::develop_xmp::apa_attrs(e, plan) {
                xml.push_str(&format!("\n    {name}=\"{}\"", escape_xml(&value)));
            }
        }
    }
    let writes_digest = match plan.as_ref() {
        Some(p) => p.manage_apa && !p.export,
        None => existing_scan.legacy_apa_is_stale(),
    };
    if writes_digest {
        xml.push_str(&format!(
            "\n    apa:CrsDigest=\"{}\"",
            super::develop_xmp::DIGEST_PLACEHOLDER
        ));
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
    // The structured lists, apart from the legacy `photoshop:City`/… fields above (SwiftUI
    // `applyLocations`): an entry keeps the unmodeled fields of the existing item it replaces.
    locations::write_location_list(
        &mut xml,
        "LocationCreated",
        &meta.non_empty_locations_created(),
        existing_xml,
    );
    locations::write_location_list(
        &mut xml,
        "LocationShown",
        &meta.all_locations_shown(),
        existing_xml,
    );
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
    if let (Some(e), Some(plan)) = (edits, plan.as_ref())
        && plan.groups.contains(super::develop_xmp::Groups::TONE_CURVE)
    {
        for (name, points) in super::develop_xmp::curve_children(e) {
            write_seq(&mut xml, name, &points);
        }
    }
    // SwiftUI's masks, library watermarks and layer order
    xml.push_str(&layer_write.children);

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
    super::develop_xmp::finish_digest(xml)
}

/// Whether `date` is a packet's own `xmp:CreateDate` standing in for a missing
/// `photoshop:DateCreated` (SwiftUI reads it as Date Created too). Such an unchanged date stays
/// where it is (`xmp:CreateDate` is preserved) rather than being copied into
/// `photoshop:DateCreated`.
fn date_is_the_packets_create_date(existing_xml: &str, date: &str) -> bool {
    let [date_created, create_date] = top_level_simple_values(
        existing_xml,
        [(NS_PHOTOSHOP, "DateCreated"), (NS_XMP, "CreateDate")],
    );
    date_created.is_none() && create_date.is_some_and(|c| c.trim() == date.trim())
}

/// The values of simple properties of a packet's top-level `rdf:Description`, written as
/// attributes or as elements.
fn top_level_simple_values<const N: usize>(
    xml: &str,
    wanted: [(&str, &str); N],
) -> [Option<String>; N] {
    let mut out: [Option<String>; N] = std::array::from_fn(|_| None);
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut ns = NsStack::default();
    let mut buf = Vec::new();
    // Open elements inside a top-level `rdf:Description` (0 = outside one).
    let mut desc_depth = 0usize;
    // The wanted property whose element text comes next.
    let mut in_property: Option<usize> = None;
    loop {
        let event = reader.read_event_into(&mut buf);
        match event {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let is_empty = matches!(event, Ok(Event::Empty(_)));
                ns.push_from_start(e);
                let qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let (uri, local) = ns.resolve_uri(&qname);
                if desc_depth == 0 {
                    if local == "Description" {
                        for attr in e.attributes().flatten() {
                            let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
                            if let Some(i) = wanted.iter().position(|w| *w == ns.resolve_uri(&key)) {
                                out[i] = Some(String::from_utf8_lossy(&attr.value).to_string());
                            }
                        }
                        if !is_empty {
                            desc_depth = 1;
                        }
                    }
                } else {
                    if desc_depth == 1 {
                        in_property = wanted.iter().position(|w| *w == (uri, local));
                        if let Some(i) = in_property
                            && is_empty
                        {
                            out[i].get_or_insert_with(String::new);
                            in_property = None;
                        }
                    }
                    if !is_empty {
                        desc_depth += 1;
                    }
                }
                if is_empty {
                    ns.pop();
                }
            }
            Ok(Event::Text(ref t)) => {
                if let Some(i) = in_property
                    && let Ok(text) = t.decode()
                {
                    out[i] = Some(text.into_owned());
                }
            }
            Ok(Event::End(_)) => {
                ns.pop();
                if let Some(i) = in_property.take() {
                    out[i].get_or_insert_with(String::new);
                }
                desc_depth = desc_depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// `exif:GPSLatitude` + `exif:GPSLongitude` for `lat`/`lon`. Each keeps the packet's own string
/// when it reads as the same coordinate (SwiftUI writes decimal degrees, other apps degrees and
/// minutes), so a save that didn't move the photo leaves the text as it was. New values use the
/// XMP spec's `D,MM.mmmmmmN` form.
fn gps_coordinate_attrs(lat: f64, lon: f64, existing_xml: Option<&str>) -> (String, String) {
    let [old_lat, old_lon] = existing_xml
        .map(|xml| {
            top_level_simple_values(xml, [(NS_EXIF, "GPSLatitude"), (NS_EXIF, "GPSLongitude")])
        })
        .unwrap_or_default();
    let keep = |old: Option<String>, value: f64, is_lat: bool| {
        old.map(|s| s.trim().to_string())
            .filter(|s| parse_xmp_gps_coord(s, is_lat) == Some(value))
    };
    (
        keep(old_lat, lat, true).unwrap_or_else(|| format_xmp_gps(lat, 'N', 'S')),
        keep(old_lon, lon, false).unwrap_or_else(|| format_xmp_gps(lon, 'E', 'W')),
    )
}

/// `exif:GPSAltitude` + `exif:GPSAltitudeRef` for `alt`. The packet's own strings when they
/// read as this altitude, else the exact rational of its shortest decimal form (`28.5` →
/// `57/2`), which reads back to the same value.
fn gps_altitude_attrs(alt: f64, existing_xml: Option<&str>) -> (String, String) {
    if let Some(xml) = existing_xml {
        let [value, alt_ref] = top_level_simple_values(
            xml,
            [(NS_EXIF, "GPSAltitude"), (NS_EXIF, "GPSAltitudeRef")],
        );
        if let Some(value) = value
            && let Some(parsed) = parse_xmp_rational_or_float(&value)
        {
            let below = alt_ref.as_deref().is_some_and(|r| r.trim() == "1");
            if (if below { -parsed.abs() } else { parsed }) == alt {
                let alt_ref = alt_ref.unwrap_or_else(|| "0".into());
                return (value.trim().to_string(), alt_ref.trim().to_string());
            }
        }
    }
    let alt_ref = if alt < 0.0 { "1" } else { "0" };
    (format_xmp_rational(alt.abs()), alt_ref.to_string())
}

/// A non-negative value as the exact, reduced rational of its shortest decimal form. A value
/// needing more digits than an `f64` holds exactly (float noise such as `297.80629529699996`)
/// gets the most precise decimal rational that does (15+ significant digits).
fn format_xmp_rational(value: f64) -> String {
    fn gcd(mut a: u64, mut b: u64) -> u64 {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a.max(1)
    }
    const EXACT: u64 = 1 << 53;
    let text = format!("{value}");
    let (int_part, frac) = text.split_once('.').unwrap_or((&text, ""));
    let exact = (frac.len() <= 15)
        .then(|| format!("{int_part}{frac}").parse::<u64>().ok())
        .flatten()
        .filter(|n| *n <= EXACT)
        .map(|n| (n, 10u64.pow(frac.len() as u32)));
    let (num, den) = exact.unwrap_or_else(|| {
        let k = (0..=15u32)
            .rev()
            .find(|k| value * 10f64.powi(*k as i32) <= EXACT as f64)
            .unwrap_or(0);
        let scale = 10u64.pow(k);
        ((value * scale as f64).round().min(EXACT as f64) as u64, scale)
    });
    let g = gcd(num, den);
    format!("{}/{}", num / g, den / g)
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
    fn raw_decode_profile_roundtrips_in_aaphoto_xmp() {
        let mut edits = EditSettings::default();
        edits.raw_decode_profile = Some(RawDecodeProfile::Linear);
        let xml = serialize_xmp_preserving(None, &PhotoMetadata::default(), Some(&edits));
        assert!(xml.contains("aaphoto:RAWDecodeProfile=\"linear\""));
        assert!(!xml.contains("apa:RawDecodeProfile"));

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

#[cfg(test)]
mod keyword_case_tests {
    use super::*;

    /// Real SwiftUI sidecars hold `sport` and `Sport` side by side. SwiftUI keeps both (exact
    /// dedupe), so reading must too, or the next save deletes one.
    #[test]
    fn keywords_differing_only_in_case_survive_a_read_and_write() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
         <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
           <dc:subject><rdf:Bag>
            <rdf:li>sport</rdf:li><rdf:li>håndball</rdf:li><rdf:li>Sport</rdf:li>
            <rdf:li>Håndball</rdf:li><rdf:li>sport</rdf:li>
           </rdf:Bag></dc:subject>
          </rdf:Description>
         </rdf:RDF>
        </x:xmpmeta>"#;
        let parsed = parse_xmp(xml);
        assert_eq!(parsed.metadata.keywords, ["sport", "håndball", "Sport", "Håndball"]);
        let people = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description rdf:about="" xmlns:Iptc4xmpExt="http://iptc.org/std/Iptc4xmpExt/2008-02-29/">
           <Iptc4xmpExt:PersonInImage><rdf:Bag><rdf:li>Ola Nordmann</rdf:li><rdf:li>ola nordmann</rdf:li></rdf:Bag></Iptc4xmpExt:PersonInImage>
          </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        assert_eq!(parse_xmp(people).metadata.person_shown, ["Ola Nordmann", "ola nordmann"]);
        let written = serialize_xmp_preserving(Some(xml), &parsed.metadata, None);
        assert_eq!(parse_xmp(&written).metadata.keywords, parsed.metadata.keywords);
    }
}

#[cfg(test)]
mod write_value_tests {
    use super::*;

    fn written(meta: &PhotoMetadata, existing: Option<&str>) -> (String, PhotoMetadata) {
        let out = serialize_xmp_preserving(existing, meta, None);
        let reread = parse_xmp(&out).metadata;
        (out, reread)
    }

    #[test]
    fn altitude_keeps_full_precision() {
        for (alt, expected) in [
            (28.5, "57/2"),
            (0.1, "1/10"),
            (123.456789, "123456789/1000000"),
            (-12.34, "617/50"),
            (1500.0, "1500/1"),
        ] {
            let meta = PhotoMetadata {
                gps_altitude: Some(alt),
                ..Default::default()
            };
            let (out, reread) = written(&meta, None);
            assert!(out.contains(&format!(r#"exif:GPSAltitude="{expected}""#)), "{alt}: {out}");
            let alt_ref = if alt < 0.0 { "1" } else { "0" };
            assert!(out.contains(&format!(r#"exif:GPSAltitudeRef="{alt_ref}""#)));
            assert_eq!(reread.gps_altitude, Some(alt));
        }
    }

    #[test]
    fn any_altitude_reads_back_exactly() {
        for i in 0..2000u32 {
            // Up to 15 significant digits: every altitude a camera or a person writes.
            let alt: f64 = format!("{:.9}", f64::from(i) * 0.731_234_9 - 300.0).parse().unwrap();
            let meta = PhotoMetadata {
                gps_altitude: Some(alt),
                ..Default::default()
            };
            assert_eq!(written(&meta, None).1.gps_altitude, Some(alt), "{alt}");
        }
        // Float noise beyond what an exact rational can carry keeps 15+ significant digits.
        let noisy = -297.806_295_296_999_96_f64;
        let meta = PhotoMetadata {
            gps_altitude: Some(noisy),
            ..Default::default()
        };
        let back = written(&meta, None).1.gps_altitude.unwrap();
        assert!((back - noisy).abs() < 1e-11, "{back}");
    }

    #[test]
    fn an_unchanged_altitude_keeps_its_original_spelling() {
        let existing = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/"
 exif:GPSAltitude="285000/10000" exif:GPSAltitudeRef="1"/></rdf:RDF></x:xmpmeta>"#;
        let meta = parse_xmp(existing).metadata;
        assert_eq!(meta.gps_altitude, Some(-28.5));
        let (out, _) = written(&meta, Some(existing));
        assert!(out.contains(r#"exif:GPSAltitude="285000/10000""#), "{out}");
        assert!(out.contains(r#"exif:GPSAltitudeRef="1""#));

        let changed = PhotoMetadata {
            gps_altitude: Some(30.25),
            ..meta
        };
        let (out, reread) = written(&changed, Some(existing));
        assert!(out.contains(r#"exif:GPSAltitude="121/4""#), "{out}");
        assert!(out.contains(r#"exif:GPSAltitudeRef="0""#));
        assert_eq!(reread.gps_altitude, Some(30.25));
    }

    #[test]
    fn rating_is_always_written_like_photo_mechanic() {
        // Photo Mechanic writes `xmp:Rating="0"` for an unrated or cleared photo.
        let (out, reread) = written(&PhotoMetadata::default(), None);
        assert!(out.contains(r#"xmp:Rating="0""#), "{out}");
        assert_eq!(reread.rating, 0);
        let rated = PhotoMetadata {
            rating: 4,
            ..Default::default()
        };
        assert!(written(&rated, None).0.contains(r#"xmp:Rating="4""#));
        let rejected = PhotoMetadata {
            rejected: true,
            ..Default::default()
        };
        let (out, reread) = written(&rejected, None);
        assert!(out.contains(r#"xmp:Rating="-1""#), "{out}");
        assert!(reread.rejected);
    }

    #[test]
    fn labels_are_written_with_photo_mechanic_names_and_bridge_names_still_read() {
        let red = PhotoMetadata {
            color_label: ColorLabel::Red,
            ..Default::default()
        };
        let (out, reread) = written(&red, None);
        assert!(out.contains(r#"xmp:Label="Red""#), "{out}");
        assert_eq!(reread.color_label, ColorLabel::Red);

        let bridge = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Label="Approved"/></rdf:RDF></x:xmpmeta>"#;
        assert_eq!(parse_xmp(bridge).metadata.color_label, ColorLabel::Green);
    }

    #[test]
    fn unchanged_coordinates_keep_their_original_spelling() {
        // SwiftUI writes decimal degrees; a save that doesn't move the photo keeps them.
        let existing = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/"
 exif:GPSLatitude="59.913868" exif:GPSLongitude="-10.752245"/></rdf:RDF></x:xmpmeta>"#;
        let meta = parse_xmp(existing).metadata;
        assert!(meta.gps_latitude.is_some() && meta.gps_longitude.is_some());
        let (out, reread) = written(&meta, Some(existing));
        assert!(out.contains(r#"exif:GPSLatitude="59.913868""#), "{out}");
        assert!(out.contains(r#"exif:GPSLongitude="-10.752245""#), "{out}");
        assert_eq!(reread.gps_latitude, meta.gps_latitude);
        assert_eq!(reread.gps_longitude, meta.gps_longitude);

        // A moved photo gets the spec form.
        let moved = PhotoMetadata {
            gps_latitude: Some(60.5),
            ..meta
        };
        let (out, reread) = written(&moved, Some(existing));
        assert!(!out.contains(r#"exif:GPSLatitude="59.913868""#), "{out}");
        assert!(out.contains(r#"exif:GPSLongitude="-10.752245""#), "{out}");
        assert_eq!(reread.gps_latitude, Some(60.5));
    }
}
