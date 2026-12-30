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
//! the anonymizer, Skin Tone, SDR settings and future keys survive untouched.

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
fn encode(e: &EditSettings, is_raw: bool, geometry: Option<DevelopGeometry>) -> Map<String, Value> {
    let plan = WritePlan::full(is_raw, geometry);
    let attrs = develop_xmp::develop_attrs(e, &plan, &PacketScan::default());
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
    let new = encode(e, is_raw, geometry);
    let Some(existing) = existing.and_then(Value::as_object) else {
        return Value::Object(new);
    };
    let as_read = encode(
        &to_edit_settings(&Value::Object(existing.clone()), is_raw, geometry),
        is_raw,
        geometry,
    );
    Value::Object(merge(existing, &new, &as_read))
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
        let back = encode(&e, true, Some(geom));
        let crop = &back["crop"];
        for (k, v) in [("top", 0.1), ("left", 0.2), ("bottom", 0.8), ("right", 0.9), ("angle", 3.5)] {
            assert!((crop[k].as_f64().unwrap() - v).abs() < 1e-3, "{k}: {crop}");
        }
    }
}
