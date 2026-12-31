//! SwiftUI's `CameraRawSettings` JSON (Models/IPTCMetadata.swift; synthesized `Codable`, so the
//! keys are the Swift property names) mapped to and from [`EditSettings`].
//!
//! The JSON appears in develop version catalogs (`snapshot.settings`) and develop templates.
//! Values go through the same code as the XMP `crs:`/`aaphoto:` fields, so white balance,
//! HSL, film and tone curves mean exactly what they mean in a sidecar. The crop is SwiftUI's
//! upright sensor-frame rectangle (`decodedFromACR`), converted with the photo's geometry.
//!
//! Writing merges into the existing object: a key (or a nested key such as one HSL channel) is
//! rewritten only when this app's value differs from what it reads out of it. Masks, watermarks,
//! the anonymizer, Skin Tone, SDR settings and future keys survive untouched. A neutral value is
//! written as an absent key (SwiftUI's `nil`), so identity settings encode as `{}`.
//!
//! This is the one SwiftUI-develop ↔ Rust mapping: version catalogs use [`to_edit_settings`] and
//! [`from_edit_settings`]; develop templates use the [`CameraRawJson`] functions on top of them.

use serde_json::{Map, Value, json};

use crate::edits::EditSettings;
use crate::metadata::develop_xmp::{self, DevelopGeometry, EdgeRect, PacketScan, WritePlan};

/// `(JSON key, XMP property, kind)` for the flat scalar keys.
const SCALARS: &[(&str, &str, Kind)] = &[
    ("version", "crs:Version", Kind::Str),
    ("processVersion", "crs:ProcessVersion", Kind::Str),
    ("whiteBalance", "crs:WhiteBalance", Kind::Str),
    ("temperature", "crs:Temperature", Kind::Int),
    ("tint", "crs:Tint", Kind::Int),
    ("incrementalTemperature", "crs:IncrementalTemperature", Kind::Int),
    ("incrementalTint", "crs:IncrementalTint", Kind::Int),
    ("exposure2012", "crs:Exposure2012", Kind::Double),
    ("contrast2012", "crs:Contrast2012", Kind::Int),
    ("highlights2012", "crs:Highlights2012", Kind::Int),
    ("shadows2012", "crs:Shadows2012", Kind::Int),
    ("whites2012", "crs:Whites2012", Kind::Int),
    ("blacks2012", "crs:Blacks2012", Kind::Int),
    ("saturation", "crs:Saturation", Kind::Int),
    ("vibrance", "crs:Vibrance", Kind::Int),
    ("sharpness", "crs:Sharpness", Kind::Int),
    ("clarity2012", "crs:Clarity2012", Kind::Int),
    ("dehaze", "crs:Dehaze", Kind::Int),
    ("hasSettings", "crs:HasSettings", Kind::Bool),
    ("hdrEditMode", "crs:HDREditMode", Kind::Int),
    ("hdrMaxValue", "crs:HDRMaxValue", Kind::Str),
    ("sdrBrightness", "crs:SDRBrightness", Kind::Int),
    ("sdrContrast", "crs:SDRContrast", Kind::Int),
    ("sdrClarity", "crs:SDRClarity", Kind::Int),
    ("sdrHighlights", "crs:SDRHighlights", Kind::Int),
    ("sdrShadows", "crs:SDRShadows", Kind::Int),
    ("sdrWhites", "crs:SDRWhites", Kind::Int),
    ("sdrBlend", "crs:SDRBlend", Kind::Int),
    ("globalDensity", "aaphoto:GlobalDensity", Kind::Int),
    ("highlightReconstruction", "aaphoto:HighlightReconstruction", Kind::Int),
    ("rawDecodeProfile", "aaphoto:RAWDecodeProfile", Kind::Str),
    ("asShotNeutralTemperature", "crs:AsShotTemperature", Kind::Double),
    ("asShotNeutralTint", "crs:AsShotTint", Kind::Double),
];

const FILM: &[(&str, &str)] = &[
    ("grain", "aaphoto:FilmGrain"),
    ("grainCoarseness", "aaphoto:FilmGrainCoarseness"),
    ("halation", "aaphoto:FilmHalation"),
    ("bloom", "aaphoto:FilmBloom"),
    ("vignette", "aaphoto:FilmVignette"),
    ("edgeBlur", "aaphoto:FilmEdgeBlur"),
];

/// SwiftUI `HSLAdjustments` channel keys and their `crs:` color names.
const HSL_CHANNELS: &[(&str, &str)] = &[
    ("red", "Red"),
    ("yellow", "Yellow"),
    ("green", "Green"),
    ("cyan", "Aqua"),
    ("blue", "Blue"),
    ("magenta", "Magenta"),
    ("skinTone", "SkinTone"),
];

const HSL_COMPONENTS: &[(&str, &str)] = &[
    ("hueShift", "HueAdjustment"),
    ("saturation", "SaturationAdjustment"),
    ("luminance", "LuminanceAdjustment"),
];

const CURVES: &[(&str, &str)] = &[
    ("master", "crs:ToneCurvePV2012"),
    ("red", "crs:ToneCurvePV2012Red"),
    ("green", "crs:ToneCurvePV2012Green"),
    ("blue", "crs:ToneCurvePV2012Blue"),
];

/// Keys never written into a snapshot (SwiftUI clears them before persisting).
const AS_SHOT_KEYS: &[&str] = &["asShotNeutralTemperature", "asShotNeutralTint"];

#[derive(Clone, Copy)]
enum Kind {
    Str,
    Int,
    Double,
    Bool,
}

fn xmp_value(v: &Value, kind: Kind) -> Option<String> {
    match (kind, v) {
        (Kind::Str, Value::String(s)) => Some(s.clone()),
        (Kind::Bool, Value::Bool(b)) => Some(if *b { "True" } else { "False" }.into()),
        (Kind::Int | Kind::Double, Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn json_value(s: &str, kind: Kind) -> Option<Value> {
    let s = s.trim();
    match kind {
        Kind::Str => Some(Value::String(s.to_string())),
        Kind::Bool => Some(Value::Bool(s.eq_ignore_ascii_case("true"))),
        Kind::Int => s
            .trim_start_matches('+')
            .parse::<f64>()
            .ok()
            .map(|v| json!(v.round() as i64)),
        Kind::Double => s.trim_start_matches('+').parse::<f64>().ok().map(|v| json!(v)),
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The develop settings a CameraRawSettings object describes. Crops need `geometry`; without it
/// the rectangle is taken as axis-aligned in the display frame.
pub fn to_edit_settings(json: &Value, is_raw: bool, geometry: Option<DevelopGeometry>) -> EditSettings {
    let _ = is_raw; // White balance is self-describing (absolute vs incremental keys).
    let empty = Map::new();
    let obj = json.as_object().unwrap_or(&empty);
    let mut attrs: Vec<(String, String)> = Vec::new();
    for (key, prop, kind) in SCALARS {
        if let Some(v) = obj.get(*key).and_then(|v| xmp_value(v, *kind)) {
            attrs.push((prop.to_string(), v));
        }
    }
    if let Some(film) = obj.get("filmEmulation").and_then(Value::as_object) {
        for (key, prop) in FILM {
            if let Some(v) = film.get(*key).and_then(|v| xmp_value(v, Kind::Double)) {
                attrs.push((prop.to_string(), v));
            }
        }
    }
    if let Some(hsl) = obj.get("hslAdjustments").and_then(Value::as_object) {
        for (channel, color) in HSL_CHANNELS {
            let Some(c) = hsl.get(*channel).and_then(Value::as_object) else { continue };
            for (key, prefix) in HSL_COMPONENTS {
                if let Some(v) = c.get(*key).and_then(|v| xmp_value(v, Kind::Int)) {
                    attrs.push((format!("crs:{prefix}{color}"), v));
                }
            }
        }
    }
    let mut children = String::new();
    if let Some(curves) = obj.get("toneCurve").and_then(Value::as_object) {
        for (key, prop) in CURVES {
            let Some(points) = curves.get(*key).and_then(Value::as_array) else { continue };
            children.push_str(&format!("<{prop}><rdf:Seq>"));
            for p in points {
                let x = p.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = p.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                children.push_str(&format!(
                    "<rdf:li>{}, {}</rdf:li>",
                    (x * 255.0).round() as i64,
                    (y * 255.0).round() as i64
                ));
            }
            children.push_str(&format!("</rdf:Seq></{prop}>"));
        }
    }
    let mut xml = String::from(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" \
         xmlns:aaphoto=\"http://aagedal.me/ns/photo/1.0/\"",
    );
    for (name, value) in &attrs {
        xml.push_str(&format!(" {name}=\"{}\"", escape(value)));
    }
    xml.push('>');
    xml.push_str(&children);
    xml.push_str("</rdf:Description></rdf:RDF></x:xmpmeta>");
    let mut e = crate::metadata::xmp::parse_xmp(&xml).edits.unwrap_or_default();
    e.xmp_provenance = Default::default();

    // Crop: SwiftUI's upright sensor-frame rect.
    e.crop = Default::default();
    e.straighten_degrees = 0.0;
    if let Some(crop) = obj.get("crop").and_then(Value::as_object) {
        let f = |k: &str, d: f64| crop.get(k).and_then(Value::as_f64).unwrap_or(d);
        let rect = EdgeRect {
            top: f("top", 0.0),
            left: f("left", 0.0),
            bottom: f("bottom", 1.0),
            right: f("right", 1.0),
        };
        let angle = f("angle", 0.0);
        let has_crop = crop.get("hasCrop").and_then(Value::as_bool).unwrap_or(true);
        if has_crop {
            match geometry {
                Some(g) => {
                    let (c, straighten) = develop_xmp::swift_to_rust(rect, angle, g, 0, false, false);
                    e.crop = c;
                    e.straighten_degrees = straighten;
                }
                None => {
                    e.crop = develop_xmp::crop_rect_from_edges(rect);
                    e.straighten_degrees = -angle as f32;
                }
            }
        }
    }
    e
}

/// SwiftUI's encoding of `e`, one entry per top-level key (nested objects for crop, HSL, film
/// and curves). Only the keys this app models; absent means unset.
fn encode(
    e: &EditSettings,
    is_raw: bool,
    geometry: Option<DevelopGeometry>,
    existing: Option<&Map<String, Value>>,
) -> Map<String, Value> {
    let plan = WritePlan::full(is_raw, geometry);
    let attrs = develop_xmp::develop_attrs(e, &plan, &scan_of(existing));
    let get = |prop: &str| attrs.iter().find(|(n, _)| n == prop).map(|(_, v)| v.as_str());
    let mut out = Map::new();
    for (key, prop, kind) in SCALARS {
        if AS_SHOT_KEYS.contains(key) {
            continue;
        }
        if let Some(v) = get(prop).and_then(|v| json_value(v, *kind)) {
            out.insert(key.to_string(), v);
        }
    }
    // As Shot is SwiftUI's `nil` white balance.
    if out.get("whiteBalance").and_then(Value::as_str) == Some("As Shot") {
        out.remove("whiteBalance");
    }
    let mut film = Map::new();
    for (key, prop) in FILM {
        if let Some(v) = get(prop).and_then(|v| json_value(v, Kind::Double)) {
            film.insert(key.to_string(), v);
        }
    }
    if !film.is_empty() {
        out.insert("filmEmulation".into(), Value::Object(film));
    }
    let mut hsl = Map::new();
    for (channel, color) in HSL_CHANNELS {
        let mut c = Map::new();
        for (key, prefix) in HSL_COMPONENTS {
            if let Some(v) = get(&format!("crs:{prefix}{color}")).and_then(|v| json_value(v, Kind::Int))
                && v.as_i64() != Some(0)
            {
                c.insert(key.to_string(), v);
            }
        }
        if !c.is_empty() {
            hsl.insert(channel.to_string(), Value::Object(c));
        }
    }
    if !hsl.is_empty() {
        out.insert("hslAdjustments".into(), Value::Object(hsl));
    }
    let mut curves = Map::new();
    for (prop, points) in develop_xmp::curve_children(e) {
        let Some((key, _)) = CURVES.iter().find(|(_, p)| *p == prop) else { continue };
        let pts: Vec<Value> = points
            .iter()
            .filter_map(|p| {
                let (x, y) = p.split_once(',')?;
                let x: f64 = x.trim().parse().ok()?;
                let y: f64 = y.trim().parse().ok()?;
                Some(json!({"x": x / 255.0, "y": y / 255.0}))
            })
            .collect();
        curves.insert(key.to_string(), Value::Array(pts));
    }
    if !curves.is_empty() {
        out.insert("toneCurve".into(), Value::Object(curves));
    }
    if get("crs:HasCrop") == Some("True") {
        let (rect, angle) = match geometry {
            Some(g) => develop_xmp::rust_to_swift(
                e.crop,
                e.straighten_degrees,
                g,
                e.rotation_quarter_turns,
                e.flip_horizontal,
                e.flip_vertical,
            ),
            None => {
                let c = e.crop.sanitized();
                (
                    EdgeRect {
                        top: c.y as f64,
                        left: c.x as f64,
                        bottom: (c.y + c.h) as f64,
                        right: (c.x + c.w) as f64,
                    },
                    -(e.straighten_degrees as f64),
                )
            }
        };
        let r6 = |v: f64| (v * 1e6).round() / 1e6;
        out.insert(
            "crop".into(),
            json!({
                "top": r6(rect.top), "left": r6(rect.left),
                "bottom": r6(rect.bottom), "right": r6(rect.right),
                "angle": r6(angle), "hasCrop": true,
            }),
        );
    }
    out
}

/// The CameraRawSettings object for `e`, merged into `existing` (see the module docs).
pub fn from_edit_settings(
    e: &EditSettings,
    existing: Option<&Value>,
    is_raw: bool,
    geometry: Option<DevelopGeometry>,
) -> Value {
    let existing = existing.and_then(Value::as_object);
    let new = encode(e, is_raw, geometry, existing);
    let Some(existing) = existing else {
        return Value::Object(new);
    };
    let as_read = encode(
        &to_edit_settings(&Value::Object(existing.clone()), is_raw, geometry),
        is_raw,
        geometry,
        Some(existing),
    );
    Value::Object(merge(existing, &new, &as_read))
}

/// What the encoder needs from the object being rewritten: its version strings and as-shot
/// white balance (the reference for absolute Kelvin).
fn scan_of(existing: Option<&Map<String, Value>>) -> PacketScan {
    let mut scan = PacketScan::default();
    if let Some(obj) = existing {
        let text = |k: &str| obj.get(k).and_then(Value::as_str).map(str::to_string);
        scan.version = text("version");
        scan.process_version = text("processVersion");
        scan.as_shot_temperature = obj.get("asShotNeutralTemperature").and_then(Value::as_f64);
        scan.as_shot_tint = obj.get("asShotNeutralTint").and_then(Value::as_f64);
    }
    scan
}

// ---------------------------------------------------------------------------------------------
// Develop templates (`Templates/Develop/<UUID>.json`)
// ---------------------------------------------------------------------------------------------

/// A `CameraRawSettings` JSON object.
pub type CameraRawJson = Map<String, Value>;

/// A template keeps white balance as absolute Kelvin when it was captured from a RAW file;
/// rewriting it keeps that form.
fn absolute_white_balance(settings: &CameraRawJson) -> bool {
    settings.contains_key("temperature") && !settings.contains_key("incrementalTemperature")
}

/// The Rust settings for `settings`, starting from the defaults.
pub fn edits_from_camera_raw(settings: &CameraRawJson) -> EditSettings {
    to_edit_settings(
        &Value::Object(settings.clone()),
        absolute_white_balance(settings),
        None,
    )
}

/// Sets every Rust control SwiftUI can express from `settings`; an absent member resets its
/// control to neutral. Rust-only controls (split toning, noise reduction, orange and purple
/// HSL, rotation, layers, ...) are left alone.
/// Copies the HSL bands SwiftUI has no member for (orange, purple) from `src` into `dst`.
pub fn keep_rust_only_hsl(dst: &mut EditSettings, src: &EditSettings) {
    for (i, name) in crate::edits::HSL_CHANNEL_NAMES.iter().enumerate() {
        if matches!(*name, "Orange" | "Purple") {
            dst.hsl[i] = src.hsl[i];
        }
    }
}

pub fn overlay_camera_raw(settings: &CameraRawJson, e: &mut EditSettings) {
    let s = edits_from_camera_raw(settings);
    e.exposure = s.exposure;
    e.contrast = s.contrast;
    e.highlights = s.highlights;
    e.shadows = s.shadows;
    e.whites = s.whites;
    e.blacks = s.blacks;
    e.saturation = s.saturation;
    e.vibrance = s.vibrance;
    e.density = s.density;
    e.sharpness = s.sharpness;
    e.clarity = s.clarity;
    e.dehaze = s.dehaze;
    e.highlight_recovery = s.highlight_recovery;
    e.temperature = s.temperature;
    e.tint = s.tint;
    for (i, name) in crate::edits::HSL_CHANNEL_NAMES.iter().enumerate() {
        // SwiftUI has no orange or purple band.
        if !matches!(*name, "Orange" | "Purple") {
            e.hsl[i] = s.hsl[i];
        }
    }
    e.tone_curve = s.tone_curve;
    e.tone_curve_r = s.tone_curve_r;
    e.tone_curve_g = s.tone_curve_g;
    e.tone_curve_b = s.tone_curve_b;
    e.tone_curve_points = s.tone_curve_points;
    e.crop = s.crop;
    e.straighten_degrees = s.straighten_degrees;
    e.grain_amount = s.grain_amount;
    e.grain_size = s.grain_size;
    e.halation = s.halation;
    e.bloom = s.bloom;
    e.vignette_amount = s.vignette_amount;
    e.edge_blur = s.edge_blur;
    e.hdr_enabled = s.hdr_enabled;
    e.hdr_headroom_stops = s.hdr_headroom_stops;
}

/// `e` as `CameraRawSettings`, merged into `base` (members whose Rust value didn't change keep
/// their bytes).
pub fn camera_raw_from_edits(e: &EditSettings, base: &CameraRawJson) -> CameraRawJson {
    let existing = (!base.is_empty()).then(|| Value::Object(base.clone()));
    match from_edit_settings(e, existing.as_ref(), absolute_white_balance(base), None) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// A digest of `settings` that ignores key order and number spelling, so the same settings
/// re-encoded by SwiftUI still match.
pub fn fingerprint(settings: &CameraRawJson) -> String {
    fn canonical(value: &Value, out: &mut String) {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                out.push('{');
                for key in keys {
                    out.push_str(&serde_json::to_string(key).unwrap_or_default());
                    out.push(':');
                    canonical(&map[key], out);
                    out.push(',');
                }
                out.push('}');
            }
            Value::Array(items) => {
                out.push('[');
                for item in items {
                    canonical(item, out);
                    out.push(',');
                }
                out.push(']');
            }
            Value::Number(n) => out.push_str(&format!("{:?}", n.as_f64().unwrap_or(0.0))),
            other => out.push_str(&other.to_string()),
        }
    }
    let mut text = String::new();
    canonical(&Value::Object(settings.clone()), &mut text);
    let mut hasher = crate::ingest::Sha256::new();
    hasher.update(text.as_bytes());
    hasher.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Keys whose encoding changed take the new value (nested objects merge key by key); everything
/// else in `existing` is kept as it was.
fn merge(existing: &Map<String, Value>, new: &Map<String, Value>, as_read: &Map<String, Value>) -> Map<String, Value> {
    let mut out = existing.clone();
    let keys: std::collections::BTreeSet<&String> = new.keys().chain(as_read.keys()).collect();
    for key in keys {
        let (n, r) = (new.get(key), as_read.get(key));
        if n == r {
            continue;
        }
        match (n, out.get(key), r) {
            (Some(Value::Object(n)), Some(Value::Object(old)), r) => {
                let empty = Map::new();
                let r = r.and_then(Value::as_object).unwrap_or(&empty);
                let merged = merge(old, n, r);
                out.insert(key.clone(), Value::Object(merged));
            }
            (Some(n), _, _) => {
                out.insert(key.clone(), n.clone());
            }
            (None, Some(Value::Object(old)), Some(Value::Object(r))) => {
                // Everything this app reads from the object was reset: drop those keys only.
                let merged = merge(old, &Map::new(), r);
                if merged.is_empty() {
                    out.remove(key);
                } else {
                    out.insert(key.clone(), Value::Object(merged));
                }
            }
            (None, _, _) => {
                out.remove(key);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swift_settings() -> Value {
        json!({
            "blacks2012": 11,
            "exposure2012": 0.19,
            "hasSettings": true,
            "processVersion": "15.4",
            "saturation": -10,
            "temperature": 4480,
            "tint": 9,
            "version": "15.4",
            "whiteBalance": "Custom",
            "asShotNeutralTemperature": 5200.0,
            "hslAdjustments": {"red": {"saturation": 20}, "skinTone": {"hueShift": 4}},
            "filmEmulation": {"grain": 30.0},
            "toneCurve": {"master": [{"x": 0.0, "y": 0.0}, {"x": 0.5, "y": 0.6}, {"x": 1.0, "y": 1.0}]},
            "localAdjustments": [{"id": "6D1F1C1E-0000-4000-8000-000000000001"}],
            "watermarkLayers": [],
            "sdrBrightness": 12
        })
    }

    #[test]
    fn reads_the_same_values_as_the_xmp_fields() {
        let e = to_edit_settings(&swift_settings(), true, None);
        assert!((e.exposure - 0.19).abs() < 1e-6);
        assert_eq!(e.blacks, 11.0);
        assert_eq!(e.saturation, -10.0);
        // A 4480 K white balance under a 5200 K as-shot neutral renders cooler.
        assert!(e.temperature < 0.0, "{}", e.temperature);
        assert_eq!(e.hsl[0].saturation, 20.0);
        assert!(e.grain_amount > 0.0);
    }

    #[test]
    fn untouched_settings_survive_and_a_change_merges() {
        let existing = swift_settings();
        let mut e = to_edit_settings(&existing, true, None);
        let same = from_edit_settings(&e, Some(&existing), true, None);
        assert_eq!(same, existing);

        e.exposure = 1.0;
        e.hsl[0].saturation = 0.0;
        let out = from_edit_settings(&e, Some(&existing), true, None);
        assert_eq!(out["exposure2012"], 1.0);
        // The red channel was reset; Skin Tone (not modelled here) is kept.
        assert!(out["hslAdjustments"].get("red").is_none());
        assert_eq!(out["hslAdjustments"]["skinTone"]["hueShift"], 4);
        for key in ["localAdjustments", "watermarkLayers", "sdrBrightness", "temperature", "toneCurve"] {
            assert_eq!(out[key], existing[key], "{key}");
        }
    }

    #[test]
    fn crop_round_trips_through_the_upright_sensor_frame() {
        let geom = DevelopGeometry { sensor_w: 6000, sensor_h: 4000, orientation: 6 };
        let settings = json!({"crop": {"top": 0.1, "left": 0.2, "bottom": 0.8, "right": 0.9,
                                       "angle": 3.5, "hasCrop": true}});
        let e = to_edit_settings(&settings, true, Some(geom));
        let back = encode(&e, true, Some(geom), None);
        let crop = &back["crop"];
        for (k, v) in [("top", 0.1), ("left", 0.2), ("bottom", 0.8), ("right", 0.9), ("angle", 3.5)] {
            assert!((crop[k].as_f64().unwrap() - v).abs() < 1e-3, "{k}: {crop}");
        }
    }

    // Develop templates (the shape of a real SwiftUI template's settings, values made up).

    fn template_map(value: Value) -> CameraRawJson {
        value.as_object().cloned().unwrap()
    }

    fn template_settings() -> CameraRawJson {
        template_map(json!({
            "blacks2012": -12, "version": "16.2", "temperature": 6200, "whiteBalance": "Custom",
            "saturation": 8, "shadows2012": 35, "processVersion": "15.4",
            "crop": {"left": 0.1, "top": 0.05, "angle": 0, "right": 0.9, "bottom": 0.95, "hasCrop": true},
            "hasSettings": true, "vibrance": 14, "hdrEditMode": 0, "highlights2012": -40,
            "contrast2012": 10, "exposure2012": 0.35, "tint": 6, "globalDensity": 0,
            "hslAdjustments": {"skinTone": {"saturation": -5, "hueShift": 2, "luminance": 3},
                               "red": {"saturation": 10, "hueShift": -4, "luminance": 0}},
            "localAdjustments": [{"id": "6B0E3E52-3C1F-4C53-9D7C-36D4B0B0F2C4", "exposure": 0.5,
                                  "enabled": true, "inverted": false, "name": "Radial", "amount": 100,
                                  "geometry": {"centerX": 0.5, "centerY": 0.5, "radiusX": 0.2,
                                               "radiusY": 0.3, "feather": 50, "rotation": 0}}],
            "sharpness": 40, "dehaze": 5, "clarity2012": 12, "whites2012": 20,
            "toneCurve": {"master": [{"x": 0, "y": 0}, {"x": 0.5, "y": 0.6}, {"x": 1, "y": 1}]},
            "filmEmulation": {"grain": 20, "halation": 10}
        }))
    }

    #[test]
    fn template_settings_map_like_their_xmp() {
        let e = edits_from_camera_raw(&template_settings());
        assert!((e.exposure - 0.35).abs() < 1e-6);
        assert_eq!((e.contrast, e.highlights, e.shadows), (10.0, -40.0, 35.0));
        assert_eq!((e.whites, e.blacks, e.clarity, e.dehaze), (20.0, -12.0, 12.0, 5.0));
        assert_eq!((e.saturation, e.vibrance, e.sharpness), (8.0, 14.0, 40.0));
        // 6200 K against the 5500 K reference, as `metadata::xmp` converts crs:Temperature.
        assert!((crate::edits::temperature_slider_to_kelvin(e.temperature) - 6200.0).abs() < 5.0);
        assert!(e.temperature > 0.0);
        assert!((e.tint - 4.0).abs() < 1e-4);
        assert_eq!((e.hsl[0].hue, e.hsl[0].saturation), (-4.0, 10.0));
        assert!((e.crop.x - 0.1).abs() < 1e-6 && (e.crop.w - 0.8).abs() < 1e-6);
        assert!((e.tone_curve[2] - 0.6).abs() < 1e-2, "{:?}", e.tone_curve);
        assert_eq!((e.grain_amount, e.halation), (20.0, 10.0));
        assert!(!e.hdr_enabled);
    }

    #[test]
    fn unchanged_template_settings_are_written_back_verbatim() {
        let base = template_settings();
        let edits = edits_from_camera_raw(&base);
        assert_eq!(camera_raw_from_edits(&edits, &base), base);
    }

    #[test]
    fn changed_template_controls_rewrite_only_their_members() {
        let base = template_settings();
        let mut edits = edits_from_camera_raw(&base);
        edits.exposure = -1.234;
        edits.contrast = 0.0;
        edits.hsl[3].saturation = 25.0;
        edits.temperature += 10.0;
        edits.split_shadow_sat = 40.0; // Rust-only: never reaches the JSON
        let out = camera_raw_from_edits(&edits, &base);

        assert_eq!(out["exposure2012"], json!(-1.23));
        assert!(!out.contains_key("contrast2012"), "neutral is written as nil");
        assert_eq!(out["hslAdjustments"]["green"], json!({"saturation": 25}));
        assert_eq!(out["hslAdjustments"]["skinTone"], base["hslAdjustments"]["skinTone"]);
        assert_eq!(out["hslAdjustments"]["red"], base["hslAdjustments"]["red"]);
        // A RAW template keeps its Kelvin form.
        assert!(out["temperature"].as_i64().unwrap() > 6200);
        assert!(!out.contains_key("incrementalTemperature"));
        for key in ["localAdjustments", "crop", "toneCurve", "filmEmulation", "version"] {
            assert_eq!(out[key], base[key], "{key} is kept");
        }
        let back = edits_from_camera_raw(&out);
        assert!((back.temperature - edits.temperature).abs() < 0.5);
        assert!((back.exposure + 1.23).abs() < 1e-6);
    }

    #[test]
    fn new_template_settings_use_incremental_white_balance_and_plain_members() {
        let mut edits = EditSettings::default();
        assert!(camera_raw_from_edits(&edits, &Map::new()).is_empty());

        edits.temperature = -20.0;
        edits.crop = crate::edits::CropRect { x: 0.2, y: 0.0, w: 0.6, h: 1.0 };
        edits.tone_curve_b = [0.0, 0.2, 0.5, 0.8, 1.0];
        // Coarseness goes with a grain amount, as in the XMP.
        edits.grain_amount = 15.0;
        edits.grain_size = 60.0;
        edits.hdr_enabled = true;
        let out = camera_raw_from_edits(&edits, &Map::new());
        assert_eq!(out["incrementalTemperature"], json!(-20));
        assert_eq!(out["whiteBalance"], json!("Custom"));
        assert_eq!(out["crop"]["hasCrop"], json!(true));
        assert_eq!(out["toneCurve"]["blue"].as_array().unwrap().len(), 5);
        assert_eq!(out["filmEmulation"], json!({"grain": 15.0, "grainCoarseness": 60.0}));
        assert_eq!(out["hdrEditMode"], json!(1));
        assert_eq!(out["hasSettings"], json!(true));
        assert!(out.values().all(|v| !v.is_null()));

        let back = edits_from_camera_raw(&out);
        assert_eq!(back.temperature, -20.0);
        assert!((back.crop.x - 0.2).abs() < 1e-6 && (back.crop.w - 0.6).abs() < 1e-6);
        assert!((back.tone_curve_b[1] - 0.2).abs() < 1e-2);
        assert!(back.hdr_enabled);
    }

    #[test]
    fn overlay_keeps_what_swiftui_cannot_express() {
        let mut e = EditSettings::default();
        e.hsl[1].saturation = 30.0; // orange
        e.split_shadow_sat = 40.0;
        e.rotation_quarter_turns = 1;
        overlay_camera_raw(&template_settings(), &mut e);
        assert_eq!(e.hsl[1].saturation, 30.0);
        assert_eq!(e.split_shadow_sat, 40.0);
        assert_eq!(e.rotation_quarter_turns, 1);
        assert_eq!(e.hsl[0].saturation, 10.0);
        assert!((e.exposure - 0.35).abs() < 1e-6);
    }

    #[test]
    fn fingerprints_ignore_key_order_and_number_spelling() {
        let a = template_map(json!({"exposure2012": 1.0, "crop": {"top": 0, "left": 0.5}}));
        let b: CameraRawJson =
            serde_json::from_str(r#"{"crop":{"left":0.5,"top":0.0},"exposure2012":1}"#).unwrap();
        assert_eq!(fingerprint(&a), fingerprint(&b));
        let c = template_map(json!({"exposure2012": 1.5, "crop": {"top": 0, "left": 0.5}}));
        assert_ne!(fingerprint(&a), fingerprint(&c));
    }

}
