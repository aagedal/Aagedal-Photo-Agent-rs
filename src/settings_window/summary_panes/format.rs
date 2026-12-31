//! Export & Publishing › Format (SwiftUI `SettingsView.formatTab`): SDR and HDR format,
//! quality and colour gamut, output resolution, edit versions and TIFF compression, under
//! SwiftUI's own keys. Below it, Rust's export codecs card (`render_tools_sync_tab`).

use super::*;
use crate::swift_defaults::{DefaultsValue, SwiftDefaults};
use crate::swift_settings::{
    ExportColorGamut, ExportFormatHdr, ExportFormatSdr, ExportResolutionLimit, SwiftRawEnum, keys,
};

/// SwiftUI `AdvancedExportConfiguration.minimumQuality`.
const MINIMUM_QUALITY: f64 = 0.10;
const DEFAULT_QUALITY: f64 = 0.92;

pub(super) const SDR_FORMATS: [(ExportFormatSdr, &str); 7] = [
    (ExportFormatSdr::Jpeg, "JPEG"),
    (ExportFormatSdr::Png, "PNG"),
    (ExportFormatSdr::Tiff, "TIFF"),
    (ExportFormatSdr::Heic, "HEIC"),
    (ExportFormatSdr::Avif, "AVIF (macOS)"),
    (ExportFormatSdr::AvifFfmpeg, "AVIF (FFmpeg)"),
    (ExportFormatSdr::Jxl, "JPEG XL"),
];

pub(super) const HDR_FORMATS: [(ExportFormatHdr, &str); 7] = [
    (ExportFormatHdr::JpegGainMap, "JPEG (HDR Gain Map)"),
    (ExportFormatHdr::Heic10Bit, "HEIC (10-bit)"),
    (ExportFormatHdr::Avif10Bit, "AVIF (macOS, 10-bit)"),
    (ExportFormatHdr::AvifFfmpeg10Bit, "AVIF (FFmpeg, 10-bit)"),
    (ExportFormatHdr::Jxl, "JPEG XL"),
    (ExportFormatHdr::Tiff16Bit, "TIFF (16-bit)"),
    (ExportFormatHdr::Png16Bit, "PNG (16-bit)"),
];

const GAMUTS: [(ExportColorGamut, &str); 4] = [
    (ExportColorGamut::Srgb, "sRGB"),
    (ExportColorGamut::DisplayP3, "Display P3"),
    (ExportColorGamut::Rec2020, "Rec. 2020"),
    (ExportColorGamut::AdobeRgb, "Adobe RGB"),
];

const RESOLUTIONS: [(ExportResolutionLimit, &str); 6] = [
    (ExportResolutionLimit::Original, "Original"),
    (ExportResolutionLimit::Pixels6000, "6,000 px"),
    (ExportResolutionLimit::Pixels4000, "4,000 px"),
    (ExportResolutionLimit::Pixels3000, "3,000 px"),
    (ExportResolutionLimit::Pixels2048, "2,048 px"),
    (ExportResolutionLimit::Pixels1600, "1,600 px"),
];

const EDIT_VERSIONS: [(&str, &str); 2] = [("mainOnly", "Main Version Only"), ("allVersions", "All Edit Versions")];
const TIFF_COMPRESSIONS: [(&str, &str); 3] = [("none", "None"), ("lzw", "LZW"), ("zip", "ZIP")];

fn sdr_description(f: ExportFormatSdr) -> &'static str {
    match f {
        ExportFormatSdr::Jpeg => tr!("Widely compatible, lossy compression. Best for photos shared online."),
        ExportFormatSdr::Png => tr!("Lossless compression. Larger files, best for graphics or when quality is critical."),
        ExportFormatSdr::Tiff => tr!("Uncompressed or lossless. Very large files, used in print workflows."),
        ExportFormatSdr::Heic => tr!("Modern Apple format with excellent compression. May not be compatible with all software."),
        ExportFormatSdr::Avif => tr!("Native macOS AVIF encoding with embedded color-profile support."),
        ExportFormatSdr::AvifFfmpeg => tr!("AVIF encoded with FFmpeg and libaom for improved compression efficiency."),
        ExportFormatSdr::Jxl => tr!("JPEG XL — excellent quality and compression. Very limited software support currently."),
    }
}

fn hdr_description(f: ExportFormatHdr) -> &'static str {
    match f {
        ExportFormatHdr::JpegGainMap => tr!("Adaptive HDR JPEG with an SDR-compatible base image and an ISO HDR gain map. Best compatibility with JPEG workflows."),
        ExportFormatHdr::Heic10Bit => tr!("10-bit HEIC preserves HDR data with good compression. Best Apple ecosystem compatibility."),
        ExportFormatHdr::Avif10Bit => tr!("Native macOS 10-bit AVIF with embedded HDR color information."),
        ExportFormatHdr::AvifFfmpeg10Bit => tr!("10-bit HLG AVIF encoded with FFmpeg and libaom."),
        ExportFormatHdr::Jxl => tr!("JPEG XL supports HDR natively with excellent quality. Very limited software support."),
        ExportFormatHdr::Tiff16Bit => tr!("16-bit TIFF preserves full dynamic range. Very large files, best for archival."),
        ExportFormatHdr::Png16Bit => tr!("16-bit PNG preserves full dynamic range. Large files, lossless."),
    }
}

fn gamut_description(g: ExportColorGamut) -> &'static str {
    match g {
        ExportColorGamut::Srgb => tr!("Standard gamut for web and most displays. Widest compatibility."),
        ExportColorGamut::DisplayP3 => tr!("Wider gamut used by modern Apple displays. 25% more colors than sRGB."),
        ExportColorGamut::Rec2020 => tr!("Ultra-wide gamut for HDR and cinema workflows. Limited display support."),
        ExportColorGamut::AdobeRgb => tr!("Wide gamut for print and photography workflows. Common in Adobe software."),
    }
}

fn label_of<T: PartialEq + Copy>(options: &[(T, &'static str)], value: T) -> &'static str {
    options.iter().find(|(v, _)| *v == value).map(|(_, l)| *l).unwrap_or("")
}

pub(super) fn sdr_supports_quality(f: ExportFormatSdr) -> bool {
    !matches!(f, ExportFormatSdr::Png | ExportFormatSdr::Tiff)
}

pub(super) fn hdr_supports_quality(f: ExportFormatHdr) -> bool {
    !matches!(f, ExportFormatHdr::Tiff16Bit | ExportFormatHdr::Png16Bit)
}

/// SwiftUI `ExportFormatHDR.effectiveGamut(for:)`.
pub(super) fn hdr_effective_gamut(f: ExportFormatHdr, requested: ExportColorGamut) -> ExportColorGamut {
    match (f, requested) {
        (_, ExportColorGamut::DisplayP3 | ExportColorGamut::Rec2020) => requested,
        (ExportFormatHdr::JpegGainMap | ExportFormatHdr::Tiff16Bit, ExportColorGamut::Srgb) => {
            ExportColorGamut::Srgb
        }
        _ => ExportColorGamut::DisplayP3,
    }
}

/// SwiftUI's export format preferences (`SettingsViewModel` export block).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ExportFormatPrefs {
    pub sdr: ExportFormatSdr,
    pub hdr: ExportFormatHdr,
    pub quality_sdr: f64,
    pub quality_hdr: f64,
    pub gamut_sdr: ExportColorGamut,
    pub gamut_hdr: ExportColorGamut,
    pub resolution: ExportResolutionLimit,
    pub edit_versions: &'static str,
    pub tiff_compression: &'static str,
}

fn raw_enum<E: SwiftRawEnum>(d: &SwiftDefaults, key: &str, fallback: E) -> E {
    d.string(key).and_then(|s| E::from_raw(&s)).unwrap_or(fallback)
}

fn quality(d: &SwiftDefaults, key: &str) -> f64 {
    d.float(key).unwrap_or(DEFAULT_QUALITY).clamp(MINIMUM_QUALITY, 1.0)
}

fn one_of(d: &SwiftDefaults, key: &str, options: &[(&'static str, &'static str)], fallback: &'static str) -> &'static str {
    let stored = d.string(key);
    options
        .iter()
        .map(|(raw, _)| *raw)
        .find(|raw| stored.as_deref() == Some(*raw))
        .unwrap_or(fallback)
}

impl ExportFormatPrefs {
    pub fn load(d: &SwiftDefaults) -> Self {
        Self {
            sdr: raw_enum(d, keys::EXPORT_FORMAT_SDR, ExportFormatSdr::Jpeg),
            hdr: raw_enum(d, keys::EXPORT_FORMAT_HDR, ExportFormatHdr::Jxl),
            quality_sdr: quality(d, keys::EXPORT_QUALITY_SDR),
            quality_hdr: quality(d, keys::EXPORT_QUALITY_HDR),
            gamut_sdr: raw_enum(d, keys::EXPORT_COLOR_GAMUT_SDR, ExportColorGamut::Srgb),
            gamut_hdr: raw_enum(d, keys::EXPORT_COLOR_GAMUT_HDR, ExportColorGamut::DisplayP3),
            resolution: raw_enum(d, keys::EXPORT_RESOLUTION_LIMIT, ExportResolutionLimit::Original),
            edit_versions: one_of(d, keys::EXPORT_EDIT_VERSIONS_MODE, &EDIT_VERSIONS, "allVersions"),
            tiff_compression: one_of(d, keys::EXPORT_TIFF_COMPRESSION, &TIFF_COMPRESSIONS, "lzw"),
        }
    }
}

/// A quality step as SwiftUI stores it (0.10–1.0, two decimals).
pub(super) fn stored_quality(q: f64) -> DefaultsValue {
    DefaultsValue::Float(((q.clamp(MINIMUM_QUALITY, 1.0)) * 100.0).round() / 100.0)
}

impl SettingsWindow {
    fn set_export_pref(&mut self, key: &'static str, value: DefaultsValue, cx: &mut Context<Self>) {
        self.write_swift_pref(key, value);
        self.export_prefs_changed(cx);
    }

    fn set_export_raw(&mut self, key: &'static str, raw: &str, cx: &mut Context<Self>) {
        self.set_export_pref(key, DefaultsValue::String(raw.to_string()), cx);
    }

    fn quality_stepper(
        id: &'static str,
        key: &'static str,
        value: f64,
        cx: &mut Context<Self>,
    ) -> Div {
        Self::stepper(
            id,
            format!("{}%", (value * 100.0).round() as i64),
            value,
            (MINIMUM_QUALITY, 1.0),
            0.01,
            0.10,
            move |win, q, cx| win.set_export_pref(key, stored_quality(q), cx),
            cx,
        )
    }

    pub(in crate::settings_window) fn render_format_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = ExportFormatPrefs::load(crate::swift_defaults::shared());

        let mut sdr = Self::card_body()
            .child(Self::form_row(
                tr!("Default Format"),
                Self::choice_chips("fmt-sdr", &SDR_FORMATS, p.sdr, |w, v, cx| w.set_export_raw(keys::EXPORT_FORMAT_SDR, v.raw(), cx), cx),
            ))
            .child(Self::pane_caption(sdr_description(p.sdr)));
        if p.sdr == ExportFormatSdr::Heic {
            sdr = sdr.child(Self::pane_warning(
                tr!("This app can't write HEIC. Its “Photo Agent defaults” export preset keeps its previous format until you choose another one here."),
            ));
        }
        if sdr_supports_quality(p.sdr) {
            sdr = sdr.child(Self::form_row(
                tr!("Quality"),
                Self::quality_stepper("fmt-q-sdr", keys::EXPORT_QUALITY_SDR, p.quality_sdr, cx),
            ));
        }
        sdr = sdr
            .child(Self::form_row(
                tr!("Color Gamut"),
                Self::choice_chips("fmt-gamut-sdr", &GAMUTS, p.gamut_sdr, |w, v, cx| w.set_export_raw(keys::EXPORT_COLOR_GAMUT_SDR, v.raw(), cx), cx),
            ))
            .child(Self::pane_caption(gamut_description(p.gamut_sdr)));

        let mut hdr = Self::card_body()
            .child(Self::form_row(
                tr!("Default Format"),
                Self::choice_chips("fmt-hdr", &HDR_FORMATS, p.hdr, |w, v, cx| w.set_export_raw(keys::EXPORT_FORMAT_HDR, v.raw(), cx), cx),
            ))
            .child(Self::pane_caption(hdr_description(p.hdr)))
            .child(Self::pane_caption(tr!("HDR brightness may vary across viewers due to inconsistent HDR support.")));
        if hdr_supports_quality(p.hdr) {
            hdr = hdr.child(Self::form_row(
                tr!("Quality"),
                Self::quality_stepper("fmt-q-hdr", keys::EXPORT_QUALITY_HDR, p.quality_hdr, cx),
            ));
        }
        hdr = hdr
            .child(Self::form_row(
                tr!("Color Gamut"),
                Self::choice_chips("fmt-gamut-hdr", &GAMUTS, p.gamut_hdr, |w, v, cx| w.set_export_raw(keys::EXPORT_COLOR_GAMUT_HDR, v.raw(), cx), cx),
            ))
            .child(Self::pane_caption(gamut_description(p.gamut_hdr)));
        let effective = hdr_effective_gamut(p.hdr, p.gamut_hdr);
        if effective != p.gamut_hdr {
            hdr = hdr.child(Self::pane_caption(tr!(
                "ⓘ %1$@ has no %2$@ HDR variant; it is saved as %3$@.",
                tr(label_of(&HDR_FORMATS, p.hdr)),
                tr(label_of(&GAMUTS, p.gamut_hdr)),
                tr(label_of(&GAMUTS, effective))
            )));
        }
        hdr = hdr.child(Self::pane_caption(
            tr!("Photo Agent uses the HDR format for HDR renders. This app exports HDR through each export preset's own settings."),
        ));

        let resolution = Self::card_body()
            .child(Self::form_row(
                tr!("Maximum Long Edge"),
                Self::choice_chips("fmt-res", &RESOLUTIONS, p.resolution, |w, v, cx| w.set_export_raw(keys::EXPORT_RESOLUTION_LIMIT, v.raw(), cx), cx),
            ))
            .child(Self::pane_caption(
                tr!("Applies to Export, Develop Save and signed renders. Save As and FTP uploads keep the full resolution. The aspect ratio is preserved, and smaller images are never enlarged."),
            ));

        let versions = Self::card_body()
            .child(Self::form_row(
                tr!("Export Versions"),
                Self::choice_chips("fmt-versions", &EDIT_VERSIONS, p.edit_versions, |w, v, cx| w.set_export_raw(keys::EXPORT_EDIT_VERSIONS_MODE, v, cx), cx),
            ))
            .child(Self::pane_caption(if p.edit_versions == "mainOnly" {
                tr!("Exports only the main edit (or default version if one is set) for each photo.")
            } else {
                tr!("Exports the main edit plus every named version, adding each version's name to its filename.")
            }));

        let synced = [
            keys::EXPORT_FORMAT_SDR,
            keys::EXPORT_FORMAT_HDR,
            keys::EXPORT_QUALITY_SDR,
            keys::EXPORT_QUALITY_HDR,
            keys::EXPORT_COLOR_GAMUT_SDR,
            keys::EXPORT_COLOR_GAMUT_HDR,
            keys::EXPORT_RESOLUTION_LIMIT,
            keys::EXPORT_EDIT_VERSIONS_MODE,
            keys::EXPORT_TIFF_COMPRESSION,
        ];
        let mut stack = Self::pane_stack()
            .child(self.render_synced_group_card(tr!("SDR Format"), &synced).child(sdr))
            .child(self.render_group_card(tr!("HDR Format")).child(hdr))
            .child(self.render_group_card(tr!("Output Resolution")).child(resolution))
            .child(self.render_group_card(tr!("Edit Versions")).child(versions));
        if p.sdr == ExportFormatSdr::Tiff || p.hdr == ExportFormatHdr::Tiff16Bit {
            stack = stack.child(
                self.render_group_card(tr!("TIFF Options")).child(
                    Self::card_body()
                        .child(Self::form_row(
                            tr!("Compression"),
                            Self::choice_chips("fmt-tiff", &TIFF_COMPRESSIONS, p.tiff_compression, |w, v, cx| w.set_export_raw(keys::EXPORT_TIFF_COMPRESSION, v, cx), cx),
                        ))
                        .child(Self::pane_caption(match p.tiff_compression {
                            "none" => tr!("No compression. Largest files, fastest processing."),
                            "zip" => tr!("Lossless ZIP/Deflate compression. Slightly better compression than LZW."),
                            _ => tr!("Lossless LZW compression. Good balance of size and compatibility."),
                        })),
                ),
            );
        }
        stack
            .child(
                Self::pane_caption(
                    tr!("Shared with Photo Agent. This app's “Photo Agent defaults” export preset follows these settings; other export presets keep their own."),
                ),
            )
            .child(Self::button_row().child(
                Self::pane_button("format-open-export", tr!("Edit Export Presets…"))
                    .on_click(cx.listener(|win, _, _, cx| win.open_export_drawer(cx))),
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_labels_are_translated() {
        let labels = SDR_FORMATS
            .iter()
            .map(|(_, l)| *l)
            .chain(HDR_FORMATS.iter().map(|(_, l)| *l))
            .chain(GAMUTS.iter().map(|(_, l)| *l))
            .chain(RESOLUTIONS.iter().map(|(_, l)| *l))
            .chain(EDIT_VERSIONS.iter().map(|(_, l)| *l))
            .chain(TIFF_COMPRESSIONS.iter().map(|(_, l)| *l));
        super::super::assert_labels_translated(
            labels,
            &[
                "PNG", "HEIC", "AVIF (macOS)", "AVIF (FFmpeg)", "JPEG XL", "sRGB", "Display P3",
                "Rec. 2020", "Adobe RGB", "6,000 px", "4,000 px", "3,000 px", "2,048 px",
                "1,600 px", "LZW", "ZIP",
            ],
        );
    }

    fn defaults() -> (SwiftDefaults, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("apa-format-pane-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        (SwiftDefaults::json_file(dir.join("defaults.json")), dir)
    }

    #[test]
    fn missing_keys_use_swiftui_defaults() {
        let (d, dir) = defaults();
        let p = ExportFormatPrefs::load(&d);
        assert_eq!(p.sdr, ExportFormatSdr::Jpeg);
        assert_eq!(p.hdr, ExportFormatHdr::Jxl);
        assert_eq!(p.quality_sdr, 0.92);
        assert_eq!(p.gamut_sdr, ExportColorGamut::Srgb);
        assert_eq!(p.gamut_hdr, ExportColorGamut::DisplayP3);
        assert_eq!(p.resolution, ExportResolutionLimit::Original);
        assert_eq!(p.edit_versions, "allVersions");
        assert_eq!(p.tiff_compression, "lzw");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stored_values_round_trip_and_quality_is_clamped() {
        let (d, dir) = defaults();
        d.set_string(keys::EXPORT_FORMAT_HDR, "heic10bit").unwrap();
        d.set_string(keys::EXPORT_TIFF_COMPRESSION, "zip").unwrap();
        d.set_float(keys::EXPORT_QUALITY_SDR, 0.01).unwrap();
        d.set(keys::EXPORT_QUALITY_HDR, Some(stored_quality(0.8549))).unwrap();
        d.set_string(keys::EXPORT_EDIT_VERSIONS_MODE, "bogus").unwrap();
        let p = ExportFormatPrefs::load(&d);
        assert_eq!(p.hdr, ExportFormatHdr::Heic10Bit);
        assert_eq!(p.tiff_compression, "zip");
        assert_eq!(p.quality_sdr, MINIMUM_QUALITY);
        assert_eq!(p.quality_hdr, 0.85);
        assert_eq!(p.edit_versions, "allVersions");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hdr_gamut_fallback_matches_swiftui() {
        use ExportColorGamut::*;
        assert_eq!(hdr_effective_gamut(ExportFormatHdr::Jxl, Srgb), DisplayP3);
        assert_eq!(hdr_effective_gamut(ExportFormatHdr::JpegGainMap, Srgb), Srgb);
        assert_eq!(hdr_effective_gamut(ExportFormatHdr::Heic10Bit, AdobeRgb), DisplayP3);
        assert_eq!(hdr_effective_gamut(ExportFormatHdr::Heic10Bit, Rec2020), Rec2020);
        assert!(!sdr_supports_quality(ExportFormatSdr::Tiff));
        assert!(hdr_supports_quality(ExportFormatHdr::JpegGainMap));
    }
}
