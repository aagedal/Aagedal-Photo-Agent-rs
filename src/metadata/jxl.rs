//! Pure-Rust JPEG XL (`.jxl`) container & bare-codestream metadata reader.
//! Reads `Exif` (with 4-byte offset prefix), `xml ` (XMP), `brob` (Brotli-compressed `Exif`/`xml `),
//! `jumb` (C2PA Content Credentials), and JXL SizeHeader dimensions.

use crate::metadata::exif::parse_tiff_full;
use crate::metadata::icc::inspect_c2pa_payload;
use crate::metadata::model::MetadataBundle;
use crate::metadata::tiff::bundle_from_parsed_tiff;
use crate::metadata::xmp::parse_xmp;
use anyhow::{Context, Result, anyhow};
use std::io::Read;
use std::path::Path;

const JXL_CONTAINER_SIG: [u8; 12] = [
    0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
];

pub fn read_jxl_metadata(path: &Path) -> Result<MetadataBundle> {
    let bytes = std::fs::read(path).with_context(|| format!("read jxl {}", path.display()))?;
    parse_jxl_bytes(&bytes)
}

pub fn parse_jxl_bytes(bytes: &[u8]) -> Result<MetadataBundle> {
    if bytes.len() < 2 {
        return Err(anyhow!("JXL file too small"));
    }

    let mut bundle = MetadataBundle::default();

    // Bare codestream (`FF 0A`) — no embedded Exif/XMP boxes, just decode dimensions
    if bytes[0] == 0xFF && bytes[1] == 0x0A {
        if let Some((w, h)) = decode_jxl_size_header(&bytes[2..]) {
            bundle.technical.width = w;
            bundle.technical.height = h;
        }
        return Ok(bundle);
    }

    if bytes.len() < 12 || bytes[..12] != JXL_CONTAINER_SIG {
        return Err(anyhow!("not a JPEG XL file"));
    }

    let mut exif_tiff: Option<Vec<u8>> = None;
    let mut xmp_xml: Option<String> = None;
    let mut dims: Option<(u32, u32)> = None;
    let mut c2pa_payload: Option<Vec<u8>> = None;

    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let size32 = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let btype = &bytes[pos + 4..pos + 8];
        let (hdr, box_size) = if size32 == 1 {
            if pos + 16 > bytes.len() {
                break;
            }
            let s64 = u64::from_be_bytes(bytes[pos + 8..pos + 16].try_into().unwrap()) as usize;
            (16usize, s64)
        } else if size32 == 0 {
            (8usize, bytes.len() - pos)
        } else {
            (8usize, size32)
        };
        if box_size < hdr || pos + box_size > bytes.len() {
            break;
        }
        let payload = &bytes[pos + hdr..pos + box_size];

        match btype {
            b"Exif" => {
                if exif_tiff.is_none()
                    && let Some(t) = strip_exif_box_prefix(payload)
                {
                    exif_tiff = Some(t.to_vec());
                }
            }
            b"xml " => {
                if xmp_xml.is_none() {
                    xmp_xml = Some(String::from_utf8_lossy(payload).into_owned());
                }
            }
            b"brob" if payload.len() > 4 => {
                let inner_type = &payload[0..4];
                if (inner_type == b"Exif" && exif_tiff.is_none())
                    || (inner_type == b"xml " && xmp_xml.is_none())
                {
                    if let Some(decompressed) = brotli_decompress(&payload[4..]) {
                        if inner_type == b"Exif" {
                            if let Some(t) = strip_exif_box_prefix(&decompressed) {
                                exif_tiff = Some(t.to_vec());
                            }
                        } else if inner_type == b"xml " {
                            xmp_xml = Some(String::from_utf8_lossy(&decompressed).into_owned());
                        }
                    }
                }
            }
            b"jxlc" if dims.is_none() => {
                if payload.len() >= 4 && payload[0] == 0xFF && payload[1] == 0x0A {
                    dims = decode_jxl_size_header(&payload[2..]);
                }
            }
            b"jxlp" if dims.is_none() && payload.len() >= 8 => {
                let chunk = &payload[4..];
                if chunk[0] == 0xFF && chunk[1] == 0x0A {
                    dims = decode_jxl_size_header(&chunk[2..]);
                }
            }
            b"jumb" => {
                c2pa_payload = Some(payload.to_vec());
            }
            _ => {}
        }

        pos += box_size;
    }

    if let Some(tiff) = &exif_tiff
        && let Some(parsed) = parse_tiff_full(tiff)
    {
        bundle = bundle_from_parsed_tiff(parsed);
    }

    if let Some((w, h)) = dims {
        bundle.technical.width = w;
        bundle.technical.height = h;
    }

    if let Some(c2pa_bytes) = &c2pa_payload {
        let c2pa = inspect_c2pa_payload(c2pa_bytes);
        if c2pa.has_c2pa {
            bundle.technical.has_c2pa = true;
            bundle.technical.c2pa_claim_generator = c2pa.claim_generator;
            bundle.technical.c2pa_author = c2pa.author;
            bundle.technical.c2pa_edited = c2pa.edited;
        }
    }

    if let Some(xml) = xmp_xml {
        let parsed = parse_xmp(&xml);
        bundle.metadata.merge_from(&parsed.metadata);
        if parsed.edits.is_some() {
            bundle.edits = parsed.edits;
        }
    }

    if bundle.metadata.date_created.is_none() {
        bundle.metadata.date_created = bundle.technical.captured.clone();
    }
    bundle.metadata.has_saved_metadata = bundle.metadata.has_descriptive_content();
    Ok(bundle)
}

fn strip_exif_box_prefix(payload: &[u8]) -> Option<&[u8]> {
    if payload.len() <= 4 {
        return None;
    }
    let off = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
    let start = 4usize.checked_add(off)?;
    if start < payload.len() {
        Some(&payload[start..])
    } else {
        None
    }
}

fn brotli_decompress(compressed: &[u8]) -> Option<Vec<u8>> {
    let mut reader = brotli_decompressor::Decompressor::new(compressed, 4096);
    let mut out = Vec::new();
    let mut limited = reader.by_ref().take(8 * 1024 * 1024);
    limited.read_to_end(&mut out).ok()?;
    Some(out)
}

/// Decode JPEG XL SizeHeader (ISO/IEC 18181-1 §C.2) from LSB-first bitstream after `FF 0A`.
fn decode_jxl_size_header(data: &[u8]) -> Option<(u32, u32)> {
    let mut r = LsbBitReader {
        data,
        byte_idx: 0,
        bit_idx: 0,
    };
    let small = r.read_bits(1)?;
    let ysize = if small == 1 {
        (r.read_bits(5)? + 1) * 8
    } else {
        let sel = r.read_bits(2)? as usize;
        let widths = [9, 13, 18, 30];
        r.read_bits(widths[sel])? + 1
    };
    let ratio = r.read_bits(3)? as usize;
    let xsize = if ratio == 0 {
        if small == 1 {
            (r.read_bits(5)? + 1) * 8
        } else {
            let sel = r.read_bits(2)? as usize;
            let widths = [9, 13, 18, 30];
            r.read_bits(widths[sel])? + 1
        }
    } else {
        let nums = [0u64, 1, 12, 4, 3, 16, 5, 2];
        let dens = [0u64, 1, 10, 3, 2, 9, 4, 1];
        ((ysize as u64 * nums[ratio]) / dens[ratio]) as u32
    };
    Some((xsize, ysize))
}

struct LsbBitReader<'a> {
    data: &'a [u8],
    byte_idx: usize,
    bit_idx: u8,
}

impl<'a> LsbBitReader<'a> {
    fn read_bit(&mut self) -> Option<u32> {
        if self.byte_idx >= self.data.len() {
            return None;
        }
        let bit = ((self.data[self.byte_idx] >> self.bit_idx) & 1) as u32;
        self.bit_idx += 1;
        if self.bit_idx == 8 {
            self.bit_idx = 0;
            self.byte_idx += 1;
        }
        Some(bit)
    }

    fn read_bits(&mut self, count: usize) -> Option<u32> {
        let mut val = 0u32;
        for i in 0..count {
            val |= self.read_bit()? << i;
        }
        Some(val)
    }
}
