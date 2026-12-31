//! SwiftUI's Redact Anonymizer: settings, XMP fields and a CPU port of the render chain.
//!
//! Mirrors `Models/RedactAnonymizer.swift`, `AnonymizerSettings` (IPTCMetadata.swift),
//! `Services/RedactRenderSettings.swift` and `Services/RedactAnonymizer.metal` in the SwiftUI
//! app. The same `aaphoto:Anonymizer*` fields are written at the top level (the global
//! anonymizer) and inside each `crs:MaskGroupBasedCorrections` entry (a mask anonymizer).
//!
//! The render runs on display-encoded BGRA8, where SwiftUI runs in linear light and applies
//! the noise, frost lift and grain to a gamma-2.2 encoding. Here the buffer already is that
//! encoding, so those steps apply directly; blurs average display values instead of linear
//! ones (slightly darker edges around bright detail). Positions (warp, cells, grain) are in
//! image pixels through [`RedactFrame`], so a preview and an export land on the same cells.

use crate::edits::MosaicShape;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Parameter ranges and defaults (`RedactDefaults`).
pub mod defaults {
    pub const DISTORTION_AMOUNT: f64 = 20.0;
    pub const DISTORTION_AMOUNT_RANGE: (f64, f64) = (15.0, 200.0);
    pub const DISTORTION_SCALE: f64 = 11.0;
    pub const DISTORTION_SCALE_RANGE: (f64, f64) = (4.0, 400.0);
    pub const BLUR_RADIUS: f64 = 20.0;
    pub const BLUR_AFTER_MOSAIC_RADIUS: f64 = 40.0;
    pub const BLUR_RADIUS_RANGE: (f64, f64) = (15.0, 100.0);
    pub const MOSAIC_SIZE: f64 = 30.0;
    pub const MOSAIC_SIZE_RANGE: (f64, f64) = (21.0, 256.0);
    pub const CELL_NOISE: f64 = 3.0;
    pub const COLOR_NOISE: f64 = 1.0;
    pub const NOISE_RANGE: (f64, f64) = (0.0, 25.0);
    pub const DESATURATE: f64 = 0.0;
    pub const PERCENT_RANGE: (f64, f64) = (0.0, 100.0);
    pub const FROST_AMOUNT: f64 = 40.0;
    pub const SEED_MAX: i64 = 16_777_215;
    pub const COLOR_NOISE_BLURRED_GAIN: f32 = 2.5;
    pub const FROST_BLUR_CELLS: f32 = 1.75;
    pub const REFERENCE_SHORT_SIDE: f32 = 1080.0;
}

impl MosaicShape {
    /// `AnonymizerMosaicShape.rawValue`.
    pub fn swift_name(self) -> &'static str {
        match self {
            Self::Square => "Square",
            Self::Triangle => "Triangle",
            Self::Hexagon => "Hexagon",
        }
    }

    pub fn from_swift_name(s: &str) -> Option<Self> {
        match s {
            "Square" => Some(Self::Square),
            "Triangle" => Some(Self::Triangle),
            "Hexagon" => Some(Self::Hexagon),
            _ => None,
        }
    }
}

/// Frosted Glass tint, 0…1 per channel (`AnonymizerColor`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AnonymizerColor {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
}

impl AnonymizerColor {
    pub const FROST_DEFAULT: Self = Self { red: 0.75, green: 0.75, blue: 0.75 };

    pub fn xmp_value(&self) -> String {
        format!("{:.3},{:.3},{:.3}", self.red, self.green, self.blue)
    }

    pub fn from_xmp(s: &str) -> Option<Self> {
        let parts: Vec<Option<f64>> = s.split(',').map(|p| p.trim().parse::<f64>().ok()).collect();
        let [Some(r), Some(g), Some(b)] = parts.as_slice() else {
            return None;
        };
        if !(r.is_finite() && g.is_finite() && b.is_finite()) {
            return None;
        }
        Some(Self { red: r.clamp(0.0, 1.0), green: g.clamp(0.0, 1.0), blue: b.clamp(0.0, 1.0) })
    }
}

/// SwiftUI's `AnonymizerSettings` (every field optional; `seed == None` is a legacy
/// single-strength anonymizer). Serialized camelCase like its `Codable` form.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AnonymizerSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub black_out: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distortion_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mosaic_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distortion_amount: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distortion_scale: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur_radius: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mosaic_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mosaic_shape: Option<MosaicShape>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_noise: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_noise: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desaturate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur_after_mosaic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frosted_glass: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frost_amount: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frost_color: Option<AnonymizerColor>,
}

/// Fully resolved Redact parameters in 1080p-reference pixels and percent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RedactParameters {
    pub seed: i64,
    pub distortion_enabled: bool,
    pub blur_enabled: bool,
    pub mosaic_enabled: bool,
    pub distortion_amount: f64,
    pub distortion_scale: f64,
    pub blur_radius: f64,
    pub mosaic_size: f64,
    pub mosaic_shape: MosaicShape,
    pub cell_noise: f64,
    pub color_noise: f64,
    pub desaturate: f64,
    pub blur_after_mosaic: bool,
    pub frosted_glass: bool,
    pub frost_amount: f64,
    pub frost_color: AnonymizerColor,
}

impl Default for RedactParameters {
    fn default() -> Self {
        use defaults::*;
        Self {
            seed: 0,
            distortion_enabled: true,
            blur_enabled: true,
            mosaic_enabled: true,
            distortion_amount: DISTORTION_AMOUNT,
            distortion_scale: DISTORTION_SCALE,
            blur_radius: BLUR_RADIUS,
            mosaic_size: MOSAIC_SIZE,
            mosaic_shape: MosaicShape::Square,
            cell_noise: CELL_NOISE,
            color_noise: COLOR_NOISE,
            desaturate: DESATURATE,
            blur_after_mosaic: false,
            frosted_glass: false,
            frost_amount: FROST_AMOUNT,
            frost_color: AnonymizerColor::FROST_DEFAULT,
        }
    }
}

fn clamp_range(v: f64, r: (f64, f64)) -> f64 {
    if v.is_finite() { v.clamp(r.0, r.1) } else { r.0 }
}

impl RedactParameters {
    /// A legacy single-strength anonymizer (0…100) mapped onto Redact's layers.
    pub fn from_legacy_amount(amount: f64) -> Self {
        use defaults::*;
        let t = (amount / 100.0).clamp(0.0, 1.0);
        let base = 4.0 + (128.0 - 4.0) * t * t;
        Self {
            mosaic_size: base.max(MOSAIC_SIZE_RANGE.0),
            blur_radius: (base * 0.6).max(BLUR_RADIUS_RANGE.0),
            distortion_amount: (base * 0.6).max(DISTORTION_AMOUNT_RANGE.0),
            distortion_scale: (base * 0.4).max(DISTORTION_SCALE),
            ..Self::default()
        }
    }

    pub fn clamped(&self) -> Self {
        use defaults::*;
        let mut p = *self;
        p.seed = self.seed.clamp(0, SEED_MAX);
        p.distortion_amount = clamp_range(self.distortion_amount, DISTORTION_AMOUNT_RANGE);
        p.distortion_scale = clamp_range(self.distortion_scale, DISTORTION_SCALE_RANGE);
        p.blur_radius = clamp_range(self.blur_radius, BLUR_RADIUS_RANGE);
        p.mosaic_size = clamp_range(self.mosaic_size, MOSAIC_SIZE_RANGE);
        p.cell_noise = clamp_range(self.cell_noise, NOISE_RANGE);
        p.color_noise = clamp_range(self.color_noise, NOISE_RANGE);
        p.desaturate = clamp_range(self.desaturate, PERCENT_RANGE);
        p.frost_amount = clamp_range(self.frost_amount, PERCENT_RANGE);
        p
    }

    pub fn has_no_active_layer(&self) -> bool {
        !self.distortion_enabled && !self.blur_enabled && !self.mosaic_enabled
    }

    /// The `AnonymizerAmount` written for readers that only know the single strength.
    pub fn compatible_legacy_amount(&self) -> f64 {
        let t = ((self.mosaic_size.max(4.0) - 4.0) / 124.0).sqrt();
        ((t * 1000.0).round() / 10.0).clamp(1.0, 100.0)
    }
}

impl AnonymizerSettings {
    pub fn is_empty(&self) -> bool {
        self.amount.unwrap_or(0.0) <= 0.0 && !self.black_out.unwrap_or(false) && self.seed.is_none()
    }

    pub fn is_black_out(&self) -> bool {
        self.black_out == Some(true)
    }

    pub fn is_legacy_strength_only(&self) -> bool {
        self.seed.is_none()
    }

    /// A new anonymizer at Redact's defaults with `seed`.
    pub fn redact_defaults(seed: i64) -> Self {
        let mut s = Self::default();
        s.store(&RedactParameters::default(), Some(seed));
        s
    }

    /// A random seed in SwiftUI's range (1…16 777 215).
    pub fn random_seed() -> i64 {
        let bytes = *uuid::Uuid::new_v4().as_bytes();
        let v = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]) as i64;
        v.clamp(1, defaults::SEED_MAX)
    }

    pub fn redact_parameters(&self) -> RedactParameters {
        let Some(seed) = self.seed else {
            return RedactParameters::from_legacy_amount(self.amount.unwrap_or(0.0)).clamped();
        };
        let d = RedactParameters::default();
        RedactParameters {
            seed,
            distortion_enabled: self.distortion_enabled.unwrap_or(d.distortion_enabled),
            blur_enabled: self.blur_enabled.unwrap_or(d.blur_enabled),
            mosaic_enabled: self.mosaic_enabled.unwrap_or(d.mosaic_enabled),
            distortion_amount: self.distortion_amount.unwrap_or(d.distortion_amount),
            distortion_scale: self.distortion_scale.unwrap_or(d.distortion_scale),
            blur_radius: self.blur_radius.unwrap_or(d.blur_radius),
            mosaic_size: self.mosaic_size.unwrap_or(d.mosaic_size),
            mosaic_shape: self.mosaic_shape.unwrap_or(d.mosaic_shape),
            cell_noise: self.cell_noise.unwrap_or(d.cell_noise),
            color_noise: self.color_noise.unwrap_or(d.color_noise),
            desaturate: self.desaturate.unwrap_or(d.desaturate),
            blur_after_mosaic: self.blur_after_mosaic.unwrap_or(d.blur_after_mosaic),
            frosted_glass: self.frosted_glass.unwrap_or(d.frosted_glass),
            frost_amount: self.frost_amount.unwrap_or(d.frost_amount),
            frost_color: self.frost_color.unwrap_or(d.frost_color),
        }
        .clamped()
    }

    /// Writes every Redact field (making the settings Redact-era); Black Out is kept.
    pub fn store(&mut self, parameters: &RedactParameters, seed: Option<i64>) {
        let p = parameters.clamped();
        self.amount = None;
        self.seed = Some(seed.unwrap_or(p.seed));
        self.distortion_enabled = Some(p.distortion_enabled);
        self.blur_enabled = Some(p.blur_enabled);
        self.mosaic_enabled = Some(p.mosaic_enabled);
        self.distortion_amount = Some(p.distortion_amount);
        self.distortion_scale = Some(p.distortion_scale);
        self.blur_radius = Some(p.blur_radius);
        self.mosaic_size = Some(p.mosaic_size);
        self.mosaic_shape = Some(p.mosaic_shape);
        self.cell_noise = Some(p.cell_noise);
        self.color_noise = Some(p.color_noise);
        self.desaturate = Some(p.desaturate);
        self.blur_after_mosaic = Some(p.blur_after_mosaic);
        self.frosted_glass = Some(p.frosted_glass);
        self.frost_amount = Some(p.frost_amount);
        self.frost_color = Some(p.frost_color);
    }

    /// Applies `change` to the resolved parameters and stores the result.
    pub fn update_parameters(&mut self, change: impl FnOnce(&mut RedactParameters)) {
        let mut p = self.redact_parameters();
        change(&mut p);
        self.store(&p, None);
    }

    /// True when this anonymizer changes pixels.
    pub fn renders(&self) -> bool {
        !self.is_empty() && (self.is_black_out() || !self.redact_parameters().has_no_active_layer())
    }

    /// The privacy merge rule for paste/templates (`atLeastAsStrong`): never turn off or weaken.
    pub fn at_least_as_strong(
        target: Option<&AnonymizerSettings>,
        incoming: Option<&AnonymizerSettings>,
    ) -> Option<AnonymizerSettings> {
        let Some(target) = target.filter(|t| !t.is_empty()) else {
            return incoming.cloned();
        };
        let Some(incoming) = incoming.filter(|i| !i.is_empty()) else {
            return Some(target.clone());
        };
        let black_out = target.is_black_out() || incoming.is_black_out();
        let t = target.redact_parameters();
        let i = incoming.redact_parameters();
        let strengths = |p: &RedactParameters| {
            [
                if p.distortion_enabled { p.distortion_amount } else { 0.0 },
                if p.blur_enabled { p.blur_radius } else { 0.0 },
                if p.mosaic_enabled { p.mosaic_size } else { 0.0 },
                if p.mosaic_enabled { p.cell_noise } else { 0.0 },
                if p.mosaic_enabled { p.color_noise } else { 0.0 },
                p.desaturate,
            ]
        };
        let ge = |a: &RedactParameters, b: &RedactParameters| {
            strengths(a).iter().zip(strengths(b).iter()).all(|(x, y)| x >= y)
        };
        let mut result = if target.is_legacy_strength_only() && incoming.is_legacy_strength_only() {
            let amount = target.amount.unwrap_or(0.0).max(incoming.amount.unwrap_or(0.0));
            AnonymizerSettings { amount: (amount > 0.0).then_some(amount), ..Default::default() }
        } else if ge(&i, &t) {
            incoming.clone()
        } else if ge(&t, &i) {
            target.clone()
        } else {
            let mut m = t;
            m.distortion_enabled = t.distortion_enabled || i.distortion_enabled;
            m.blur_enabled = t.blur_enabled || i.blur_enabled;
            m.mosaic_enabled = t.mosaic_enabled || i.mosaic_enabled;
            let pick = |te: bool, tv: f64, ie: bool, iv: f64| {
                (if te { tv } else { 0.0 }).max(if ie { iv } else { 0.0 })
            };
            m.distortion_amount = pick(t.distortion_enabled, t.distortion_amount, i.distortion_enabled, i.distortion_amount);
            m.blur_radius = pick(t.blur_enabled, t.blur_radius, i.blur_enabled, i.blur_radius);
            m.mosaic_size = pick(t.mosaic_enabled, t.mosaic_size, i.mosaic_enabled, i.mosaic_size);
            m.cell_noise = pick(t.mosaic_enabled, t.cell_noise, i.mosaic_enabled, i.cell_noise);
            m.color_noise = pick(t.mosaic_enabled, t.color_noise, i.mosaic_enabled, i.color_noise);
            m.desaturate = t.desaturate.max(i.desaturate);
            let mut r = target.clone();
            r.store(&m, None);
            r
        };
        result.black_out = black_out.then_some(true);
        Some(result)
    }
}

// MARK: - XMP

pub const XMP_AMOUNT: &str = "AnonymizerAmount";
pub const XMP_BLACK_OUT: &str = "AnonymizerBlackOut";
pub const XMP_SEED: &str = "AnonymizerSeed";

/// Every property SwiftUI writes for an anonymizer (`AnonymizerXMP.propertyNames`).
pub const XMP_PROPERTY_NAMES: [&str; 18] = [
    "AnonymizerAmount",
    "AnonymizerBlackOut",
    "AnonymizerSeed",
    "AnonymizerDistortion",
    "AnonymizerBlur",
    "AnonymizerMosaic",
    "AnonymizerDistortionAmount",
    "AnonymizerDistortionScale",
    "AnonymizerBlurRadius",
    "AnonymizerMosaicSize",
    "AnonymizerMosaicShape",
    "AnonymizerCellNoise",
    "AnonymizerColorNoise",
    "AnonymizerDesaturate",
    "AnonymizerBlurAfterMosaic",
    "AnonymizerFrostedGlass",
    "AnonymizerFrostAmount",
    "AnonymizerFrostColor",
];

/// `(property, value)` pairs for `settings` in SwiftUI's order; empty when it doesn't redact.
pub fn xmp_fields(settings: Option<&AnonymizerSettings>) -> Vec<(&'static str, String)> {
    let Some(s) = settings.filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let num = |v: f64| format!("{v:.1}");
    let flag = |v: bool| if v { "True" } else { "False" }.to_string();
    let mut out = Vec::new();
    if s.is_legacy_strength_only() {
        if let Some(a) = s.amount.filter(|a| *a > 0.0) {
            out.push((XMP_AMOUNT, num(a)));
        }
    } else {
        let p = s.redact_parameters();
        out.push((XMP_AMOUNT, num(p.compatible_legacy_amount())));
        out.push((XMP_SEED, p.seed.to_string()));
        out.push(("AnonymizerDistortion", flag(p.distortion_enabled)));
        out.push(("AnonymizerBlur", flag(p.blur_enabled)));
        out.push(("AnonymizerMosaic", flag(p.mosaic_enabled)));
        out.push(("AnonymizerDistortionAmount", num(p.distortion_amount)));
        out.push(("AnonymizerDistortionScale", num(p.distortion_scale)));
        out.push(("AnonymizerBlurRadius", num(p.blur_radius)));
        out.push(("AnonymizerMosaicSize", num(p.mosaic_size)));
        out.push(("AnonymizerMosaicShape", p.mosaic_shape.swift_name().to_string()));
        out.push(("AnonymizerCellNoise", num(p.cell_noise)));
        out.push(("AnonymizerColorNoise", num(p.color_noise)));
        out.push(("AnonymizerDesaturate", num(p.desaturate)));
        out.push(("AnonymizerBlurAfterMosaic", flag(p.blur_after_mosaic)));
        out.push(("AnonymizerFrostedGlass", flag(p.frosted_glass)));
        out.push(("AnonymizerFrostAmount", num(p.frost_amount)));
        out.push(("AnonymizerFrostColor", p.frost_color.xmp_value()));
    }
    if s.is_black_out() {
        out.push((XMP_BLACK_OUT, "True".to_string()));
    }
    out
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

fn parse_double(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

/// Reads an anonymizer from app-private fields (`value(name)` returns the raw XMP text);
/// `None` when the fields don't redact. With a seed the settings are normalized to the
/// stored form, so a re-read compares equal to what was saved.
pub fn settings_from_xmp(value: impl Fn(&str) -> Option<String>) -> Option<AnonymizerSettings> {
    let dbl = |n: &str| value(n).as_deref().and_then(parse_double);
    let bol = |n: &str| value(n).as_deref().and_then(parse_bool);
    let mut s = AnonymizerSettings { amount: dbl(XMP_AMOUNT), black_out: bol(XMP_BLACK_OUT), ..Default::default() };
    if let Some(seed) = dbl(XMP_SEED).filter(|v| v.is_finite()) {
        s.amount = None;
        s.seed = Some(seed.trunc().clamp(0.0, defaults::SEED_MAX as f64) as i64);
        s.distortion_enabled = bol("AnonymizerDistortion");
        s.blur_enabled = bol("AnonymizerBlur");
        s.mosaic_enabled = bol("AnonymizerMosaic");
        s.distortion_amount = dbl("AnonymizerDistortionAmount");
        s.distortion_scale = dbl("AnonymizerDistortionScale");
        s.blur_radius = dbl("AnonymizerBlurRadius");
        s.mosaic_size = dbl("AnonymizerMosaicSize");
        s.mosaic_shape = value("AnonymizerMosaicShape").as_deref().and_then(MosaicShape::from_swift_name);
        s.cell_noise = dbl("AnonymizerCellNoise");
        s.color_noise = dbl("AnonymizerColorNoise");
        s.desaturate = dbl("AnonymizerDesaturate");
        s.blur_after_mosaic = bol("AnonymizerBlurAfterMosaic");
        s.frosted_glass = bol("AnonymizerFrostedGlass");
        s.frost_amount = dbl("AnonymizerFrostAmount");
        s.frost_color = value("AnonymizerFrostColor").as_deref().and_then(AnonymizerColor::from_xmp);
        let black_out = s.black_out;
        let p = s.redact_parameters();
        s.store(&p, None);
        s.black_out = black_out;
    } else if s.amount.unwrap_or(0.0) <= 0.0 {
        s.amount = None;
    }
    if s.black_out != Some(true) {
        s.black_out = None;
    }
    (!s.is_empty()).then_some(s)
}

// MARK: - Render

/// Maps buffer pixels to image pixels (`image = tex * scale + offset`). `image_short_side`
/// is the short side of the full image frame the 1080p-reference sizes scale against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RedactFrame {
    pub scale: f32,
    pub offset: (f32, f32),
    pub image_size: (f32, f32),
}

impl RedactFrame {
    /// The buffer is the whole image.
    pub fn identity(w: usize, h: usize) -> Self {
        Self { scale: 1.0, offset: (0.0, 0.0), image_size: (w as f32, h as f32) }
    }
}

fn ihash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

pub fn warp_seed(seed: i64) -> u32 {
    let s = seed.clamp(0, u32::MAX as i64) as u32;
    ihash(s.wrapping_mul(0x9E37_79B1) ^ 0x5BD1_E995)
}

pub fn cell_seed(warp_seed: u32) -> u32 {
    ihash(warp_seed ^ 0xA5C3_E1F7)
}

fn rand01(ix: i32, iy: i32, seed: u32, channel: u32) -> f32 {
    let h = ihash(
        (ix as u32).wrapping_mul(0x9E37_79B1)
            ^ (iy as u32).wrapping_mul(0x85EB_CA77)
            ^ seed.wrapping_mul(0xC2B2_AE3D)
            ^ channel.wrapping_mul(0x27D4_EB2F),
    );
    h as f32 * (1.0 / 4_294_967_295.0)
}

fn vnoise(px: f32, py: f32, seed: u32, channel: u32) -> f32 {
    let fx = px.floor();
    let fy = py.floor();
    let ix = fx as i32;
    let iy = fy as i32;
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let tx = smooth(px - fx);
    let ty = smooth(py - fy);
    let a = rand01(ix, iy, seed, channel);
    let b = rand01(ix.wrapping_add(1), iy, seed, channel);
    let c = rand01(ix, iy.wrapping_add(1), seed, channel);
    let d = rand01(ix.wrapping_add(1), iy.wrapping_add(1), seed, channel);
    let ab = a + (b - a) * tx;
    let cd = c + (d - c) * tx;
    ab + (cd - ab) * ty
}

fn displacement(x: f32, y: f32, inv_scale: f32, seed: u32) -> (f32, f32) {
    let px = x * inv_scale;
    let py = y * inv_scale;
    let qx = (px * 0.8 - py * 0.6) * 2.7;
    let qy = (px * 0.6 + py * 0.8) * 2.7;
    let n0 = vnoise(px, py, seed, 0) * 2.0 - 1.0;
    let n1 = vnoise(px, py, seed, 1) * 2.0 - 1.0;
    let n2 = vnoise(qx, qy, seed, 2) * 2.0 - 1.0;
    let n3 = vnoise(qx, qy, seed, 3) * 2.0 - 1.0;
    ((n0 + n2 * 0.5) * 0.666_666_7, (n1 + n3 * 0.5) * 0.666_666_7)
}

fn displacement_bias(width: usize, height: usize, scale: f32, seed: u32) -> (f32, f32) {
    if width == 0 || height == 0 {
        return (0.0, 0.0);
    }
    let inv = 1.0 / scale.max(2.0);
    let step = (width.max(height) / 64).max(1);
    let (mut sx_sum, mut sy_sum, mut n) = (0.0f32, 0.0f32, 0usize);
    let mut sy = step / 2;
    while sy < height {
        let mut sx = step / 2;
        while sx < width {
            let (dx, dy) = displacement(sx as f32, sy as f32, inv, seed);
            sx_sum += dx;
            sy_sum += dy;
            n += 1;
            sx += step;
        }
        sy += step;
    }
    if n == 0 { (0.0, 0.0) } else { (sx_sum / n as f32, sy_sum / n as f32) }
}

/// The Redact chain for one anonymizer in image pixels (`RedactRenderSettings`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RedactRenderSettings {
    pub distort_amount: f32,
    pub distort_scale: f32,
    pub blur_radius: f32,
    pub mosaic_size: f32,
    pub mosaic_shape: MosaicShape,
    pub blur_after_mosaic: bool,
    pub desaturate: f32,
    pub cell_noise: f32,
    pub color_noise: f32,
    pub frosted_glass: bool,
    pub frost_amount: f32,
    pub frost_color: [f32; 3],
    pub frost_blur_radius: f32,
    pub frost_grain_size: f32,
    pub seed: u32,
    pub cell_seed: u32,
    pub bias: (f32, f32),
}

impl RedactRenderSettings {
    pub fn new(p: &RedactParameters, image_size: (f32, f32)) -> Self {
        let short = image_size.0.min(image_size.1).max(1.0);
        let ds = short / defaults::REFERENCE_SHORT_SIDE;
        let distort_amount = if p.distortion_enabled { p.distortion_amount as f32 * ds } else { 0.0 };
        let distort_scale = (p.distortion_scale as f32 * ds).max(2.0);
        let blur_radius = if p.blur_enabled { p.blur_radius as f32 * ds } else { 0.0 };
        let mosaic_size = if p.mosaic_enabled { (p.mosaic_size as f32 * ds).max(1.0) } else { 1.0 };
        let mut color = (p.color_noise / 100.0) as f32;
        if p.blur_after_mosaic && blur_radius >= 1.0 && !p.frosted_glass {
            color *= defaults::COLOR_NOISE_BLURRED_GAIN;
        }
        let seed = warp_seed(p.seed);
        let bias = if distort_amount > 0.001 {
            displacement_bias(image_size.0 as usize, image_size.1 as usize, distort_scale, seed)
        } else {
            (0.0, 0.0)
        };
        Self {
            distort_amount,
            distort_scale,
            blur_radius,
            mosaic_size,
            mosaic_shape: p.mosaic_shape,
            blur_after_mosaic: p.blur_after_mosaic,
            desaturate: (p.desaturate.clamp(0.0, 100.0) / 100.0) as f32,
            cell_noise: (p.cell_noise / 100.0) as f32,
            color_noise: color,
            frosted_glass: p.frosted_glass,
            frost_amount: (p.frost_amount.clamp(0.0, 100.0) / 100.0) as f32,
            frost_color: [p.frost_color.red as f32, p.frost_color.green as f32, p.frost_color.blue as f32],
            frost_blur_radius: defaults::FROST_BLUR_CELLS
                * mosaic_size.max(defaults::MOSAIC_SIZE as f32 * ds),
            frost_grain_size: (1.5 * ds).round().max(1.0),
            seed,
            cell_seed: cell_seed(seed),
            bias,
        }
    }

    /// Buffer pixels around a region the chain reads from (blur reach + mosaic cell + frost).
    pub fn halo(&self, frame: &RedactFrame) -> usize {
        let tex = 1.0 / frame.scale.max(1e-6);
        let mut r = self.blur_radius * tex + self.mosaic_size * tex + 2.0;
        if self.frosted_glass {
            r += self.frost_blur_radius * tex;
        }
        r.ceil() as usize
    }
}

fn round_half_up(v: f32) -> f32 {
    (v + 0.5).floor()
}

/// Triangle / hexagon cell centre in image pixels (`redactCellCenter`).
fn cell_center(qx: f32, qy: f32, b: f32, shape: MosaicShape) -> (f32, f32) {
    if shape == MosaicShape::Triangle {
        let fx = qx / b;
        let fy = qy / b;
        let ixf = fx.floor();
        let iyf = fy.floor();
        let u = fx - ixf;
        let v = fy - iyf;
        let (cx, cy) = if ((ixf + iyf) as i32 & 1) == 0 {
            if u > v { (2.0 / 3.0, 1.0 / 3.0) } else { (1.0 / 3.0, 2.0 / 3.0) }
        } else if u + v < 1.0 {
            (1.0 / 3.0, 1.0 / 3.0)
        } else {
            (2.0 / 3.0, 2.0 / 3.0)
        };
        return ((ixf + cx) * b, (iyf + cy) * b);
    }
    let s = b * 0.5;
    let xf = (0.577_350_27 * qx - 0.333_333_33 * qy) / s;
    let zf = (0.666_666_67 * qy) / s;
    let yf = -xf - zf;
    let mut rx = round_half_up(xf);
    let mut ry = round_half_up(yf);
    let mut rz = round_half_up(zf);
    let dx = (rx - xf).abs();
    let dy = (ry - yf).abs();
    let dz = (rz - zf).abs();
    if dx > dy && dx > dz {
        rx = -ry - rz;
    } else if dy > dz {
        ry = -rx - rz;
    } else {
        rz = -rx - ry;
    }
    let _ = ry;
    let hy = rx + rz * 0.5;
    (s * 1.732_050_8 * hy, s * 1.5 * rz)
}

/// An RGB float working patch (display-encoded 0…1).
struct Patch {
    w: usize,
    h: usize,
    px: Vec<[f32; 3]>,
}

impl Patch {
    fn sample_bilinear(&self, x: f32, y: f32) -> [f32; 3] {
        let x = x.clamp(0.0, (self.w - 1) as f32);
        let y = y.clamp(0.0, (self.h - 1) as f32);
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let x1 = (x0 + 1).min(self.w - 1);
        let y1 = (y0 + 1).min(self.h - 1);
        let tx = x - x0 as f32;
        let ty = y - y0 as f32;
        let a = self.px[y0 * self.w + x0];
        let b = self.px[y0 * self.w + x1];
        let c = self.px[y1 * self.w + x0];
        let d = self.px[y1 * self.w + x1];
        let mut out = [0.0; 3];
        for k in 0..3 {
            let ab = a[k] + (b[k] - a[k]) * tx;
            let cd = c[k] + (d[k] - c[k]) * tx;
            out[k] = ab + (cd - ab) * ty;
        }
        out
    }
}

/// Largest blur radius run directly on the CPU; wider ones run on a box-reduced copy.
const MAX_DIRECT_BLUR: f32 = 24.0;

fn gaussian_1d(p: &mut Patch, radius: f32, sigma: f32) {
    let r = radius.ceil() as i32;
    if r < 1 {
        return;
    }
    let two_s2 = 2.0 * sigma * sigma;
    let weights: Vec<f32> = (-r..=r).map(|i| (-((i * i) as f32) / two_s2).exp()).collect();
    let norm: f32 = weights.iter().sum();
    let (w, h) = (p.w, p.h);
    let mut tmp = vec![[0.0f32; 3]; w * h];
    tmp.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let mut acc = [0.0f32; 3];
            for (k, wt) in weights.iter().enumerate() {
                let sx = (x as i32 + k as i32 - r).clamp(0, w as i32 - 1) as usize;
                let s = p.px[y * w + sx];
                acc[0] += s[0] * wt;
                acc[1] += s[1] * wt;
                acc[2] += s[2] * wt;
            }
            *out = [acc[0] / norm, acc[1] / norm, acc[2] / norm];
        }
    });
    p.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let mut acc = [0.0f32; 3];
            for (k, wt) in weights.iter().enumerate() {
                let sy = (y as i32 + k as i32 - r).clamp(0, h as i32 - 1) as usize;
                let s = tmp[sy * w + x];
                acc[0] += s[0] * wt;
                acc[1] += s[1] * wt;
                acc[2] += s[2] * wt;
            }
            *out = [acc[0] / norm, acc[1] / norm, acc[2] / norm];
        }
    });
}

/// SwiftUI's blur stage (radius in buffer pixels, sigma = radius / 2, truncated at 2σ), with
/// wide radii computed on an f×f box-reduced copy and bilinearly scaled back.
fn blur(p: &mut Patch, radius: f32) {
    if radius.ceil() < 1.0 {
        return;
    }
    let sigma = (radius * 0.5).max(0.1);
    if radius <= MAX_DIRECT_BLUR {
        gaussian_1d(p, radius, sigma);
        return;
    }
    let f = (radius / MAX_DIRECT_BLUR).ceil() as usize;
    let ff = f as f32;
    let reduced_sigma = ((sigma * sigma - ff * ff / 4.0).max(0.0).sqrt()).max(0.25 * ff) / ff;
    let rw = p.w.div_ceil(f);
    let rh = p.h.div_ceil(f);
    let mut small = Patch { w: rw, h: rh, px: vec![[0.0; 3]; rw * rh] };
    small.px.par_chunks_mut(rw).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let (x0, y0) = (x * f, y * f);
            let (x1, y1) = ((x0 + f).min(p.w), (y0 + f).min(p.h));
            let mut acc = [0.0f32; 3];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let s = p.px[sy * p.w + sx];
                    acc[0] += s[0];
                    acc[1] += s[1];
                    acc[2] += s[2];
                }
            }
            let n = ((x1 - x0) * (y1 - y0)).max(1) as f32;
            *out = [acc[0] / n, acc[1] / n, acc[2] / n];
        }
    });
    gaussian_1d(&mut small, 2.0 * reduced_sigma, reduced_sigma);
    let w = p.w;
    p.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let sx = (x as f32 + 0.5) / ff - 0.5;
            let sy = (y as f32 + 0.5) / ff - 0.5;
            *out = small.sample_bilinear(sx, sy);
        }
    });
}

/// Renders the redacted version of `bgra` over `roi = (x0, y0, x1, y1)` (buffer pixels) and
/// returns it as an RGB float patch the same size as `roi`, display-encoded 0…1.
pub fn redact_region(
    bgra: &[u8],
    w: usize,
    h: usize,
    roi: (usize, usize, usize, usize),
    params: &RedactParameters,
    frame: &RedactFrame,
) -> Vec<[f32; 3]> {
    let rs = RedactRenderSettings::new(params, frame.image_size);
    let halo = rs.halo(frame);
    let (rx0, ry0, rx1, ry1) = roi;
    let px0 = rx0.saturating_sub(halo);
    let py0 = ry0.saturating_sub(halo);
    let px1 = (rx1 + halo).min(w);
    let py1 = (ry1 + halo).min(h);
    let pw = px1 - px0;
    let ph = py1 - py0;
    if pw == 0 || ph == 0 {
        return Vec::new();
    }
    let tex_scale = 1.0 / frame.scale.max(1e-6);
    let to_image = |tx: f32, ty: f32| {
        (tx * frame.scale + frame.offset.0, ty * frame.scale + frame.offset.1)
    };
    let read = |x: usize, y: usize| {
        let o = (y * w + x) * 4;
        [bgra[o + 2] as f32 / 255.0, bgra[o + 1] as f32 / 255.0, bgra[o] as f32 / 255.0]
    };
    let full_sample = |x: f32, y: f32| {
        let x = x.clamp(0.0, (w - 1) as f32);
        let y = y.clamp(0.0, (h - 1) as f32);
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = x - x0 as f32;
        let ty = y - y0 as f32;
        let (a, b, c, d) = (read(x0, y0), read(x1, y0), read(x0, y1), read(x1, y1));
        let mut out = [0.0; 3];
        for k in 0..3 {
            let ab = a[k] + (b[k] - a[k]) * tx;
            let cd = c[k] + (d[k] - c[k]) * tx;
            out[k] = ab + (cd - ab) * ty;
        }
        out
    };

    // Layer 1: distortion (reads the full buffer so the warp can pull from outside the patch).
    let mut patch = Patch { w: pw, h: ph, px: vec![[0.0; 3]; pw * ph] };
    let inv_scale = 1.0 / rs.distort_scale.max(2.0);
    patch.px.par_chunks_mut(pw).enumerate().for_each(|(ly, row)| {
        let gy = py0 + ly;
        for (lx, out) in row.iter_mut().enumerate() {
            let gx = px0 + lx;
            *out = if rs.distort_amount <= 0.001 {
                read(gx, gy)
            } else {
                let (ix, iy) = to_image(gx as f32, gy as f32);
                let (nx, ny) = displacement(ix, iy, inv_scale, rs.seed);
                let dx = (nx - rs.bias.0) * rs.distort_amount * tex_scale;
                let dy = (ny - rs.bias.1) * rs.distort_amount * tex_scale;
                full_sample(gx as f32 + dx, gy as f32 + dy)
            };
        }
    });

    let mosaic = |patch: &mut Patch| {
        let b = rs.mosaic_size;
        let src = patch.px.clone();
        patch.px.par_chunks_mut(pw).enumerate().for_each(|(ly, row)| {
            for (lx, out) in row.iter_mut().enumerate() {
                let mut c = src[ly * pw + lx];
                if b > 1.0 {
                    let (qx, qy) = to_image((px0 + lx) as f32, (py0 + ly) as f32);
                    let (center, key) = if rs.mosaic_shape == MosaicShape::Square {
                        let cx = (qx / b).floor();
                        let cy = (qy / b).floor();
                        ((cx * b + b * 0.5, cy * b + b * 0.5), (cx as i32, cy as i32))
                    } else {
                        let c = cell_center(qx, qy, b, rs.mosaic_shape);
                        (c, ((c.0 * 3.0 / b).round() as i32, (c.1 * 3.0 / b).round() as i32))
                    };
                    let tcx = (center.0 - frame.offset.0) * tex_scale - px0 as f32;
                    let tcy = (center.1 - frame.offset.1) * tex_scale - py0 as f32;
                    let sx = (tcx.round() as i64).clamp(0, pw as i64 - 1) as usize;
                    let sy = (tcy.round() as i64).clamp(0, ph as i64 - 1) as usize;
                    c = src[sy * pw + sx];
                    if rs.cell_noise > 0.0 || rs.color_noise > 0.0 {
                        let offset = (rand01(key.0, key.1, rs.cell_seed, 7) * 2.0 - 1.0) * rs.cell_noise;
                        let mut chroma = [
                            (rand01(key.0, key.1, rs.cell_seed, 8) * 2.0 - 1.0) * rs.color_noise,
                            (rand01(key.0, key.1, rs.cell_seed, 9) * 2.0 - 1.0) * rs.color_noise,
                            (rand01(key.0, key.1, rs.cell_seed, 10) * 2.0 - 1.0) * rs.color_noise,
                        ];
                        let l = chroma[0] * 0.2126 + chroma[1] * 0.7152 + chroma[2] * 0.0722;
                        for k in 0..3 {
                            chroma[k] -= l;
                            c[k] = (c[k] + offset + chroma[k]).max(0.0);
                        }
                    }
                }
                if rs.desaturate > 0.0 {
                    let l = c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722;
                    let t = rs.desaturate.min(1.0);
                    for v in &mut c {
                        *v += (l - *v) * t;
                    }
                }
                *out = c;
            }
        });
    };

    if rs.blur_after_mosaic {
        mosaic(&mut patch);
        blur(&mut patch, rs.blur_radius * tex_scale);
    } else {
        blur(&mut patch, rs.blur_radius * tex_scale);
        mosaic(&mut patch);
    }
    if rs.frosted_glass {
        blur(&mut patch, rs.frost_blur_radius * tex_scale);
        let grain_size = rs.frost_grain_size.max(1.0);
        patch.px.par_chunks_mut(pw).enumerate().for_each(|(ly, row)| {
            for (lx, c) in row.iter_mut().enumerate() {
                let (qx, qy) = to_image((px0 + lx) as f32, (py0 + ly) as f32);
                let gx = (qx / grain_size).floor() as i32;
                let gy = (qy / grain_size).floor() as i32;
                let grain = (rand01(gx, gy, rs.cell_seed, 12) * 2.0 - 1.0)
                    * (0.015 + 0.03 * rs.frost_amount);
                for k in 0..3 {
                    c[k] = (c[k] + (rs.frost_color[k] - c[k]) * rs.frost_amount + grain).max(0.0);
                }
            }
        });
    }

    // Crop the halo back off.
    let ow = rx1 - rx0;
    let oh = ry1 - ry0;
    let mut out = Vec::with_capacity(ow * oh);
    for y in ry0..ry1 {
        let row = (y - py0) * pw;
        out.extend_from_slice(&patch.px[row + (rx0 - px0)..row + (rx0 - px0) + ow]);
    }
    let _ = oh;
    out
}

/// Blends an anonymizer into `bgra` through `coverage` (one weight per pixel, or `None` for
/// the whole frame). Black Out writes black.
pub fn apply_anonymizer_bgra(
    bgra: &mut [u8],
    w: usize,
    h: usize,
    settings: &AnonymizerSettings,
    coverage: Option<&[f32]>,
    frame: &RedactFrame,
) {
    if w < 2 || h < 2 || !settings.renders() {
        return;
    }
    // Bounding box of the coverage.
    let (mut x0, mut y0, mut x1, mut y1) = (0, 0, w, h);
    if let Some(mask) = coverage {
        let (mut minx, mut miny, mut maxx, mut maxy) = (w, h, 0usize, 0usize);
        for y in 0..h {
            let row = &mask[y * w..(y + 1) * w];
            if let Some(first) = row.iter().position(|a| *a > 0.002) {
                let last = row.iter().rposition(|a| *a > 0.002).unwrap_or(first);
                minx = minx.min(first);
                maxx = maxx.max(last);
                miny = miny.min(y);
                maxy = maxy.max(y);
            }
        }
        if minx > maxx || miny > maxy {
            return;
        }
        (x0, y0, x1, y1) = (minx, miny, maxx + 1, maxy + 1);
    }
    let stride = w * 4;
    if settings.is_black_out() {
        bgra[y0 * stride..y1 * stride].par_chunks_mut(stride).enumerate().for_each(|(i, row)| {
            let y = y0 + i;
            for x in x0..x1 {
                let a = coverage.map_or(1.0, |m| m[y * w + x]).clamp(0.0, 1.0);
                if a <= 0.0 {
                    continue;
                }
                let o = x * 4;
                for k in 0..3 {
                    row[o + k] = (row[o + k] as f32 * (1.0 - a)).round() as u8;
                }
            }
        });
        return;
    }
    let params = settings.redact_parameters();
    let patch = redact_region(bgra, w, h, (x0, y0, x1, y1), &params, frame);
    if patch.is_empty() {
        return;
    }
    let pw = x1 - x0;
    bgra[y0 * stride..y1 * stride].par_chunks_mut(stride).enumerate().for_each(|(i, row)| {
        let y = y0 + i;
        for x in x0..x1 {
            let a = coverage.map_or(1.0, |m| m[y * w + x]).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let c = patch[i * pw + (x - x0)];
            let o = x * 4;
            // BGRA order.
            for (k, ch) in [2usize, 1, 0].iter().enumerate() {
                let v = c[k].clamp(0.0, 1.0) * 255.0;
                row[o + ch] = (row[o + ch] as f32 * (1.0 - a) + v * a).round() as u8;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn fields_map(fields: &[(&str, String)]) -> HashMap<String, String> {
        fields.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn redact_settings_round_trip_through_xmp_fields() {
        let mut s = AnonymizerSettings::redact_defaults(4242);
        s.update_parameters(|p| {
            p.mosaic_shape = MosaicShape::Hexagon;
            p.frosted_glass = true;
            p.frost_color = AnonymizerColor { red: 0.1, green: 0.2, blue: 0.3 };
            p.blur_after_mosaic = true;
            p.mosaic_size = 64.0;
        });
        s.black_out = Some(true);
        let fields = xmp_fields(Some(&s));
        assert_eq!(fields[0].0, "AnonymizerAmount");
        assert_eq!(fields[1], ("AnonymizerSeed", "4242".to_string()));
        assert_eq!(fields.last().unwrap(), &("AnonymizerBlackOut", "True".to_string()));
        let map = fields_map(&fields);
        assert_eq!(map["AnonymizerMosaicShape"], "Hexagon");
        assert_eq!(map["AnonymizerFrostColor"], "0.100,0.200,0.300");
        assert_eq!(map["AnonymizerMosaicSize"], "64.0");
        let back = settings_from_xmp(|k| map.get(k).cloned()).unwrap();
        assert_eq!(back, s);
        assert_eq!(xmp_fields(Some(&back)), fields);
    }

    #[test]
    fn legacy_amount_reads_and_writes_alone() {
        let map: HashMap<String, String> = [("AnonymizerAmount".to_string(), "55.0".to_string())].into();
        let s = settings_from_xmp(|k| map.get(k).cloned()).unwrap();
        assert!(s.is_legacy_strength_only());
        assert_eq!(xmp_fields(Some(&s)), vec![("AnonymizerAmount", "55.0".to_string())]);
        // The legacy mapping is raised to Redact's floors.
        let p = s.redact_parameters();
        assert!(p.mosaic_size >= 21.0 && p.blur_radius >= 15.0);
        // Empty input reads as no anonymizer.
        assert!(settings_from_xmp(|_| None).is_none());
    }

    #[test]
    fn seeds_match_swift_hashes() {
        // RedactDisplacement.warpSeed(0) = iHash(0 ^ 0x5BD1E995).
        assert_eq!(warp_seed(0), ihash(0x5BD1_E995));
        assert_eq!(cell_seed(warp_seed(7)), ihash(warp_seed(7) ^ 0xA5C3_E1F7));
    }

    #[test]
    fn redact_changes_only_covered_pixels() {
        let (w, h) = (96usize, 64usize);
        let mut bgra = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                bgra[o] = (x * 255 / w) as u8;
                bgra[o + 1] = (y * 255 / h) as u8;
                bgra[o + 2] = ((x ^ y) & 0xFF) as u8;
                bgra[o + 3] = 255;
            }
        }
        let original = bgra.clone();
        let mut mask = vec![0.0f32; w * h];
        for y in 16..48 {
            for x in 24..72 {
                mask[y * w + x] = 1.0;
            }
        }
        let s = AnonymizerSettings::redact_defaults(99);
        apply_anonymizer_bgra(&mut bgra, w, h, &s, Some(&mask), &RedactFrame::identity(w, h));
        assert_eq!(&bgra[..4], &original[..4]);
        let inside = (32 * w + 48) * 4;
        let changed = (16..48)
            .flat_map(|y| (24..72).map(move |x| (y * w + x) * 4))
            .filter(|&o| bgra[o..o + 3] != original[o..o + 3])
            .count();
        assert!(changed > 32 * 48 / 2, "most covered pixels change ({changed})");
        let _ = inside;

        let mut black = original.clone();
        let mut bo = AnonymizerSettings::default();
        bo.black_out = Some(true);
        apply_anonymizer_bgra(&mut black, w, h, &bo, Some(&mask), &RedactFrame::identity(w, h));
        assert_eq!(&black[inside..inside + 3], &[0, 0, 0]);
    }
}
