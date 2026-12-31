//! Develop (Camera Raw) XMP interop with Photo Agent for Mac (SwiftUI).
//!
//! Both apps keep develop settings in the same packet: Adobe `crs:` plus SwiftUI's app-private
//! `aaphoto:` (`http://aagedal.me/ns/photo/1.0/`). They are the source of truth for every
//! parameter both apps understand. The Rust app's own `apa:` namespace carries only what
//! SwiftUI has no field for (quarter-turn rotation, flips, tone mapping, redactions, its own
//! layers and watermarks) plus `apa:CrsDigest`, a hash of the `crs:`/`aaphoto:` content Rust
//! last wrote, so a later edit by another app is detected.
//!
//! Writes are a field-group three-way merge: a Rust save rewrites only the groups the user
//! changed in this app since the packet was read (or last written). Every other `crs:`/`aaphoto:`
//! property — including SwiftUI-only masks, watermarks, anonymizer, SkinTone and SDR settings,
//! and anything SwiftUI changed meanwhile — is preserved byte for byte.

use super::model::TechnicalMeta;
use crate::edits::{CropRect, EditSettings, HSL_CHANNEL_NAMES, ToneMappingMode};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const NS_CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";
const NS_APA: &str = "https://aagedal.me/ns/photo-agent/1.0/";
const NS_AAPHOTO: &str = "http://aagedal.me/ns/photo/1.0/";
const NS_RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const NS_TIFF: &str = "http://ns.adobe.com/tiff/1.0/";
const NS_EXIF: &str = "http://ns.adobe.com/exif/1.0/";

/// `x:xmptk` stamped by this app's serializer.
pub const RUST_XMPTK: &str = "Aagedal Photo Agent Rust";

/// Version / ProcessVersion SwiftUI writes when a packet has none (`settings.version ?? "15.4"`).
pub const DEFAULT_CRS_VERSION: &str = "15.4";

// ---------------------------------------------------------------------------------------------
// Provenance carried inside `EditSettings`
// ---------------------------------------------------------------------------------------------

/// Where a set of develop settings was read from, and what the packet looked like then. Lives in
/// [`EditSettings::xmp_provenance`]; it never takes part in equality (so `is_identity` and
/// change detection ignore it) and is never serialized.
#[derive(Debug, Clone, Default)]
pub struct XmpProvenance {
    data: Option<Arc<ProvenanceData>>,
    plan: Option<Arc<WritePlan>>,
    /// The develop version catalog these settings' named versions were read from.
    catalog: Option<Arc<crate::photo_versions::CatalogReadState>>,
    /// Set for a save after the named versions were stored in the version catalog: the
    /// carriers drop `apa:VersionsJson` instead of writing it.
    versions_in_catalog: bool,
}

impl PartialEq for XmpProvenance {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProvenanceData {
    /// Photo the settings belong to.
    pub photo: Option<PathBuf>,
    /// File whose packet they were parsed from (the photo itself for embedded XMP, or a sidecar).
    pub carrier: Option<PathBuf>,
    pub geometry: Option<DevelopGeometry>,
    /// The settings as read (after geometry resolution), the base of the three-way merge.
    pub basis: Option<EditSettings>,
    /// Raw ACR crop from the packet, resolved against the image geometry on read.
    pub acr_crop: Option<AcrCrop>,
    pub lineage: u64,
    /// Written by an older Rust build that mirrored every value into `apa:` and nobody else has
    /// touched the packet since. Its `crs:` crop is in the old display-frame encoding, so the
    /// next develop save rewrites every group.
    pub legacy_rust_packet: bool,
    /// Another app changed the packet since Rust last wrote it.
    pub external_edit: bool,
    pub swift_only: SwiftOnlyDevelop,
    /// Rust-only features that now sit next to their SwiftUI counterpart (e.g. both apps' masks).
    pub conflicts: Vec<&'static str>,
    /// SwiftUI's layer chain as found in the packet, re-imported once the geometry is known.
    pub layer_packet: Option<Arc<crate::swift_layers::LayerPacket>>,
    /// Some layers came from an older Rust build's `apa:LayersJson`: the next develop save
    /// writes them as `crs:` masks.
    pub layers_from_apa: bool,
}

impl XmpProvenance {
    pub fn data(&self) -> Option<&ProvenanceData> {
        self.data.as_deref()
    }

    pub(crate) fn plan(&self) -> Option<&WritePlan> {
        self.plan.as_deref()
    }

    pub(crate) fn set_data(&mut self, data: ProvenanceData) {
        self.data = Some(Arc::new(data));
    }

    pub(crate) fn set_plan(&mut self, plan: Option<WritePlan>) {
        self.plan = plan.map(Arc::new);
    }

    pub(crate) fn catalog(&self) -> Option<&crate::photo_versions::CatalogReadState> {
        self.catalog.as_deref()
    }

    pub(crate) fn set_catalog(&mut self, state: crate::photo_versions::CatalogReadState) {
        self.catalog = Some(Arc::new(state));
    }

    pub(crate) fn versions_in_catalog(&self) -> bool {
        self.versions_in_catalog
    }

    pub(crate) fn set_versions_in_catalog(&mut self, in_catalog: bool) {
        self.versions_in_catalog = in_catalog;
    }

    /// One-line notice for develop features this app keeps but can't show, e.g.
    /// "Edited in Photo Agent for Mac: 3 masks, anonymizer not shown here (kept when saving)".
    pub fn notice(&self) -> Option<String> {
        let data = self.data()?;
        let mut text = data.swift_only.notice()?;
        if !data.conflicts.is_empty() {
            text.push_str(". Also has this app's ");
            text.push_str(&data.conflicts.join(", "));
        }
        Some(text)
    }
}

/// Image geometry needed to convert crops between the ACR sensor frame and Rust's display frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DevelopGeometry {
    /// Un-oriented (sensor-frame) pixel size.
    pub sensor_w: u32,
    pub sensor_h: u32,
    /// EXIF orientation the decoder applies (1–8).
    pub orientation: u16,
}

impl DevelopGeometry {
    pub fn from_technical(t: &TechnicalMeta) -> Option<Self> {
        (t.width > 0 && t.height > 0).then_some(Self {
            sensor_w: t.width,
            sensor_h: t.height,
            orientation: if (1..=8).contains(&t.orientation) {
                t.orientation
            } else {
                1
            },
        })
    }

    pub(crate) fn sensor_aspect(&self) -> f64 {
        self.sensor_w as f64 / self.sensor_h.max(1) as f64
    }

    /// Pixel size after the EXIF orientation and `turns` clockwise quarter turns.
    pub(crate) fn display_dims(&self, turns: u8) -> (f64, f64) {
        let (mut w, mut h) = (self.sensor_w.max(1) as f64, self.sensor_h.max(1) as f64);
        if (5..=8).contains(&self.orientation) {
            std::mem::swap(&mut w, &mut h);
        }
        if turns % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        (w, h)
    }
}

/// `crs:CropTop/Left/Bottom/Right/Angle/HasCrop` as stored (ACR un-rotated corner convention).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AcrCrop {
    pub rect: EdgeRect,
    pub angle: f64,
}

/// SwiftUI-only develop content found in a packet. Preserved byte for byte on every Rust save.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SwiftOnlyDevelop {
    pub mask_corrections: usize,
    pub watermark_layers: usize,
    pub anonymizer: bool,
    pub layer_order: bool,
    pub skin_tone: bool,
    pub sdr: bool,
}

impl SwiftOnlyDevelop {
    pub fn any(&self) -> bool {
        self.mask_corrections > 0
            || self.watermark_layers > 0
            || self.anonymizer
            || self.layer_order
            || self.skin_tone
            || self.sdr
    }

    pub fn notice(&self) -> Option<String> {
        fn count(n: usize, one: &str, many: &str) -> String {
            format!("{n} {}", if n == 1 { one } else { many })
        }
        let mut parts = Vec::new();
        if self.mask_corrections > 0 {
            parts.push(count(self.mask_corrections, "mask", "masks"));
        }
        if self.watermark_layers > 0 {
            parts.push(count(self.watermark_layers, "watermark", "watermarks"));
        }
        if self.anonymizer {
            parts.push("anonymizer".to_string());
        }
        if self.skin_tone {
            parts.push("Skin Tone color".to_string());
        }
        if self.sdr {
            parts.push("SDR rendition".to_string());
        }
        if parts.is_empty() {
            return None;
        }
        Some(format!(
            "Edited in Photo Agent for Mac: {} not shown here (kept when saving)",
            parts.join(", ")
        ))
    }
}

// ---------------------------------------------------------------------------------------------
// Field groups
// ---------------------------------------------------------------------------------------------

/// A set of develop field groups. Each group is written or preserved as a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Groups(u32);

impl Groups {
    pub const EXPOSURE: Self = Self(1 << 0);
    pub const CONTRAST: Self = Self(1 << 1);
    pub const HIGHLIGHTS: Self = Self(1 << 2);
    pub const SHADOWS: Self = Self(1 << 3);
    pub const WHITES: Self = Self(1 << 4);
    pub const BLACKS: Self = Self(1 << 5);
    pub const CLARITY: Self = Self(1 << 6);
    pub const DEHAZE: Self = Self(1 << 7);
    pub const VIBRANCE: Self = Self(1 << 8);
    pub const SATURATION: Self = Self(1 << 9);
    pub const SHARPNESS: Self = Self(1 << 10);
    pub const WHITE_BALANCE: Self = Self(1 << 11);
    pub const LUMA_NR: Self = Self(1 << 12);
    pub const CHROMA_NR: Self = Self(1 << 13);
    pub const CROP: Self = Self(1 << 14);
    pub const VIGNETTE: Self = Self(1 << 15);
    pub const GRAIN: Self = Self(1 << 16);
    pub const HALATION: Self = Self(1 << 17);
    pub const BLOOM: Self = Self(1 << 18);
    pub const EDGE_BLUR: Self = Self(1 << 19);
    pub const BLACK_AND_WHITE: Self = Self(1 << 20);
    pub const HDR: Self = Self(1 << 21);
    pub const SPLIT_TONING: Self = Self(1 << 22);
    pub const HSL: Self = Self(1 << 23);
    pub const TONE_CURVE: Self = Self(1 << 24);
    pub const DENSITY: Self = Self(1 << 25);
    pub const HIGHLIGHT_RECOVERY: Self = Self(1 << 26);
    pub const RAW_DECODE_PROFILE: Self = Self(1 << 27);
    /// SwiftUI's layer chain: `crs:MaskGroupBasedCorrections` (+ `CompatibleVersion`),
    /// `aaphoto:WatermarkLayers`, `aaphoto:LayerOrder`, `aaphoto:GlobalLayerIndex`.
    pub const LAYERS: Self = Self(1 << 28);
    /// The global `aaphoto:Anonymizer*` fields.
    pub const ANONYMIZER: Self = Self(1 << 29);
    pub const ALL: Self = Self((1 << 30) - 1);

    pub fn empty() -> Self {
        Self(0)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, other: Self) -> bool {
        other.0 != 0 && self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

/// The group a `crs:` property belongs to. `None` for properties this app never writes
/// (masks, SkinTone, SDR, unknown ACR settings), which are always preserved.
fn crs_group(loc: &str) -> Option<Groups> {
    Some(match loc {
        "Exposure2012" => Groups::EXPOSURE,
        "Contrast2012" => Groups::CONTRAST,
        "Highlights2012" => Groups::HIGHLIGHTS,
        "Shadows2012" => Groups::SHADOWS,
        "Whites2012" => Groups::WHITES,
        "Blacks2012" => Groups::BLACKS,
        "Clarity2012" => Groups::CLARITY,
        "Dehaze" => Groups::DEHAZE,
        "Vibrance" => Groups::VIBRANCE,
        "Saturation" => Groups::SATURATION,
        "Sharpness" => Groups::SHARPNESS,
        "WhiteBalance" | "Temperature" | "Tint" | "IncrementalTemperature" | "IncrementalTint" => {
            Groups::WHITE_BALANCE
        }
        "LuminanceSmoothing" => Groups::LUMA_NR,
        "ColorNoiseReduction" => Groups::CHROMA_NR,
        "HasCrop" | "CropTop" | "CropLeft" | "CropBottom" | "CropRight" | "CropAngle"
        | "CropConstrainToWarp" | "CropConstrainToUnitSquare" => Groups::CROP,
        "PostCropVignetteAmount" | "PostCropVignetteMidpoint" | "PostCropVignetteFeather" => {
            Groups::VIGNETTE
        }
        "GrainAmount" | "GrainSize" => Groups::GRAIN,
        "ConvertToGrayscale" => Groups::BLACK_AND_WHITE,
        "HDREditMode" | "HDRMaxValue" => Groups::HDR,
        "SplitToningShadowHue"
        | "SplitToningShadowSaturation"
        | "SplitToningHighlightHue"
        | "SplitToningHighlightSaturation"
        | "SplitToningBalance" => Groups::SPLIT_TONING,
        "ToneCurvePV2012" | "ToneCurvePV2012Red" | "ToneCurvePV2012Green"
        | "ToneCurvePV2012Blue" | "ToneCurveName2012" => Groups::TONE_CURVE,
        "MaskGroupBasedCorrections" | "CompatibleVersion" => Groups::LAYERS,
        _ => {
            let channel = ["HueAdjustment", "SaturationAdjustment", "LuminanceAdjustment"]
                .iter()
                .find_map(|prefix| loc.strip_prefix(prefix))?;
            // Only this app's eight channels: SwiftUI's SkinTone is never touched.
            HSL_CHANNEL_NAMES.contains(&channel).then_some(Groups::HSL)?
        }
    })
}

fn crs_is_meta(loc: &str) -> bool {
    matches!(loc, "Version" | "ProcessVersion" | "HasSettings" | "AlreadyApplied")
}

fn aaphoto_group(loc: &str) -> Option<Groups> {
    Some(match loc {
        "GlobalDensity" => Groups::DENSITY,
        "HighlightReconstruction" => Groups::HIGHLIGHT_RECOVERY,
        "RAWDecodeProfile" => Groups::RAW_DECODE_PROFILE,
        "FilmGrain" | "FilmGrainCoarseness" => Groups::GRAIN,
        "FilmVignette" => Groups::VIGNETTE,
        "FilmHalation" => Groups::HALATION,
        "FilmBloom" => Groups::BLOOM,
        "FilmEdgeBlur" | "EdgeBlur" => Groups::EDGE_BLUR,
        "WatermarkLayers" | "LayerOrder" | "GlobalLayerIndex" => Groups::LAYERS,
        _ if crate::anonymizer::XMP_PROPERTY_NAMES.contains(&loc) => Groups::ANONYMIZER,
        _ => return None,
    })
}

/// `apa:` properties for features SwiftUI has no field for.
const APA_RUST_ONLY: &[&str] = &[
    "RotationQuarterTurns",
    "FlipH",
    "FlipV",
    "ToneMapping",
    "Redactions",
    "LayersJson",
    "WatermarksJson",
    "VersionsJson",
    "DefaultVersionId",
    "CrsDigest",
];

/// `apa:` mirrors of shared parameters written by older Rust builds. Dropped on the next save.
const APA_LEGACY_SHARED: &[&str] = &[
    "Exposure",
    "Contrast",
    "Highlights",
    "Shadows",
    "Whites",
    "Blacks",
    "HighlightRecovery",
    "Temperature",
    "Tint",
    "Saturation",
    "Vibrance",
    "Density",
    "Sharpness",
    "Clarity",
    "Dehaze",
    "LumaNR",
    "ChromaNR",
    "Straighten",
    "VignetteAmount",
    "VignetteMidpoint",
    "VignetteFeather",
    "GrainAmount",
    "GrainSize",
    "Halation",
    "Bloom",
    "EdgeBlur",
    "SplitShadowHue",
    "SplitShadowSat",
    "SplitHighlightHue",
    "SplitHighlightSat",
    "SplitBalance",
    "CurveBlacks",
    "CurveShadows",
    "CurveMidtones",
    "CurveHighlights",
    "CurveWhites",
    "CropX",
    "CropY",
    "CropW",
    "CropH",
    "CurveR",
    "CurveG",
    "CurveB",
    "HslJson",
    "RawDecodeProfile",
    "BlackAndWhite",
    "HdrEnabled",
    "HdrHeadroom",
];

fn has_visible_crop(e: &EditSettings) -> bool {
    !e.crop.is_full() || e.straighten_degrees.abs() >= 0.01
}

/// Groups whose values differ between `a` and `b`.
pub fn changed_groups(a: &EditSettings, b: &EditSettings) -> Groups {
    let mut g = Groups::empty();
    let mut check = |changed: bool, group: Groups| {
        if changed {
            g.insert(group);
        }
    };
    check(a.exposure != b.exposure, Groups::EXPOSURE);
    check(a.contrast != b.contrast, Groups::CONTRAST);
    check(a.highlights != b.highlights, Groups::HIGHLIGHTS);
    check(a.shadows != b.shadows, Groups::SHADOWS);
    check(a.whites != b.whites, Groups::WHITES);
    check(a.blacks != b.blacks, Groups::BLACKS);
    check(a.clarity != b.clarity, Groups::CLARITY);
    check(a.dehaze != b.dehaze, Groups::DEHAZE);
    check(a.vibrance != b.vibrance, Groups::VIBRANCE);
    check(a.saturation != b.saturation, Groups::SATURATION);
    check(a.sharpness != b.sharpness, Groups::SHARPNESS);
    check(
        a.temperature != b.temperature || a.tint != b.tint,
        Groups::WHITE_BALANCE,
    );
    check(
        a.luma_noise_reduction != b.luma_noise_reduction,
        Groups::LUMA_NR,
    );
    check(
        a.chroma_noise_reduction != b.chroma_noise_reduction,
        Groups::CHROMA_NR,
    );
    // Quarter turns and flips change how the display-frame crop maps to the sensor frame.
    let geometry_changed = a.rotation_quarter_turns != b.rotation_quarter_turns
        || a.flip_horizontal != b.flip_horizontal
        || a.flip_vertical != b.flip_vertical;
    check(
        a.crop != b.crop
            || a.straighten_degrees != b.straighten_degrees
            || (geometry_changed && (has_visible_crop(a) || has_visible_crop(b))),
        Groups::CROP,
    );
    check(
        a.vignette_amount != b.vignette_amount
            || a.vignette_midpoint != b.vignette_midpoint
            || a.vignette_feather != b.vignette_feather,
        Groups::VIGNETTE,
    );
    check(
        a.grain_amount != b.grain_amount || a.grain_size != b.grain_size,
        Groups::GRAIN,
    );
    check(a.halation != b.halation, Groups::HALATION);
    check(a.bloom != b.bloom, Groups::BLOOM);
    check(a.edge_blur != b.edge_blur, Groups::EDGE_BLUR);
    check(a.black_and_white != b.black_and_white, Groups::BLACK_AND_WHITE);
    check(
        a.hdr_enabled != b.hdr_enabled
            || (a.hdr_enabled && a.hdr_headroom_stops != b.hdr_headroom_stops),
        Groups::HDR,
    );
    check(
        a.split_shadow_hue != b.split_shadow_hue
            || a.split_shadow_sat != b.split_shadow_sat
            || a.split_highlight_hue != b.split_highlight_hue
            || a.split_highlight_sat != b.split_highlight_sat
            || a.split_balance != b.split_balance,
        Groups::SPLIT_TONING,
    );
    check(a.hsl != b.hsl, Groups::HSL);
    check(
        a.tone_curve != b.tone_curve
            || a.tone_curve_r != b.tone_curve_r
            || a.tone_curve_g != b.tone_curve_g
            || a.tone_curve_b != b.tone_curve_b
            || a.tone_curve_points != b.tone_curve_points,
        Groups::TONE_CURVE,
    );
    check(a.density != b.density, Groups::DENSITY);
    check(
        a.highlight_recovery != b.highlight_recovery,
        Groups::HIGHLIGHT_RECOVERY,
    );
    check(
        a.raw_decode_profile != b.raw_decode_profile,
        Groups::RAW_DECODE_PROFILE,
    );
    // Masks live in this app's canvas frame: a new turn, flip or straighten moves them in the
    // sensor frame XMP stores, so they are re-encoded.
    let canvas_changed = geometry_changed || a.straighten_degrees != b.straighten_degrees;
    check(
        a.layers != b.layers
            || library_watermarks(a) != library_watermarks(b)
            || a.layer_order != b.layer_order
            || (canvas_changed && (!a.layers.is_empty() || !b.layers.is_empty())),
        Groups::LAYERS,
    );
    check(a.anonymizer != b.anonymizer, Groups::ANONYMIZER);
    g
}

fn library_watermarks(e: &EditSettings) -> Vec<&crate::edits::WatermarkLayer> {
    e.watermarks.iter().filter(|w| w.library.is_some()).collect()
}

fn own_watermarks(e: &EditSettings) -> Vec<&crate::edits::WatermarkLayer> {
    e.watermarks.iter().filter(|w| w.library.is_none()).collect()
}

/// True when `e` carries anything of the LAYERS group.
fn carries_layers(e: &EditSettings) -> bool {
    !e.layers.is_empty() || !library_watermarks(e).is_empty() || !e.layer_order.is_empty()
}

/// True when a field stored only in `apa:` differs.
///
/// When `a`'s named versions live in the version catalog, the packet's versions (`b`, as read)
/// count as changed only while it still carries `apa:VersionsJson`, which the save then drops.
pub fn apa_only_changed(a: &EditSettings, b: &EditSettings) -> bool {
    let versions_changed = if a.xmp_provenance.versions_in_catalog() {
        !b.versions.is_empty() || b.default_version_id.is_some()
    } else {
        a.versions != b.versions || a.default_version_id != b.default_version_id
    };
    a.rotation_quarter_turns != b.rotation_quarter_turns
        || a.flip_horizontal != b.flip_horizontal
        || a.flip_vertical != b.flip_vertical
        || a.tone_mapping != b.tone_mapping
        || a.redactions != b.redactions
        || own_watermarks(a) != own_watermarks(b)
        || versions_changed
}

/// Copies the fields only `apa:` carries from `src` into `dst`.
pub(crate) fn copy_apa_only(dst: &mut EditSettings, src: &EditSettings) {
    dst.rotation_quarter_turns = src.rotation_quarter_turns;
    dst.flip_horizontal = src.flip_horizontal;
    dst.flip_vertical = src.flip_vertical;
    dst.tone_mapping = src.tone_mapping;
    dst.redactions = src.redactions.clone();
    dst.layers = src.layers.clone();
    dst.watermarks = src.watermarks.clone();
    dst.versions = src.versions.clone();
    dst.default_version_id = src.default_version_id;
}

// ---------------------------------------------------------------------------------------------
// Write plan
// ---------------------------------------------------------------------------------------------

/// What a serializer may rewrite in one packet.
#[derive(Debug, Clone)]
pub struct WritePlan {
    /// `crs:`/`aaphoto:` groups to rewrite (existing values removed, new ones written).
    pub groups: Groups,
    /// Rewrite this app's `apa:` properties (and `apa:CrsDigest`).
    pub manage_apa: bool,
    /// RAW white balance is absolute Kelvin; everything else is incremental.
    pub is_raw: bool,
    pub geometry: Option<DevelopGeometry>,
    /// Named versions live in the SwiftUI version catalog: don't write `apa:VersionsJson`.
    pub versions_in_catalog: bool,
    /// Rendered export: `crs:` only, `AlreadyApplied="True"`, no `aaphoto:`/`apa:`.
    pub export: bool,
    /// The settings the carrier's packet was last read or written with: a layer unchanged since
    /// then is re-emitted as the packet's own XML.
    pub basis: Option<Arc<EditSettings>>,
    /// Write `tiff:Orientation` and `exif:Orientation` with this value: a sidecar whose photo was
    /// turned or flipped here, written the way SwiftUI rotates a photo.
    pub orientation: Option<u16>,
}

impl WritePlan {
    pub fn full(is_raw: bool, geometry: Option<DevelopGeometry>) -> Self {
        Self {
            groups: Groups::ALL,
            manage_apa: true,
            is_raw,
            geometry,
            versions_in_catalog: false,
            export: false,
            basis: None,
            orientation: None,
        }
    }

    pub fn export() -> Self {
        Self {
            groups: Groups::ALL,
            manage_apa: false,
            is_raw: false,
            geometry: None,
            versions_in_catalog: false,
            export: true,
            basis: None,
            orientation: None,
        }
    }

    /// A full write of `e` without a merge basis manages SwiftUI's masks, watermarks and
    /// anonymizer only when `e` carries them, so a paste or template never deletes them.
    pub(crate) fn restrict_to_carried(&mut self, e: &EditSettings) {
        if !carries_layers(e) {
            self.groups.remove(Groups::LAYERS);
        }
        if e.anonymizer.is_none() {
            self.groups.remove(Groups::ANONYMIZER);
        }
    }

    fn manage_meta(&self) -> bool {
        !self.groups.is_empty()
    }

    /// Whether a top-level property (attribute or element) is rewritten under this plan.
    pub(crate) fn manages(&self, uri: &str, loc: &str, existing: &PacketScan) -> bool {
        match uri {
            NS_CRS => {
                if self.export {
                    return true;
                }
                if crs_is_meta(loc) {
                    return self.manage_meta();
                }
                crs_group(loc).is_some_and(|g| self.groups.contains(g))
            }
            NS_AAPHOTO => {
                if self.export {
                    return true;
                }
                aaphoto_group(loc).is_some_and(|g| self.groups.contains(g))
            }
            NS_APA => {
                if self.export {
                    return true;
                }
                (self.manage_apa && is_known_apa(loc)) || existing.drops_legacy_apa(loc)
            }
            _ => false,
        }
    }
}

fn is_known_apa(loc: &str) -> bool {
    APA_RUST_ONLY.contains(&loc) || APA_LEGACY_SHARED.contains(&loc)
}

// ---------------------------------------------------------------------------------------------
// Packet scan: digest, SwiftUI-only content, legacy markers
// ---------------------------------------------------------------------------------------------

/// Facts about an XMP packet's develop content, from one pass over the XML.
#[derive(Debug, Clone, Default)]
pub struct PacketScan {
    /// Hash of all `crs:` + `aaphoto:` content (order- and prefix-independent).
    pub crs_digest: String,
    pub apa_digest: Option<String>,
    pub xmptk_is_rust: bool,
    /// Older Rust `apa:` mirrors of shared parameters are present.
    pub apa_legacy_shared: bool,
    pub version: Option<String>,
    pub process_version: Option<String>,
    pub as_shot_temperature: Option<f64>,
    pub as_shot_tint: Option<f64>,
    pub swift_only: SwiftOnlyDevelop,
    /// Any `crs:`/`aaphoto:` develop property at all.
    pub has_develop: bool,
    pub tiff_orientation: Option<u16>,
    pub exif_orientation: Option<u16>,
}

impl PacketScan {
    /// A Rust save drops older Rust's `apa:` mirrors once they may be stale: another app
    /// re-serialized the packet, or it already carries a digest.
    pub(crate) fn drops_legacy_apa(&self, loc: &str) -> bool {
        self.legacy_apa_is_stale()
            && (APA_LEGACY_SHARED.contains(&loc) || loc == "CrsDigest")
    }

    pub(crate) fn legacy_apa_is_stale(&self) -> bool {
        self.apa_legacy_shared && (!self.xmptk_is_rust || self.apa_digest.is_some())
    }

    /// The display orientation the packet sets: `tiff:Orientation` (Adobe's authoritative tag),
    /// falling back to `exif:Orientation`, as SwiftUI reads a sidecar.
    pub fn orientation(&self) -> Option<u16> {
        self.tiff_orientation.or(self.exif_orientation)
    }
}

fn short_ns(uri: &str) -> &str {
    match uri {
        NS_CRS => "crs",
        NS_AAPHOTO => "aaphoto",
        NS_APA => "apa",
        NS_RDF => "rdf",
        other => other,
    }
}

#[derive(Default)]
struct ScanNs {
    frames: Vec<Vec<(String, String)>>,
}

impl ScanNs {
    fn push(&mut self, e: &BytesStart<'_>) {
        let mut frame = Vec::new();
        for attr in e.attributes().flatten() {
            let key = String::from_utf8_lossy(attr.key.as_ref());
            if let Some(prefix) = key.strip_prefix("xmlns:") {
                frame.push((
                    prefix.to_string(),
                    String::from_utf8_lossy(&attr.value).into_owned(),
                ));
            }
        }
        self.frames.push(frame);
    }

    fn pop(&mut self) {
        self.frames.pop();
    }

    fn resolve(&self, qname: &str) -> (String, String) {
        let Some((prefix, local)) = qname.split_once(':') else {
            return (String::new(), qname.to_string());
        };
        for frame in self.frames.iter().rev() {
            if let Some((_, uri)) = frame.iter().find(|(p, _)| p == prefix) {
                return (uri.clone(), local.to_string());
            }
        }
        let uri = match prefix {
            "crs" => NS_CRS,
            "apa" => NS_APA,
            "aaphoto" => NS_AAPHOTO,
            "rdf" => NS_RDF,
            _ => "",
        };
        (uri.to_string(), local.to_string())
    }
}

fn attr_value(attr: &quick_xml::events::attributes::Attribute<'_>) -> String {
    attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).into_owned())
}

/// Scans an XMP packet for develop facts. Never fails; malformed XML yields what was read.
pub fn scan_packet(xml: &str) -> PacketScan {
    let mut scan = PacketScan::default();
    let mut entries: Vec<(String, String)> = Vec::new();
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut ns = ScanNs::default();
    let mut buf = Vec::new();

    // Depth relative to the innermost top-level rdf:Description (0 = outside).
    let mut desc_depth = 0usize;
    // Current top-level crs/aaphoto child being captured: (key, canonical text, depth).
    let mut capture: Option<(String, String)> = None;
    let mut capture_depth = 0usize;
    // Counting direct items of masks / watermark layers.
    let mut counting: Option<(&'static str, usize)> = None;
    // Text of a top-level `<tiff:Orientation>` / `<exif:Orientation>` element.
    let mut orientation_text: Option<(String, String)> = None;

    let handle_attrs =
        |e: &BytesStart<'_>, ns: &ScanNs, scan: &mut PacketScan, entries: &mut Vec<(String, String)>| {
            for attr in e.attributes().flatten() {
                let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
                if key == "xmlns" || key.starts_with("xmlns:") || key == "rdf:about" {
                    continue;
                }
                let (uri, loc) = ns.resolve(&key);
                let value = attr_value(&attr).trim().to_string();
                note_property(&uri, &loc, &value, scan);
                if uri == NS_CRS || uri == NS_AAPHOTO {
                    entries.push((format!("{}:{loc}", short_ns(&uri)), value));
                }
            }
        };

    loop {
        let event = reader.read_event_into(&mut buf);
        match event {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let is_empty = matches!(event, Ok(Event::Empty(_)));
                ns.push(e);
                let qname = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                let (uri, loc) = ns.resolve(&qname);
                if loc == "xmpmeta" {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"x:xmptk" {
                            scan.xmptk_is_rust = attr_value(&attr).trim() == RUST_XMPTK;
                        }
                    }
                }
                if desc_depth == 0 {
                    if uri == NS_RDF && loc == "Description" {
                        handle_attrs(e, &ns, &mut scan, &mut entries);
                        if !is_empty {
                            desc_depth = 1;
                        }
                    }
                } else {
                    if capture.is_some() {
                        let (_, text) = capture.as_mut().unwrap();
                        text.push('<');
                        text.push_str(short_ns(&uri));
                        text.push(':');
                        text.push_str(&loc);
                        let mut attrs: Vec<String> = e
                            .attributes()
                            .flatten()
                            .filter_map(|a| {
                                let k = String::from_utf8_lossy(a.key.as_ref()).into_owned();
                                if k.starts_with("xmlns") || k == "rdf:parseType" {
                                    return None;
                                }
                                let (au, al) = ns.resolve(&k);
                                Some(format!("{}:{al}={}", short_ns(&au), attr_value(&a).trim()))
                            })
                            .collect();
                        attrs.sort();
                        for a in attrs {
                            text.push(' ');
                            text.push_str(&a);
                        }
                        text.push('>');
                        if let Some((_, n)) = counting.as_mut()
                            && uri == NS_RDF
                            && loc == "li"
                            && capture_depth == 2
                        {
                            *n += 1;
                        }
                        if is_empty {
                            text.push_str("</>");
                        } else {
                            capture_depth += 1;
                        }
                    } else if desc_depth == 1 {
                        // A top-level property element.
                        let simple_attrs_struct = e.attributes().flatten().any(|a| {
                            let k = String::from_utf8_lossy(a.key.as_ref()).into_owned();
                            !k.starts_with("xmlns") && k != "rdf:parseType"
                        });
                        note_property(&uri, &loc, "", &mut scan);
                        if !is_empty && (uri == NS_TIFF || uri == NS_EXIF) && loc == "Orientation" {
                            orientation_text = Some((uri.clone(), String::new()));
                        }
                        if uri == NS_CRS || uri == NS_AAPHOTO {
                            let key = format!("{}:{loc}", short_ns(&uri));
                            counting = match (uri.as_str(), loc.as_str()) {
                                (NS_CRS, "MaskGroupBasedCorrections") => Some(("masks", 0)),
                                (NS_AAPHOTO, "WatermarkLayers") => Some(("watermarks", 0)),
                                _ => None,
                            };
                            if is_empty {
                                let mut text = String::new();
                                if simple_attrs_struct {
                                    let mut attrs: Vec<String> = e
                                        .attributes()
                                        .flatten()
                                        .filter_map(|a| {
                                            let k =
                                                String::from_utf8_lossy(a.key.as_ref()).into_owned();
                                            if k.starts_with("xmlns") || k == "rdf:parseType" {
                                                return None;
                                            }
                                            let (au, al) = ns.resolve(&k);
                                            Some(format!(
                                                "{}:{al}={}",
                                                short_ns(&au),
                                                attr_value(&a).trim()
                                            ))
                                        })
                                        .collect();
                                    attrs.sort();
                                    text = attrs.join(" ");
                                }
                                entries.push((key, text));
                                counting = None;
                            } else {
                                capture = Some((key, String::new()));
                                capture_depth = 1;
                            }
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
                if let Some((_, text)) = orientation_text.as_mut()
                    && let Ok(decoded) = t.decode()
                {
                    text.push_str(&decoded);
                }
                if let Some((_, text)) = capture.as_mut()
                    && let Ok(decoded) = t.decode()
                {
                    let trimmed = decoded.trim();
                    if !trimmed.is_empty() {
                        text.push_str(trimmed);
                    }
                }
            }
            Ok(Event::GeneralRef(ref r)) => {
                if let Some((_, text)) = capture.as_mut() {
                    if let Ok(Some(ch)) = r.resolve_char_ref() {
                        text.push(ch);
                    } else {
                        text.push('&');
                        text.push_str(&String::from_utf8_lossy(r.as_ref()));
                        text.push(';');
                    }
                }
            }
            Ok(Event::CData(ref c)) => {
                if let Some((_, text)) = capture.as_mut() {
                    text.push_str(String::from_utf8_lossy(c.as_ref()).trim());
                }
            }
            Ok(Event::End(_)) => {
                if desc_depth > 0 {
                    desc_depth -= 1;
                    if desc_depth == 1
                        && let Some((uri, text)) = orientation_text.take()
                    {
                        note_property(&uri, "Orientation", &text, &mut scan);
                    }
                    if capture.is_some() {
                        capture_depth = capture_depth.saturating_sub(1);
                        if capture_depth == 0 {
                            let (key, text) = capture.take().unwrap();
                            note_text_property(&key, &text, &mut scan);
                            entries.push((key, text));
                            if let Some((kind, n)) = counting.take() {
                                match kind {
                                    "masks" => scan.swift_only.mask_corrections += n,
                                    _ => scan.swift_only.watermark_layers += n,
                                }
                            }
                        } else {
                            capture.as_mut().unwrap().1.push_str("</>");
                        }
                    }
                }
                ns.pop();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    entries.sort();
    let mut canonical = String::new();
    for (k, v) in &entries {
        canonical.push_str(k);
        canonical.push('=');
        canonical.push_str(v);
        canonical.push('\n');
    }
    let digest = crate::ingest::sha256_hex(&crate::ingest::sha256_bytes(canonical.as_bytes()));
    scan.crs_digest = digest[..16].to_string();
    scan
}

/// Records facts from one top-level property (attribute value, or "" for an element).
fn note_property(uri: &str, loc: &str, value: &str, scan: &mut PacketScan) {
    match uri {
        NS_CRS => {
            match loc {
                "Version" => scan.version = Some(value.to_string()).filter(|v| !v.is_empty()),
                "ProcessVersion" => {
                    scan.process_version = Some(value.to_string()).filter(|v| !v.is_empty())
                }
                "AsShotTemperature" => scan.as_shot_temperature = value.parse().ok(),
                "AsShotTint" => scan.as_shot_tint = value.parse().ok(),
                _ => {}
            }
            if !crs_is_meta(loc) {
                scan.has_develop = true;
            }
            if loc.starts_with("SDR") {
                scan.swift_only.sdr = true;
            }
            if loc.ends_with("AdjustmentSkinTone")
                && value.parse::<f64>().map(|v| v != 0.0).unwrap_or(!value.is_empty())
            {
                scan.swift_only.skin_tone = true;
            }
        }
        NS_AAPHOTO => {
            scan.has_develop = true;
            if loc.starts_with("Anonymizer") {
                scan.swift_only.anonymizer = true;
            }
            if loc == "LayerOrder" {
                scan.swift_only.layer_order = true;
            }
        }
        NS_TIFF | NS_EXIF if loc == "Orientation" => {
            if let Some(o) = crate::exif_orientation::parse(value) {
                if uri == NS_TIFF {
                    scan.tiff_orientation = Some(o);
                } else {
                    scan.exif_orientation = Some(o);
                }
            }
        }
        NS_APA => {
            if loc == "CrsDigest" {
                scan.apa_digest = Some(value.to_string()).filter(|v| !v.is_empty());
            } else if APA_LEGACY_SHARED.contains(&loc) {
                scan.apa_legacy_shared = true;
            }
        }
        _ => {}
    }
}

/// Element-form simple values (`<crs:Version>15.4</crs:Version>`) once their text is known.
fn note_text_property(key: &str, text: &str, scan: &mut PacketScan) {
    let (uri, loc) = match key.split_once(':') {
        Some(("crs", loc)) => (NS_CRS, loc),
        Some(("aaphoto", loc)) => (NS_AAPHOTO, loc),
        _ => return,
    };
    if !text.contains('<') {
        note_property(uri, loc, text, scan);
    }
}

// ---------------------------------------------------------------------------------------------
// Read: precedence between crs/aaphoto and apa
// ---------------------------------------------------------------------------------------------

/// Combines what `parse_xmp` collected. `apa` holds everything read from `apa:` (or `None`),
/// `crs` the settings from `crs:` + `aaphoto:`.
pub(crate) fn resolve_parsed_develop(
    apa: Option<EditSettings>,
    crs: Option<EditSettings>,
    scan: &PacketScan,
    packet: crate::swift_layers::LayerPacket,
) -> Option<EditSettings> {
    let mut data = ProvenanceData {
        swift_only: scan.swift_only.clone(),
        ..Default::default()
    };
    let legacy = scan.apa_legacy_shared && scan.apa_digest.is_none();
    let mut out = if legacy && scan.xmptk_is_rust {
        // An older Rust build wrote every value to both namespaces and nothing else has
        // re-serialized the packet since: its precise `apa:` values are current.
        data.legacy_rust_packet = true;
        let mut e = apa.unwrap_or_default();
        e.xmp_provenance = XmpProvenance::default();
        data.layers_from_apa = !e.layers.is_empty();
        e
    } else {
        let mut e = crs.unwrap_or_default();
        if let Some(acr) = e.xmp_provenance.data().and_then(|d| d.acr_crop) {
            data.acr_crop = Some(acr);
        }
        e.xmp_provenance = XmpProvenance::default();
        if let Some(a) = apa.as_ref() {
            copy_apa_only(&mut e, a);
        }
        data.external_edit = legacy
            || scan
                .apa_digest
                .as_deref()
                .is_some_and(|d| d != scan.crs_digest);
        e
    };
    if data.external_edit && !out.redactions.is_empty() && scan.swift_only.anonymizer {
        data.conflicts.push("redactions");
    }
    if !data.legacy_rust_packet {
        // SwiftUI's layer chain, in this app's model. Converted here with a stand-in geometry,
        // and again by `attach_read_context` once the image size is known.
        let apa_layers = std::mem::take(&mut out.layers);
        let chain = crate::swift_layers::import_chain(&packet, None, &out);
        data.layers_from_apa = !apa_layers.is_empty();
        out.layers = chain.layers;
        for l in apa_layers {
            if !out.layers.iter().any(|x| x.id == l.id) {
                out.layers.push(l);
            }
        }
        out.watermarks.retain(|w| w.library.is_none());
        out.watermarks.extend(chain.watermarks);
        out.layer_order = chain.order;
        out.anonymizer = packet.global_anonymizer.clone();
        // What remains unshown: corrections and watermark entries this app can't model.
        data.swift_only.mask_corrections = chain.preserved_corrections;
        data.swift_only.watermark_layers = chain.preserved_watermarks;
        data.swift_only.anonymizer = false;
        data.swift_only.layer_order = false;
    }
    data.layer_packet = (!packet.is_empty()).then(|| Arc::new(packet));
    if out.is_identity() && !data.swift_only.any() && data.layer_packet.is_none() {
        return None;
    }
    out.xmp_provenance.set_data(data);
    Some(out)
}

static NEXT_LINEAGE: AtomicU64 = AtomicU64::new(1);

fn file_orientation(technical: &TechnicalMeta) -> u16 {
    if (1..=8).contains(&technical.orientation) {
        technical.orientation
    } else {
        1
    }
}

/// SwiftUI rotates a photo that has a sidecar by rewriting the sidecar's `tiff:Orientation`, and
/// shows that orientation instead of the file's own. When it disagrees with this app's turns and
/// flips on top of the file's orientation, take the turns and flip that reproduce it. Call before
/// [`attach_read_context`]: the crop and masks resolve against the turns and flips.
pub fn adopt_sidecar_orientation(
    edits: &mut EditSettings,
    sidecar_orientation: u16,
    technical: &TechnicalMeta,
) -> bool {
    adopt_orientation(edits, sidecar_orientation, file_orientation(technical))
}

fn adopt_orientation(edits: &mut EditSettings, xmp: u16, file_orientation: u16) -> bool {
    use crate::exif_orientation::{compose, delta};
    let current = compose(
        file_orientation,
        edits.rotation_quarter_turns,
        edits.flip_horizontal,
        edits.flip_vertical,
    );
    if current == xmp {
        return false;
    }
    let (turns, flip_h) = delta(file_orientation, xmp);
    edits.rotation_quarter_turns = turns;
    edits.flip_horizontal = flip_h;
    edits.flip_vertical = false;
    true
}

/// Develop settings for a sidecar that carries only an orientation (a photo rotated in SwiftUI
/// and not otherwise edited), or `None` when it matches the file's own orientation.
pub fn orientation_only_edits(technical: &TechnicalMeta, xmp_orientation: u16) -> Option<EditSettings> {
    let mut edits = EditSettings::default();
    adopt_sidecar_orientation(&mut edits, xmp_orientation, technical).then_some(edits)
}

/// Completes provenance once the photo is known: resolves the ACR crop against the image
/// geometry and records the merge basis. Called by `read_metadata` for the edits it returns.
pub fn attach_read_context(
    edits: &mut EditSettings,
    photo: &Path,
    carrier: &Path,
    technical: &TechnicalMeta,
) {
    let mut data = edits
        .xmp_provenance
        .data()
        .cloned()
        .unwrap_or_default();
    let geometry = DevelopGeometry::from_technical(technical);
    if let (Some(acr), Some(geom)) = (data.acr_crop, geometry) {
        let (crop, straighten) = acr_to_rust(
            acr,
            geom,
            edits.rotation_quarter_turns,
            edits.flip_horizontal,
            edits.flip_vertical,
        );
        edits.crop = crop;
        edits.straighten_degrees = straighten;
    }
    if let (Some(packet), Some(geom)) = (data.layer_packet.clone(), geometry) {
        // Re-import SwiftUI's masks and watermarks against the real image geometry.
        let chain = crate::swift_layers::import_chain(&packet, Some(geom), edits);
        for l in edits.layers.iter_mut() {
            if let Some(n) = chain.layers.iter().find(|n| n.id == l.id) {
                *l = n.clone();
            }
        }
        for w in edits.watermarks.iter_mut() {
            if let Some(n) = chain.watermarks.iter().find(|n| n.id == w.id) {
                *w = n.clone();
            }
        }
    }
    data.photo = Some(photo.to_path_buf());
    data.carrier = Some(carrier.to_path_buf());
    data.geometry = geometry;
    data.lineage = NEXT_LINEAGE.fetch_add(1, Ordering::Relaxed);
    let mut basis = edits.clone();
    basis.xmp_provenance = XmpProvenance::default();
    data.basis = Some(basis);
    edits.xmp_provenance.set_data(data);
}

// ---------------------------------------------------------------------------------------------
// Write: per-carrier plan (three-way merge base) and last-written bookkeeping
// ---------------------------------------------------------------------------------------------

/// Settings this process last wrote into each carrier, keyed by lineage, so a value changed and
/// then changed back is still written.
fn last_written() -> &'static Mutex<HashMap<PathBuf, (u64, EditSettings)>> {
    static MAP: OnceLock<Mutex<HashMap<PathBuf, (u64, EditSettings)>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(x), Ok(y)) if x == y
        )
}

/// The edits to hand a serializer for one carrier of `photo`, with the write plan attached, or
/// `None` when nothing develop-related needs writing there (a descriptive-only save).
///
/// `geometry` is called only when a crop has to be converted and the read didn't record one.
pub fn edits_for_carrier(
    photo: &Path,
    carrier: &Path,
    edits: Option<&EditSettings>,
    is_raw: bool,
    geometry: impl FnOnce() -> Option<DevelopGeometry>,
) -> Option<EditSettings> {
    let e = edits?;
    let data = e
        .xmp_provenance
        .data()
        .filter(|d| d.photo.as_deref().is_some_and(|p| same_path(p, photo)));
    let lineage = data.map(|d| d.lineage).unwrap_or(0);

    let remembered = (lineage != 0)
        .then(|| {
            last_written()
                .lock()
                .ok()
                .and_then(|m| m.get(carrier).filter(|(l, _)| *l == lineage).map(|(_, s)| s.clone()))
        })
        .flatten();
    let source_basis = data
        .filter(|d| d.carrier.as_deref().is_some_and(|c| same_path(c, carrier)))
        .and_then(|d| d.basis.clone());
    let merge_basis = remembered.or(source_basis);

    let mut plan = match (&merge_basis, data) {
        (Some(basis), Some(d)) => {
            let mut groups = changed_groups(e, basis);
            let apa_changed = apa_only_changed(e, basis);
            if groups.is_empty() && !apa_changed {
                return None;
            }
            if d.legacy_rust_packet && !groups.is_empty() {
                // Re-encode every group once: the old writer's crs crop is in the display frame.
                groups = Groups::ALL;
            }
            if d.layers_from_apa {
                // `apa:LayersJson` is dropped by every save: its layers move to `crs:`.
                groups.insert(Groups::LAYERS);
            }
            WritePlan {
                groups,
                manage_apa: true,
                basis: Some(Arc::new(basis.clone())),
                ..WritePlan::full(is_raw, d.geometry)
            }
        }
        (None, Some(d)) => {
            // A carrier the settings weren't read from (e.g. the sidecar mirror of an embedded
            // write): bring it fully in line only when this save changes develop at all.
            if let Some(basis) = d.basis.as_ref()
                && changed_groups(e, basis).is_empty()
                && !apa_only_changed(e, basis)
            {
                return None;
            }
            let mut plan = WritePlan::full(is_raw, d.geometry);
            let deleted = d.basis.as_ref().map(|b| changed_groups(e, b)).unwrap_or_default();
            plan.restrict_to_carried(e);
            for g in [Groups::LAYERS, Groups::ANONYMIZER] {
                if deleted.contains(g) {
                    plan.groups.insert(g);
                }
            }
            plan
        }
        // No provenance for this photo (pasted, template, reset, imported): full write.
        _ => {
            let mut plan = WritePlan::full(is_raw, None);
            plan.restrict_to_carried(e);
            plan
        }
    };
    // SwiftUI shows a photo with a sidecar in the sidecar's orientation: a turn or flip made
    // here is written there too (a photo's own EXIF orientation is never rewritten).
    let rotation_basis = merge_basis
        .as_ref()
        .or_else(|| data.and_then(|d| d.basis.as_ref()));
    let writes_orientation = !same_path(photo, carrier)
        && rotation_basis.is_none_or(|b| {
            b.rotation_quarter_turns % 4 != e.rotation_quarter_turns % 4
                || b.flip_horizontal != e.flip_horizontal
                || b.flip_vertical != e.flip_vertical
        });
    let needs_geometry = (plan.groups.contains(Groups::CROP) && has_visible_crop(e))
        || (plan.groups.contains(Groups::LAYERS) && !e.layers.is_empty())
        || writes_orientation;
    if plan.geometry.is_none() && needs_geometry {
        plan.geometry = geometry();
    }
    if writes_orientation {
        plan.orientation = plan.geometry.map(|g| {
            crate::exif_orientation::compose(
                g.orientation,
                e.rotation_quarter_turns,
                e.flip_horizontal,
                e.flip_vertical,
            )
        });
    }
    plan.versions_in_catalog = e.xmp_provenance.versions_in_catalog();
    let mut out = e.clone();
    out.xmp_provenance.set_plan(Some(plan));
    Some(out)
}

/// Remembers what was written into `carrier`, after a successful write.
pub fn note_written(carrier: &Path, written: Option<&EditSettings>) {
    let Some(e) = written else { return };
    let Some(lineage) = e.xmp_provenance.data().map(|d| d.lineage).filter(|l| *l != 0) else {
        return;
    };
    let mut snapshot = e.clone();
    snapshot.xmp_provenance = XmpProvenance::default();
    if e.xmp_provenance.plan().is_some_and(|p| p.versions_in_catalog) {
        // What the packet now holds: no `apa:VersionsJson`.
        snapshot.versions.clear();
        snapshot.default_version_id = None;
    }
    if let Ok(mut map) = last_written().lock() {
        if map.len() > 4096 {
            map.clear();
        }
        map.insert(carrier.to_path_buf(), (lineage, snapshot));
    }
}

// ---------------------------------------------------------------------------------------------
// Crop conversion (ACR sensor-frame corners ↔ SwiftUI upright rect ↔ Rust display canvas)
// ---------------------------------------------------------------------------------------------

/// Normalized edges, `top`/`left`/`bottom`/`right` in `0..=1` of some frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeRect {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
}

impl EdgeRect {
    fn normalized(self) -> Self {
        Self {
            top: self.top.min(self.bottom),
            left: self.left.min(self.right),
            bottom: self.top.max(self.bottom),
            right: self.left.max(self.right),
        }
    }

    fn center(self) -> (f64, f64) {
        ((self.left + self.right) / 2.0, (self.top + self.bottom) / 2.0)
    }

    fn size(self) -> (f64, f64) {
        (self.right - self.left, self.bottom - self.top)
    }

    fn from_center(cx: f64, cy: f64, w: f64, h: f64) -> Self {
        Self {
            top: cy - h / 2.0,
            left: cx - w / 2.0,
            bottom: cy + h / 2.0,
            right: cx + w / 2.0,
        }
    }
}

/// SwiftUI `rotatedDiagonal`: rotate the corner diagonal by `theta` in pixel-proportional space.
fn rotated_diagonal(r: EdgeRect, angle: f64, aspect: Option<f64>, theta: f64, absolute: bool) -> EdgeRect {
    let Some(aspect) = aspect.filter(|a| *a > 0.0 && a.is_finite()) else {
        return r;
    };
    if angle.abs() <= 0.0001 {
        return r;
    }
    let dx = (r.right - r.left) * aspect;
    let dy = r.bottom - r.top;
    let (s, c) = theta.sin_cos();
    let mut rx = dx * c - dy * s;
    let mut ry = dx * s + dy * c;
    if absolute {
        rx = rx.abs();
        ry = ry.abs();
    }
    let (cx, cy) = r.center();
    EdgeRect {
        left: cx - rx / (2.0 * aspect),
        right: cx + rx / (2.0 * aspect),
        top: cy - ry / 2.0,
        bottom: cy + ry / 2.0,
    }
}

/// SwiftUI `decodedFromACR`: ACR un-rotated corners → upright sensor-frame rect.
pub fn acr_decode(r: EdgeRect, angle: f64, sensor_aspect: Option<f64>) -> (EdgeRect, f64) {
    let angle = angle.clamp(-45.0, 45.0);
    let d = rotated_diagonal(r, angle, sensor_aspect, -angle.to_radians(), true);
    let edge = |v: f64| v.clamp(-1.0, 2.0);
    (
        EdgeRect {
            top: edge(d.top),
            left: edge(d.left),
            bottom: edge(d.bottom),
            right: edge(d.right),
        },
        angle,
    )
}

/// SwiftUI `encodedForACR`: upright sensor-frame rect → ACR un-rotated corners.
pub fn acr_encode(r: EdgeRect, angle: f64, sensor_aspect: Option<f64>) -> EdgeRect {
    rotated_diagonal(r, angle, sensor_aspect, angle.to_radians(), false)
}

/// SwiftUI `CameraRawCrop.transformedForDisplay(orientation:)`.
pub fn orient_for_display(r: EdgeRect, orientation: u16) -> EdgeRect {
    let n = r.normalized();
    let (t, l, b, r) = (n.top, n.left, n.bottom, n.right);
    let (top, left, bottom, right) = match orientation {
        2 => (t, 1.0 - r, b, 1.0 - l),
        3 => (1.0 - b, 1.0 - r, 1.0 - t, 1.0 - l),
        4 => (1.0 - b, l, 1.0 - t, r),
        5 => (l, t, r, b),
        6 => (l, 1.0 - b, r, 1.0 - t),
        7 => (1.0 - r, 1.0 - b, 1.0 - l, 1.0 - t),
        8 => (1.0 - r, t, 1.0 - l, b),
        _ => return n,
    };
    EdgeRect { top, left, bottom, right }
}

/// SwiftUI `CameraRawCrop.transformedForSensor(orientation:)`.
pub fn orient_for_sensor(r: EdgeRect, orientation: u16) -> EdgeRect {
    match orientation {
        6 => orient_for_display(r, 8),
        8 => orient_for_display(r, 6),
        o => orient_for_display(r, o),
    }
}

/// One clockwise quarter turn of the frame (Rust `rotated_quarter_turns(1)`).
fn quarter_turn_cw(r: EdgeRect) -> EdgeRect {
    EdgeRect {
        top: r.left,
        left: 1.0 - r.bottom,
        bottom: r.right,
        right: 1.0 - r.top,
    }
}

fn quarter_turn_ccw(r: EdgeRect) -> EdgeRect {
    EdgeRect {
        top: 1.0 - r.right,
        left: r.top,
        bottom: 1.0 - r.left,
        right: r.bottom,
    }
}

fn flip(r: EdgeRect, horizontal: bool, vertical: bool) -> EdgeRect {
    let mut out = r;
    if horizontal {
        out = EdgeRect {
            left: 1.0 - r.right,
            right: 1.0 - r.left,
            ..out
        };
    }
    if vertical {
        out = EdgeRect {
            top: 1.0 - out.bottom,
            bottom: 1.0 - out.top,
            ..out
        };
    }
    out
}

/// Rust's straighten zoom-to-fill factor (`LinearImage::straightened`).
pub(crate) fn rust_zoom(straighten_deg: f64, aspect: f64) -> f64 {
    if straighten_deg.abs() < 0.01 {
        return 1.0;
    }
    let (s, c) = straighten_deg.to_radians().sin_cos();
    let (s, c) = (s.abs(), c.abs());
    (c + s / aspect).max(c + s * aspect).max(1.0)
}

/// Rotates the window center about the frame center (y-down, pixel space). Positive `angle`
/// turns content counter-clockwise, as SwiftUI's CoreImage straighten does.
fn rotate_window(r: EdgeRect, angle: f64, w: f64, h: f64) -> EdgeRect {
    let (cx, cy) = r.center();
    let (rw, rh) = r.size();
    let (dx, dy) = ((cx - 0.5) * w, (cy - 0.5) * h);
    let (s, c) = angle.to_radians().sin_cos();
    let (rx, ry) = (dx * c + dy * s, -dx * s + dy * c);
    EdgeRect::from_center(0.5 + rx / w, 0.5 + ry / h, rw, rh)
}

fn zoom_about_center(r: EdgeRect, zoom: f64) -> EdgeRect {
    let z = |v: f64| 0.5 + (v - 0.5) * zoom;
    EdgeRect {
        top: z(r.top),
        left: z(r.left),
        bottom: z(r.bottom),
        right: z(r.right),
    }
}

/// SwiftUI's upright sensor-frame crop + angle → Rust's display-frame canvas crop + straighten.
pub fn swift_to_rust(
    sw: EdgeRect,
    angle: f64,
    geom: DevelopGeometry,
    turns: u8,
    flip_h: bool,
    flip_v: bool,
) -> (CropRect, f32) {
    let turns = turns % 4;
    let (ow, oh) = geom.display_dims(0);
    // Straighten in SwiftUI's display frame, then apply this app's own turns and flips.
    let mut r = rotate_window(orient_for_display(sw, geom.orientation), angle, ow, oh);
    for _ in 0..turns {
        r = quarter_turn_cw(r);
    }
    r = flip(r, flip_h, flip_v);
    let straighten = if flip_h ^ flip_v { angle } else { -angle };
    let (rw, rh) = geom.display_dims(turns);
    let r = zoom_about_center(r, rust_zoom(straighten, rw / rh));
    (crop_rect_from_edges(r), straighten as f32)
}

/// Inverse of [`swift_to_rust`].
pub fn rust_to_swift(
    crop: CropRect,
    straighten: f32,
    geom: DevelopGeometry,
    turns: u8,
    flip_h: bool,
    flip_v: bool,
) -> (EdgeRect, f64) {
    let turns = turns % 4;
    let straighten = straighten as f64;
    let angle = if flip_h ^ flip_v { straighten } else { -straighten };
    let (rw, rh) = geom.display_dims(turns);
    let c = crop.sanitized();
    let mut r = EdgeRect {
        top: c.y as f64,
        left: c.x as f64,
        bottom: (c.y + c.h) as f64,
        right: (c.x + c.w) as f64,
    };
    r = zoom_about_center(r, 1.0 / rust_zoom(straighten, rw / rh));
    r = flip(r, flip_h, flip_v);
    for _ in 0..turns {
        r = quarter_turn_ccw(r);
    }
    let (ow, oh) = geom.display_dims(0);
    let r = rotate_window(r, -angle, ow, oh);
    (orient_for_sensor(r, geom.orientation), angle)
}

pub fn acr_to_rust(acr: AcrCrop, geom: DevelopGeometry, turns: u8, flip_h: bool, flip_v: bool) -> (CropRect, f32) {
    let (sw, angle) = acr_decode(acr.rect, acr.angle, Some(geom.sensor_aspect()));
    swift_to_rust(sw, angle, geom, turns, flip_h, flip_v)
}

pub fn rust_to_acr(e: &EditSettings, geom: Option<DevelopGeometry>) -> AcrCrop {
    match geom {
        Some(g) => {
            let (sw, angle) = rust_to_swift(
                e.crop,
                e.straighten_degrees,
                g,
                e.rotation_quarter_turns,
                e.flip_horizontal,
                e.flip_vertical,
            );
            AcrCrop {
                rect: acr_encode(sw, angle, Some(g.sensor_aspect())),
                angle,
            }
        }
        None => {
            // Geometry unknown: axis-aligned rect, which is exact for upright photos at angle 0.
            let c = e.crop.sanitized();
            AcrCrop {
                rect: EdgeRect {
                    top: c.y as f64,
                    left: c.x as f64,
                    bottom: (c.y + c.h) as f64,
                    right: (c.x + c.w) as f64,
                },
                angle: -(e.straighten_degrees as f64),
            }
        }
    }
}

/// Clamped Rust crop from canvas edges (the stored canvas never extends past the image).
pub fn crop_rect_from_edges(r: EdgeRect) -> CropRect {
    let n = r.normalized();
    let left = (n.left as f32).clamp(0.0, 0.98);
    let top = (n.top as f32).clamp(0.0, 0.98);
    let right = (n.right as f32).clamp(left + 0.02, 1.0);
    let bottom = (n.bottom as f32).clamp(top + 0.02, 1.0);
    CropRect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
}

// ---------------------------------------------------------------------------------------------
// Serialization of develop groups (SwiftUI XMPDataBuilder formatting)
// ---------------------------------------------------------------------------------------------

pub fn fmt_signed_int(v: f32) -> String {
    let i = v.round() as i64;
    if i > 0 { format!("+{i}") } else { format!("{i}") }
}

fn fmt_unsigned_int(v: f32) -> String {
    format!("{}", v.round() as i64)
}

pub fn fmt_signed_double(v: f64, precision: usize) -> String {
    let abs = format!("{:.*}", precision, v.abs());
    let zero = abs.chars().all(|c| c == '0' || c == '.');
    if v > 0.0 && !zero {
        format!("+{abs}")
    } else if v < 0.0 && !zero {
        format!("-{abs}")
    } else {
        abs
    }
}

fn fmt_unsigned_double(v: f64, precision: usize) -> String {
    let s = format!("{:.*}", precision, v);
    if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') {
        s[1..].to_string()
    } else {
        s
    }
}

fn fmt_film(v: f32) -> String {
    format!("{:.1}", v)
}

/// Attribute list for the develop groups in `plan`, as `(qualified name, value)`.
pub(crate) fn develop_attrs(
    e: &EditSettings,
    plan: &WritePlan,
    existing: &PacketScan,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let g = plan.groups;
    let mut crs = |name: &str, value: String| out.push((format!("crs:{name}"), value));

    let develop_present = !e.is_identity() || existing.swift_only.any();
    if plan.manage_meta() && develop_present {
        let version = existing
            .version
            .clone()
            .filter(|_| !plan.export)
            .unwrap_or_else(|| DEFAULT_CRS_VERSION.to_string());
        let process = existing
            .process_version
            .clone()
            .filter(|_| !plan.export)
            .unwrap_or_else(|| DEFAULT_CRS_VERSION.to_string());
        crs("Version", version);
        crs("ProcessVersion", process);
        crs("HasSettings", "True".to_string());
        crs(
            "AlreadyApplied",
            if plan.export { "True" } else { "False" }.to_string(),
        );
    }

    let scalar = |g: Groups, group: Groups, v: f32| g.contains(group) && v.abs() >= 0.5;
    if g.contains(Groups::EXPOSURE) && e.exposure.abs() >= 0.005 {
        crs("Exposure2012", fmt_signed_double(e.exposure as f64, 2));
    }
    for (group, name, v) in [
        (Groups::CONTRAST, "Contrast2012", e.contrast),
        (Groups::HIGHLIGHTS, "Highlights2012", e.highlights),
        (Groups::SHADOWS, "Shadows2012", e.shadows),
        (Groups::WHITES, "Whites2012", e.whites),
        (Groups::BLACKS, "Blacks2012", e.blacks),
        (Groups::CLARITY, "Clarity2012", e.clarity),
        (Groups::DEHAZE, "Dehaze", e.dehaze),
        (Groups::VIBRANCE, "Vibrance", e.vibrance),
        (Groups::SATURATION, "Saturation", e.saturation),
    ] {
        if scalar(g, group, v) {
            crs(name, fmt_signed_int(v));
        }
    }
    if scalar(g, Groups::SHARPNESS, e.sharpness) {
        crs("Sharpness", fmt_unsigned_int(e.sharpness));
    }
    if scalar(g, Groups::LUMA_NR, e.luma_noise_reduction) {
        crs("LuminanceSmoothing", fmt_unsigned_int(e.luma_noise_reduction));
    }
    if scalar(g, Groups::CHROMA_NR, e.chroma_noise_reduction) {
        crs("ColorNoiseReduction", fmt_unsigned_int(e.chroma_noise_reduction));
    }

    if g.contains(Groups::WHITE_BALANCE) {
        let (t, ti) = (e.temperature, e.tint);
        if t.abs() < 0.05 && ti.abs() < 0.05 {
            crs("WhiteBalance", "As Shot".to_string());
        } else if plan.is_raw {
            // Absolute Kelvin, as SwiftUI and ACR store RAW white balance. An untouched
            // component is omitted, so SwiftUI keeps the decoder's as-shot value for it.
            crs("WhiteBalance", "Custom".to_string());
            if t.abs() >= 0.05 {
                let reference = existing
                    .as_shot_temperature
                    .filter(|k| *k > 500.0)
                    .unwrap_or(crate::edits::DEFAULT_REFERENCE_KELVIN as f64);
                let mired = (1_000_000.0 / reference - t as f64 * 1.5).clamp(20.0, 500.0);
                let kelvin = (1_000_000.0 / mired).clamp(2000.0, 50000.0).round();
                crs("Temperature", format!("{}", kelvin as i64));
            }
            if ti.abs() >= 0.05 {
                let base = existing.as_shot_tint.unwrap_or(0.0) as f32;
                crs("Tint", fmt_signed_int((base + ti * 1.5).clamp(-150.0, 150.0)));
            }
        } else {
            crs("WhiteBalance", "Custom".to_string());
            crs("IncrementalTemperature", fmt_signed_int(t));
            crs("IncrementalTint", fmt_signed_int(ti));
        }
    }

    if g.contains(Groups::CROP) && has_visible_crop(e) {
        let acr = rust_to_acr(e, plan.geometry);
        crs("CropTop", fmt_unsigned_double(acr.rect.top, 6));
        crs("CropLeft", fmt_unsigned_double(acr.rect.left, 6));
        crs("CropBottom", fmt_unsigned_double(acr.rect.bottom, 6));
        crs("CropRight", fmt_unsigned_double(acr.rect.right, 6));
        crs("CropAngle", fmt_unsigned_double(acr.angle, 6));
        crs("HasCrop", "True".to_string());
        crs("CropConstrainToWarp", "0".to_string());
        crs("CropConstrainToUnitSquare", "1".to_string());
    }

    if g.contains(Groups::VIGNETTE) && e.vignette_amount.abs() >= 0.5 {
        crs("PostCropVignetteAmount", fmt_signed_int(e.vignette_amount));
        crs("PostCropVignetteMidpoint", fmt_unsigned_int(e.vignette_midpoint));
        crs("PostCropVignetteFeather", fmt_unsigned_int(e.vignette_feather));
    }
    if g.contains(Groups::GRAIN) && e.grain_amount >= 0.05 {
        crs("GrainAmount", fmt_unsigned_int(e.grain_amount));
        crs("GrainSize", fmt_unsigned_int(e.grain_size));
    }
    if g.contains(Groups::BLACK_AND_WHITE) && e.black_and_white {
        crs("ConvertToGrayscale", "True".to_string());
    }
    if g.contains(Groups::HDR) && e.hdr_enabled {
        crs("HDREditMode", "1".to_string());
        crs("HDRMaxValue", format!("{:.2}", e.hdr_headroom_stops.clamp(0.5, 4.0)));
    }
    if g.contains(Groups::SPLIT_TONING) && e.has_split_toning() {
        crs("SplitToningShadowHue", fmt_unsigned_int(e.split_shadow_hue));
        crs("SplitToningShadowSaturation", fmt_unsigned_int(e.split_shadow_sat));
        crs("SplitToningHighlightHue", fmt_unsigned_int(e.split_highlight_hue));
        crs("SplitToningHighlightSaturation", fmt_unsigned_int(e.split_highlight_sat));
        crs("SplitToningBalance", fmt_signed_int(e.split_balance));
    }
    if g.contains(Groups::HSL) {
        for (idx, name) in HSL_CHANNEL_NAMES.iter().enumerate() {
            let adj = e.hsl[idx];
            for (prefix, v) in [
                ("HueAdjustment", adj.hue),
                ("SaturationAdjustment", adj.saturation),
                ("LuminanceAdjustment", adj.luminance),
            ] {
                if v.abs() >= 0.5 {
                    crs(&format!("{prefix}{name}"), fmt_signed_int(v));
                }
            }
        }
    }
    if g.contains(Groups::TONE_CURVE) && curves_modified(e) {
        crs("ToneCurveName2012", "Custom".to_string());
    }

    if !plan.export {
        let mut aa = |name: &str, value: String| out.push((format!("aaphoto:{name}"), value));
        if g.contains(Groups::DENSITY) && e.density.abs() >= 0.5 {
            aa("GlobalDensity", fmt_signed_int(e.density));
        }
        if g.contains(Groups::HIGHLIGHT_RECOVERY) && e.highlight_recovery >= 0.5 {
            aa("HighlightReconstruction", fmt_unsigned_int(e.highlight_recovery));
        }
        if g.contains(Groups::RAW_DECODE_PROFILE)
            && let Some(profile) = e.raw_decode_profile
        {
            aa("RAWDecodeProfile", profile.as_str().to_string());
        }
        if g.contains(Groups::GRAIN) && e.grain_amount >= 0.05 {
            aa("FilmGrain", fmt_film(e.grain_amount));
            aa("FilmGrainCoarseness", fmt_film(e.grain_size));
        }
        if g.contains(Groups::VIGNETTE) && e.vignette_amount.abs() >= 0.05 {
            aa("FilmVignette", fmt_film(e.vignette_amount));
        }
        if g.contains(Groups::HALATION) && e.halation >= 0.05 {
            aa("FilmHalation", fmt_film(e.halation));
        }
        if g.contains(Groups::BLOOM) && e.bloom >= 0.05 {
            aa("FilmBloom", fmt_film(e.bloom));
        }
        if g.contains(Groups::EDGE_BLUR) && e.edge_blur >= 0.05 {
            aa("FilmEdgeBlur", fmt_film(e.edge_blur));
        }
    }
    out
}

pub(crate) fn curves_modified(e: &EditSettings) -> bool {
    e.has_tone_curve()
}

/// `apa:` attributes for this app's own features. `CrsDigest` is added by the serializer.
pub(crate) fn apa_attrs(e: &EditSettings, plan: &WritePlan) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut apa = |name: &str, value: String| out.push((format!("apa:{name}"), value));
    if e.rotation_quarter_turns % 4 != 0 {
        apa("RotationQuarterTurns", (e.rotation_quarter_turns % 4).to_string());
    }
    if e.flip_horizontal {
        apa("FlipH", "True".to_string());
    }
    if e.flip_vertical {
        apa("FlipV", "True".to_string());
    }
    if e.tone_mapping != ToneMappingMode::Standard {
        apa("ToneMapping", e.tone_mapping.code().to_string());
    }
    if !e.redactions.is_empty() {
        apa(
            "Redactions",
            crate::edits::RedactRegion::serialize_list(&e.redactions),
        );
    }
    // Masks are SwiftUI's `crs:MaskGroupBasedCorrections` and library watermarks
    // `aaphoto:WatermarkLayers` (see `layer_write`); only this app's own watermarks stay here.
    let own = own_watermarks(e);
    if !own.is_empty()
        && let Ok(json) = serde_json::to_string(&own)
    {
        apa("WatermarksJson", json);
    }
    if !plan.versions_in_catalog {
        if !e.versions.is_empty()
            && let Ok(json) = serde_json::to_string(&e.versions)
        {
            apa("VersionsJson", json);
        }
        if let Some(id) = e.default_version_id {
            apa("DefaultVersionId", id.to_string());
        }
    }
    out
}

/// SwiftUI's layer chain and global anonymizer for one write: top-level attributes and child
/// elements (already indented XML).
#[derive(Debug, Default)]
pub(crate) struct LayerWrite {
    pub attrs: Vec<(String, String)>,
    pub children: String,
}

/// Encodes the LAYERS and ANONYMIZER groups of `plan` for `e` against the existing packet.
pub(crate) fn layer_write(e: &EditSettings, plan: &WritePlan, existing_xml: Option<&str>) -> LayerWrite {
    use crate::swift_layers as sl;
    let mut out = LayerWrite::default();
    let layers = plan.groups.contains(Groups::LAYERS);
    let anonymizer = plan.groups.contains(Groups::ANONYMIZER);
    if plan.export || !(layers || anonymizer) {
        return out;
    }
    let packet = existing_xml.map(sl::read_packet).unwrap_or_default();
    if anonymizer {
        for (k, v) in crate::anonymizer::xmp_fields(e.anonymizer.as_ref()) {
            out.attrs.push((format!("aaphoto:{k}"), v));
        }
    }
    if !layers {
        return out;
    }
    let geom = plan.geometry;
    let map = sl::CanvasMap::new(geom.unwrap_or_else(sl::CanvasMap::fallback_geometry), e);
    let basis = plan.basis.as_deref();
    // A layer's stored XML is reused only while the canvas maps to the sensor frame as it did.
    let same_canvas = basis.is_some_and(|b| {
        b.rotation_quarter_turns == e.rotation_quarter_turns
            && b.flip_horizontal == e.flip_horizontal
            && b.flip_vertical == e.flip_vertical
            && b.straighten_degrees == e.straighten_degrees
    });
    let corrections = sl::corrections_xml(e, basis, &packet, &map, same_canvas);
    if corrections.is_empty() {
        if let Some(v) = packet.compatible_version.clone() {
            out.attrs.push(("crs:CompatibleVersion".to_string(), v));
        }
    } else {
        out.attrs.push(("crs:CompatibleVersion".to_string(), sl::COMPATIBLE_VERSION.to_string()));
        out.children.push_str(&corrections);
    }
    out.children.push_str(&sl::watermarks_xml(e, basis, &packet, map.orientation));
    out.children.push_str(&sl::layer_order_xml(e));
    if let Some(n) = sl::global_layer_index(e) {
        out.attrs.push(("aaphoto:GlobalLayerIndex".to_string(), n.to_string()));
    }
    out
}

/// The 0–255 `"x, y"` points of each modified curve, as `(property, points)`: a curve read
/// with more points keeps them all while it is unchanged here.
pub(crate) fn curve_children(e: &EditSettings) -> Vec<(&'static str, Vec<String>)> {
    use crate::edits::CurveChannel;
    let mut out = Vec::new();
    for (name, ch) in [
        ("crs:ToneCurvePV2012", CurveChannel::Rgb),
        ("crs:ToneCurvePV2012Red", CurveChannel::Red),
        ("crs:ToneCurvePV2012Green", CurveChannel::Green),
        ("crs:ToneCurvePV2012Blue", CurveChannel::Blue),
    ] {
        let curve = crate::tone_points::effective(e, ch);
        if curve.is_modified() {
            out.push((name, curve.acr_points()));
        }
    }
    out
}

/// Placeholder the serializer replaces with the digest of its own output.
pub(crate) const DIGEST_PLACEHOLDER: &str = "__APA_CRS_DIGEST__";

/// Fills in `apa:CrsDigest` from the packet's final `crs:`/`aaphoto:` content.
pub(crate) fn finish_digest(xml: String) -> String {
    if !xml.contains(DIGEST_PLACEHOLDER) {
        return xml;
    }
    let digest = scan_packet(&xml).crs_digest;
    xml.replacen(DIGEST_PLACEHOLDER, &digest, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn orientation_6_maps_sensor_crop_to_display_frame() {
        let geom = DevelopGeometry {
            sensor_w: 6000,
            sensor_h: 4000,
            orientation: 6,
        };
        let acr = AcrCrop {
            rect: EdgeRect {
                top: 0.1,
                left: 0.2,
                bottom: 0.5,
                right: 0.6,
            },
            angle: 0.0,
        };
        let (crop, straighten) = acr_to_rust(acr, geom, 0, false, false);
        assert_eq!(straighten, 0.0);
        assert!((crop.x - 0.5).abs() < 1e-6 && (crop.y - 0.2).abs() < 1e-6);
        assert!((crop.w - 0.4).abs() < 1e-6 && (crop.h - 0.4).abs() < 1e-6);
    }

    #[test]
    fn crop_conversion_is_invertible_for_every_orientation_turn_and_flip() {
        let sw = EdgeRect {
            top: 0.25,
            left: 0.3,
            bottom: 0.7,
            right: 0.65,
        };
        for orientation in 1..=8u16 {
            for turns in 0..4u8 {
                for (fh, fv) in [(false, false), (true, false), (false, true), (true, true)] {
                    for angle in [0.0, 6.0, -11.5] {
                        let geom = DevelopGeometry {
                            sensor_w: 6000,
                            sensor_h: 4000,
                            orientation,
                        };
                        let (crop, s) = swift_to_rust(sw, angle, geom, turns, fh, fv);
                        let (back, back_angle) = rust_to_swift(crop, s, geom, turns, fh, fv);
                        let ctx = format!("o{orientation} t{turns} {fh}/{fv} a{angle}");
                        assert!(close(back_angle, angle), "{ctx}");
                        assert!(
                            close(back.top, sw.top)
                                && close(back.left, sw.left)
                                && close(back.bottom, sw.bottom)
                                && close(back.right, sw.right),
                            "{ctx}: {back:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn acr_corner_encoding_round_trips_like_swiftui() {
        // SwiftUI's own catalog example: an inscribed crop at 20.83° on a 3:2 sensor.
        let sw = EdgeRect {
            top: 0.167,
            left: 0.1675,
            bottom: 0.832,
            right: 0.8325,
        };
        let aspect = Some(1.5);
        let acr = acr_encode(sw, 20.827555, aspect);
        assert!(!close(acr.top, sw.top), "angled crops change the stored corners");
        let (back, angle) = acr_decode(acr, 20.827555, aspect);
        assert!(close(angle, 20.827555));
        assert!(close(back.top, sw.top) && close(back.right, sw.right), "{back:?}");
        // Identity at angle 0.
        assert_eq!(acr_encode(sw, 0.0, aspect), sw);
    }

    #[test]
    fn swiftui_number_formatting() {
        assert_eq!(fmt_signed_int(18.0), "+18");
        assert_eq!(fmt_signed_int(-0.2), "0");
        assert_eq!(fmt_signed_int(-40.0), "-40");
        assert_eq!(fmt_signed_double(-0.39, 2), "-0.39");
        assert_eq!(fmt_signed_double(0.5, 2), "+0.50");
        assert_eq!(fmt_signed_double(0.001, 2), "0.00");
        assert_eq!(fmt_unsigned_double(-0.0000001, 6), "0.000000");
    }

    #[test]
    fn digest_ignores_prefixes_attribute_order_and_apa() {
        let a = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:ns1="http://aagedal.me/ns/photo/1.0/"
 crs:Exposure2012="+0.50" ns1:FilmGrain="12.0" crs:Contrast2012="+18"/></rdf:RDF></x:xmpmeta>"#;
        let b = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:c="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:aaphoto="http://aagedal.me/ns/photo/1.0/" xmlns:apa="https://aagedal.me/ns/photo-agent/1.0/"
 c:Contrast2012="+18" apa:CrsDigest="x" aaphoto:FilmGrain="12.0" c:Exposure2012="+0.50"/></rdf:RDF></x:xmpmeta>"#;
        assert_eq!(scan_packet(a).crs_digest, scan_packet(b).crs_digest);
        let c = a.replace("+18", "+19");
        assert_ne!(scan_packet(a).crs_digest, scan_packet(&c).crs_digest);
    }
}
