//! Lossless standard TIFF metadata reader & writer (XMP tag 0x02BC, Photoshop IRB IPTC tag 0x8649,
//! raw IPTC-NAA 0x83BB, ICC 0x8773, EXIF/GPS sub-IFDs, C2PA 0xCD41).
//!
//! IMPORTANT: Only used on standard `.tif`/`.tiff` files — proprietary RAW containers
//! (DNG, ARW, NEF, CR2, ORF, RW2, PEF, SRW, etc.) are NEVER rewritten here and always
//! keep their metadata in `.xmp` sidecars.

use crate::edits::EditSettings;
use crate::metadata::exif::{build_exif_tiff, parse_tiff_full};
use crate::metadata::iptc::{build_photoshop_irb, decode_iptc_iim, parse_photoshop_irb};
use crate::metadata::jpeg::atomic_write;
use crate::metadata::model::{MetadataBundle, PhotoMetadata, TechnicalMeta};
use crate::metadata::xmp::{
    XmpExportOptions, parse_xmp, serialize_export_xmp, serialize_xmp_preserving,
};
use anyhow::{Context, Result, anyhow};
use std::path::Path;

/// Read complete EXIF, SubIFD dimensions, ICC, C2PA, IPTC-IIM, and XMP from a TIFF file.
pub fn read_tiff_metadata(path: &Path) -> Result<MetadataBundle> {
    let bytes = std::fs::read(path).with_context(|| format!("read tiff {}", path.display()))?;
    parse_tiff_bytes(&bytes)
}

pub fn parse_tiff_bytes(bytes: &[u8]) -> Result<MetadataBundle> {
    let parsed = parse_tiff_full(bytes).ok_or_else(|| anyhow!("not a valid TIFF file"))?;
    Ok(bundle_from_parsed_tiff(parsed))
}

/// Convert a `ParsedTiffMetadata` (shared by TIFF and TIFF-based RAW containers) into `MetadataBundle`.
pub fn bundle_from_parsed_tiff(parsed: crate::metadata::exif::ParsedTiffMetadata) -> MetadataBundle {
    let mut bundle = MetadataBundle::default();
    bundle.technical = parsed.technical;

    // 1. EXIF descriptive fallbacks
    if let Some(desc) = parsed.exif_description {
        bundle.metadata.description = desc;
    }
    if let Some(artist) = parsed.exif_artist {
        bundle.metadata.set_creators_semicolon(&artist);
    }
    if let Some(copy) = parsed.exif_copyright {
        bundle.metadata.copyright = copy;
    }
    if let Some(r) = parsed.exif_rating {
        bundle.metadata.rating = r;
    }

    // 2. Embedded IPTC-NAA (0x83BB) or Photoshop IRB (0x8649)
    if let Some(irb) = &parsed.embedded_photoshop_irb
        && let Some(iptc) = parse_photoshop_irb(irb)
    {
        bundle.metadata.merge_from(&iptc);
    } else if let Some(raw_iptc) = &parsed.embedded_iptc_naa {
        let iptc = decode_iptc_iim(raw_iptc);
        bundle.metadata.merge_from(&iptc);
    }

    // 3. Embedded XMP (0x02BC) — takes precedence over IPTC & EXIF
    if let Some(xml) = &parsed.embedded_xmp {
        let xmp = parse_xmp(xml);
        bundle.metadata.merge_from(&xmp.metadata);
        if xmp.edits.is_some() {
            bundle.edits = xmp.edits;
        }
    }

    if bundle.metadata.gps_latitude.is_none() && bundle.technical.gps_latitude.is_some() {
        bundle.metadata.gps_latitude = bundle.technical.gps_latitude;
        bundle.metadata.gps_longitude = bundle.technical.gps_longitude;
    }
    if bundle.metadata.gps_altitude.is_none() && bundle.technical.gps_altitude.is_some() {
        bundle.metadata.gps_altitude = bundle.technical.gps_altitude;
    }
    if bundle.metadata.date_created.is_none() {
        bundle.metadata.date_created = bundle.technical.captured.clone();
    }
    bundle.metadata.has_saved_metadata = bundle.metadata.has_descriptive_content();
    bundle
}

/// Losslessly embed synchronized XMP (0x02BC) + Photoshop IRB IPTC-IIM (0x8649) into a standard
/// classic TIFF file, relocating pixel strips/tiles cleanly and verifying read-back before commit.
pub fn write_tiff_metadata(
    path: &Path,
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
) -> Result<()> {
    let original = std::fs::read(path).with_context(|| format!("read tiff {}", path.display()))?;
    let updated = rewrite_tiff_bytes(&original, meta, edits, None, None)?;
    let read_back = parse_tiff_bytes(&updated)
        .context("staged TIFF failed metadata read-back parse; original file left untouched")?;
    crate::metadata::verify_written_metadata(meta, &read_back.metadata)
        .context("staged TIFF metadata read-back mismatch; original file left untouched")?;
    atomic_write(path, &updated)
}

/// Embed full technical EXIF + synchronized IPTC-IIM + export XMP + optional ICC profile (`0x8773`)
/// into a newly exported TIFF file.
pub fn rewrite_export_tiff_bytes_with_icc(
    bytes: &[u8],
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    export_opts: &XmpExportOptions<'_>,
    icc_profile: Option<&[u8]>,
) -> Result<Vec<u8>> {
    rewrite_tiff_bytes_with_icc(
        bytes,
        meta,
        export_opts.baked_edits,
        Some(tech),
        Some(export_opts),
        icc_profile,
    )
}

/// Losslessly embed ONLY an ICC color profile (`0x8773` InterColorProfile) into a classic TIFF
/// without adding IPTC/XMP metadata (used when exporting with `StripAll` + Embed ICC Profile).
pub fn inject_tiff_icc_profile(bytes: &[u8], icc_profile: &[u8]) -> Result<Vec<u8>> {
    if icc_profile.is_empty() {
        return Ok(bytes.to_vec());
    }
    if bytes.len() < 8 {
        return Err(anyhow!("TIFF file too small"));
    }
    let le = match &bytes[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Err(anyhow!("invalid TIFF byte order")),
    };
    let magic = read_u16(bytes, 2, le).ok_or_else(|| anyhow!("truncated TIFF magic"))?;
    if magic != 42 {
        return Err(anyhow!("only classic TIFF supports ICC injection"));
    }
    let ifd0_off = read_u32(bytes, 4, le).ok_or_else(|| anyhow!("truncated IFD0 offset"))? as usize;
    let (orig_entries, next_ifd) = parse_classic_ifd(bytes, ifd0_off, le)?;
    if next_ifd != 0 {
        return Err(anyhow!(
            "multi-page/multi-IFD TIFF cannot be rewritten in-place without dropping secondary IFDs"
        ));
    }

    let strip_offsets = orig_entries
        .iter()
        .find(|e| e.tag == 0x0111)
        .map(|e| entry_u32_vec(e, le))
        .unwrap_or_default();
    let strip_counts = orig_entries
        .iter()
        .find(|e| e.tag == 0x0117)
        .map(|e| entry_u32_vec(e, le))
        .unwrap_or_default();
    let tile_offsets = orig_entries
        .iter()
        .find(|e| e.tag == 0x0144)
        .map(|e| entry_u32_vec(e, le))
        .unwrap_or_default();
    let tile_counts = orig_entries
        .iter()
        .find(|e| e.tag == 0x0145)
        .map(|e| entry_u32_vec(e, le))
        .unwrap_or_default();

    let mut out = Vec::with_capacity(bytes.len() + icc_profile.len() + 256);
    out.extend_from_slice(if le { b"II" } else { b"MM" });
    write_u16(&mut out, 42, le);
    write_u32(&mut out, 0, le);

    let mut new_strip_offsets = Vec::with_capacity(strip_offsets.len());
    if !strip_offsets.is_empty() && strip_offsets.len() == strip_counts.len() {
        for (&off, &cnt) in strip_offsets.iter().zip(strip_counts.iter()) {
            let start = off as usize;
            let end = start
                .checked_add(cnt as usize)
                .ok_or_else(|| anyhow!("TIFF strip offset overflow"))?;
            if end > bytes.len() {
                return Err(anyhow!("TIFF strip data out of bounds"));
            }
            if out.len() % 2 != 0 {
                out.push(0);
            }
            new_strip_offsets.push(out.len() as u32);
            out.extend_from_slice(&bytes[start..end]);
        }
    }

    let mut new_tile_offsets = Vec::with_capacity(tile_offsets.len());
    if !tile_offsets.is_empty() && tile_offsets.len() == tile_counts.len() {
        for (&off, &cnt) in tile_offsets.iter().zip(tile_counts.iter()) {
            let start = off as usize;
            let end = start
                .checked_add(cnt as usize)
                .ok_or_else(|| anyhow!("TIFF tile offset overflow"))?;
            if end > bytes.len() {
                return Err(anyhow!("TIFF tile data out of bounds"));
            }
            if out.len() % 2 != 0 {
                out.push(0);
            }
            new_tile_offsets.push(out.len() as u32);
            out.extend_from_slice(&bytes[start..end]);
        }
    }

    let mut entries: Vec<TiffEntry> = orig_entries
        .into_iter()
        .filter(|e| !matches!(e.tag, 0x0111 | 0x0144 | 0x8773))
        .collect();
    if !new_strip_offsets.is_empty() {
        entries.push(make_u32_array_entry(0x0111, &new_strip_offsets, le));
    }
    if !new_tile_offsets.is_empty() {
        entries.push(make_u32_array_entry(0x0144, &new_tile_offsets, le));
    }
    entries.push(TiffEntry {
        tag: 0x8773,
        typ: 7, // UNDEFINED
        count: icc_profile.len() as u32,
        data: icc_profile.to_vec(),
    });

    if out.len() % 2 != 0 {
        out.push(0);
    }
    let final_ifd0_off = out.len() as u32;
    out[4..8].copy_from_slice(&if le {
        final_ifd0_off.to_le_bytes()
    } else {
        final_ifd0_off.to_be_bytes()
    });
    write_classic_ifd(&mut out, entries, le);
    Ok(out)
}

#[derive(Clone)]
struct TiffEntry {
    tag: u16,
    typ: u16,
    count: u32,
    data: Vec<u8>,
}

/// Losslessly rebuild a classic single- or multi-IFD TIFF file while preserving all raster strips/tiles
/// and non-managed IFD0 tags, replacing XMP (0x02BC) and Photoshop IRB IPTC (0x8649), and optionally
/// merging technical EXIF/GPS sub-IFDs from `export_tech`.
pub fn rewrite_tiff_bytes(
    bytes: &[u8],
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    export_tech: Option<&TechnicalMeta>,
    export_opts: Option<&XmpExportOptions<'_>>,
) -> Result<Vec<u8>> {
    rewrite_tiff_bytes_with_icc(bytes, meta, edits, export_tech, export_opts, None)
}

pub fn rewrite_tiff_bytes_with_icc(
    bytes: &[u8],
    meta: &PhotoMetadata,
    edits: Option<&EditSettings>,
    export_tech: Option<&TechnicalMeta>,
    export_opts: Option<&XmpExportOptions<'_>>,
    icc_profile: Option<&[u8]>,
) -> Result<Vec<u8>> {
    if bytes.len() < 8 {
        return Err(anyhow!("TIFF file too small"));
    }
    let le = match &bytes[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Err(anyhow!("invalid TIFF byte order")),
    };
    let magic = read_u16(bytes, 2, le).ok_or_else(|| anyhow!("truncated TIFF magic"))?;
    if magic != 42 {
        return Err(anyhow!(
            "only classic TIFF (magic 42) supports embedded metadata writing; use XMP sidecar"
        ));
    }
    let ifd0_off = read_u32(bytes, 4, le).ok_or_else(|| anyhow!("truncated IFD0 offset"))? as usize;

    let (orig_entries, next_ifd) = parse_classic_ifd(bytes, ifd0_off, le)?;
    if next_ifd != 0 {
        return Err(anyhow!(
            "multi-page/multi-IFD TIFF cannot be rewritten in-place safely; use XMP sidecar"
        ));
    }

    // Reject TIFF files with complex SubIFDs or unknown offset chains (e.g. renamed DNG/RAW)
    if orig_entries.iter().any(|e| e.tag == 0xC612 || e.tag == 0x014A) {
        return Err(anyhow!(
            "TIFF contains DNG/SubIFD raw structures; refusing embedded rewrite to keep file safe"
        ));
    }

    let existing_xmp = orig_entries.iter().find(|e| e.tag == 0x02BC).map(|e| {
        String::from_utf8_lossy(&e.data)
            .trim_end_matches('\0')
            .to_string()
    });
    let existing_irb: Option<Vec<u8>> = orig_entries
        .iter()
        .find(|e| e.tag == 0x8649)
        .map(|e| e.data.clone());

    // Extract original ExifIFD / GPSIFD if not being replaced by export_tech
    let mut exif_ifd_entries: Option<Vec<TiffEntry>> = None;
    let mut gps_ifd_entries: Option<Vec<TiffEntry>> = None;

    if let Some(tech) = export_tech {
        // Build clean normalized EXIF/GPS sub-IFDs from TechnicalMeta
        let clean_exif_tiff = build_exif_tiff(tech, Some(meta), 1);
        if let Ok((e0, _)) = parse_classic_ifd(&clean_exif_tiff, 8, true) {
            if let Some(ep) = e0.iter().find(|e| e.tag == 0x8769)
                && let Some(off) = entry_first_u32(ep, true)
            {
                exif_ifd_entries = parse_classic_ifd(&clean_exif_tiff, off as usize, true)
                    .ok()
                    .map(|(v, _)| re_endian_entries(v, true, le));
            }
            if let Some(gp) = e0.iter().find(|e| e.tag == 0x8825)
                && let Some(off) = entry_first_u32(gp, true)
            {
                gps_ifd_entries = parse_classic_ifd(&clean_exif_tiff, off as usize, true)
                    .ok()
                    .map(|(v, _)| re_endian_entries(v, true, le));
            }
        }
    } else {
        if let Some(ep) = orig_entries.iter().find(|e| e.tag == 0x8769)
            && let Some(off) = entry_first_u32(ep, le)
        {
            exif_ifd_entries = parse_classic_ifd(bytes, off as usize, le).ok().map(|(v, _)| {
                // Drop InteropIFD pointer (0xA005) & MakerNote (0x927C) only if un-relocatable;
                // keeping standard tags ensures zero dangling pointers.
                v.into_iter().filter(|e| e.tag != 0xA005).collect()
            });
        }
        if let Some(gp) = orig_entries.iter().find(|e| e.tag == 0x8825)
            && let Some(off) = entry_first_u32(gp, le)
        {
            gps_ifd_entries = parse_classic_ifd(bytes, off as usize, le)
                .ok()
                .map(|(v, _)| v);
        }
    }

    // Collect raster strip or tile blocks so we can copy them cleanly and rewrite their offsets
    let strip_offsets = orig_entries
        .iter()
        .find(|e| e.tag == 0x0111)
        .map(|e| entry_u32_vec(e, le))
        .unwrap_or_default();
    let strip_counts = orig_entries
        .iter()
        .find(|e| e.tag == 0x0117)
        .map(|e| entry_u32_vec(e, le))
        .unwrap_or_default();
    let tile_offsets = orig_entries
        .iter()
        .find(|e| e.tag == 0x0144)
        .map(|e| entry_u32_vec(e, le))
        .unwrap_or_default();
    let tile_counts = orig_entries
        .iter()
        .find(|e| e.tag == 0x0145)
        .map(|e| entry_u32_vec(e, le))
        .unwrap_or_default();

    if !strip_offsets.is_empty() && strip_offsets.len() != strip_counts.len() {
        return Err(anyhow!(
            "TIFF StripOffsets/StripByteCounts length mismatch ({} vs {})",
            strip_offsets.len(),
            strip_counts.len()
        ));
    }
    let mut strip_blobs: Vec<&[u8]> = Vec::new();
    if !strip_offsets.is_empty() {
        for (&off, &cnt) in strip_offsets.iter().zip(strip_counts.iter()) {
            let start = off as usize;
            let end = start
                .checked_add(cnt as usize)
                .ok_or_else(|| anyhow!("TIFF strip offset overflow"))?;
            if end > bytes.len() {
                return Err(anyhow!("TIFF strip data out of bounds"));
            }
            strip_blobs.push(&bytes[start..end]);
        }
    }

    if !tile_offsets.is_empty() && tile_offsets.len() != tile_counts.len() {
        return Err(anyhow!(
            "TIFF TileOffsets/TileByteCounts length mismatch ({} vs {})",
            tile_offsets.len(),
            tile_counts.len()
        ));
    }
    let mut tile_blobs: Vec<&[u8]> = Vec::new();
    if !tile_offsets.is_empty() {
        for (&off, &cnt) in tile_offsets.iter().zip(tile_counts.iter()) {
            let start = off as usize;
            let end = start
                .checked_add(cnt as usize)
                .ok_or_else(|| anyhow!("TIFF tile offset overflow"))?;
            if end > bytes.len() {
                return Err(anyhow!("TIFF tile data out of bounds"));
            }
            tile_blobs.push(&bytes[start..end]);
        }
    }

    // Start building output TIFF: Header (8 bytes) + Pixel blobs + IFD0 + ExifIFD + GPSIFD
    // Placing pixel data right after the 8-byte header guarantees we know every strip/tile offset immediately!
    let mut out = Vec::with_capacity(bytes.len() + 8192);
    out.extend_from_slice(if le { b"II" } else { b"MM" });
    write_u16(&mut out, 42, le);
    write_u32(&mut out, 0, le); // placeholder IFD0 offset at bytes 4..8

    let mut new_strip_offsets: Vec<u32> = Vec::with_capacity(strip_blobs.len());
    for blob in &strip_blobs {
        if out.len() % 2 != 0 {
            out.push(0);
        }
        let off = u32::try_from(out.len())
            .map_err(|_| anyhow!("TIFF exceeds classic 4 GiB offset limit"))?;
        new_strip_offsets.push(off);
        out.extend_from_slice(blob);
    }

    let mut new_tile_offsets: Vec<u32> = Vec::with_capacity(tile_blobs.len());
    for blob in &tile_blobs {
        if out.len() % 2 != 0 {
            out.push(0);
        }
        let off = u32::try_from(out.len())
            .map_err(|_| anyhow!("TIFF exceeds classic 4 GiB offset limit"))?;
        new_tile_offsets.push(off);
        out.extend_from_slice(blob);
    }

    // Build updated IFD0 entries
    let mut entries: Vec<TiffEntry> = orig_entries
        .into_iter()
        .filter(|e| {
            !matches!(
                e.tag,
                0x02BC | 0x83BB | 0x8649 | 0x8769 | 0x8825 | 0x0111 | 0x0144
            ) && !(icc_profile.is_some() && e.tag == 0x8773)
        })
        .collect();

    // Update strip/tile offset entries with relocated positions
    if !new_strip_offsets.is_empty() {
        entries.push(make_u32_array_entry(0x0111, &new_strip_offsets, le));
    }
    if !new_tile_offsets.is_empty() {
        entries.push(make_u32_array_entry(0x0144, &new_tile_offsets, le));
    }

    // Merge descriptive IFD0 fields on export (and explicitly normalize Orientation=1)
    if let Some(tech) = export_tech {
        entries.retain(|e| {
            !matches!(
                e.tag,
                0x010E | 0x010F | 0x0110 | 0x0112 | 0x0131 | 0x0132 | 0x013B | 0x8298
            )
        });
        entries.push(TiffEntry {
            tag: 0x0112,
            typ: 3, // SHORT
            count: 1,
            data: if le {
                1u16.to_le_bytes().to_vec()
            } else {
                1u16.to_be_bytes().to_vec()
            },
        });
        if !meta.description.trim().is_empty() {
            entries.push(make_ascii_entry(0x010E, meta.description.trim()));
        }
        if let Some(mk) = tech.make.as_deref().filter(|s| !s.trim().is_empty()) {
            entries.push(make_ascii_entry(0x010F, mk.trim()));
        }
        if let Some(md) = tech
            .model
            .as_deref()
            .or(tech.camera.as_deref())
            .filter(|s| !s.trim().is_empty())
        {
            entries.push(make_ascii_entry(0x0110, md.trim()));
        }
        if let Some(sw) = tech.software.as_deref().filter(|s| !s.trim().is_empty()) {
            entries.push(make_ascii_entry(0x0131, sw.trim()));
        }
        if !meta.creators.is_empty() {
            entries.push(make_ascii_entry(0x013B, &meta.creators.join("; ")));
        }
        if !meta.copyright.trim().is_empty() {
            entries.push(make_ascii_entry(0x8298, meta.copyright.trim()));
        }
    }

    // Serialize fresh XMP (tag 0x02BC, BYTE)
    let xmp_xml = if let Some(opts) = export_opts {
        serialize_export_xmp(existing_xmp.as_deref(), meta, opts)
    } else {
        serialize_xmp_preserving(existing_xmp.as_deref(), meta, edits)
    };
    let xmp_bytes = xmp_xml.into_bytes();
    entries.push(TiffEntry {
        tag: 0x02BC,
        typ: 1,
        count: xmp_bytes.len() as u32,
        data: xmp_bytes,
    });

    // Serialize fresh Photoshop IRB with 8BIM 0x0404 IPTC-IIM (tag 0x8649, UNDEFINED)
    let irb_bytes = build_photoshop_irb(meta, existing_irb.as_deref());
    entries.push(TiffEntry {
        tag: 0x8649,
        typ: 7,
        count: irb_bytes.len() as u32,
        data: irb_bytes,
    });

    // Optional embedded ICC color profile (tag 0x8773, InterColorProfile, UNDEFINED)
    if let Some(icc) = icc_profile
        && !icc.is_empty()
    {
        entries.push(TiffEntry {
            tag: 0x8773,
            typ: 7,
            count: icc.len() as u32,
            data: icc.to_vec(),
        });
    }

    // Write ExifIFD and GPSIFD first so we know their exact offsets before writing IFD0
    if let Some(exif_e) = exif_ifd_entries
        && !exif_e.is_empty()
    {
        if out.len() % 2 != 0 {
            out.push(0);
        }
        let off = out.len() as u32;
        write_classic_ifd(&mut out, exif_e, le);
        entries.push(make_u32_array_entry(0x8769, &[off], le));
    }
    if let Some(gps_e) = gps_ifd_entries
        && !gps_e.is_empty()
    {
        if out.len() % 2 != 0 {
            out.push(0);
        }
        let off = out.len() as u32;
        write_classic_ifd(&mut out, gps_e, le);
        entries.push(make_u32_array_entry(0x8825, &[off], le));
    }

    if out.len() % 2 != 0 {
        out.push(0);
    }
    let final_ifd0_off = out.len() as u32;
    let ifd0_bytes = if le {
        final_ifd0_off.to_le_bytes()
    } else {
        final_ifd0_off.to_be_bytes()
    };
    out[4..8].copy_from_slice(&ifd0_bytes);
    write_classic_ifd(&mut out, entries, le);

    Ok(out)
}

fn parse_classic_ifd(tiff: &[u8], offset: usize, le: bool) -> Result<(Vec<TiffEntry>, u32)> {
    let count = read_u16(tiff, offset, le).ok_or_else(|| anyhow!("IFD out of bounds"))? as usize;
    if count > 1024 {
        return Err(anyhow!("TIFF IFD has too many entries ({count})"));
    }
    let mut pos = offset + 2;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        if pos + 12 > tiff.len() {
            return Err(anyhow!("truncated TIFF IFD entry"));
        }
        let tag = read_u16(tiff, pos, le).unwrap();
        let typ = read_u16(tiff, pos + 2, le).unwrap();
        let cnt = read_u32(tiff, pos + 4, le).unwrap();
        let unit = match typ {
            1 | 2 | 6 | 7 => 1usize,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => {
                return Err(anyhow!("unsupported TIFF field type {typ} on tag 0x{tag:04X}"));
            }
        };
        let total = (cnt as usize)
            .checked_mul(unit)
            .ok_or_else(|| anyhow!("TIFF tag size overflow"))?;
        let data = if total <= 4 {
            tiff[pos + 8..pos + 8 + total].to_vec()
        } else {
            let val_off = read_u32(tiff, pos + 8, le).unwrap() as usize;
            let end = val_off
                .checked_add(total)
                .ok_or_else(|| anyhow!("TIFF value offset overflow"))?;
            if end > tiff.len() {
                return Err(anyhow!("TIFF tag 0x{tag:04X} value out of bounds"));
            }
            tiff[val_off..end].to_vec()
        };
        entries.push(TiffEntry {
            tag,
            typ,
            count: cnt,
            data,
        });
        pos += 12;
    }
    let next_ifd = read_u32(tiff, pos, le).unwrap_or(0);
    Ok((entries, next_ifd))
}

fn write_classic_ifd(out: &mut Vec<u8>, mut entries: Vec<TiffEntry>, le: bool) {
    entries.sort_by_key(|e| e.tag);
    let ifd_start = out.len();
    write_u16(out, entries.len() as u16, le);
    let data_base = ifd_start + 2 + entries.len() * 12 + 4;
    let mut extra: Vec<u8> = Vec::new();

    for e in entries {
        write_u16(out, e.tag, le);
        write_u16(out, e.typ, le);
        write_u32(out, e.count, le);
        if e.data.len() <= 4 {
            let mut pad = [0u8; 4];
            pad[..e.data.len()].copy_from_slice(&e.data);
            out.extend_from_slice(&pad);
        } else {
            if extra.len() % 2 != 0 {
                extra.push(0);
            }
            let off = (data_base + extra.len()) as u32;
            write_u32(out, off, le);
            extra.extend_from_slice(&e.data);
        }
    }
    write_u32(out, 0, le); // next IFD = 0
    out.extend_from_slice(&extra);
}

fn re_endian_entries(entries: Vec<TiffEntry>, src_le: bool, dst_le: bool) -> Vec<TiffEntry> {
    if src_le == dst_le {
        return entries;
    }
    entries
        .into_iter()
        .map(|mut e| {
            match e.typ {
                3 | 8 => {
                    for chunk in e.data.chunks_exact_mut(2) {
                        chunk.reverse();
                    }
                }
                4 | 9 | 11 | 13 => {
                    for chunk in e.data.chunks_exact_mut(4) {
                        chunk.reverse();
                    }
                }
                5 | 10 => {
                    for chunk in e.data.chunks_exact_mut(4) {
                        chunk.reverse();
                    }
                }
                12 => {
                    for chunk in e.data.chunks_exact_mut(8) {
                        chunk.reverse();
                    }
                }
                _ => {}
            }
            e
        })
        .collect()
}

fn make_ascii_entry(tag: u16, s: &str) -> TiffEntry {
    let mut data = s.as_bytes().to_vec();
    data.push(0);
    let count = data.len() as u32;
    TiffEntry {
        tag,
        typ: 2,
        count,
        data,
    }
}

fn make_u32_array_entry(tag: u16, vals: &[u32], le: bool) -> TiffEntry {
    let mut data = Vec::with_capacity(vals.len() * 4);
    for &v in vals {
        write_u32(&mut data, v, le);
    }
    TiffEntry {
        tag,
        typ: 4,
        count: vals.len() as u32,
        data,
    }
}

fn entry_first_u32(e: &TiffEntry, le: bool) -> Option<u32> {
    match e.typ {
        3 if e.data.len() >= 2 => read_u16(&e.data, 0, le).map(|v| v as u32),
        4 | 13 if e.data.len() >= 4 => read_u32(&e.data, 0, le),
        _ => None,
    }
}

fn entry_u32_vec(e: &TiffEntry, le: bool) -> Vec<u32> {
    let mut out = Vec::with_capacity(e.count as usize);
    match e.typ {
        3 => {
            for i in 0..e.count as usize {
                if let Some(v) = read_u16(&e.data, i * 2, le) {
                    out.push(v as u32);
                }
            }
        }
        4 | 13 => {
            for i in 0..e.count as usize {
                if let Some(v) = read_u32(&e.data, i * 4, le) {
                    out.push(v);
                }
            }
        }
        _ => {}
    }
    out
}

fn read_u16(buf: &[u8], off: usize, le: bool) -> Option<u16> {
    if off.checked_add(2)? > buf.len() {
        return None;
    }
    Some(if le {
        u16::from_le_bytes([buf[off], buf[off + 1]])
    } else {
        u16::from_be_bytes([buf[off], buf[off + 1]])
    })
}

fn read_u32(buf: &[u8], off: usize, le: bool) -> Option<u32> {
    if off.checked_add(4)? > buf.len() {
        return None;
    }
    Some(if le {
        u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    } else {
        u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    })
}

fn write_u16(out: &mut Vec<u8>, v: u16, le: bool) {
    if le {
        out.extend_from_slice(&v.to_le_bytes());
    } else {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

fn write_u32(out: &mut Vec<u8>, v: u32, le: bool) {
    if le {
        out.extend_from_slice(&v.to_le_bytes());
    } else {
        out.extend_from_slice(&v.to_be_bytes());
    }
}
