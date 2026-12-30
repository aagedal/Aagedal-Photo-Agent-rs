//! SwiftUI's `CameraRawSettings` JSON and how it maps to Rust's [`EditSettings`].
//!
//! SwiftUI stores the develop look as a synthesized-`Codable` `CameraRawSettings` object: one
//! optional member per control, in Adobe Camera Raw units (`exposure2012` in EV, the other
//! sliders as integers, `temperature` in Kelvin or `incrementalTemperature` for non-RAW files),
//! with `nil` meaning neutral. Develop templates (`Templates/Develop/<UUID>.json`), version
//! catalogs and metadata sidecars embed it.
//!
//! The mapping here follows how `metadata::xmp` reads the same values from a photo's `crs:` and
//! `aaphoto:` XMP, so a look carries over the same way through a template or a photo. Members
//! Rust can't model (masks, watermarks, anonymizer, skin tone, layer order) are left exactly as
//! they are: [`camera_raw_from_edits`] rewrites only the members whose Rust value changed and
//! never writes anything SwiftUI's decoder would drop. SwiftUI refuses to save a template whose
//! settings don't survive its own decode (`TemplateJSONPreservation.develop`), so this matters.

use crate::edits::{CropRect, DEFAULT_TONE_CURVE, EditSettings};
use serde_json::{Map, Value};

/// A `CameraRawSettings` JSON object.
pub type CameraRawJson = Map<String, Value>;

/// SwiftUI `HSLAdjustments` channels with their index in `EditSettings::hsl`
/// (`HSL_CHANNEL_NAMES`). SwiftUI writes `cyan` as ACR's `Aqua`; Rust's orange and purple have
/// no SwiftUI channel, and SwiftUI's `skinTone` has no Rust one.
const HSL_CHANNELS: [(&str, usize); 6] = [
    ("red", 0),
    ("yellow", 2),
    ("green", 3),
    ("cyan", 4),
    ("blue", 5),
    ("magenta", 7),
];

/// Integer sliders: SwiftUI key and the Rust range `metadata::xmp` clamps to.
const INT_SLIDERS: [(&str, f32, f32); 12] = [
    ("contrast2012", -100.0, 100.0),
    ("highlights2012", -100.0, 100.0),
    ("shadows2012", -100.0, 100.0),
    ("whites2012", -100.0, 100.0),
    ("blacks2012", -100.0, 100.0),
    ("saturation", -100.0, 100.0),
    ("vibrance", -100.0, 100.0),
    ("globalDensity", -100.0, 100.0),
    ("sharpness", 0.0, 100.0),
    ("clarity2012", -100.0, 100.0),
    ("dehaze", -100.0, 100.0),
    ("highlightReconstruction", 0.0, 100.0),
];

fn slider(e: &EditSettings, key: &str) -> f32 {
    match key {
        "contrast2012" => e.contrast,
        "highlights2012" => e.highlights,
        "shadows2012" => e.shadows,
        "whites2012" => e.whites,
        "blacks2012" => e.blacks,
        "saturation" => e.saturation,
        "vibrance" => e.vibrance,
        "globalDensity" => e.density,
        "sharpness" => e.sharpness,
        "clarity2012" => e.clarity,
        "dehaze" => e.dehaze,
        "highlightReconstruction" => e.highlight_recovery,
        _ => 0.0,
    }
}

fn slider_mut<'a>(e: &'a mut EditSettings, key: &str) -> Option<&'a mut f32> {
    Some(match key {
        "contrast2012" => &mut e.contrast,
        "highlights2012" => &mut e.highlights,
        "shadows2012" => &mut e.shadows,
        "whites2012" => &mut e.whites,
        "blacks2012" => &mut e.blacks,
        "saturation" => &mut e.saturation,
        "vibrance" => &mut e.vibrance,
        "globalDensity" => &mut e.density,
        "sharpness" => &mut e.sharpness,
        "clarity2012" => &mut e.clarity,
        "dehaze" => &mut e.dehaze,
        "highlightReconstruction" => &mut e.highlight_recovery,
        _ => return None,
    })
}

/// `FilmEmulationSettings` members: key, Rust range, and the Rust field.
const FILM: [(&str, f32, f32); 6] = [
    ("grain", 0.0, 100.0),
    ("grainCoarseness", 0.0, 100.0),
    ("halation", 0.0, 100.0),
    ("bloom", 0.0, 100.0),
    ("vignette", -100.0, 100.0),
    ("edgeBlur", 0.0, 100.0),
];

fn film(e: &EditSettings, key: &str) -> f32 {
    match key {
        "grain" => e.grain_amount,
        "grainCoarseness" => e.grain_size,
        "halation" => e.halation,
        "bloom" => e.bloom,
        "vignette" => e.vignette_amount,
        "edgeBlur" => e.edge_blur,
        _ => 0.0,
    }
}

fn film_mut<'a>(e: &'a mut EditSettings, key: &str) -> Option<&'a mut f32> {
    Some(match key {
        "grain" => &mut e.grain_amount,
        "grainCoarseness" => &mut e.grain_size,
        "halation" => &mut e.halation,
        "bloom" => &mut e.bloom,
        "vignette" => &mut e.vignette_amount,
        "edgeBlur" => &mut e.edge_blur,
        _ => return None,
    })
}

/// The reference white balance `metadata::xmp` uses when a file has no as-shot Kelvin value.
const REFERENCE_KELVIN: f32 = 5500.0;

fn kelvin_to_slider(kelvin: f32) -> f32 {
    let mired_delta = (1_000_000.0 / kelvin) - (1_000_000.0 / REFERENCE_KELVIN);
    (-mired_delta / 1.5).clamp(-100.0, 100.0)
}

fn slider_to_kelvin(slider: f32) -> i64 {
    let mired = 1_000_000.0 / REFERENCE_KELVIN - slider * 1.5;
    (1_000_000.0 / mired.max(20.0)).clamp(2000.0, 50_000.0).round() as i64
}

fn num(map: &CameraRawJson, key: &str) -> Option<f32> {
    map.get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v as f32)
}

fn obj<'a>(map: &'a CameraRawJson, key: &str) -> Option<&'a CameraRawJson> {
    map.get(key).and_then(Value::as_object)
}

/// The Rust settings for `settings`, starting from the defaults.
pub fn edits_from_camera_raw(settings: &CameraRawJson) -> EditSettings {
    let mut edits = EditSettings::default();
    overlay_camera_raw(settings, &mut edits);
    edits
}

/// Sets every Rust control SwiftUI can express from `settings`. An absent member resets its
/// control to neutral. Rust-only controls (split toning, noise reduction, orange and purple
/// HSL, rotation, layers, ...) are left alone.
pub fn overlay_camera_raw(s: &CameraRawJson, e: &mut EditSettings) {
    let defaults = EditSettings::default();
    e.exposure = num(s, "exposure2012").unwrap_or(0.0).clamp(-5.0, 5.0);
    for (key, lo, hi) in INT_SLIDERS {
        if let Some(slot) = slider_mut(e, key) {
            *slot = num(s, key).map(|v| v.clamp(lo, hi)).unwrap_or(0.0);
        }
    }

    let as_shot = s
        .get("whiteBalance")
        .and_then(Value::as_str)
        .is_some_and(|m| m.eq_ignore_ascii_case("as shot"));
    e.temperature = if let Some(v) = num(s, "incrementalTemperature") {
        v.clamp(-100.0, 100.0)
    } else if let Some(kelvin) = num(s, "temperature").filter(|k| *k > 500.0 && !as_shot) {
        kelvin_to_slider(kelvin)
    } else {
        0.0
    };
    e.tint = if let Some(v) = num(s, "incrementalTint") {
        v.clamp(-100.0, 100.0)
    } else if let Some(tint) = num(s, "tint").filter(|_| !as_shot) {
        (tint / 1.5).clamp(-100.0, 100.0)
    } else {
        0.0
    };

    let hsl = obj(s, "hslAdjustments");
    for (name, idx) in HSL_CHANNELS {
        let channel = hsl.and_then(|h| obj(h, name));
        let get = |key: &str| {
            channel
                .and_then(|c| num(c, key))
                .map(|v| v.clamp(-100.0, 100.0))
                .unwrap_or(0.0)
        };
        e.hsl[idx].hue = get("hueShift");
        e.hsl[idx].saturation = get("saturation");
        e.hsl[idx].luminance = get("luminance");
    }

    let curves = obj(s, "toneCurve");
    for (name, target) in [
        ("master", &mut e.tone_curve),
        ("red", &mut e.tone_curve_r),
        ("green", &mut e.tone_curve_g),
        ("blue", &mut e.tone_curve_b),
    ] {
        *target = curves
            .and_then(|c| c.get(name))
            .and_then(sample_curve)
            .unwrap_or(DEFAULT_TONE_CURVE);
    }

    let (crop, angle) = crop_from(s);
    e.crop = crop;
    e.straighten_degrees = angle;

    let film_settings = obj(s, "filmEmulation");
    for (key, lo, hi) in FILM {
        let fallback = film(&defaults, key);
        if let Some(slot) = film_mut(e, key) {
            *slot = film_settings
                .and_then(|f| num(f, key))
                .map(|v| v.clamp(lo, hi))
                .unwrap_or(fallback);
        }
    }

    e.hdr_enabled = num(s, "hdrEditMode").is_some_and(|v| v != 0.0);
    e.hdr_headroom_stops = s
        .get("hdrMaxValue")
        .and_then(Value::as_str)
        .and_then(|t| t.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.5, 4.0))
        .unwrap_or(defaults.hdr_headroom_stops);
}

/// SwiftUI `ToneCurvePoint`s (`x`, `y` in 0...1) sampled at Rust's five fixed inputs.
fn sample_curve(points: &Value) -> Option<[f32; 5]> {
    let mut pts: Vec<(f32, f32)> = points
        .as_array()?
        .iter()
        .filter_map(|p| {
            let p = p.as_object()?;
            Some((
                num(p, "x")?.clamp(0.0, 1.0),
                num(p, "y")?.clamp(0.0, 1.0),
            ))
        })
        .collect();
    if pts.len() < 2 {
        return None;
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let sample = |tx: f32| -> f32 {
        if tx <= pts[0].0 {
            return pts[0].1;
        }
        if tx >= pts[pts.len() - 1].0 {
            return pts[pts.len() - 1].1;
        }
        for w in pts.windows(2) {
            let ((x0, y0), (x1, y1)) = (w[0], w[1]);
            if tx >= x0 && tx <= x1 {
                let t = (tx - x0) / (x1 - x0).max(1e-5);
                return (y0 + (y1 - y0) * t).clamp(0.0, 1.0);
            }
        }
        tx
    };
    Some([
        sample(0.0),
        sample(0.25),
        sample(0.5),
        sample(0.75),
        sample(1.0),
    ])
}

/// SwiftUI keeps the crop as the upright rectangle (`CameraRawCrop`), which is also how Rust's
/// `CropRect` reads a crop; the two agree exactly when there is no straighten angle.
fn crop_from(s: &CameraRawJson) -> (CropRect, f32) {
    let Some(c) = obj(s, "crop") else {
        return (CropRect::default(), 0.0);
    };
    if c.get("hasCrop").and_then(Value::as_bool) == Some(false) {
        return (CropRect::default(), 0.0);
    }
    let angle = num(c, "angle").unwrap_or(0.0).clamp(-45.0, 45.0);
    let left = num(c, "left").unwrap_or(0.0).clamp(0.0, 0.98);
    let top = num(c, "top").unwrap_or(0.0).clamp(0.0, 0.98);
    let right = num(c, "right").unwrap_or(1.0).clamp(left + 0.02, 1.0);
    let bottom = num(c, "bottom").unwrap_or(1.0).clamp(top + 0.02, 1.0);
    let rect = CropRect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
    .sanitized();
    (rect, angle)
}

fn round_to(value: f32, decimals: i32) -> f64 {
    let scale = 10f64.powi(decimals);
    (f64::from(value) * scale).round() / scale
}

fn put_int(map: &mut CameraRawJson, key: &str, value: f32) {
    let rounded = value.round() as i64;
    if rounded == 0 {
        map.remove(key);
    } else {
        map.insert(key.to_string(), Value::from(rounded));
    }
}

fn int_changed(new: f32, old: f32) -> bool {
    new.round() as i64 != old.round() as i64
}

/// Replaces `map[key]` with `child`, or removes it when `child` is empty.
fn put_object(map: &mut CameraRawJson, key: &str, child: CameraRawJson) {
    if child.is_empty() {
        map.remove(key);
    } else {
        map.insert(key.to_string(), Value::Object(child));
    }
}

/// `base` with every member whose Rust control differs from what `base` already says
/// rewritten from `edits`. Members that still match keep SwiftUI's exact values, and members
/// Rust can't model are kept as they are. Pass an empty `base` for a new template.
pub fn camera_raw_from_edits(e: &EditSettings, base: &CameraRawJson) -> CameraRawJson {
    let mut out = base.clone();
    let was = edits_from_camera_raw(base);

    if (e.exposure - was.exposure).abs() > 0.005 {
        let value = round_to(e.exposure.clamp(-5.0, 5.0), 2);
        if value == 0.0 {
            out.remove("exposure2012");
        } else {
            out.insert("exposure2012".into(), Value::from(value));
        }
    }
    for (key, lo, hi) in INT_SLIDERS {
        let new = slider(e, key).clamp(lo, hi);
        if int_changed(new, slider(&was, key)) {
            put_int(&mut out, key, new);
        }
    }

    if int_changed(e.temperature, was.temperature) || int_changed(e.tint, was.tint) {
        let neutral = e.temperature.round() == 0.0 && e.tint.round() == 0.0;
        let absolute =
            base.contains_key("temperature") && !base.contains_key("incrementalTemperature");
        if absolute {
            // Keep a RAW template's Kelvin form so SwiftUI still applies it to RAW files.
            if neutral {
                out.remove("temperature");
                out.remove("tint");
                out.insert("whiteBalance".into(), Value::from("As Shot"));
            } else {
                out.insert(
                    "temperature".into(),
                    Value::from(slider_to_kelvin(e.temperature)),
                );
                out.insert("tint".into(), Value::from((e.tint * 1.5).round() as i64));
                out.insert("whiteBalance".into(), Value::from("Custom"));
            }
        } else {
            out.remove("temperature");
            out.remove("tint");
            put_int(&mut out, "incrementalTemperature", e.temperature);
            put_int(&mut out, "incrementalTint", e.tint);
            if !neutral {
                out.insert("whiteBalance".into(), Value::from("Custom"));
            } else if out.get("whiteBalance").and_then(Value::as_str) == Some("Custom") {
                out.remove("whiteBalance");
            }
        }
    }

    let mut hsl = obj(&out, "hslAdjustments").cloned().unwrap_or_default();
    let mut hsl_touched = false;
    for (name, idx) in HSL_CHANNELS {
        let (new, old) = (e.hsl[idx], was.hsl[idx]);
        if int_changed(new.hue, old.hue)
            || int_changed(new.saturation, old.saturation)
            || int_changed(new.luminance, old.luminance)
        {
            hsl_touched = true;
            let mut channel = Map::new();
            put_int(&mut channel, "hueShift", new.hue.clamp(-100.0, 100.0));
            put_int(&mut channel, "saturation", new.saturation.clamp(-100.0, 100.0));
            put_int(&mut channel, "luminance", new.luminance.clamp(-100.0, 100.0));
            put_object(&mut hsl, name, channel);
        }
    }
    if hsl_touched {
        put_object(&mut out, "hslAdjustments", hsl);
    }

    let mut curves = obj(&out, "toneCurve").cloned().unwrap_or_default();
    let mut curves_touched = false;
    for (name, new, old) in [
        ("master", e.tone_curve, was.tone_curve),
        ("red", e.tone_curve_r, was.tone_curve_r),
        ("green", e.tone_curve_g, was.tone_curve_g),
        ("blue", e.tone_curve_b, was.tone_curve_b),
    ] {
        if new.iter().zip(old.iter()).any(|(a, b)| (a - b).abs() > 1e-3) {
            curves_touched = true;
            let identity = new
                .iter()
                .zip(DEFAULT_TONE_CURVE.iter())
                .all(|(a, b)| (a - b).abs() < 1e-3);
            if identity {
                curves.remove(name);
            } else {
                let points = DEFAULT_TONE_CURVE
                    .iter()
                    .zip(new.iter())
                    .map(|(x, y)| {
                        let mut p = Map::new();
                        p.insert("x".into(), Value::from(round_to(*x, 4)));
                        p.insert("y".into(), Value::from(round_to(y.clamp(0.0, 1.0), 4)));
                        Value::Object(p)
                    })
                    .collect();
                curves.insert(name.to_string(), Value::Array(points));
            }
        }
    }
    if curves_touched {
        put_object(&mut out, "toneCurve", curves);
    }

    let crop_changed = (e.crop.x - was.crop.x).abs() > 1e-4
        || (e.crop.y - was.crop.y).abs() > 1e-4
        || (e.crop.w - was.crop.w).abs() > 1e-4
        || (e.crop.h - was.crop.h).abs() > 1e-4
        || (e.straighten_degrees - was.straighten_degrees).abs() > 1e-3;
    if crop_changed {
        if e.crop.is_full() && e.straighten_degrees.abs() < 1e-3 {
            out.remove("crop");
        } else {
            let mut crop = Map::new();
            crop.insert("left".into(), Value::from(round_to(e.crop.x, 6)));
            crop.insert("top".into(), Value::from(round_to(e.crop.y, 6)));
            crop.insert("right".into(), Value::from(round_to(e.crop.x + e.crop.w, 6)));
            crop.insert("bottom".into(), Value::from(round_to(e.crop.y + e.crop.h, 6)));
            if e.straighten_degrees.abs() >= 1e-3 {
                crop.insert(
                    "angle".into(),
                    Value::from(round_to(e.straighten_degrees.clamp(-45.0, 45.0), 6)),
                );
            }
            crop.insert("hasCrop".into(), Value::Bool(true));
            out.insert("crop".into(), Value::Object(crop));
        }
    }

    let mut film_settings = obj(&out, "filmEmulation").cloned().unwrap_or_default();
    let mut film_touched = false;
    for (key, lo, hi) in FILM {
        let new = film(e, key).clamp(lo, hi);
        if (new - film(&was, key)).abs() > 0.05 {
            film_touched = true;
            let value = round_to(new, 1);
            // A nil coarseness means SwiftUI's own default, so it is always written explicitly.
            if value == 0.0 && key != "grainCoarseness" {
                film_settings.remove(key);
            } else {
                film_settings.insert(key.to_string(), Value::from(value));
            }
        }
    }
    if film_touched {
        put_object(&mut out, "filmEmulation", film_settings);
    }

    if e.hdr_enabled != was.hdr_enabled {
        if e.hdr_enabled {
            out.insert("hdrEditMode".into(), Value::from(1));
        } else {
            out.remove("hdrEditMode");
        }
    }
    if (e.hdr_headroom_stops - was.hdr_headroom_stops).abs() > 0.01 {
        let stops = round_to(e.hdr_headroom_stops.clamp(0.5, 4.0), 2);
        out.insert(
            "hdrMaxValue".into(),
            Value::from(crate::swift_codable::format_swift_double(stops)),
        );
    }

    if !out.is_empty() && !out.contains_key("hasSettings") {
        out.insert("hasSettings".into(), Value::Bool(true));
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(value: Value) -> CameraRawJson {
        value.as_object().cloned().unwrap()
    }

    /// The shape of a real SwiftUI develop template's settings (values made up).
    fn swift_settings() -> CameraRawJson {
        map(json!({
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
    fn swift_settings_map_like_their_xmp() {
        let e = edits_from_camera_raw(&swift_settings());
        assert!((e.exposure - 0.35).abs() < 1e-6);
        assert_eq!((e.contrast, e.highlights, e.shadows), (10.0, -40.0, 35.0));
        assert_eq!((e.whites, e.blacks, e.clarity, e.dehaze), (20.0, -12.0, 12.0, 5.0));
        assert_eq!((e.saturation, e.vibrance, e.sharpness), (8.0, 14.0, 40.0));
        // 6200 K against the 5500 K reference, as `metadata::xmp` converts crs:Temperature.
        assert!((e.temperature - kelvin_to_slider(6200.0)).abs() < 1e-4);
        assert!(e.temperature > 0.0);
        assert!((e.tint - 4.0).abs() < 1e-4);
        assert_eq!((e.hsl[0].hue, e.hsl[0].saturation), (-4.0, 10.0));
        assert!((e.crop.x - 0.1).abs() < 1e-6 && (e.crop.w - 0.8).abs() < 1e-6);
        assert!((e.tone_curve[2] - 0.6).abs() < 1e-6);
        assert_eq!((e.grain_amount, e.halation), (20.0, 10.0));
        assert!(!e.hdr_enabled);
    }

    #[test]
    fn unchanged_settings_are_written_back_verbatim() {
        let base = swift_settings();
        let edits = edits_from_camera_raw(&base);
        assert_eq!(camera_raw_from_edits(&edits, &base), base);
    }

    #[test]
    fn changed_controls_rewrite_only_their_members() {
        let base = swift_settings();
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
    fn new_settings_use_incremental_white_balance_and_plain_members() {
        let mut edits = EditSettings::default();
        assert!(camera_raw_from_edits(&edits, &Map::new()).is_empty());

        edits.temperature = -20.0;
        edits.crop = CropRect { x: 0.2, y: 0.0, w: 0.6, h: 1.0 };
        edits.tone_curve_b = [0.0, 0.2, 0.5, 0.8, 1.0];
        edits.grain_size = 60.0;
        edits.hdr_enabled = true;
        let out = camera_raw_from_edits(&edits, &Map::new());
        assert_eq!(out["incrementalTemperature"], json!(-20));
        assert_eq!(out["whiteBalance"], json!("Custom"));
        assert_eq!(out["crop"]["hasCrop"], json!(true));
        assert_eq!(out["toneCurve"]["blue"].as_array().unwrap().len(), 5);
        assert_eq!(out["filmEmulation"], json!({"grainCoarseness": 60.0}));
        assert_eq!(out["hdrEditMode"], json!(1));
        assert_eq!(out["hasSettings"], json!(true));
        assert!(out.values().all(|v| !v.is_null()));

        let back = edits_from_camera_raw(&out);
        assert_eq!(back.temperature, -20.0);
        assert!((back.crop.x - 0.2).abs() < 1e-6 && (back.crop.w - 0.6).abs() < 1e-6);
        assert!((back.tone_curve_b[1] - 0.2).abs() < 1e-4);
        assert!(back.hdr_enabled);
    }

    #[test]
    fn fingerprints_ignore_key_order_and_number_spelling() {
        let a = map(json!({"exposure2012": 1.0, "crop": {"top": 0, "left": 0.5}}));
        let b: CameraRawJson =
            serde_json::from_str(r#"{"crop":{"left":0.5,"top":0.0},"exposure2012":1}"#).unwrap();
        assert_eq!(fingerprint(&a), fingerprint(&b));
        let c = map(json!({"exposure2012": 1.5, "crop": {"top": 0, "left": 0.5}}));
        assert_ne!(fingerprint(&a), fingerprint(&c));
    }
}
