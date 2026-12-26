//! Pure-Rust JPEG XL (`.jxl`) container & bare-codestream metadata reader.
//! Reads `Exif` (with 4-byte offset prefix), `xml ` (XMP), `brob` (Brotli-compressed `Exif`/`xml `),
//! `jumb` (C2PA Content Credentials), and JXL SizeHeader dimensions.

use crate::metadata::exif::parse_tiff_full;
use crate::metadata::icc::inspect_c2pa_payload;
use crate::metadata::model::MetadataBundle;
use crate::metadata::tiff::bundle_from_parsed_tiff;
use crate::metadata::xmp::parse_xmp;
use anyhow::{Context, Result, anyhow};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const JXL_CONTAINER_SIG: [u8; 12] = [
    0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
];

/// Maximum single metadata box payload (`Exif`, `xml `, `brob`, `jumb`) read from disk.
const MAX_JXL_META_BOX_BYTES: usize = 8 * 1024 * 1024;

/// Streaming ISOBMFF JPEG XL metadata reader (seeks past large `jxlc`/`jxlp` codestream boxes
/// without loading the entire image file into memory).
pub fn read_jxl_metadata(path: &Path) -> Result<MetadataBundle> {
    let mut file = File::open(path).with_context(|| format!("open jxl {}", path.display()))?;
    let file_len = file
        .metadata()
        .with_context(|| format!("stat jxl {}", path.display()))?
        .len();
    read_jxl_reader(&mut file, file_len)
}

fn read_jxl_reader<R: Read + Seek>(reader: &mut R, file_len: u64) -> Result<MetadataBundle> {
    if file_len < 2 {
        return Err(anyhow!("JXL file too small"));
    }

    let mut head = [0u8; 12];
    let head_read = (file_len as usize).min(12);
    reader.read_exact(&mut head[..head_read])?;

    let mut bundle = MetadataBundle::default();

    // Bare codestream (`FF 0A`) — read only first 64 bytes to decode SizeHeader dimensions
    if head[0] == 0xFF && head[1] == 0x0A {
        let extra_len = (file_len.saturating_sub(2)).min(64) as usize;
        let mut codestream_hdr = vec![0u8; extra_len];
        reader.seek(SeekFrom::Start(2))?;
        reader.read_exact(&mut codestream_hdr)?;
        if let Some((w, h)) = decode_jxl_size_header(&codestream_hdr) {
            bundle.technical.width = w;
            bundle.technical.height = h;
        }
        return Ok(bundle);
    }

    if file_len < 12 || head != JXL_CONTAINER_SIG {
        return Err(anyhow!("not a JPEG XL file"));
    }

    let mut exif_tiff: Option<Vec<u8>> = None;
    let mut xmp_xml: Option<String> = None;
    let mut dims: Option<(u32, u32)> = None;
    let mut c2pa_payload: Option<Vec<u8>> = None;

    let mut pos: u64 = 12;
    while pos + 8 <= file_len {
        reader.seek(SeekFrom::Start(pos))?;
        let mut box_hdr = [0u8; 8];
        if reader.read_exact(&mut box_hdr).is_err() {
            break;
        }
        let size32 = u32::from_be_bytes([box_hdr[0], box_hdr[1], box_hdr[2], box_hdr[3]]) as u64;
        let btype = &box_hdr[4..8];
        let (hdr_len, box_size) = if size32 == 1 {
            if pos + 16 > file_len {
                break;
            }
            let mut ext = [0u8; 8];
            if reader.read_exact(&mut ext).is_err() {
                break;
            }
            (16u64, u64::from_be_bytes(ext))
        } else if size32 == 0 {
            (8u64, file_len - pos)
        } else {
            (8u64, size32)
        };

        if box_size < hdr_len || pos.saturating_add(box_size) > file_len {
            break;
        }
        let payload_len = box_size - hdr_len;

        match btype {
            b"Exif" if exif_tiff.is_none() && payload_len <= MAX_JXL_META_BOX_BYTES as u64 => {
                let mut payload = vec![0u8; payload_len as usize];
                if reader.read_exact(&mut payload).is_ok()
                    && let Some(t) = strip_exif_box_prefix(&payload)
                {
                    exif_tiff = Some(t.to_vec());
                }
            }
            b"xml " if xmp_xml.is_none() && payload_len <= MAX_JXL_META_BOX_BYTES as u64 => {
                let mut payload = vec![0u8; payload_len as usize];
                if reader.read_exact(&mut payload).is_ok() {
                    xmp_xml = Some(String::from_utf8_lossy(&payload).into_owned());
                }
            }
            b"brob" if payload_len > 4 && payload_len <= MAX_JXL_META_BOX_BYTES as u64 => {
                let mut inner_type = [0u8; 4];
                if reader.read_exact(&mut inner_type).is_ok()
                    && ((&inner_type == b"Exif" && exif_tiff.is_none())
                        || (&inner_type == b"xml " && xmp_xml.is_none()))
                {
                    let mut compressed = vec![0u8; (payload_len - 4) as usize];
                    if reader.read_exact(&mut compressed).is_ok()
                        && let Some(decompressed) = brotli_decompress(&compressed)
                    {
                        if &inner_type == b"Exif" {
                            if let Some(t) = strip_exif_box_prefix(&decompressed) {
                                exif_tiff = Some(t.to_vec());
                            }
                        } else if &inner_type == b"xml " {
                            xmp_xml = Some(String::from_utf8_lossy(&decompressed).into_owned());
                        }
                    }
                }
            }
            b"jxlc" if dims.is_none() && payload_len >= 4 => {
                // Only read the first 64 bytes of the codestream to decode SizeHeader, skipping the rest
                let peek_len = payload_len.min(64) as usize;
                let mut peek = vec![0u8; peek_len];
                if reader.read_exact(&mut peek).is_ok()
                    && peek[0] == 0xFF
                    && peek[1] == 0x0A
                {
                    dims = decode_jxl_size_header(&peek[2..]);
                }
            }
            b"jxlp" if dims.is_none() && payload_len >= 8 => {
                let peek_len = payload_len.min(68) as usize;
                let mut peek = vec![0u8; peek_len];
                if reader.read_exact(&mut peek).is_ok()
                    && peek[4] == 0xFF
                    && peek[5] == 0x0A
                {
                    dims = decode_jxl_size_header(&peek[6..]);
                }
            }
            b"jumb" if c2pa_payload.is_none() && payload_len <= MAX_JXL_META_BOX_BYTES as u64 => {
                let mut payload = vec![0u8; payload_len as usize];
                if reader.read_exact(&mut payload).is_ok() {
                    c2pa_payload = Some(payload);
                }
            }
            _ => {}
        }

        pos = pos.saturating_add(box_size);
    }

    finalize_jxl_bundle(bundle, exif_tiff, xmp_xml, dims, c2pa_payload)
}

fn finalize_jxl_bundle(
    mut bundle: MetadataBundle,
    exif_tiff: Option<Vec<u8>>,
    xmp_xml: Option<String>,
    dims: Option<(u32, u32)>,
    c2pa_payload: Option<Vec<u8>>,
) -> Result<MetadataBundle> {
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

pub fn parse_jxl_bytes(bytes: &[u8]) -> Result<MetadataBundle> {
    let mut cursor = std::io::Cursor::new(bytes);
    read_jxl_reader(&mut cursor, bytes.len() as u64)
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
