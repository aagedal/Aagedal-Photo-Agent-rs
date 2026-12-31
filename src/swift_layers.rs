//! SwiftUI's develop layer chain in XMP: `crs:MaskGroupBasedCorrections`, `aaphoto:LayerOrder`,
//! `aaphoto:GlobalLayerIndex` and the global `aaphoto:Anonymizer*` fields.
//!
//! Mirrors `parseMaskGroupBasedCorrections` / `encodeMaskGroupBasedCorrections`
//! (IPTCMetadataParsing.swift) and `applyLayerChain` (XMPDataBuilder.swift):
//!
//! - `Mask/CircularGradient` → radial (or rounded rectangle with `aaphoto:CornerRadius`)
//! - `Mask/Gradient` → linear gradient
//! - `Mask/Aggregate` of `Mask/Paint` → brush strokes
//! - `aaphoto:What="Mask/AISelection"` + `aaphoto:AIMask*` → AI matte (PNG)
//! - `aaphoto:FullFrame` / `aaphoto:ColorTransformMode` → extra Global / LUT layers
//!
//! Corrections this app can't model are kept as their original XML and re-emitted after the
//! modeled ones, as SwiftUI does. A modeled correction whose layer is unchanged since it was
//! read is also re-emitted byte for byte; only edited layers are re-encoded.
//!
//! Geometry: XMP stores masks in the sensor (un-oriented) frame; SwiftUI renders them in the
//! display frame; Rust keeps them in its canvas frame (after its own quarter turns, flips and
//! straighten zoom, before the crop). [`CanvasMap`] converts between the three.

use crate::anonymizer::{self, AnonymizerSettings};
use crate::edits::{BrushDab, EditSettings, LayerRef, MaskKind, MaskLayer};
use crate::layer_id::LayerId;
use crate::metadata::develop_xmp::DevelopGeometry;
use base64::Engine;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::sync::Arc;

pub const NS_CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";
pub const NS_AAPHOTO: &str = "http://aagedal.me/ns/photo/1.0/";
pub const NS_RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
/// `crs:CompatibleVersion` SwiftUI writes whenever masks exist.
pub const COMPATIBLE_VERSION: &str = "234881024";

// ---------------------------------------------------------------------------------------------
// A small namespace-resolving DOM that remembers each element's source span
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct XNode {
    pub uri: String,
    pub local: String,
    /// `(uri, local, qualified name, value)`; namespace declarations are left out.
    pub attrs: Vec<(String, String, String, String)>,
    pub children: Vec<XNode>,
    pub text: String,
    /// Byte range of the element in the parsed document.
    pub span: (usize, usize),
}

impl XNode {
    pub fn is(&self, uri: &str, local: &str) -> bool {
        self.uri == uri && self.local == local
    }

    /// The `rdf:li` items of this property's container (`rdf:Seq`/`rdf:Bag`/`rdf:Alt`).
    pub fn items(&self) -> Vec<&XNode> {
        self.children
            .iter()
            .filter(|c| c.uri == NS_RDF && matches!(c.local.as_str(), "Seq" | "Bag" | "Alt"))
            .flat_map(|c| c.children.iter().filter(|li| li.is(NS_RDF, "li")))
            .collect()
    }
}

fn resolve(frames: &[Vec<(String, String)>], qname: &str, is_attr: bool) -> (String, String) {
    let (prefix, local) = match qname.split_once(':') {
        Some((p, l)) => (p, l),
        None if is_attr => return (String::new(), qname.to_string()),
        None => ("", qname),
    };
    for frame in frames.iter().rev() {
        if let Some((_, uri)) = frame.iter().find(|(p, _)| p == prefix) {
            return (uri.clone(), local.to_string());
        }
    }
    let uri = match prefix {
        "crs" => NS_CRS,
        "aaphoto" => NS_AAPHOTO,
        "rdf" => NS_RDF,
        _ => "",
    };
    (uri.to_string(), local.to_string())
}

/// Parses `xml` into a tree. `None` for malformed input.
pub fn parse_dom(xml: &str) -> Option<XNode> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut frames: Vec<Vec<(String, String)>> = Vec::new();
    let mut stack: Vec<XNode> = vec![XNode::default()];
    loop {
        let before = reader.buffer_position() as usize;
        let ev = reader.read_event().ok()?;
        let after = reader.buffer_position() as usize;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                let mut frame = Vec::new();
                let mut raw_attrs = Vec::new();
                for a in e.attributes().flatten() {
                    let key = String::from_utf8_lossy(a.key.as_ref()).into_owned();
                    let value = a
                        .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).into_owned());
                    if let Some(p) = key.strip_prefix("xmlns:") {
                        frame.push((p.to_string(), value));
                    } else if key == "xmlns" {
                        frame.push((String::new(), value));
                    } else {
                        raw_attrs.push((key, value));
                    }
                }
                frames.push(frame);
                let qname = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                let (uri, local) = resolve(&frames, &qname, false);
                let attrs = raw_attrs
                    .into_iter()
                    .map(|(k, v)| {
                        let (u, l) = resolve(&frames, &k, true);
                        (u, l, k, v)
                    })
                    .collect();
                let node = XNode { uri, local, attrs, children: Vec::new(), text: String::new(), span: (before, after) };
                if empty {
                    frames.pop();
                    stack.last_mut()?.children.push(node);
                } else {
                    stack.push(node);
                }
            }
            Event::End(_) => {
                frames.pop();
                let mut node = stack.pop()?;
                node.span.1 = after;
                stack.last_mut()?.children.push(node);
            }
            Event::Text(t) => {
                if let Ok(s) = t.decode() {
                    stack.last_mut()?.text.push_str(&s);
                }
            }
            Event::GeneralRef(r) => {
                let ch = match &*r {
                    b"amp" => Some('&'),
                    b"lt" => Some('<'),
                    b"gt" => Some('>'),
                    b"quot" => Some('"'),
                    b"apos" => Some('\''),
                    _ => r.resolve_char_ref().ok().flatten(),
                };
                if let Some(c) = ch {
                    stack.last_mut()?.text.push(c);
                }
            }
            Event::CData(c) => {
                stack.last_mut()?.text.push_str(&String::from_utf8_lossy(c.as_ref()));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let mut root = stack.pop()?;
    root.children.pop().filter(|_| stack.is_empty())
}

/// The fields of an RDF struct value, whichever of the three RDF spellings it uses
/// (attributes on the `rdf:li`, a nested `rdf:Description`, or `rdf:parseType="Resource"`).
pub struct Fields<'a> {
    items: Vec<(&'a str, &'a str, FieldValue<'a>)>,
}

pub enum FieldValue<'a> {
    Text(&'a str),
    Node(&'a XNode),
}

impl<'a> Fields<'a> {
    pub fn of(node: &'a XNode) -> Self {
        let mut items = Vec::new();
        let mut add = |n: &'a XNode| {
            for (u, l, _, v) in &n.attrs {
                if u == NS_RDF {
                    continue;
                }
                items.push((u.as_str(), l.as_str(), FieldValue::Text(v.as_str())));
            }
            for c in &n.children {
                if c.is(NS_RDF, "Description") {
                    continue;
                }
                if c.children.is_empty() && c.attrs.iter().all(|(u, _, _, _)| u == NS_RDF) {
                    items.push((c.uri.as_str(), c.local.as_str(), FieldValue::Text(c.text.trim())));
                } else {
                    items.push((c.uri.as_str(), c.local.as_str(), FieldValue::Node(c)));
                }
            }
        };
        add(node);
        for d in node.children.iter().filter(|c| c.is(NS_RDF, "Description")) {
            add(d);
        }
        Fields { items }
    }

    pub fn text(&self, uri: &str, local: &str) -> Option<&'a str> {
        self.items.iter().find_map(|(u, l, v)| match v {
            FieldValue::Text(t) if *u == uri && *l == local => Some(*t),
            _ => None,
        })
    }

    pub fn node(&self, uri: &str, local: &str) -> Option<&'a XNode> {
        self.items.iter().find_map(|(u, l, v)| match v {
            FieldValue::Node(n) if *u == uri && *l == local => Some(*n),
            _ => None,
        })
    }

    fn f64(&self, uri: &str, local: &str) -> Option<f64> {
        self.text(uri, local)
            .and_then(|t| t.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
    }

    fn bool(&self, uri: &str, local: &str) -> Option<bool> {
        self.text(uri, local).and_then(|t| match t.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        })
    }

    fn int(&self, uri: &str, local: &str) -> Option<i64> {
        self.f64(uri, local).map(|v| v.round() as i64)
    }
}

// ---------------------------------------------------------------------------------------------
// The layer chain as found in one packet
// ---------------------------------------------------------------------------------------------

/// One `rdf:li` of a layer array: its parsed tree and its exact source text.
#[derive(Debug, Clone)]
pub struct RawItem {
    pub node: XNode,
    pub raw: String,
}

#[derive(Debug, Clone, Default)]
pub struct LayerPacket {
    pub corrections: Vec<RawItem>,
    pub watermarks: Vec<RawItem>,
    pub layer_order: Option<Vec<String>>,
    pub global_layer_index: Option<i64>,
    pub global_anonymizer: Option<AnonymizerSettings>,
    pub compatible_version: Option<String>,
}

impl LayerPacket {
    pub fn is_empty(&self) -> bool {
        self.corrections.is_empty()
            && self.watermarks.is_empty()
            && self.layer_order.is_none()
            && self.global_layer_index.is_none()
            && self.global_anonymizer.is_none()
            && self.compatible_version.is_none()
    }
}

/// Reads the develop layer chain from an XMP packet.
pub fn read_packet(xml: &str) -> LayerPacket {
    let mut out = LayerPacket::default();
    if !(xml.contains("MaskGroupBasedCorrections")
        || xml.contains("WatermarkLayers")
        || xml.contains("LayerOrder")
        || xml.contains("GlobalLayerIndex")
        || xml.contains("Anonymizer")
        || xml.contains("CompatibleVersion"))
    {
        return out;
    }
    let Some(root) = parse_dom(xml) else { return out };
    let mut descs = Vec::new();
    fn find<'a>(n: &'a XNode, out: &mut Vec<&'a XNode>) {
        for c in &n.children {
            if c.is(NS_RDF, "RDF") {
                out.extend(c.children.iter().filter(|d| d.is(NS_RDF, "Description")));
            } else {
                find(c, out);
            }
        }
    }
    if root.is(NS_RDF, "RDF") {
        descs.extend(root.children.iter().filter(|d| d.is(NS_RDF, "Description")));
    } else {
        find(&root, &mut descs);
    }
    let mut top: Vec<(String, String)> = Vec::new();
    for d in descs {
        for (u, l, _, v) in &d.attrs {
            if u == NS_AAPHOTO {
                top.push((l.clone(), v.clone()));
            } else if u == NS_CRS && l == "CompatibleVersion" {
                out.compatible_version = Some(v.clone());
            }
        }
        for c in &d.children {
            let raw_items = |c: &XNode| {
                c.items()
                    .into_iter()
                    .map(|li| RawItem { node: li.clone(), raw: xml[li.span.0..li.span.1].to_string() })
                    .collect::<Vec<_>>()
            };
            if c.is(NS_CRS, "MaskGroupBasedCorrections") {
                out.corrections.extend(raw_items(c));
            } else if c.is(NS_AAPHOTO, "WatermarkLayers") {
                out.watermarks.extend(raw_items(c));
            } else if c.is(NS_AAPHOTO, "LayerOrder") {
                out.layer_order = Some(c.items().iter().map(|li| li.text.trim().to_string()).collect());
            } else if c.uri == NS_AAPHOTO && c.children.is_empty() {
                top.push((c.local.clone(), c.text.trim().to_string()));
            } else if c.is(NS_CRS, "CompatibleVersion") {
                out.compatible_version = Some(c.text.trim().to_string());
            }
        }
    }
    let get = |name: &str| top.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    out.global_layer_index = get("GlobalLayerIndex").and_then(|v| v.trim().parse::<f64>().ok()).map(|v| v as i64);
    out.global_anonymizer = anonymizer::settings_from_xmp(get);
    out
}

// ---------------------------------------------------------------------------------------------
// Frames: sensor (XMP) ↔ display (EXIF orientation applied) ↔ Rust canvas
// ---------------------------------------------------------------------------------------------

/// SwiftUI `BrushMaskGeometry.mapPoint`: sensor UV → display UV under an EXIF orientation.
pub fn map_point(x: f64, y: f64, orientation: u16) -> (f64, f64) {
    match orientation {
        2 => (1.0 - x, y),
        3 => (1.0 - x, 1.0 - y),
        4 => (x, 1.0 - y),
        5 => (y, x),
        6 => (1.0 - y, x),
        7 => (1.0 - y, 1.0 - x),
        8 => (y, 1.0 - x),
        _ => (x, y),
    }
}

pub fn inverse_orientation(o: u16) -> u16 {
    match o {
        6 => 8,
        8 => 6,
        o => o,
    }
}

/// Ellipse in a frame: centre (UV), true semi-axes (x as a fraction of the frame width, y
/// of its height) and rotation (degrees, clockwise on screen).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipse {
    pub cx: f64,
    pub cy: f64,
    pub ax: f64,
    pub ay: f64,
    pub rot: f64,
}

/// SwiftUI `trueRadii`: oriented-corner half extents → true semi-axes.
pub fn true_radii(rx: f64, ry: f64, rot: f64, aspect: f64) -> (f64, f64) {
    if aspect <= 0.0 {
        return (rx, ry);
    }
    let (s, c) = rot.to_radians().sin_cos();
    let (dx, dy) = (rx * aspect, ry);
    ((dx * c + dy * s) / aspect, -dx * s + dy * c)
}

/// SwiftUI `setTrueRadii`: true semi-axes → oriented-corner half extents.
pub fn corner_radii(ax: f64, ay: f64, rot: f64, aspect: f64) -> (f64, f64) {
    if aspect <= 0.0 {
        return (ax, ay);
    }
    let (s, c) = rot.to_radians().sin_cos();
    let (x, y) = (ax * aspect, ay);
    ((x * c - y * s) / aspect, x * s + y * c)
}

/// SwiftUI `EllipseMaskGeometry.transformedForDisplay`, on true semi-axes.
pub fn orient_ellipse(e: Ellipse, orientation: u16) -> Ellipse {
    let (cx, cy) = map_point(e.cx, e.cy, orientation);
    let mut out = Ellipse { cx, cy, ..e };
    match orientation {
        2 | 4 => out.rot = -e.rot,
        5 | 7 => {
            out.rot = -e.rot;
            (out.ax, out.ay) = (e.ay, e.ax);
        }
        6 | 8 => (out.ax, out.ay) = (e.ay, e.ax),
        _ => {}
    }
    // SwiftUI swaps the fractions directly here (only reachable at exactly −45° for ACR's
    // canonical input range); mirrored for identical results.
    if out.rot <= -45.0 {
        out.rot += 90.0;
        (out.ax, out.ay) = (out.ay, out.ax);
    }
    out
}

/// Normalizes an ellipse angle into ACR's canonical (−45°, 45°]. A quarter turn swaps the
/// axes' pixel lengths; `aspect` (frame width / height) converts them between the axes'
/// fractions of width and height.
pub fn canonical_ellipse(mut e: Ellipse, aspect: f64) -> Ellipse {
    let aspect = if aspect > 0.0 { aspect } else { 1.0 };
    let quarter = |e: &mut Ellipse| (e.ax, e.ay) = (e.ay / aspect, e.ax * aspect);
    e.rot = e.rot.rem_euclid(180.0);
    if e.rot > 90.0 {
        e.rot -= 180.0;
    }
    while e.rot > 45.0 {
        e.rot -= 90.0;
        quarter(&mut e);
    }
    while e.rot <= -45.0 {
        e.rot += 90.0;
        quarter(&mut e);
    }
    e
}

/// Maps between SwiftUI's display frame and Rust's canvas frame for one photo's geometry.
#[derive(Debug, Clone, Copy)]
pub struct CanvasMap {
    pub orientation: u16,
    pub sensor_aspect: f64,
    /// Display-frame pixel size (EXIF orientation applied, no Rust turns).
    pub ow: f64,
    pub oh: f64,
    /// SwiftUI straighten angle (positive turns content counter-clockwise).
    pub angle: f64,
    pub turns: u8,
    pub flip_h: bool,
    pub flip_v: bool,
    pub zoom: f64,
    /// Canvas pixel size.
    pub cw: f64,
    pub ch: f64,
}

impl CanvasMap {
    /// Fallback when the image geometry is unknown: a 3:2 landscape, upright.
    pub fn fallback_geometry() -> DevelopGeometry {
        DevelopGeometry { sensor_w: 3000, sensor_h: 2000, orientation: 1 }
    }

    pub fn new(geom: DevelopGeometry, e: &EditSettings) -> Self {
        let turns = e.rotation_quarter_turns % 4;
        let (ow, oh) = geom.display_dims(0);
        let (cw, ch) = geom.display_dims(turns);
        let straighten = e.straighten_degrees as f64;
        let flipped = e.flip_horizontal ^ e.flip_vertical;
        let angle = if flipped { straighten } else { -straighten };
        Self {
            orientation: geom.orientation,
            sensor_aspect: geom.sensor_aspect(),
            ow,
            oh,
            angle,
            turns,
            flip_h: e.flip_horizontal,
            flip_v: e.flip_vertical,
            zoom: crate::metadata::develop_xmp::rust_zoom(straighten, cw / ch),
            cw,
            ch,
        }
    }

    pub fn display_aspect(&self) -> f64 {
        self.ow / self.oh
    }

    pub fn display_to_canvas(&self, (u, v): (f64, f64)) -> (f64, f64) {
        let (dx, dy) = ((u - 0.5) * self.ow, (v - 0.5) * self.oh);
        let (s, c) = self.angle.to_radians().sin_cos();
        let (mut x, mut y) = (0.5 + (dx * c + dy * s) / self.ow, 0.5 + (-dx * s + dy * c) / self.oh);
        for _ in 0..self.turns {
            (x, y) = (1.0 - y, x);
        }
        if self.flip_h {
            x = 1.0 - x;
        }
        if self.flip_v {
            y = 1.0 - y;
        }
        (0.5 + (x - 0.5) * self.zoom, 0.5 + (y - 0.5) * self.zoom)
    }

    pub fn canvas_to_display(&self, (u, v): (f64, f64)) -> (f64, f64) {
        let (mut x, mut y) = (0.5 + (u - 0.5) / self.zoom, 0.5 + (v - 0.5) / self.zoom);
        if self.flip_v {
            y = 1.0 - y;
        }
        if self.flip_h {
            x = 1.0 - x;
        }
        for _ in 0..self.turns {
            (x, y) = (y, 1.0 - x);
        }
        let (dx, dy) = ((x - 0.5) * self.ow, (y - 0.5) * self.oh);
        let (s, c) = (-self.angle).to_radians().sin_cos();
        (0.5 + (dx * c + dy * s) / self.ow, 0.5 + (-dx * s + dy * c) / self.oh)
    }

    pub fn sensor_to_canvas(&self, (x, y): (f64, f64)) -> (f64, f64) {
        self.display_to_canvas(map_point(x, y, self.orientation))
    }

    pub fn canvas_to_sensor(&self, p: (f64, f64)) -> (f64, f64) {
        let (u, v) = self.canvas_to_display(p);
        map_point(u, v, inverse_orientation(self.orientation))
    }

    fn flipped_once(&self) -> bool {
        self.flip_h ^ self.flip_v
    }

    /// Display-frame ellipse → canvas ellipse.
    pub fn ellipse_to_canvas(&self, e: Ellipse) -> Ellipse {
        let (cx, cy) = self.display_to_canvas((e.cx, e.cy));
        let (a, b) = (e.ax * self.ow * self.zoom, e.ay * self.oh * self.zoom);
        let mut rot = e.rot - self.angle + 90.0 * self.turns as f64;
        if self.flipped_once() {
            rot = -rot;
        }
        let mut rot = rot.rem_euclid(180.0);
        if rot > 90.0 {
            rot -= 180.0;
        }
        Ellipse { cx, cy, ax: a / self.cw, ay: b / self.ch, rot }
    }

    /// Canvas ellipse → display-frame ellipse.
    pub fn ellipse_to_display(&self, e: Ellipse) -> Ellipse {
        let (cx, cy) = self.canvas_to_display((e.cx, e.cy));
        let (a, b) = (e.ax * self.cw / self.zoom, e.ay * self.ch / self.zoom);
        let mut rot = e.rot;
        if self.flipped_once() {
            rot = -rot;
        }
        rot = rot - 90.0 * self.turns as f64 + self.angle;
        Ellipse { cx, cy, ax: a / self.ow, ay: b / self.oh, rot }
    }

    /// SwiftUI brush radius (fraction of the display long edge) → Rust (fraction of the
    /// canvas short side).
    pub fn brush_radius_to_canvas(&self, r: f64) -> f64 {
        r * self.ow.max(self.oh) * self.zoom / self.cw.min(self.ch)
    }

    pub fn brush_radius_to_swift(&self, r: f64) -> f64 {
        r * self.cw.min(self.ch) / (self.ow.max(self.oh) * self.zoom)
    }
}

// ---------------------------------------------------------------------------------------------
// SwiftUI-only state kept on a layer for a faithful write
// ---------------------------------------------------------------------------------------------

/// What a layer imported from SwiftUI carries beyond the Rust model.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SwiftMaskExtra {
    pub ai: Option<AiSource>,
    pub color_transform: Option<ColorTransform>,
}

/// Serde for `MaskLayer::swift` (an `Option<Arc<_>>`, which serde can't derive without `rc`).
pub mod arc_extra_serde {
    use super::SwiftMaskExtra;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn serialize<S: Serializer>(v: &Option<Arc<SwiftMaskExtra>>, s: S) -> Result<S::Ok, S::Error> {
        v.as_deref().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Arc<SwiftMaskExtra>>, D::Error> {
        Ok(Option::<SwiftMaskExtra>::deserialize(d).ok().flatten().map(Arc::new))
    }
}

mod b64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let t = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD.decode(t).map_err(serde::de::Error::custom)
    }

    pub mod opt {
        use base64::Engine;
        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(v: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
            match v {
                Some(b) => s.serialize_some(&base64::engine::general_purpose::STANDARD.encode(b)),
                None => s.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
            Ok(Option::<String>::deserialize(d)?
                .and_then(|t| base64::engine::general_purpose::STANDARD.decode(t).ok()))
        }
    }
}

/// The stored AI matte as read, re-emitted while the matte is unchanged.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AiSource {
    #[serde(with = "b64")]
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub orientation: u16,
    pub target: Option<String>,
    /// Hash of the canvas-frame matte made from the PNG on import.
    pub canvas_hash: u64,
}

/// `aaphoto:ColorTransformMode` and friends.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ColorTransform {
    pub mode: String,
    pub lut_name: Option<String>,
    #[serde(default, with = "b64::opt")]
    pub lut_data: Option<Vec<u8>>,
    pub cst_input: Option<String>,
    pub cst_output: Option<String>,
    /// The cache file the embedded LUT was written to for rendering.
    pub lut_cache_path: Option<String>,
}

impl ColorTransform {
    pub fn is_cst(&self) -> bool {
        self.mode == "cst"
    }
}

fn alpha_hash(a: &crate::ai_masking::AiMaskAlpha) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (a.width, a.height).hash(&mut h);
    a.alpha_u8.hash(&mut h);
    h.finish()
}

/// Writes an embedded LUT to a per-content cache file so the existing `.cube` loader can
/// render it.
fn cache_lut(data: &[u8], name: Option<&str>) -> Option<String> {
    let digest = crate::ingest::sha256_hex(&crate::ingest::sha256_bytes(data));
    let dir = std::env::temp_dir().join("aagedal-photo-agent-luts");
    std::fs::create_dir_all(&dir).ok()?;
    let ext = name
        .and_then(|n| std::path::Path::new(n).extension())
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| e == "cube")
        .unwrap_or_else(|| "cube".to_string());
    let path = dir.join(format!("{}.{ext}", &digest[..24]));
    if !path.exists() {
        std::fs::write(&path, data).ok()?;
    }
    Some(path.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------------------------
// Import: corrections → Rust layers
// ---------------------------------------------------------------------------------------------

/// A correction this app models, as a Rust layer.
pub struct ImportedLayers {
    pub layers: Vec<MaskLayer>,
    /// Raw XML of corrections it can't model.
    pub preserved: Vec<String>,
    pub order: Vec<LayerRef>,
}

fn sync_id_of(f: &Fields<'_>) -> Option<LayerId> {
    f.text(NS_CRS, "CorrectionSyncID").and_then(|s| {
        let t = s.trim();
        uuid::Uuid::parse_str(t).ok().map(LayerId)
    })
}

/// Classifies and converts one correction, or `None` when it must be preserved. `light` only
/// classifies: no AI matte resampling and no LUT cache file.
fn import_correction(item: &RawItem, index: usize, map: &CanvasMap, light: bool) -> Option<MaskLayer> {
    let f = Fields::of(&item.node);
    let masks: Vec<&XNode> = f.node(NS_CRS, "CorrectionMasks").map(|n| n.items()).unwrap_or_default();
    let first = masks.first().map(|m| Fields::of(m));
    let single = masks.len() == 1;
    let what = first.as_ref().and_then(|m| m.text(NS_CRS, "What"));
    let ai_what = first.as_ref().and_then(|m| m.text(NS_AAPHOTO, "What"));

    let mut layer = MaskLayer::new(
        sync_id_of(&f).unwrap_or_else(|| LayerId::from_seed(&item.raw)),
        MaskKind::Radial,
        f.text(NS_CRS, "CorrectionName").map(str::to_string).unwrap_or_else(|| format!("Mask {}", index + 1)),
    );
    layer.enabled = f.bool(NS_CRS, "CorrectionActive").unwrap_or(true);
    layer.opacity = f.f64(NS_CRS, "CorrectionAmount").unwrap_or(1.0) as f32;
    let mut extra = SwiftMaskExtra::default();

    // Shape. Order follows SwiftUI's parser.
    let ai = ai_fields(&f, map, light);
    let shape_ok = if let (true, Some(m), Some("Mask/AISelection")) = (single, first.as_ref(), ai_what) {
        let linked = f.text(NS_AAPHOTO, "LinkedMaskID").and_then(LayerId::parse);
        if ai.is_some() || linked.is_some() {
            layer.kind = MaskKind::AiMask;
            layer.inverted = m.bool(NS_AAPHOTO, "Inverted").unwrap_or(false);
            true
        } else {
            false
        }
    } else {
        false
    };
    let shape_ok = shape_ok
        || match (single, first.as_ref(), what) {
            (true, Some(m), Some("Mask/Aggregate")) => match brush_dabs(m, map) {
                Some(dabs) => {
                    layer.kind = if ai.is_some() { MaskKind::AiMask } else { MaskKind::Brush };
                    layer.dabs = dabs;
                    layer.inverted = m.bool(NS_CRS, "MaskInverted").unwrap_or(false);
                    true
                }
                None => false,
            },
            (true, Some(m), Some("Mask/Gradient")) => {
                match (
                    m.f64(NS_CRS, "FullX"),
                    m.f64(NS_CRS, "FullY"),
                    m.f64(NS_CRS, "ZeroX"),
                    m.f64(NS_CRS, "ZeroY"),
                ) {
                    (Some(fx), Some(fy), Some(zx), Some(zy)) => {
                        let (x0, y0) = map.sensor_to_canvas((fx, fy));
                        let (x1, y1) = map.sensor_to_canvas((zx, zy));
                        layer.kind = MaskKind::Linear;
                        (layer.x0, layer.y0, layer.x1, layer.y1) = (x0 as f32, y0 as f32, x1 as f32, y1 as f32);
                        layer.inverted = m.bool(NS_CRS, "MaskInverted").unwrap_or(false);
                        true
                    }
                    _ => false,
                }
            }
            (true, Some(m), Some("Mask/CircularGradient")) => {
                match (
                    m.f64(NS_CRS, "Top"),
                    m.f64(NS_CRS, "Left"),
                    m.f64(NS_CRS, "Bottom"),
                    m.f64(NS_CRS, "Right"),
                ) {
                    (Some(t), Some(l), Some(b), Some(r)) => {
                        let rot = m.f64(NS_CRS, "Angle").unwrap_or(0.0);
                        let (ax, ay) = true_radii((r - l) / 2.0, (b - t) / 2.0, rot, map.sensor_aspect);
                        let sensor = Ellipse { cx: (l + r) / 2.0, cy: (t + b) / 2.0, ax, ay, rot };
                        let c = canonical_ellipse(
                            map.ellipse_to_canvas(orient_ellipse(sensor, map.orientation)),
                            map.cw / map.ch,
                        );
                        layer.kind = MaskKind::Radial;
                        (layer.cx, layer.cy) = (c.cx as f32, c.cy as f32);
                        (layer.rx, layer.ry) = (c.ax as f32, c.ay as f32);
                        layer.rotation = c.rot as f32;
                        layer.feather = (m.f64(NS_CRS, "Feather").unwrap_or(50.0) / 100.0) as f32;
                        let flipped = m.bool(NS_CRS, "Flipped").unwrap_or(true);
                        let mask_inverted = m.bool(NS_CRS, "MaskInverted").unwrap_or(false);
                        layer.inverted = (!flipped) != mask_inverted;
                        if let Some(cr) = f.f64(NS_AAPHOTO, "CornerRadius") {
                            let cr = cr.clamp(0.0, 1.0);
                            if cr < 0.999999 {
                                layer.kind = MaskKind::Box;
                                layer.corner_radius = cr as f32;
                            }
                        }
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        };
    if !shape_ok {
        return None;
    }

    if let Some((alpha, source, a)) = ai {
        layer.ai_mask = Some(alpha);
        layer.ai_target = a.target;
        layer.ai_points = a.points;
        layer.ai_box = a.prompt_box;
        layer.ai_selection_size = a.size;
        layer.ai_black_point = a.black as f32;
        layer.ai_white_point = a.white as f32;
        layer.ai_blur_radius = a.blur as f32;
        extra.ai = Some(source);
    }

    // Correction-level effect fields (ACR fractions of full range; exposure is ±4 EV).
    let pct = |name: &str| f.f64(NS_CRS, name).map(|v| (v * 100.0).round() as f32).unwrap_or(0.0);
    layer.exposure = f.f64(NS_CRS, "LocalExposure2012").map(|v| (v * 4.0).clamp(-10.0, 10.0) as f32).unwrap_or(0.0);
    if layer.exposure.abs() < 0.001 {
        layer.exposure = 0.0;
    }
    layer.contrast = pct("LocalContrast2012");
    layer.highlights = pct("LocalHighlights2012");
    layer.shadows = pct("LocalShadows2012");
    layer.whites = pct("LocalWhites2012");
    layer.blacks = pct("LocalBlacks2012");
    layer.saturation = pct("LocalSaturation");
    layer.vibrance = pct("LocalVibrance");
    layer.dehaze = pct("LocalDehaze");
    layer.temperature = f.f64(NS_CRS, "LocalTemperature").map(|v| (v * 100.0) as f32).unwrap_or(0.0);
    layer.tint = f.f64(NS_CRS, "LocalTint").map(|v| (v * 100.0) as f32).unwrap_or(0.0);
    // Rust-only local detail SwiftUI writes as zero.
    layer.clarity = pct("LocalClarity2012");
    layer.sharpness = pct("LocalSharpness");

    // Luminance range.
    let lum = [
        f.f64(NS_AAPHOTO, "LumRangeMin"),
        f.f64(NS_AAPHOTO, "LumRangeMax"),
        f.f64(NS_AAPHOTO, "LumRangeFeatherLow"),
        f.f64(NS_AAPHOTO, "LumRangeFeatherHigh"),
        f.f64(NS_AAPHOTO, "LumRangeSpatialFeather"),
    ];
    if lum.iter().any(Option::is_some) {
        let lo = lum[0].unwrap_or(0.0).clamp(0.0, 1.0);
        let hi = lum[1].unwrap_or(1.0).clamp(lo, 1.0);
        if !(lo <= 0.0001 && hi >= 0.9999) {
            layer.lum_range_min = lo as f32;
            layer.lum_range_max = hi as f32;
            layer.lum_feather_low = Some(lum[2].unwrap_or(0.1).clamp(0.0, 0.5) as f32);
            layer.lum_feather_high = Some(lum[3].unwrap_or(0.1).clamp(0.0, 0.5) as f32);
            layer.lum_range_feather = lum[4].unwrap_or(0.0).clamp(0.0, 1.0) as f32;
        }
    }
    layer.linked_mask_id = f.text(NS_AAPHOTO, "LinkedMaskID").and_then(LayerId::parse);
    layer.set_anonymizer(anonymizer::settings_from_xmp(|n| f.text(NS_AAPHOTO, n).map(str::to_string)));

    // Full-frame and colour-transform layers.
    if let Some(mode) = f.text(NS_AAPHOTO, "ColorTransformMode").filter(|m| *m == "lut" || *m == "cst") {
        let lut_name = f.text(NS_AAPHOTO, "LUTName").map(str::to_string);
        let lut_data = f
            .text(NS_AAPHOTO, "LUTData")
            .filter(|t| t.len() <= 12_000_000)
            .and_then(|t| base64::engine::general_purpose::STANDARD.decode(t.split_whitespace().collect::<String>()).ok())
            .filter(|d| !d.is_empty() && d.len() <= 8_000_000);
        let cache = if mode == "lut" && !light {
            lut_data.as_deref().and_then(|d| cache_lut(d, lut_name.as_deref()))
        } else {
            None
        };
        layer.kind = if mode == "lut" { MaskKind::Lut } else { MaskKind::Global };
        layer.lut_path = cache.clone();
        extra.color_transform = Some(ColorTransform {
            mode: mode.to_string(),
            lut_name,
            lut_data,
            cst_input: f.text(NS_AAPHOTO, "CSTInput").map(str::to_string),
            cst_output: f.text(NS_AAPHOTO, "CSTOutput").map(str::to_string),
            lut_cache_path: cache,
        });
    } else if f.bool(NS_AAPHOTO, "FullFrame") == Some(true) {
        layer.kind = MaskKind::Global;
    }
    if extra != SwiftMaskExtra::default() {
        layer.swift = Some(Arc::new(extra));
    }
    Some(layer)
}

struct AiParsed {
    target: Option<crate::ai_masking::AiMaskTarget>,
    points: Vec<crate::ai_masking::AiMaskPoint>,
    prompt_box: Option<crate::ai_masking::AiMaskPromptBox>,
    size: crate::ai_masking::AiMaskSelectionSize,
    black: f64,
    white: f64,
    blur: f64,
}

/// Maps a point in a matte's own frame (display frame for `source_orientation`) to the canvas.
fn matte_to_canvas(p: (f64, f64), source_orientation: u16, map: &CanvasMap) -> (f64, f64) {
    let sensor = map_point(p.0, p.1, inverse_orientation(source_orientation));
    map.sensor_to_canvas(sensor)
}

fn canvas_to_matte(p: (f64, f64), source_orientation: u16, map: &CanvasMap) -> (f64, f64) {
    let sensor = map.canvas_to_sensor(p);
    map_point(sensor.0, sensor.1, source_orientation)
}

/// The AI matte of a correction, resampled into the canvas frame.
fn ai_fields(
    f: &Fields<'_>,
    map: &CanvasMap,
    light: bool,
) -> Option<(crate::ai_masking::AiMaskAlpha, AiSource, AiParsed)> {
    use crate::ai_masking::{AiMaskAlpha, AiMaskPoint, AiMaskPromptBox, AiMaskSelectionSize, AiMaskTarget};
    let encoded = f.text(NS_AAPHOTO, "AIMaskPNG").filter(|t| t.len() <= 2_800_000)?;
    let png = base64::engine::general_purpose::STANDARD
        .decode(encoded.split_whitespace().collect::<String>())
        .ok()
        .filter(|d| !d.is_empty() && d.len() <= 2_000_000)?;
    let width = f.int(NS_AAPHOTO, "AIMaskWidth").filter(|w| (1..=4096).contains(w))? as u32;
    let height = f.int(NS_AAPHOTO, "AIMaskHeight").filter(|h| (1..=4096).contains(h))? as u32;
    let orientation = f.int(NS_AAPHOTO, "AIMaskOrientation").unwrap_or(1).clamp(1, 8) as u16;
    let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png).ok()?.to_rgba8();
    let (pw, ph) = (decoded.width() as usize, decoded.height() as usize);
    if pw == 0 || ph == 0 {
        return None;
    }
    let red: Vec<u8> = decoded.pixels().map(|p| p.0[0]).collect();
    let sample = |u: f64, v: f64| -> f32 {
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return 0.0;
        }
        let x = (u * pw as f64 - 0.5).clamp(0.0, (pw - 1) as f64);
        let y = (v * ph as f64 - 0.5).clamp(0.0, (ph - 1) as f64);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(pw - 1), (y0 + 1).min(ph - 1));
        let (tx, ty) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
        let g = |x: usize, y: usize| red[y * pw + x] as f32;
        let a = g(x0, y0) + (g(x1, y0) - g(x0, y0)) * tx;
        let b = g(x0, y1) + (g(x1, y1) - g(x0, y1)) * tx;
        a + (b - a) * ty
    };
    // Canvas-frame matte with the PNG's long edge and the canvas aspect.
    let long = pw.max(ph).clamp(16, 2048) as f64;
    let (aw, ah) = if map.cw >= map.ch {
        (long, (long * map.ch / map.cw).round().max(1.0))
    } else {
        ((long * map.cw / map.ch).round().max(1.0), long)
    };
    let (aw, ah) = if light { (0, 0) } else { (aw as usize, ah as usize) };
    let mut alpha = vec![0u8; aw * ah];
    for y in 0..ah {
        for x in 0..aw {
            let cu = (x as f64 + 0.5) / aw as f64;
            let cv = (y as f64 + 0.5) / ah as f64;
            let (mu, mv) = canvas_to_matte((cu, cv), orientation, map);
            alpha[y * aw + x] = sample(mu, mv).round().clamp(0.0, 255.0) as u8;
        }
    }
    let alpha = AiMaskAlpha { width: aw as u16, height: ah as u16, alpha_u8: alpha };
    let target_raw = f.text(NS_AAPHOTO, "AIMaskTarget").map(str::to_string);
    let to_canvas_pt = |x: f32, y: f32| {
        let (u, v) = matte_to_canvas((x as f64, y as f64), orientation, map);
        (u.clamp(0.0, 1.0) as f32, v.clamp(0.0, 1.0) as f32)
    };
    let points = f
        .text(NS_AAPHOTO, "AIMaskPrompts")
        .map(AiMaskPoint::decode_xmp_list)
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            let (x, y) = to_canvas_pt(p.x, p.y);
            AiMaskPoint { x, y, positive: p.positive }
        })
        .collect();
    let prompt_box = f.text(NS_AAPHOTO, "AIMaskBox").and_then(AiMaskPromptBox::decode_xmp).and_then(|b| {
        let a = to_canvas_pt(b.x, b.y);
        let c = to_canvas_pt(b.x + b.width, b.y + b.height);
        AiMaskPromptBox::from_corners(a, c)
    });
    let parsed = AiParsed {
        target: target_raw.as_deref().and_then(|t| match t {
            "face" => Some(AiMaskTarget::Person),
            other => AiMaskTarget::from_xmp_code(other),
        }),
        points,
        prompt_box,
        size: f.text(NS_AAPHOTO, "AIMaskSize").and_then(AiMaskSelectionSize::from_xmp_code).unwrap_or_default(),
        black: f.f64(NS_AAPHOTO, "AIMaskBlackPoint").map(|v| v.clamp(0.0, 0.99)).unwrap_or(0.0),
        white: f.f64(NS_AAPHOTO, "AIMaskWhitePoint").map(|v| v.clamp(0.01, 1.0)).unwrap_or(1.0),
        blur: f.f64(NS_AAPHOTO, "AIMaskBlurRadius").map(|v| v.clamp(0.0, 0.02)).unwrap_or(0.0),
    };
    let source = AiSource { png, width, height, orientation, target: target_raw, canvas_hash: alpha_hash(&alpha) };
    Some((alpha, source, parsed))
}

/// Parses ACR `Dabs` records with SwiftUI's rules (`f`/`h` state, `d x y`).
pub fn parse_dabs(records: &[&str], flow: f64, hardness: f64) -> Vec<(f64, f64, f64, f64)> {
    let (mut f, mut h) = (flow, hardness);
    let mut out = Vec::new();
    for r in records {
        let parts: Vec<&str> = r.split_whitespace().collect();
        match parts.first().copied() {
            Some("f") => {
                if let Some(v) = parts.get(1).and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite()) {
                    f = v;
                }
            }
            Some("h") => {
                if let Some(v) = parts.get(1).and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite()) {
                    h = v;
                }
            }
            Some("d") => {
                let x = parts.get(1).and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite());
                let y = parts.get(2).and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite());
                if let (Some(x), Some(y)) = (x, y) {
                    out.push((x, y, f, h));
                }
            }
            _ => {}
        }
    }
    out
}

fn brush_dabs(aggregate: &Fields<'_>, map: &CanvasMap) -> Option<Vec<BrushDab>> {
    if aggregate.text(NS_CRS, "MaskBrushTable").is_some() || aggregate.node(NS_CRS, "MaskBrushTable").is_some() {
        return None;
    }
    // An unpainted brush (an Aggregate with no Paint sub-masks, as SwiftUI writes it) is kept
    // as an empty brush layer; SwiftUI itself skips it and keeps its XML.
    let subs = aggregate.node(NS_CRS, "Masks")?.items();
    let mut out = Vec::new();
    let mut stroke = 0u32;
    for sub in subs {
        let s = Fields::of(sub);
        if s.text(NS_CRS, "What") != Some("Mask/Paint") {
            return None;
        }
        let radius = s.f64(NS_CRS, "Radius")?;
        let records: Vec<&str> = s.node(NS_CRS, "Dabs")?.items().iter().map(|li| li.text.trim()).collect();
        let density = s.f64(NS_CRS, "MaskValue").unwrap_or(1.0);
        let flow = s.f64(NS_CRS, "Flow").unwrap_or(1.0);
        let hardness = s.f64(NS_CRS, "CenterWeight").unwrap_or(0.0);
        let erase = s.int(NS_CRS, "MaskBlendMode").unwrap_or(0) == 1;
        let dabs = parse_dabs(&records, flow, hardness);
        if dabs.is_empty() {
            continue;
        }
        stroke += 1;
        let r = map.brush_radius_to_canvas(radius) as f32;
        for (x, y, f, h) in dabs {
            let (u, v) = map.sensor_to_canvas((x, y));
            out.push(BrushDab {
                x: u as f32,
                y: v as f32,
                radius: r,
                hardness: h as f32,
                flow: f as f32,
                erase,
                stroke,
                density: density as f32,
            });
        }
    }
    Some(out)
}

fn parse_order_token(t: &str) -> Option<LayerRef> {
    let t = t.trim();
    if t == "global" {
        return Some(LayerRef::Global);
    }
    if let Some(id) = t.strip_prefix("mask:") {
        return uuid::Uuid::parse_str(id).ok().map(|u| LayerRef::Mask(LayerId(u)));
    }
    if let Some(id) = t.strip_prefix("watermark:") {
        return uuid::Uuid::parse_str(id).ok().map(|u| LayerRef::Watermark(LayerId(u)));
    }
    None
}

pub fn order_token(r: &LayerRef) -> String {
    match r {
        LayerRef::Global => "global".to_string(),
        LayerRef::Mask(id) => format!("mask:{id}"),
        LayerRef::Watermark(id) => format!("watermark:{id}"),
    }
}

/// Converts a packet's corrections into Rust layers in render order.
pub fn import_layers(packet: &LayerPacket, map: &CanvasMap) -> ImportedLayers {
    import_layers_mode(packet, map, false)
}

fn import_layers_mode(packet: &LayerPacket, map: &CanvasMap, light: bool) -> ImportedLayers {
    let mut layers: Vec<MaskLayer> = Vec::new();
    let mut preserved = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (i, item) in packet.corrections.iter().enumerate() {
        match import_correction(item, i, map, light) {
            Some(mut layer) => {
                if !seen.insert(layer.id) {
                    layer.id = LayerId::from_seed(&format!("{}#{i}", item.raw));
                    seen.insert(layer.id);
                }
                layers.push(layer);
            }
            None => preserved.push(item.raw.clone()),
        }
    }
    let mut order = Vec::new();
    if let Some(g) = packet.global_layer_index {
        order = layers.iter().map(|l| LayerRef::Mask(l.id)).collect();
        order.insert((g.max(0) as usize).min(order.len()), LayerRef::Global);
    }
    if let Some(tokens) = &packet.layer_order {
        let explicit: Vec<LayerRef> = tokens.iter().filter_map(|t| parse_order_token(t)).collect();
        if !explicit.is_empty() {
            order = explicit;
        }
    }
    if !order.is_empty() {
        // The chain's mask sub-order is the render order (SwiftUI `masksInRenderOrder`).
        let mut sorted: Vec<MaskLayer> = Vec::with_capacity(layers.len());
        for r in &order {
            if let LayerRef::Mask(id) = r
                && let Some(i) = layers.iter().position(|l| l.id == *id)
            {
                sorted.push(layers.remove(i));
            }
        }
        sorted.append(&mut layers);
        layers = sorted;
    }
    ImportedLayers { layers, preserved, order }
}

/// SwiftUI `resolvedLayerOrder`: drops dead and duplicate refs, keeps one global node (first
/// when missing), appends unreferenced masks and watermarks, then lays `masks` (the render
/// order) into the mask slots.
pub fn sanitize_order(order: &[LayerRef], masks: &[LayerId], watermarks: &[LayerId]) -> Vec<LayerRef> {
    let mut out = Vec::new();
    let mut saw_global = false;
    let mut seen_m = std::collections::HashSet::new();
    let mut seen_w = std::collections::HashSet::new();
    for r in order {
        match r {
            LayerRef::Global if !saw_global => {
                saw_global = true;
                out.push(*r);
            }
            LayerRef::Mask(id) if masks.contains(id) && seen_m.insert(*id) => out.push(*r),
            LayerRef::Watermark(id) if watermarks.contains(id) && seen_w.insert(*id) => out.push(*r),
            _ => {}
        }
    }
    if !saw_global {
        out.insert(0, LayerRef::Global);
    }
    out.extend(masks.iter().filter(|id| !seen_m.contains(*id)).map(|id| LayerRef::Mask(*id)));
    out.extend(watermarks.iter().filter(|id| !seen_w.contains(*id)).map(|id| LayerRef::Watermark(*id)));
    let mut mask_iter = masks.iter();
    for r in out.iter_mut() {
        if let LayerRef::Mask(_) = r
            && let Some(id) = mask_iter.next()
        {
            *r = LayerRef::Mask(*id);
        }
    }
    out
}

/// SwiftUI `resolvedLayerOrder` for `e`, with masks in `e.layers` order (the render order).
pub fn resolved_order(e: &EditSettings) -> Vec<LayerRef> {
    let masks: Vec<LayerId> = e.layers.iter().map(|l| l.id).collect();
    let wms: Vec<LayerId> = e.watermarks.iter().filter(|w| w.library.is_some()).map(|w| w.id).collect();
    sanitize_order(&e.layer_order, &masks, &wms)
}

/// SwiftUI `DevelopLayerSessionCoordinator.reorder`: moves `dragged` to `target`'s place in
/// the layer order. Masks render in that order, so `e.layers` follows it. Without a stored
/// order only the masks move. False when nothing changed.
pub fn reorder_layer(e: &mut EditSettings, dragged: LayerRef, target: LayerRef) -> bool {
    if dragged == target {
        return false;
    }
    let before = resolved_order(e);
    let mut order = before.clone();
    let (Some(from), Some(to)) = (
        order.iter().position(|r| *r == dragged),
        order.iter().position(|r| *r == target),
    ) else {
        return false;
    };
    order.remove(from);
    order.insert(to, dragged);
    if order == before {
        return false;
    }
    let masks: Vec<LayerId> = order
        .iter()
        .filter_map(|r| match r {
            LayerRef::Mask(id) => Some(*id),
            _ => None,
        })
        .collect();
    e.layers
        .sort_by_key(|l| masks.iter().position(|id| *id == l.id).unwrap_or(usize::MAX));
    let masks_only = matches!(dragged, LayerRef::Mask(_)) && matches!(target, LayerRef::Mask(_));
    if !(e.layer_order.is_empty() && masks_only) {
        e.layer_order = order;
    }
    true
}

/// SwiftUI's duplicate and link: a stored layer order gets the new mask right after its source.
pub fn insert_after_in_order(e: &mut EditSettings, source: LayerId, new: LayerId) {
    if e.layer_order.is_empty() {
        return;
    }
    let at = e
        .layer_order
        .iter()
        .position(|r| *r == LayerRef::Mask(source))
        .map(|i| i + 1)
        .unwrap_or(e.layer_order.len());
    e.layer_order.insert(at, LayerRef::Mask(new));
}

// ---------------------------------------------------------------------------------------------
// Encode: Rust layers → SwiftUI XMP
// ---------------------------------------------------------------------------------------------

/// SwiftUI `acrNum`: integers without a fraction, else up to six decimals.
pub fn acr_num(v: f64) -> String {
    if v == v.round_ties_even() && v.abs() < 1_000_000.0 {
        return format!("{}", v as i64);
    }
    let mut s = format!("{v:.6}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\t' => out.push_str("&#x9;"),
            c => out.push(c),
        }
    }
    out
}

fn new_sync_id() -> String {
    LayerId::new().sync_id()
}

/// Rounds away float noise from the f32 model (e.g. 0.30000001 → 0.3) before formatting.
fn clean(v: f32) -> f64 {
    let d = v as f64;
    (d * 1e6).round() / 1e6
}

struct Node {
    attrs: Vec<(String, String)>,
    arrays: Vec<(String, Vec<String>)>,
    children: Vec<(String, Vec<Node>)>,
}

impl Node {
    fn new(attrs: Vec<(String, String)>) -> Self {
        Self { attrs, arrays: Vec::new(), children: Vec::new() }
    }

    fn write(&self, out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        out.push_str(&pad);
        out.push_str("<rdf:li>\n");
        out.push_str(&pad);
        out.push_str(" <rdf:Description");
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            out.push_str(&esc(v));
            out.push('"');
        }
        if self.arrays.is_empty() && self.children.is_empty() {
            out.push_str("/>\n");
        } else {
            out.push_str(">\n");
            for (name, values) in &self.arrays {
                out.push_str(&format!("{pad}  <{name}>\n{pad}   <rdf:Seq>\n"));
                for v in values {
                    out.push_str(&format!("{pad}    <rdf:li>{}</rdf:li>\n", esc(v)));
                }
                out.push_str(&format!("{pad}   </rdf:Seq>\n{pad}  </{name}>\n"));
            }
            for (name, nodes) in &self.children {
                out.push_str(&format!("{pad}  <{name}>\n{pad}   <rdf:Seq>\n"));
                for n in nodes {
                    n.write(out, indent + 4);
                }
                out.push_str(&format!("{pad}   </rdf:Seq>\n{pad}  </{name}>\n"));
            }
            out.push_str(&pad);
            out.push_str(" </rdf:Description>\n");
        }
        out.push_str(&pad);
        out.push_str("</rdf:li>\n");
    }
}

fn crs(name: &str, v: impl Into<String>) -> (String, String) {
    (format!("crs:{name}"), v.into())
}

fn aap(name: &str, v: impl Into<String>) -> (String, String) {
    (format!("aaphoto:{name}"), v.into())
}

/// SwiftUI `encodeDabs`.
pub fn encode_dabs(dabs: &[(f64, f64, f64, f64)]) -> Vec<String> {
    let mut out = Vec::new();
    let mut last_flow: Option<f64> = None;
    let mut last_hard = 0.0;
    for &(x, y, flow, hard) in dabs {
        if last_flow != Some(flow) {
            out.push(format!("f {flow:.4}"));
            last_flow = Some(flow);
        }
        if hard != last_hard {
            out.push(format!("h {hard:.4}"));
            last_hard = hard;
        }
        out.push(format!("d {x:.6} {y:.6}"));
    }
    out
}

fn brush_node(dabs: &[BrushDab], name: &str, inverted: bool, map: &CanvasMap) -> Node {
    let mut paints = Vec::new();
    let mut start = 0;
    for i in 1..=dabs.len() {
        let boundary = i == dabs.len()
            || dabs[i].stroke != dabs[start].stroke
            || dabs[i].erase != dabs[start].erase
            || (dabs[i].stroke == 0 && (dabs[i].radius - dabs[start].radius).abs() > 1e-6);
        if !boundary {
            continue;
        }
        let stroke = &dabs[start..i];
        start = i;
        let records: Vec<(f64, f64, f64, f64)> = stroke
            .iter()
            .map(|d| {
                let (x, y) = map.canvas_to_sensor((d.x as f64, d.y as f64));
                (x, y, clean(d.flow), clean(d.hardness))
            })
            .collect();
        let first = &stroke[0];
        let mut n = Node::new(vec![
            crs("What", "Mask/Paint"),
            crs("MaskActive", "true"),
            crs("MaskBlendMode", if first.erase { "1" } else { "0" }),
            crs("MaskInverted", "false"),
            crs("MaskSyncID", new_sync_id()),
            crs("MaskValue", acr_num(clean(first.density))),
            crs("Radius", acr_num((map.brush_radius_to_swift(first.radius as f64) * 1e6).round() / 1e6)),
            crs("Flow", acr_num(records[0].2)),
            crs("CenterWeight", acr_num(records[0].3)),
        ]);
        n.arrays.push(("crs:Dabs".to_string(), encode_dabs(&records)));
        paints.push(n);
    }
    let mut agg = Node::new(vec![
        crs("What", "Mask/Aggregate"),
        crs("MaskActive", "true"),
        crs("MaskBlendMode", "0"),
        crs("MaskInverted", if inverted { "true" } else { "false" }),
        crs("MaskName", name),
        crs("MaskSyncID", new_sync_id()),
        crs("MaskValue", "1"),
    ]);
    agg.children.push(("crs:Masks".to_string(), paints));
    agg
}

/// The display-frame ellipse of a radial/box layer, in SwiftUI's stored encoding.
fn ellipse_node(layer: &MaskLayer, index: usize, map: &CanvasMap) -> Node {
    let canvas = Ellipse {
        cx: layer.cx as f64,
        cy: layer.cy as f64,
        ax: layer.rx as f64,
        ay: layer.ry as f64,
        rot: layer.rotation as f64,
    };
    let display = canonical_ellipse(map.ellipse_to_display(canvas), map.display_aspect());
    let sensor = canonical_ellipse(
        orient_ellipse(display, inverse_orientation(map.orientation)),
        map.sensor_aspect,
    );
    let (rx, ry) = corner_radii(sensor.ax, sensor.ay, sensor.rot, map.sensor_aspect);
    let r6 = |v: f64| (v * 1e6).round() / 1e6;
    Node::new(vec![
        crs("What", "Mask/CircularGradient"),
        crs("Top", acr_num(r6(sensor.cy - ry))),
        crs("Left", acr_num(r6(sensor.cx - rx))),
        crs("Bottom", acr_num(r6(sensor.cy + ry))),
        crs("Right", acr_num(r6(sensor.cx + rx))),
        crs("Angle", acr_num(r6(sensor.rot))),
        crs("Feather", acr_num(r6(clean(layer.feather) * 100.0))),
        crs("Midpoint", "50"),
        crs("Roundness", "0"),
        crs("Flipped", if layer.inverted { "false" } else { "true" }),
        crs("MaskActive", "true"),
        crs("MaskBlendMode", "0"),
        crs("MaskInverted", "false"),
        crs("MaskName", format!("Radial Gradient {}", index + 1)),
        crs("MaskSyncID", new_sync_id()),
        crs("MaskValue", "1"),
        crs("Version", "2"),
    ])
}

/// The AI matte of `layer` as SwiftUI stores it: the original PNG while the matte is unchanged,
/// else a new PNG rendered into the display frame.
fn ai_png(layer: &MaskLayer, map: &CanvasMap) -> Option<(Vec<u8>, u32, u32, u16)> {
    let alpha = layer.ai_mask.as_ref()?;
    if let Some(src) = layer.swift.as_ref().and_then(|s| s.ai.as_ref())
        && src.canvas_hash == alpha_hash(alpha)
    {
        return Some((src.png.clone(), src.width, src.height, src.orientation));
    }
    let long = (alpha.width.max(alpha.height) as f64).clamp(16.0, 1024.0);
    let aspect = map.display_aspect();
    let (w, h) = if aspect >= 1.0 { (long, (long / aspect).round().max(1.0)) } else { ((long * aspect).round().max(1.0), long) };
    let (w, h) = (w as u32, h as u32);
    let mut img = image::GrayImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let du = (x as f64 + 0.5) / w as f64;
            let dv = (y as f64 + 0.5) / h as f64;
            let (cu, cv) = map.display_to_canvas((du, dv));
            let v = if (0.0..=1.0).contains(&cu) && (0.0..=1.0).contains(&cv) {
                alpha.sample(cu as f32, cv as f32)
            } else {
                0.0
            };
            img.put_pixel(x, y, image::Luma([(v * 255.0).round().clamp(0.0, 255.0) as u8]));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some((out.into_inner(), w, h, map.orientation))
}

/// SwiftUI `encodeCorrectionFields` for a Rust layer.
fn correction_fields(layer: &MaskLayer) -> Vec<(String, String)> {
    let p = |v: f32| acr_num((v as f64 / 100.0 * 1e6).round() / 1e6);
    vec![
        crs("CorrectionActive", if layer.enabled { "true" } else { "false" }),
        crs("CorrectionAmount", acr_num(clean(layer.opacity))),
        crs("CorrectionName", layer.name.clone()),
        crs("CorrectionSyncID", layer.id.sync_id()),
        crs("What", "Correction"),
        crs("LocalExposure2012", acr_num((layer.exposure as f64 / 4.0 * 1e6).round() / 1e6)),
        crs("LocalContrast2012", p(layer.contrast.round())),
        crs("LocalHighlights2012", p(layer.highlights.round())),
        crs("LocalShadows2012", p(layer.shadows.round())),
        crs("LocalWhites2012", p(layer.whites.round())),
        crs("LocalBlacks2012", p(layer.blacks.round())),
        crs("LocalSaturation", p(layer.saturation.round())),
        crs("LocalVibrance", p(layer.vibrance.round())),
        crs("LocalTemperature", p(layer.temperature)),
        crs("LocalTint", p(layer.tint)),
        crs("LocalExposure", "0"),
        crs("LocalContrast", "0"),
        crs("LocalBrightness", "0"),
        crs("LocalClarity", "0"),
        crs("LocalClarity2012", p(layer.clarity.round())),
        crs("LocalSharpness", p(layer.sharpness.round().max(0.0))),
        crs("LocalLuminanceNoise", "0"),
        crs("LocalMoire", "0"),
        crs("LocalDefringe", "0"),
        crs("LocalDehaze", p(layer.dehaze.round())),
        crs("LocalTexture", "0"),
        crs("LocalHue", "0"),
        crs("LocalToningHue", "0"),
        crs("LocalToningSaturation", "0"),
    ]
}

/// SwiftUI `encodeMaskAppPrivateFields` for a Rust layer.
fn app_private_fields(layer: &MaskLayer, map: &CanvasMap) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let extra = layer.swift.as_deref();
    let ct = extra.and_then(|x| x.color_transform.as_ref());
    let is_lut = layer.kind == MaskKind::Lut;
    let full_frame = matches!(layer.kind, MaskKind::Global | MaskKind::Lut);
    if full_frame {
        out.push(aap("FullFrame", "True"));
    }
    if is_lut || ct.is_some_and(|c| c.is_cst()) {
        let mode = if is_lut { "lut" } else { "cst" };
        out.push(aap("ColorTransformMode", mode));
        if is_lut {
            // Embed the LUT the layer renders: the imported bytes while the path is the
            // cache file they were written to, else the file the user picked.
            let (name, data) = match (ct, layer.lut_path.as_deref()) {
                (Some(c), Some(p)) if c.lut_cache_path.as_deref() == Some(p) => (c.lut_name.clone(), c.lut_data.clone()),
                (_, Some(p)) => (
                    std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()),
                    std::fs::read(p).ok(),
                ),
                (Some(c), None) => (c.lut_name.clone(), c.lut_data.clone()),
                (None, None) => (None, None),
            };
            if let Some(n) = name.filter(|n| !n.is_empty()) {
                out.push(aap("LUTName", n));
            }
            if let Some(d) = data.filter(|d| !d.is_empty() && d.len() <= 8_000_000) {
                out.push(aap("LUTData", base64::engine::general_purpose::STANDARD.encode(d)));
            }
        } else if let Some(n) = ct.and_then(|c| c.lut_name.clone()).filter(|n| !n.is_empty()) {
            out.push(aap("LUTName", n));
        }
        out.push(aap("CSTInput", ct.and_then(|c| c.cst_input.clone()).unwrap_or_else(|| "linearSRGB".into())));
        out.push(aap("CSTOutput", ct.and_then(|c| c.cst_output.clone()).unwrap_or_else(|| "linearSRGB".into())));
    }
    if layer.kind == MaskKind::Box && layer.corner_radius < 0.999999 {
        out.push(aap("CornerRadius", acr_num(clean(layer.corner_radius.clamp(0.0, 1.0)))));
    }
    if layer.kind == MaskKind::AiMask
        && let Some((png, w, h, orientation)) = ai_png(layer, map)
        && png.len() <= 2_000_000
    {
        let refined = layer.ai_black_point > 0.000001 || layer.ai_white_point < 0.999999 || layer.ai_blur_radius > 0.000001;
        out.push(aap("AIMaskVersion", if refined { "2" } else { "1" }));
        out.push(aap("AIMaskWidth", w.to_string()));
        out.push(aap("AIMaskHeight", h.to_string()));
        out.push(aap("AIMaskOrientation", orientation.clamp(1, 8).to_string()));
        let target = extra
            .and_then(|x| x.ai.as_ref())
            .and_then(|a| a.target.clone())
            .filter(|t| {
                crate::ai_masking::AiMaskTarget::from_xmp_code(t)
                    .or(if t == "face" { Some(crate::ai_masking::AiMaskTarget::Person) } else { None })
                    == layer.ai_target
            })
            .or_else(|| layer.ai_target.map(|t| t.xmp_code().to_string()))
            .unwrap_or_else(|| "automatic".to_string());
        out.push(aap("AIMaskTarget", target));
        if layer.ai_black_point > 0.000001 {
            out.push(aap("AIMaskBlackPoint", acr_num(clean(layer.ai_black_point))));
        }
        if layer.ai_white_point < 0.999999 {
            out.push(aap("AIMaskWhitePoint", acr_num(clean(layer.ai_white_point))));
        }
        if layer.ai_blur_radius > 0.000001 {
            out.push(aap("AIMaskBlurRadius", acr_num(clean(layer.ai_blur_radius))));
        }
        let to_matte = |x: f32, y: f32| {
            let (u, v) = canvas_to_matte((x as f64, y as f64), orientation, map);
            (u.clamp(0.0, 1.0) as f32, v.clamp(0.0, 1.0) as f32)
        };
        if !layer.ai_points.is_empty() {
            let pts: Vec<crate::ai_masking::AiMaskPoint> = layer
                .ai_points
                .iter()
                .map(|p| {
                    let (x, y) = to_matte(p.x, p.y);
                    crate::ai_masking::AiMaskPoint { x, y, positive: p.positive }
                })
                .collect();
            out.push(aap("AIMaskPrompts", crate::ai_masking::AiMaskPoint::encode_xmp_list(&pts)));
        }
        if let Some(b) = layer.ai_box {
            let a = to_matte(b.x, b.y);
            let c = to_matte(b.x + b.width, b.y + b.height);
            if let Some(mb) = crate::ai_masking::AiMaskPromptBox::from_corners(a, c) {
                out.push(aap("AIMaskBox", mb.encode_xmp()));
            }
        }
        if layer.ai_selection_size != crate::ai_masking::AiMaskSelectionSize::Auto {
            out.push(aap("AIMaskSize", layer.ai_selection_size.xmp_code()));
        }
        out.push(aap("AIMaskPNG", base64::engine::general_purpose::STANDARD.encode(&png)));
    }
    if let Some(link) = layer.linked_mask_id.filter(|l| *l != layer.id) {
        out.push(aap("LinkedMaskID", link.to_string()));
    }
    if layer.has_lum_range() {
        let lo = layer.lum_range_min.clamp(0.0, 1.0);
        let hi = layer.lum_range_max.clamp(lo, 1.0);
        let sm = layer.lum_range_smoothness.clamp(0.0, 0.5);
        out.push(aap("LumRangeMin", acr_num(clean(lo))));
        out.push(aap("LumRangeMax", acr_num(clean(hi))));
        out.push(aap("LumRangeFeatherLow", acr_num(clean(layer.lum_feather_low.unwrap_or(sm).clamp(0.0, 0.5)))));
        out.push(aap("LumRangeFeatherHigh", acr_num(clean(layer.lum_feather_high.unwrap_or(sm).clamp(0.0, 0.5)))));
        if layer.lum_range_feather > 0.0001 {
            out.push(aap("LumRangeSpatialFeather", acr_num(clean(layer.lum_range_feather.clamp(0.0, 1.0)))));
        }
    }
    for (k, v) in anonymizer::xmp_fields(layer.anonymizer_settings().as_ref()) {
        out.push(aap(k, v));
    }
    out
}

/// One correction `rdf:li` in SwiftUI's encoding.
pub fn encode_correction(layer: &MaskLayer, all: &[MaskLayer], index: usize, map: &CanvasMap) -> String {
    // Linked masks render their source's shape: write it, as SwiftUI's `resolvedMaskShape` does.
    let shape = layer.resolved_geometry(all);
    let mut attrs = correction_fields(layer);
    let mut shaped = layer.clone();
    shaped.kind = shape.kind;
    shaped.dabs = shape.dabs.clone();
    (shaped.cx, shaped.cy, shaped.rx, shaped.ry, shaped.rotation) = (shape.cx, shape.cy, shape.rx, shape.ry, shape.rotation);
    (shaped.x0, shaped.y0, shaped.x1, shaped.y1) = (shape.x0, shape.y0, shape.x1, shape.y1);
    (shaped.feather, shaped.corner_radius) = (shape.feather, shape.corner_radius);
    if layer.linked_mask_id.is_some() {
        shaped.ai_mask = shape.ai_mask.clone();
        shaped.swift = shape.swift.clone();
    }
    if matches!(layer.kind, MaskKind::Global | MaskKind::Lut) {
        shaped.kind = layer.kind;
    }
    attrs.extend(app_private_fields(&shaped, map));
    let mask_node = match shaped.kind {
        MaskKind::AiMask if shaped.ai_mask.is_some() && !shaped.dabs.is_empty() => {
            brush_node(&shaped.dabs, &layer.name, layer.inverted, map)
        }
        MaskKind::AiMask => Node::new(vec![
            aap("What", "Mask/AISelection"),
            aap("Inverted", if layer.inverted { "True" } else { "False" }),
            aap("Version", "1"),
        ]),
        MaskKind::Brush => brush_node(&shaped.dabs, &layer.name, layer.inverted, map),
        MaskKind::Linear => {
            let (fx, fy) = map.canvas_to_sensor((shaped.x0 as f64, shaped.y0 as f64));
            let (zx, zy) = map.canvas_to_sensor((shaped.x1 as f64, shaped.y1 as f64));
            let r6 = |v: f64| (v * 1e6).round() / 1e6;
            Node::new(vec![
                crs("What", "Mask/Gradient"),
                crs("FullX", acr_num(r6(fx))),
                crs("FullY", acr_num(r6(fy))),
                crs("ZeroX", acr_num(r6(zx))),
                crs("ZeroY", acr_num(r6(zy))),
                crs("MaskActive", "true"),
                crs("MaskBlendMode", "0"),
                crs("MaskInverted", if layer.inverted { "true" } else { "false" }),
                crs("MaskName", format!("Linear Gradient {}", index + 1)),
                crs("MaskSyncID", new_sync_id()),
                crs("MaskValue", "1"),
            ])
        }
        // Full-frame layers keep their ellipse as ACR's fallback shape, as SwiftUI does.
        MaskKind::Radial | MaskKind::Box | MaskKind::Global | MaskKind::Lut => ellipse_node(&shaped, index, map),
    };
    let mut corr = Node::new(attrs);
    corr.children.push(("crs:CorrectionMasks".to_string(), vec![mask_node]));
    let mut out = String::new();
    corr.write(&mut out, 4);
    out
}

/// The modeled corrections of `existing` by layer id, and the raw XML of the others.
fn existing_corrections<'a>(existing: &'a LayerPacket, map: &CanvasMap) -> (Vec<(LayerId, &'a str)>, Vec<&'a str>) {
    let imported = import_layers_mode(existing, map, true);
    let preserved: std::collections::HashSet<&str> = imported.preserved.iter().map(String::as_str).collect();
    let mut modeled = Vec::new();
    let mut others = Vec::new();
    let mut ids = imported.layers.iter().map(|l| l.id);
    for item in &existing.corrections {
        if preserved.contains(item.raw.as_str()) {
            others.push(item.raw.as_str());
        } else if let Some(id) = ids.next() {
            modeled.push((id, item.raw.as_str()));
        }
    }
    (modeled, others)
}

fn push_raw(body: &mut String, raw: &str) {
    body.push_str("    ");
    body.push_str(raw.trim());
    body.push('\n');
}

/// The `crs:MaskGroupBasedCorrections` element (or empty) for `e`.
///
/// A layer unchanged since `basis` (with the canvas mapped as then, `same_canvas`) is
/// re-emitted as the packet's own XML; corrections this app can't model, and modeled ones
/// another app added since `basis`, are kept after the layers.
pub fn corrections_xml(
    e: &EditSettings,
    basis: Option<&EditSettings>,
    existing: &LayerPacket,
    map: &CanvasMap,
    same_canvas: bool,
) -> String {
    let (modeled, others) = existing_corrections(existing, map);
    let in_basis = |id: LayerId| basis.is_some_and(|b| b.layers.iter().any(|l| l.id == id));
    let added_elsewhere: Vec<&str> = modeled
        .iter()
        .filter(|(id, _)| basis.is_some() && !in_basis(*id) && !e.layers.iter().any(|l| l.id == *id))
        .map(|(_, raw)| *raw)
        .collect();
    if e.layers.is_empty() && others.is_empty() && added_elsewhere.is_empty() {
        return String::new();
    }
    let mut body = String::new();
    for (i, layer) in e.layers.iter().enumerate() {
        let unchanged = same_canvas
            && basis
                .and_then(|b| b.layers.iter().find(|l| l.id == layer.id))
                .is_some_and(|b| b == layer);
        match modeled.iter().find(|(id, _)| *id == layer.id).filter(|_| unchanged) {
            Some((_, raw)) => push_raw(&mut body, raw),
            None => body.push_str(&encode_correction(layer, &e.layers, i, map)),
        }
    }
    for raw in added_elsewhere.into_iter().chain(others) {
        push_raw(&mut body, raw);
    }
    format!("   <crs:MaskGroupBasedCorrections>\n    <rdf:Seq>\n{body}    </rdf:Seq>\n   </crs:MaskGroupBasedCorrections>\n")
}

/// The `aaphoto:WatermarkLayers` element (or empty) for `e`'s library watermarks, with the
/// same reuse and merge rules as [`corrections_xml`].
pub fn watermarks_xml(e: &EditSettings, basis: Option<&EditSettings>, existing: &LayerPacket, orientation: u16) -> String {
    let mut parsed: Vec<(LayerId, &str)> = Vec::new();
    let mut others: Vec<&str> = Vec::new();
    for (i, item) in existing.watermarks.iter().enumerate() {
        match crate::swift_watermarks::parse_watermark(item, i, orientation) {
            Some(w) => parsed.push((w.id, item.raw.as_str())),
            None => others.push(item.raw.as_str()),
        }
    }
    let in_basis = |id: LayerId| basis.is_some_and(|b| b.watermarks.iter().any(|w| w.id == id));
    let lib: Vec<&crate::edits::WatermarkLayer> = e.watermarks.iter().filter(|w| w.library.is_some()).collect();
    let mut body = String::new();
    for w in &lib {
        let unchanged = basis
            .and_then(|b| b.watermarks.iter().find(|x| x.id == w.id))
            .is_some_and(|b| b == *w);
        match parsed.iter().find(|(id, _)| *id == w.id).filter(|_| unchanged) {
            Some((_, raw)) => {
                body.push_str("     ");
                body.push_str(raw.trim());
                body.push('\n');
            }
            None => body.push_str(&crate::swift_watermarks::encode_watermark(w, orientation).unwrap_or_default()),
        }
    }
    for raw in parsed
        .iter()
        .filter(|(id, _)| basis.is_some() && !in_basis(*id) && !lib.iter().any(|w| w.id == *id))
        .map(|(_, raw)| *raw)
        .chain(others)
    {
        body.push_str("     ");
        body.push_str(raw.trim());
        body.push('\n');
    }
    if body.is_empty() {
        return String::new();
    }
    format!("   <aaphoto:WatermarkLayers>\n    <rdf:Bag>\n{body}    </rdf:Bag>\n   </aaphoto:WatermarkLayers>\n")
}

/// SwiftUI's layer chain of one packet, in this app's model.
pub struct ImportedChain {
    pub layers: Vec<MaskLayer>,
    pub watermarks: Vec<crate::edits::WatermarkLayer>,
    pub order: Vec<LayerRef>,
    pub preserved_corrections: usize,
    pub preserved_watermarks: usize,
}

/// Imports `packet` for settings `e` (whose turns, flips and straighten place the canvas).
/// `geom` `None` uses a stand-in geometry until the image size is known.
pub fn import_chain(packet: &LayerPacket, geom: Option<DevelopGeometry>, e: &EditSettings) -> ImportedChain {
    let real = geom.is_some();
    let map = CanvasMap::new(geom.unwrap_or_else(CanvasMap::fallback_geometry), e);
    let imported = import_layers(packet, &map);
    let mut watermarks = Vec::new();
    let mut preserved_watermarks = 0;
    for (i, item) in packet.watermarks.iter().enumerate() {
        match crate::swift_watermarks::parse_watermark(item, i, map.orientation) {
            Some(mut w) => {
                if let Some(lib) = w.library.as_mut() {
                    lib.canvas_px = real.then_some((map.cw.round() as u32, map.ch.round() as u32));
                }
                if !watermarks.iter().any(|x: &crate::edits::WatermarkLayer| x.id == w.id) {
                    watermarks.push(w);
                }
            }
            None => preserved_watermarks += 1,
        }
    }
    let order = if imported.order.is_empty() {
        Vec::new()
    } else {
        let masks: Vec<LayerId> = imported.layers.iter().map(|l| l.id).collect();
        let wms: Vec<LayerId> = watermarks.iter().map(|w| w.id).collect();
        sanitize_order(&imported.order, &masks, &wms)
    };
    ImportedChain {
        preserved_corrections: imported.preserved.len(),
        layers: imported.layers,
        watermarks,
        order,
        preserved_watermarks,
    }
}

/// `aaphoto:LayerOrder` (when library watermarks exist) as an element, else empty.
pub fn layer_order_xml(e: &EditSettings) -> String {
    if !e.watermarks.iter().any(|w| w.library.is_some()) {
        return String::new();
    }
    let mut out = String::from("   <aaphoto:LayerOrder>\n    <rdf:Bag>\n");
    for r in resolved_order(e) {
        out.push_str(&format!("     <rdf:li>{}</rdf:li>\n", esc(&order_token(&r))));
    }
    out.push_str("    </rdf:Bag>\n   </aaphoto:LayerOrder>\n");
    out
}

/// `aaphoto:GlobalLayerIndex` when it must be written (no library watermarks, index > 0).
pub fn global_layer_index(e: &EditSettings) -> Option<usize> {
    if e.layer_order.is_empty() || e.watermarks.iter().any(|w| w.library.is_some()) {
        return None;
    }
    let order = resolved_order(e);
    let gi = order.iter().position(|r| *r == LayerRef::Global)?;
    let n = order[..gi].iter().filter(|r| matches!(r, LayerRef::Mask(_))).count();
    (n > 0).then_some(n)
}

#[cfg(test)]
mod tests;
