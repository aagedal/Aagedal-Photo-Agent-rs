pub mod cr3;
pub mod exif;
pub mod iptc;
pub mod jpeg;
pub mod model;
pub mod png;
pub mod xmp;

pub use model::{
    ColorLabel, CreatorContactInfo, DigitalSourceType, LocationInfo, MetadataBundle, PhotoMetadata,
    TechnicalMeta,
};

use crate::decoder::is_raw_path;
use crate::edits::EditSettings;
use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use rawler::decoders::RawDecodeParams;
use rawler::rawsource::RawSource;
use std::path::{Path, PathBuf};

/// Standard XMP sidecar path (`photo.CR3` -> `photo.xmp`).
pub fn sidecar_xmp_path(photo_path: &Path) -> PathBuf {
    photo_path.with_extension("xmp")
}

/// Alternate XMP sidecar path (`photo.CR3` -> `photo.CR3.xmp`, used by some Linux/darktable workflows).
pub fn alt_sidecar_xmp_path(photo_path: &Path) -> PathBuf {
    let mut os = photo_path.as_os_str().to_os_string();
    os.push(".xmp");
    PathBuf::from(os)
}

/// Read complete metadata (IPTC/XMP + technical EXIF + non-destructive edits) for any supported photo.
///
/// Precedence:
/// 1. Embedded EXIF/IPTC/XMP inside JPEG, PNG, or RAW container
/// 2. External `.xmp` sidecar (`photo.xmp` or `photo.ext.xmp`), overriding embedded descriptive metadata
/// 3. Legacy `.edits.json` sidecar if no `apa:` edits were found in XMP
pub fn read_metadata(path: &Path) -> MetadataBundle {
    let mut bundle = MetadataBundle::default();

    // File-level metadata (size & mtime)
    if let Ok(fs_meta) = std::fs::metadata(path) {
        bundle.technical.file_size_bytes = fs_meta.len();
        if let Ok(mtime) = fs_meta.modified() {
            let dt: DateTime<Local> = mtime.into();
            bundle.technical.modified = Some(dt.format("%Y-%m-%d %H:%M:%S%z").to_string());
        }
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "jpg" | "jpeg" => {
            if let Ok(parsed) = jpeg::read_jpeg_metadata(path) {
                let fs_size = bundle.technical.file_size_bytes;
                let fs_mod = bundle.technical.modified.clone();
                bundle = parsed;
                bundle.technical.file_size_bytes = fs_size;
                bundle.technical.modified = fs_mod;
            }
        }
        "png" => {
            if let Ok(parsed) = png::read_png_metadata(path) {
                let fs_size = bundle.technical.file_size_bytes;
                let fs_mod = bundle.technical.modified.clone();
                bundle = parsed;
                bundle.technical.file_size_bytes = fs_size;
                bundle.technical.modified = fs_mod;
            }
        }
        "tif" | "tiff" => {
            if let Ok(bytes) = std::fs::read(path)
                && let Some(tech) = exif::parse_tiff_exif(&bytes)
            {
                let fs_size = bundle.technical.file_size_bytes;
                let fs_mod = bundle.technical.modified.clone();
                bundle.technical = tech;
                bundle.technical.file_size_bytes = fs_size;
                bundle.technical.modified = fs_mod;
                if bundle.metadata.date_created.is_none() {
                    bundle.metadata.date_created = bundle.technical.captured.clone();
                }
            }
        }
        _ if is_raw_path(path) => {
            let fs_size = bundle.technical.file_size_bytes;
            let fs_mod = bundle.technical.modified.clone();
            if cr3::is_cr3_path(path)
                && let Some(parsed) = cr3::read_cr3_metadata(path)
            {
                bundle = parsed;
            } else if let Some(tech) = read_raw_technical(path) {
                bundle.technical = tech;
            }
            bundle.technical.file_size_bytes = fs_size;
            bundle.technical.modified = fs_mod;
            if bundle.metadata.date_created.is_none() {
                bundle.metadata.date_created = bundle.technical.captured.clone();
            }
        }
        _ => {}
    }

    // Read external `.xmp` sidecar if present
    let sidecar = [sidecar_xmp_path(path), alt_sidecar_xmp_path(path)]
        .into_iter()
        .find(|p| p.exists());

    if let Some(xmp_path) = sidecar
        && let Ok(xml) = std::fs::read_to_string(&xmp_path)
    {
        let parsed = xmp::parse_xmp(&xml);
        bundle.metadata.merge_from(&parsed.metadata);
        if parsed.edits.is_some() {
            bundle.edits = parsed.edits;
        }
        bundle.metadata.has_saved_metadata = bundle.metadata.has_descriptive_content();
    }

    // Legacy `.edits.json` fallback
    if bundle.edits.is_none() {
        bundle.edits = EditSettings::load_sidecar(path);
    }

    if bundle.metadata.gps_latitude.is_none() && bundle.technical.gps_latitude.is_some() {
        bundle.metadata.gps_latitude = bundle.technical.gps_latitude;
        bundle.metadata.gps_longitude = bundle.technical.gps_longitude;
    }

    bundle
}

/// Write IPTC + XMP metadata (and optional non-destructive edits) safely in pure Rust.
///
/// - **JPEG**: Losslessly embeds synchronized XMP (APP1) + IPTC-IIM UTF-8 (APP13 8BIM) directly
///   inside the JPEG without recompressing image pixels. If an `.xmp` sidecar already exists,
///   keeps it synchronized as well.
/// - **PNG**: Losslessly embeds XMP inside a PNG `iTXt` chunk (`XML:com.adobe.xmp`).
/// - **RAW / JXL / TIFF / other formats**: Writes a standard Adobe/Photo Mechanic compatible
///   `<stem>.xmp` sidecar file (never mutates proprietary RAW sensor data).
pub fn write_metadata(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "jpg" | "jpeg" => {
            jpeg::write_jpeg_metadata(path, meta, edits)?;
            // If user already had a sidecar next to the JPEG, keep it updated too (preserving unknown XMP)
            for sc in [sidecar_xmp_path(path), alt_sidecar_xmp_path(path)] {
                if sc.exists() {
                    let existing = std::fs::read_to_string(&sc).ok();
                    let xml = xmp::serialize_xmp_preserving(existing.as_deref(), meta, edits);
                    jpeg::atomic_write(&sc, xml.as_bytes())?;
                }
            }
            Ok("Embedded IPTC + XMP in JPEG".to_string())
        }
        "png" => {
            png::write_png_metadata(path, meta, edits)?;
            for sc in [sidecar_xmp_path(path), alt_sidecar_xmp_path(path)] {
                if sc.exists() {
                    let existing = std::fs::read_to_string(&sc).ok();
                    let xml = xmp::serialize_xmp_preserving(existing.as_deref(), meta, edits);
                    jpeg::atomic_write(&sc, xml.as_bytes())?;
                }
            }
            Ok("Embedded XMP in PNG".to_string())
        }
        _ => {
            // Respect existing `.ext.xmp` sidecar if present and standard `.xmp` isn't
            let standard = sidecar_xmp_path(path);
            let alt = alt_sidecar_xmp_path(path);
            let sidecar = if !standard.exists() && alt.exists() {
                alt
            } else {
                standard
            };
            let existing = std::fs::read_to_string(&sidecar).ok();
            let xml = xmp::serialize_xmp_preserving(existing.as_deref(), meta, edits);
            jpeg::atomic_write(&sidecar, xml.as_bytes())
                .with_context(|| format!("write XMP sidecar {}", sidecar.display()))?;
            Ok(format!(
                "Saved XMP sidecar ({})",
                sidecar
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("sidecar.xmp")
            ))
        }
    }
}

fn read_raw_technical(path: &Path) -> Option<TechnicalMeta> {
    let rawsource = RawSource::new(path).ok()?;
    let decoder = rawler::get_decoder(&rawsource).ok()?;
    let params = RawDecodeParams::default();
    let md = decoder.raw_metadata(&rawsource, &params).ok()?;

    let camera = match (md.make.trim(), md.model.trim()) {
        ("", "") => None,
        (make, model) if model.to_ascii_lowercase().starts_with(&make.to_ascii_lowercase()) => {
            Some(model.to_string())
        }
        (make, model) if !make.is_empty() && !model.is_empty() => Some(format!("{make} {model}")),
        (make, "") => Some(make.to_string()),
        ("", model) => Some(model.to_string()),
        _ => None,
    };

    let lens = md
        .lens
        .as_ref()
        .map(|l| l.lens_name.clone())
        .or_else(|| md.exif.lens_model.clone())
        .filter(|s| !s.trim().is_empty());

    let iso = md
        .exif
        .iso_speed_ratings
        .map(|v| v as u32)
        .or(md.exif.iso_speed)
        .or(md.exif.recommended_exposure_index);

    let shutter = md.exif.exposure_time.and_then(|r| {
        if r.d == 0 || r.n == 0 {
            return None;
        }
        let secs = r.n as f32 / r.d as f32;
        if secs >= 1.0 {
            Some(format!("{secs:.1} s"))
        } else {
            let denom = (1.0 / secs).round() as u32;
            Some(format!("1/{denom} s"))
        }
    });

    let aperture = md.exif.fnumber.and_then(|r| {
        if r.d == 0 || r.n == 0 {
            return None;
        }
        let fnum = r.n as f32 / r.d as f32;
        if fnum.fract().abs() < 0.05 {
            Some(format!("f/{fnum:.0}"))
        } else {
            Some(format!("f/{fnum:.1}"))
        }
    });

    let focal_length = md.exif.focal_length.and_then(|r| {
        if r.d == 0 || r.n == 0 {
            return None;
        }
        Some(format!("{:.0} mm", r.n as f32 / r.d as f32))
    });

    let captured = md
        .exif
        .date_time_original
        .clone()
        .or_else(|| md.exif.create_date.clone())
        .map(|raw| {
            let bytes = raw.as_bytes();
            if bytes.len() >= 10 && bytes[4] == b':' && bytes[7] == b':' {
                let mut out = raw.into_bytes();
                out[4] = b'-';
                out[7] = b'-';
                String::from_utf8(out).unwrap_or_default()
            } else {
                raw
            }
        });

    Some(TechnicalMeta {
        camera,
        serial_number: md.exif.serial_number.clone(),
        lens,
        captured,
        modified: None,
        focal_length,
        aperture,
        shutter,
        iso,
        white_balance: None,
        width: 0,
        height: 0,
        bit_depth: Some(16),
        color_space: Some("Linear RAW".to_string()),
        file_size_bytes: 0,
        orientation: md.exif.orientation.unwrap_or(1),
        gps_latitude: None,
        gps_longitude: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::EditSettings;

    fn sample_journalist_meta() -> PhotoMetadata {
        PhotoMetadata {
            title: "Press Briefing Oslo".to_string(),
            headline: "Statsministeren på Stortinget".to_string(),
            description: "2026-06-19 Oslo, Norge: Pressekonferanse med Åse Ødegård & Truls Aagedal."
                .to_string(),
            keywords: vec![
                "politikk".to_string(),
                "Oslo".to_string(),
                "Østlandet".to_string(),
            ],
            person_shown: vec!["Åse Ødegård".to_string(), "Jonathan".to_string()],
            creators: vec!["Truls Aagedal".to_string()],
            copyright: "Truls Aagedal / TV 2".to_string(),
            rights_usage_terms: "Editorial use only".to_string(),
            credit: "TV 2".to_string(),
            source: "Aagedal Photo Agent".to_string(),
            contact: CreatorContactInfo {
                city: "Oslo".to_string(),
                country: "Norway".to_string(),
                email: "photo@tv2.no".to_string(),
                ..Default::default()
            },
            location_created: LocationInfo {
                sublocation: "Stortinget".to_string(),
                city: "Oslo".to_string(),
                state: "Oslo".to_string(),
                country: "Norway".to_string(),
                country_code: "NOR".to_string(),
            },
            location_shown: LocationInfo {
                city: "Ålesund".to_string(),
                country: "Norway".to_string(),
                ..Default::default()
            },
            digital_source_type: DigitalSourceType::DigitalCapture,
            rating: 4,
            rejected: false,
            color_label: ColorLabel::Purple,
            gps_latitude: Some(59.9139),
            gps_longitude: Some(10.7522),
            date_created: Some("2026-06-19T14:30:00+02:00".to_string()),
            instructions: "Embargo until 18:00 CET".to_string(),
            job_id: "OSLO-2026-001".to_string(),
            caption_writer: "Truls Aagedal".to_string(),
            creator_job_title: "Staff Photographer".to_string(),
            event: "Parliament Press Briefing".to_string(),
            intellectual_genre: "Actuality".to_string(),
            scene: vec!["011200".to_string()],
            subject_code: vec!["11000000".to_string()],
            organisation_in_image: vec!["Stortinget".to_string()],
            web_statement: "https://aagedal.me/rights".to_string(),
            alt_text: "Press briefing outside Stortinget in Oslo".to_string(),
            has_saved_metadata: true,
        }
    }

    #[test]
    fn iptc_iim_utf8_roundtrip_preserves_nordic_characters() {
        let meta = sample_journalist_meta();
        let app13 = iptc::build_app13_iptc(&meta, None);
        let decoded = iptc::parse_app13_iptc(&app13).expect("parse app13");

        assert_eq!(decoded.headline, "Statsministeren på Stortinget");
        assert_eq!(decoded.description, meta.description);
        assert_eq!(decoded.keywords, meta.keywords);
        assert_eq!(decoded.creators, meta.creators);
        assert_eq!(decoded.copyright, "Truls Aagedal / TV 2");
        assert_eq!(decoded.location_created.city, "Oslo");
        assert_eq!(decoded.location_created.country_code, "NOR");
    }

    #[test]
    fn xmp_roundtrip_preserves_iptc_ext_and_apa_edits() {
        let meta = sample_journalist_meta();
        let edits = EditSettings {
            exposure: -0.85,
            contrast: 21.0,
            highlights: -16.0,
            shadows: 14.0,
            whites: 10.0,
            blacks: -5.0,
            temperature: 12.0,
            tint: 4.0,
            saturation: 22.0,
            vibrance: 8.0,
            density: 5.0,
            sharpness: 15.0,
            clarity: 10.0,
            dehaze: 4.0,
            tone_curve: [0.02, 0.23, 0.52, 0.77, 0.98],
            rotation_quarter_turns: 1,
            crop: crate::edits::CropRect {
                x: 0.1,
                y: 0.05,
                w: 0.8,
                h: 0.9,
            },
            redactions: vec![crate::edits::RedactRegion {
                x: 0.25,
                y: 0.15,
                w: 0.18,
                h: 0.22,
                style: crate::edits::RedactStyle::Blur,
            }],
            layers: vec![crate::edits::MaskLayer {
                id: 1,
                name: "Brush 1".to_string(),
                exposure: 0.75,
                anonymizer_enabled: true,
                anon_mosaic: true,
                anon_mosaic_size: 30.0,
                ..Default::default()
            }],
            ..Default::default()
        };

        let xml = xmp::serialize_xmp(&meta, Some(&edits));
        let parsed = xmp::parse_xmp(&xml);
        assert_eq!(parsed.edits.as_ref().map(|e| e.layers.len()), Some(1));
        assert_eq!(
            parsed.edits.as_ref().unwrap().layers[0].name,
            "Brush 1"
        );
        assert!(parsed.edits.as_ref().unwrap().layers[0].anonymizer_enabled);

        assert_eq!(parsed.metadata.headline, meta.headline);
        assert_eq!(parsed.metadata.description, meta.description);
        assert_eq!(parsed.metadata.keywords, meta.keywords);
        assert_eq!(parsed.metadata.person_shown, meta.person_shown);
        assert_eq!(parsed.metadata.creators, meta.creators);
        assert_eq!(parsed.metadata.copyright, meta.copyright);
        assert_eq!(parsed.metadata.rights_usage_terms, meta.rights_usage_terms);
        assert_eq!(parsed.metadata.rating, 4);
        assert_eq!(parsed.metadata.color_label, ColorLabel::Purple);
        assert_eq!(
            parsed.metadata.digital_source_type,
            DigitalSourceType::DigitalCapture
        );
        assert_eq!(parsed.metadata.contact.email, "photo@tv2.no");
        assert_eq!(parsed.metadata.location_shown.city, "Ålesund");
        assert!((parsed.metadata.gps_latitude.unwrap() - 59.9139).abs() < 1e-4);
        assert!((parsed.metadata.gps_longitude.unwrap() - 10.7522).abs() < 1e-4);

        let rt_edits = parsed.edits.expect("apa edits roundtrip");
        assert!((rt_edits.exposure - (-0.85)).abs() < 1e-2);
        assert_eq!(rt_edits.contrast, 21.0);
        assert_eq!(rt_edits.whites, 10.0);
        assert_eq!(rt_edits.rotation_quarter_turns, 1);
        assert!((rt_edits.crop.x - 0.1).abs() < 1e-3);
        assert!((rt_edits.crop.w - 0.8).abs() < 1e-3);
        assert_eq!(rt_edits.redactions.len(), 1);
        assert_eq!(rt_edits.redactions[0].style, crate::edits::RedactStyle::Blur);
        assert!((rt_edits.redactions[0].x - 0.25).abs() < 1e-3);
    }

    #[test]
    fn jpeg_lossless_segment_rewrite_roundtrip() {
        // Generate a real tiny JPEG in memory using `image`
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([120, 180, 220]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Jpeg)
            .expect("encode jpeg");
        let jpeg_bytes = cursor.into_inner();

        let meta = sample_journalist_meta();
        let rewritten = jpeg::rewrite_jpeg_bytes(&jpeg_bytes, &meta, None).expect("rewrite jpeg");

        // Verify the image still decodes cleanly with zero corruption
        let decoded_img = image::load_from_memory(&rewritten).expect("decode rewritten jpeg");
        assert_eq!(decoded_img.width(), 16);
        assert_eq!(decoded_img.height(), 16);

        // Verify both IPTC + XMP metadata read back identically
        let bundle = jpeg::parse_jpeg_bytes(&rewritten).expect("parse rewritten jpeg");
        assert_eq!(bundle.metadata.headline, meta.headline);
        assert_eq!(bundle.metadata.person_shown, meta.person_shown);
        assert_eq!(bundle.metadata.rating, 4);
        assert_eq!(bundle.metadata.color_label, ColorLabel::Purple);
    }

    #[test]
    fn png_lossless_itxt_xmp_roundtrip() {
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([40, 80, 120]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Png)
            .expect("encode png");
        let png_bytes = cursor.into_inner();

        let meta = sample_journalist_meta();
        let rewritten = png::rewrite_png_bytes(&png_bytes, &meta, None).expect("rewrite png");

        let decoded_img = image::load_from_memory(&rewritten).expect("decode rewritten png");
        assert_eq!(decoded_img.width(), 8);
        assert_eq!(decoded_img.height(), 8);

        let bundle = png::parse_png_bytes(&rewritten).expect("parse rewritten png");
        assert_eq!(bundle.metadata.headline, meta.headline);
        assert_eq!(bundle.metadata.copyright, "Truls Aagedal / TV 2");
        assert_eq!(bundle.metadata.person_shown, meta.person_shown);
    }

    #[test]
    fn xmp_preserves_unknown_namespaces_and_roundtrips_acr_crs() {
        let foreign_xmp = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmlns:photomechanic="http://ns.camerabits.com/photomechanic/1.0/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    photomechanic:ColorClass="3"
    crs:Exposure2012="+1.25"
    crs:Contrast2012="+18"
    crs:Highlights2012="-40"
    crs:Shadows2012="+32"
    crs:HueAdjustmentRed="+15"
    crs:SaturationAdjustmentBlue="-25"
    crs:HasCrop="True"
    crs:CropTop="0.1"
    crs:CropLeft="0.1"
    crs:CropBottom="0.9"
    crs:CropRight="0.9"
    crs:CropAngle="-2.5">
   <lr:hierarchicalSubject>
    <rdf:Bag>
     <rdf:li>Places|Norway|Oslo</rdf:li>
    </rdf:Bag>
   </lr:hierarchicalSubject>
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 12</rdf:li>
     <rdf:li>128, 140</rdf:li>
     <rdf:li>255, 250</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

        // 1. Parse pure Adobe Camera Raw XMP (zero `apa:` tags)
        let parsed = xmp::parse_xmp(foreign_xmp);
        let crs_edits = parsed.edits.expect("parsed ACR crs: edits");
        assert!((crs_edits.exposure - 1.25).abs() < 1e-2);
        assert_eq!(crs_edits.contrast, 18.0);
        assert_eq!(crs_edits.highlights, -40.0);
        assert_eq!(crs_edits.shadows, 32.0);
        assert_eq!(crs_edits.hsl[0].hue, 15.0);
        assert_eq!(crs_edits.hsl[5].saturation, -25.0);
        assert!((crs_edits.crop.x - 0.1).abs() < 1e-3);
        assert!((crs_edits.crop.w - 0.8).abs() < 1e-3);
        assert!((crs_edits.straighten_degrees - (-2.5)).abs() < 1e-2);
        assert!(crs_edits.tone_curve[2] > 0.53);

        // 2. Rewrite XMP preserving unknown namespaces & child subtrees
        let meta = sample_journalist_meta();
        let rewritten = xmp::serialize_xmp_preserving(Some(foreign_xmp), &meta, Some(&crs_edits));
        assert!(rewritten.contains("photomechanic:ColorClass=\"3\""));
        assert!(rewritten.contains("lr:hierarchicalSubject"));
        assert!(rewritten.contains("Places|Norway|Oslo"));
        assert!(rewritten.contains("crs:Exposure2012=\"1.25\""));
        assert!(rewritten.contains("crs:HueAdjustmentRed=\"15\""));
        assert!(rewritten.contains("photoshop:Instructions=\"Embargo until 18:00 CET\""));
        assert!(rewritten.contains("Iptc4xmpExt:Event"));

        let reparsed = xmp::parse_xmp(&rewritten);
        assert_eq!(reparsed.metadata.instructions, "Embargo until 18:00 CET");
        assert_eq!(reparsed.metadata.job_id, "OSLO-2026-001");
        assert_eq!(reparsed.metadata.event, "Parliament Press Briefing");
        assert_eq!(reparsed.metadata.organisation_in_image, vec!["Stortinget"]);
    }

    #[test]
    fn xmp_roundtrips_hdr_edit_mode_and_acr_crs() {
        let meta = sample_journalist_meta();
        let edits = EditSettings {
            hdr_enabled: true,
            hdr_headroom_stops: 3.0,
            exposure: 0.5,
            ..Default::default()
        };
        let xml = xmp::serialize_xmp_preserving(None, &meta, Some(&edits));
        assert!(xml.contains("crs:HDREditMode=\"1\""));
        assert!(xml.contains("crs:HDRMaxValue=\"3.00\""));
        assert!(xml.contains("apa:HdrEnabled=\"True\""));
        assert!(xml.contains("apa:HdrHeadroom=\"3.00\""));

        let parsed = xmp::parse_xmp(&xml);
        let round = parsed.edits.expect("parsed HDR edits");
        assert!(round.hdr_enabled);
        assert!((round.hdr_headroom_stops - 3.0).abs() < 1e-2);

        // Also test pure Adobe Camera Raw HDR XMP without `apa:` tags
        let acr_only = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    crs:HDREditMode="1"
    crs:HDRMaxValue="2.50"
    crs:Exposure2012="0.75"/>
 </rdf:RDF>
</x:xmpmeta>"#;
        let acr_parsed = xmp::parse_xmp(acr_only).edits.expect("parsed ACR HDR");
        assert!(acr_parsed.hdr_enabled);
        assert!((acr_parsed.hdr_headroom_stops - 2.5).abs() < 1e-2);
    }
}
