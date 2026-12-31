//! What of a photo's develop layers this app renders differently from Photo Agent for Mac
//! (SwiftUI), or not at all, for the Develop inspector's badge and the export warning (D10a).
//!
//! Everything listed here is still kept and written back unchanged; only the rendering differs.

use crate::edits::{EditSettings, LayerRef, MaskKind, MaskLayer};

/// One photo's develop features this app can't show as SwiftUI does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NotRendered {
    /// SwiftUI color space transform layers: drawn as a plain full-frame layer.
    pub color_transforms: usize,
    /// LUT layers whose `.cube` data isn't available.
    pub missing_luts: usize,
    /// AI masks without a stored matte.
    pub empty_ai_masks: usize,
    /// Library watermarks whose asset isn't in the Watermarks library.
    pub missing_watermarks: usize,
    /// Masks SwiftUI applies before the global adjustments (drawn after them here).
    pub masks_before_global: usize,
    /// Library watermarks SwiftUI places under a mask (drawn on top here).
    pub watermarks_under_masks: usize,
    /// SwiftUI corrections and watermarks of kinds this app keeps but can't show.
    pub kept_masks: usize,
    pub kept_watermarks: usize,
    pub skin_tone: bool,
    pub sdr: bool,
}

/// True for a mask SwiftUI draws through a color space transform this app doesn't render.
pub fn is_color_transform(layer: &MaskLayer) -> bool {
    layer
        .swift
        .as_ref()
        .and_then(|s| s.color_transform.as_ref())
        .is_some_and(|c| c.is_cst())
}

/// A layer's reason for not rendering as in SwiftUI, for its tooltip.
pub fn layer_note(layer: &MaskLayer) -> Option<&'static str> {
    if is_color_transform(layer) {
        Some(tr!("Color space transform: not rendered here"))
    } else if layer.kind == MaskKind::Lut && !lut_available(layer) {
        Some(tr!("LUT file missing: not rendered"))
    } else if layer.kind == MaskKind::AiMask && layer.ai_mask.is_none() && layer.swift.is_some() {
        Some(tr!("AI mask has no stored matte: not rendered"))
    } else {
        None
    }
}

fn lut_available(layer: &MaskLayer) -> bool {
    layer
        .lut_path
        .as_deref()
        .is_some_and(|p| std::path::Path::new(p).is_file())
}

pub fn check(e: &EditSettings) -> NotRendered {
    let mut out = NotRendered::default();
    for layer in e.layers.iter().filter(|l| l.enabled) {
        if is_color_transform(layer) {
            out.color_transforms += 1;
        } else if layer.kind == MaskKind::Lut && !lut_available(layer) {
            out.missing_luts += 1;
        } else if layer.kind == MaskKind::AiMask && layer.ai_mask.is_none() && layer.swift.is_some()
        {
            out.empty_ai_masks += 1;
        }
    }
    out.missing_watermarks = crate::swift_watermarks::unrenderable_watermarks(&e.watermarks);
    if !e.layer_order.is_empty() {
        let order = crate::swift_layers::resolved_order(e);
        let enabled_mask = |r: &LayerRef| match r {
            LayerRef::Mask(id) => e.layers.iter().any(|l| l.id == *id && l.enabled),
            _ => false,
        };
        let global = order.iter().position(|r| *r == LayerRef::Global).unwrap_or(0);
        out.masks_before_global = order[..global].iter().filter(|r| enabled_mask(r)).count();
        if let Some(last_mask) = order.iter().rposition(enabled_mask) {
            out.watermarks_under_masks = order[..last_mask]
                .iter()
                .filter(|r| match r {
                    LayerRef::Watermark(id) => e.watermarks.iter().any(|w| w.id == *id && w.enabled),
                    _ => false,
                })
                .count();
        }
    }
    if let Some(data) = e.xmp_provenance.data() {
        out.kept_masks = data.swift_only.mask_corrections;
        out.kept_watermarks = data.swift_only.watermark_layers;
        out.skin_tone = data.swift_only.skin_tone;
        out.sdr = data.swift_only.sdr;
    }
    out
}

/// `one` when `n` is 1, else `many` (a "%lld …" key) with `n` filled in.
fn count(n: usize, one: &str, many: String) -> String {
    if n == 1 { one.to_string() } else { many }
}

impl NotRendered {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Short items, e.g. "1 color space transform", "2 watermarks missing from the library".
    pub fn items(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if self.kept_masks > 0 {
            parts.push(count(
                self.kept_masks,
                tr!("1 mask of an unsupported kind"),
                tr!("%lld masks of unsupported kinds", self.kept_masks),
            ));
        }
        if self.color_transforms > 0 {
            parts.push(count(
                self.color_transforms,
                tr!("1 color space transform"),
                tr!("%lld color space transforms", self.color_transforms),
            ));
        }
        if self.missing_luts > 0 {
            parts.push(count(
                self.missing_luts,
                tr!("1 LUT layer without its LUT"),
                tr!("%lld LUT layers without their LUT", self.missing_luts),
            ));
        }
        if self.empty_ai_masks > 0 {
            parts.push(count(
                self.empty_ai_masks,
                tr!("1 AI mask without a matte"),
                tr!("%lld AI masks without a matte", self.empty_ai_masks),
            ));
        }
        if self.kept_watermarks > 0 {
            parts.push(count(
                self.kept_watermarks,
                tr!("1 unreadable watermark"),
                tr!("%lld unreadable watermarks", self.kept_watermarks),
            ));
        }
        if self.missing_watermarks > 0 {
            parts.push(count(
                self.missing_watermarks,
                tr!("1 watermark missing from the library"),
                tr!("%lld watermarks missing from the library", self.missing_watermarks),
            ));
        }
        if self.masks_before_global > 0 {
            parts.push(count(
                self.masks_before_global,
                tr!("1 mask ordered below the global adjustments"),
                tr!("%lld masks ordered below the global adjustments", self.masks_before_global),
            ));
        }
        if self.watermarks_under_masks > 0 {
            parts.push(count(
                self.watermarks_under_masks,
                tr!("1 watermark ordered below a mask"),
                tr!("%lld watermarks ordered below a mask", self.watermarks_under_masks),
            ));
        }
        if self.skin_tone {
            parts.push(tr!("Skin Tone color").to_string());
        }
        if self.sdr {
            parts.push(tr!("SDR rendition").to_string());
        }
        parts
    }

    /// The Develop inspector's notice.
    pub fn notice(&self) -> Option<String> {
        let items = self.items();
        (!items.is_empty()).then(|| {
            tr!(
                "Edited in Photo Agent for Mac. Shown differently here: %@ (all kept when saving)",
                items.join(tr!(", "))
            )
        })
    }
}

/// Export warning across the photos being exported: they render here without these.
#[derive(Debug, Clone, Default)]
pub struct ExportFidelityReport {
    pub photos: usize,
    pub items: Vec<String>,
}

impl ExportFidelityReport {
    pub fn has_warnings(&self) -> bool {
        self.photos > 0
    }

    pub fn summary_line(&self) -> String {
        let items = self.items.join(tr!(", "));
        if self.photos == 1 {
            tr!("1 photo will export without layers this app can't render: %@", items)
        } else {
            tr!("%lld photos will export without layers this app can't render: %@", self.photos, items)
        }
    }
}

pub fn export_report<'a>(edits: impl IntoIterator<Item = &'a EditSettings>) -> ExportFidelityReport {
    let mut report = ExportFidelityReport::default();
    let mut total = NotRendered::default();
    for e in edits {
        let n = check(e);
        if n.is_empty() {
            continue;
        }
        report.photos += 1;
        total.kept_masks += n.kept_masks;
        total.color_transforms += n.color_transforms;
        total.missing_luts += n.missing_luts;
        total.empty_ai_masks += n.empty_ai_masks;
        total.kept_watermarks += n.kept_watermarks;
        total.missing_watermarks += n.missing_watermarks;
        total.masks_before_global += n.masks_before_global;
        total.watermarks_under_masks += n.watermarks_under_masks;
        total.skin_tone |= n.skin_tone;
        total.sdr |= n.sdr;
    }
    report.items = total.items();
    report
}

/// The Develop inspector's notice for `e`: what renders differently from SwiftUI, plus Rust-only
/// features that sit next to a SwiftUI counterpart.
pub fn develop_notice(e: &EditSettings) -> Option<String> {
    let conflicts = e
        .xmp_provenance
        .data()
        .map(|d| d.conflicts.clone())
        .unwrap_or_default();
    let mut text = check(e).notice();
    if !conflicts.is_empty() {
        let names: Vec<&str> = conflicts.iter().map(|c| crate::l10n::tr(c)).collect();
        let extra = tr!("Also has this app's %@", names.join(tr!(", ")));
        text = Some(match text {
            Some(t) => tr!("%1$@. %2$@", t, extra),
            None => extra,
        });
    }
    text
}
