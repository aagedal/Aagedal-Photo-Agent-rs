//! Pure-Rust ICC profile description parser, ICC v2 profile generator, wide-gamut export color
//! space conversion, CICP/NCLX color space decoder, and C2PA JUMBF presence/claim-generator detector.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Target RGB color space for rendered photo exports (matching SwiftUI ColorSync options).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExportColorSpace {
    #[default]
    Srgb,
    DisplayP3,
    AdobeRgb,
    Rec2020,
}

impl ExportColorSpace {
    pub const ALL: [ExportColorSpace; 4] = [
        Self::Srgb,
        Self::DisplayP3,
        Self::AdobeRgb,
        Self::Rec2020,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Srgb => "sRGB",
            Self::DisplayP3 => "Display P3",
            Self::AdobeRgb => "Adobe RGB",
            Self::Rec2020 => "Rec. 2020",
        }
    }

    pub fn icc_description(self) -> &'static str {
        match self {
            Self::Srgb => "sRGB IEC61966-2.1",
            Self::DisplayP3 => "Display P3",
            Self::AdobeRgb => "Adobe RGB (1998)",
            Self::Rec2020 => "Rec. 2020",
        }
    }

    pub fn png_profile_name(self) -> &'static str {
        match self {
            Self::Srgb => "sRGB IEC61966-2.1",
            Self::DisplayP3 => "Display P3",
            Self::AdobeRgb => "Adobe RGB (1998)",
            Self::Rec2020 => "Rec. 2020",
        }
    }
}

fn srgb_u8_to_lin_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0.0f32; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let s = i as f32 / 255.0;
            *slot = if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            };
        }
        table
    })
}

#[inline(always)]
fn eval_export_oetf(c: f32, target: ExportColorSpace) -> f32 {
    let c = c.clamp(0.0, 1.0);
    match target {
        ExportColorSpace::Srgb | ExportColorSpace::DisplayP3 => {
            if c <= 0.0031308 {
                12.92 * c
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
        }
        ExportColorSpace::AdobeRgb => c.powf(256.0 / 563.0),
        ExportColorSpace::Rec2020 => {
            const ALPHA: f32 = 1.099_296_8;
            const BETA: f32 = 0.018_053_968;
            if c < BETA {
                4.5 * c
            } else {
                ALPHA * c.powf(0.45) - (ALPHA - 1.0)
            }
        }
    }
}

struct ExportTransferLut {
    shadow_u8: [u8; 513],
    main_u8: [u8; 4097],
    main_f32: [f32; 8193],
}

impl ExportTransferLut {
    fn build(target: ExportColorSpace) -> Self {
        let mut shadow_u8 = [0u8; 513];
        for (i, slot) in shadow_u8.iter_mut().enumerate() {
            let c = (i as f32) * (0.02 / 512.0);
            *slot = (eval_export_oetf(c, target).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
        let mut main_u8 = [0u8; 4097];
        for (i, slot) in main_u8.iter_mut().enumerate() {
            let c = (i as f32) / 4096.0;
            *slot = (eval_export_oetf(c, target).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
        let mut main_f32 = [0.0f32; 8193];
        for (i, slot) in main_f32.iter_mut().enumerate() {
            let c = (i as f32) / 8192.0;
            *slot = eval_export_oetf(c, target).clamp(0.0, 1.0);
        }
        Self {
            shadow_u8,
            main_u8,
            main_f32,
        }
    }

    #[inline(always)]
    fn encode_u8(&self, lin: f32) -> u8 {
        let c = lin.clamp(0.0, 1.0);
        if c < 0.02 {
            let idx = (c * (512.0 / 0.02) + 0.5) as usize;
            self.shadow_u8[idx.min(512)]
        } else {
            let idx = (c * 4096.0 + 0.5) as usize;
            self.main_u8[idx.min(4096)]
        }
    }

    #[inline(always)]
    fn encode_u16(&self, lin: f32, target: ExportColorSpace) -> u16 {
        let c = lin.clamp(0.0, 1.0);
        let enc = if c < 0.005 {
            eval_export_oetf(c, target)
        } else {
            let pos = c * 8192.0;
            let i0 = (pos as usize).min(8191);
            let f = pos - i0 as f32;
            self.main_f32[i0] + (self.main_f32[i0 + 1] - self.main_f32[i0]) * f
        };
        (enc.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
    }
}

fn export_transfer_lut(target: ExportColorSpace) -> &'static ExportTransferLut {
    static SRGB: OnceLock<ExportTransferLut> = OnceLock::new();
    static ADOBE: OnceLock<ExportTransferLut> = OnceLock::new();
    static REC2020: OnceLock<ExportTransferLut> = OnceLock::new();
    match target {
        ExportColorSpace::Srgb | ExportColorSpace::DisplayP3 => {
            SRGB.get_or_init(|| ExportTransferLut::build(ExportColorSpace::Srgb))
        }
        ExportColorSpace::AdobeRgb => {
            ADOBE.get_or_init(|| ExportTransferLut::build(ExportColorSpace::AdobeRgb))
        }
        ExportColorSpace::Rec2020 => {
            REC2020.get_or_init(|| ExportTransferLut::build(ExportColorSpace::Rec2020))
        }
    }
}

/// Convert an 8-bit sRGB RGB buffer in-place into `target` color space primaries + transfer curve.
///
/// Neutral grays remain strictly neutral, and saturated colors are matrix-adapted in linear D65
/// space so color-managed viewers reading the embedded ICC profile reproduce the exact image look.
pub fn convert_srgb8_to_export_color_space(rgb8: &mut [u8], target: ExportColorSpace) {
    if target == ExportColorSpace::Srgb || rgb8.len() < 3 {
        return;
    }

    let srgb_to_lin = srgb_u8_to_lin_lut();
    let lut = export_transfer_lut(target);

    // Exact D65 linear sRGB -> linear target primaries 3x3 matrices (row sums = 1.0)
    let m: [[f32; 3]; 3] = match target {
        ExportColorSpace::Srgb => unreachable!(),
        ExportColorSpace::DisplayP3 => [
            [0.822_462, 0.177_538, 0.0],
            [0.033_194_2, 0.966_805_8, 0.0],
            [0.017_082_6, 0.072_397_4, 0.910_52],
        ],
        ExportColorSpace::AdobeRgb => [
            [0.715_168_7, 0.284_831_3, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.041_169_5, 0.958_830_5],
        ],
        ExportColorSpace::Rec2020 => [
            [0.627_403_9, 0.329_283, 0.043_313_1],
            [0.069_097_3, 0.919_540_4, 0.011_362_3],
            [0.016_391_4, 0.088_013_3, 0.895_595_3],
        ],
    };

    rgb8.par_chunks_mut(4096 * 3).for_each(|chunk| {
        for px in chunk.as_chunks_mut::<3>().0 {
            let lr = srgb_to_lin[px[0] as usize];
            let lg = srgb_to_lin[px[1] as usize];
            let lb = srgb_to_lin[px[2] as usize];
            let tr = m[0][0] * lr + m[0][1] * lg + m[0][2] * lb;
            let tg = m[1][0] * lr + m[1][1] * lg + m[1][2] * lb;
            let tb = m[2][0] * lr + m[2][1] * lg + m[2][2] * lb;
            px[0] = lut.encode_u8(tr);
            px[1] = lut.encode_u8(tg);
            px[2] = lut.encode_u8(tb);
        }
    });
}

/// Convert float32 linear D65 sRGB pixels directly into 16-bit (`0..=65535`) target color space
/// pixels without any intermediate 8-bit quantization (for archival 16-bit TIFF & PNG exports).
pub fn convert_linear_srgb_to_export_rgb16(
    lin_rgb: &[f32],
    target: ExportColorSpace,
) -> Vec<u16> {
    let lut = export_transfer_lut(target);
    let m: [[f32; 3]; 3] = match target {
        ExportColorSpace::Srgb => [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ],
        ExportColorSpace::DisplayP3 => [
            [0.822_462, 0.177_538, 0.0],
            [0.033_194_2, 0.966_805_8, 0.0],
            [0.017_082_6, 0.072_397_4, 0.910_52],
        ],
        ExportColorSpace::AdobeRgb => [
            [0.715_168_7, 0.284_831_3, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.041_169_5, 0.958_830_5],
        ],
        ExportColorSpace::Rec2020 => [
            [0.627_403_9, 0.329_283, 0.043_313_1],
            [0.069_097_3, 0.919_540_4, 0.011_362_3],
            [0.016_391_4, 0.088_013_3, 0.895_595_3],
        ],
    };

    let mut out = vec![0u16; lin_rgb.len()];
    out.par_chunks_mut(4096 * 3)
        .zip(lin_rgb.par_chunks(4096 * 3))
        .for_each(|(dst_chunk, src_chunk)| {
            for (dst, src) in dst_chunk
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(src_chunk.as_chunks::<3>().0.iter())
            {
                let (lr, lg, lb) = (src[0].max(0.0), src[1].max(0.0), src[2].max(0.0));
                let tr = m[0][0] * lr + m[0][1] * lg + m[0][2] * lb;
                let tg = m[1][0] * lr + m[1][1] * lg + m[1][2] * lb;
                let tb = m[2][0] * lr + m[2][1] * lg + m[2][2] * lb;
                dst[0] = lut.encode_u16(tr, target);
                dst[1] = lut.encode_u16(tg, target);
                dst[2] = lut.encode_u16(tb, target);
            }
        });
    out
}

fn s15fixed16(val: f64) -> [u8; 4] {
    ((val * 65536.0).round() as i32).to_be_bytes()
}

fn build_xyz_tag(x: f64, y: f64, z: f64) -> Vec<u8> {
    let mut out = Vec::with_capacity(20);
    out.extend_from_slice(b"XYZ ");
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&s15fixed16(x));
    out.extend_from_slice(&s15fixed16(y));
    out.extend_from_slice(&s15fixed16(z));
    out
}

fn build_desc_tag(ascii: &str) -> Vec<u8> {
    let mut text = ascii.as_bytes().to_vec();
    text.push(0); // NUL-terminated ASCII count includes NUL per ICC v2 spec
    let mut out = Vec::with_capacity(90 + text.len());
    out.extend_from_slice(b"desc");
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&(text.len() as u32).to_be_bytes());
    out.extend_from_slice(&text);
    // Unicode language code (4) + Unicode count (4)
    out.extend_from_slice(&[0u8; 8]);
    // ScriptCode code (2) + count (1) + 67-byte fixed Macintosh string
    out.extend_from_slice(&[0u8; 70]);
    out
}

fn build_text_tag(ascii: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(9 + ascii.len());
    out.extend_from_slice(b"text");
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(ascii.as_bytes());
    out.push(0);
    out
}

fn build_chad_d65_to_d50_tag() -> Vec<u8> {
    // Standard ICC Bradford D65 -> D50 chromatic adaptation matrix (sf32Type)
    const M: [f64; 9] = [
        1.0478112, 0.0228866, -0.0501270,
        0.0295424, 0.9904844, -0.0170491,
        -0.0092345, 0.0150436, 0.7521316,
    ];
    let mut out = Vec::with_capacity(44);
    out.extend_from_slice(b"sf32");
    out.extend_from_slice(&[0u8; 4]);
    for v in M {
        out.extend_from_slice(&s15fixed16(v));
    }
    out
}

fn build_trc_tag(cs: ExportColorSpace) -> Vec<u8> {
    match cs {
        ExportColorSpace::AdobeRgb => {
            // Exact Adobe RGB (1998) pure gamma 563/256 = 2.19921875 (u8Fixed8 = 0x0233)
            let mut out = Vec::with_capacity(14);
            out.extend_from_slice(b"curv");
            out.extend_from_slice(&[0u8; 4]);
            out.extend_from_slice(&1u32.to_be_bytes());
            out.extend_from_slice(&0x0233u16.to_be_bytes());
            out
        }
        ExportColorSpace::Srgb | ExportColorSpace::DisplayP3 => {
            // 256-entry exact sRGB EOTF LUT (universally supported by ICC v2 and v4 CMMs)
            let mut out = Vec::with_capacity(12 + 256 * 2);
            out.extend_from_slice(b"curv");
            out.extend_from_slice(&[0u8; 4]);
            out.extend_from_slice(&256u32.to_be_bytes());
            for i in 0..256u32 {
                let s = i as f64 / 255.0;
                let lin = if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                };
                let v = (lin.clamp(0.0, 1.0) * 65535.0).round() as u16;
                out.extend_from_slice(&v.to_be_bytes());
            }
            out
        }
        ExportColorSpace::Rec2020 => {
            // 256-entry exact ITU-R BT.2020 EOTF LUT
            const ALPHA: f64 = 1.099_296_826_809_44;
            const BETA: f64 = 0.018_053_968_510_807;
            let mut out = Vec::with_capacity(12 + 256 * 2);
            out.extend_from_slice(b"curv");
            out.extend_from_slice(&[0u8; 4]);
            out.extend_from_slice(&256u32.to_be_bytes());
            for i in 0..256u32 {
                let s = i as f64 / 255.0;
                let lin = if s < 4.5 * BETA {
                    s / 4.5
                } else {
                    ((s + (ALPHA - 1.0)) / ALPHA).powf(1.0 / 0.45)
                };
                let v = (lin.clamp(0.0, 1.0) * 65535.0).round() as u16;
                out.extend_from_slice(&v.to_be_bytes());
            }
            out
        }
    }
}

/// Generate a valid, compact ICC v2.4 RGB display profile for `cs` (Bradford D65→D50 primaries + TRC).
///
/// Round-trips cleanly through `parse_icc_description` and works in macOS ColorSync, Windows WCS,
/// LittleCMS, web browsers, Photoshop, and Lightroom.
pub fn build_icc_profile(cs: ExportColorSpace) -> Vec<u8> {
    build_matrix_icc_profile(cs, cs.icc_description(), build_trc_tag(cs))
}

/// A linear-light (identity TRC) matrix profile for `cs`'s primaries: the profile of SwiftUI's
/// half-float HDR TIFF renditions (`TargetColorGamut.hdrLinearColorSpace`).
pub fn build_linear_icc_profile(cs: ExportColorSpace, description: &str) -> Vec<u8> {
    // `curv` with a zero entry count is the identity curve.
    let mut trc = Vec::with_capacity(12);
    trc.extend_from_slice(b"curv");
    trc.extend_from_slice(&[0u8; 4]);
    trc.extend_from_slice(&0u32.to_be_bytes());
    build_matrix_icc_profile(cs, description, trc)
}

/// The exact D65 linear sRGB → linear `target` primaries matrix (rows sum to 1).
pub fn linear_srgb_to_target_matrix(target: ExportColorSpace) -> [[f32; 3]; 3] {
    match target {
        ExportColorSpace::Srgb => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        ExportColorSpace::DisplayP3 => [
            [0.822_462, 0.177_538, 0.0],
            [0.033_194_2, 0.966_805_8, 0.0],
            [0.017_082_6, 0.072_397_4, 0.910_52],
        ],
        ExportColorSpace::AdobeRgb => [
            [0.715_168_7, 0.284_831_3, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.041_169_5, 0.958_830_5],
        ],
        ExportColorSpace::Rec2020 => [
            [0.627_403_9, 0.329_283, 0.043_313_1],
            [0.069_097_3, 0.919_540_4, 0.011_362_3],
            [0.016_391_4, 0.088_013_3, 0.895_595_3],
        ],
    }
}

fn build_matrix_icc_profile(cs: ExportColorSpace, description: &str, trc_data: Vec<u8>) -> Vec<u8> {
    let (r_xyz, g_xyz, b_xyz) = match cs {
        ExportColorSpace::Srgb => (
            (0.4360747, 0.2225045, 0.0139322),
            (0.3850649, 0.7168786, 0.0971045),
            (0.1430804, 0.0606169, 0.7141733),
        ),
        ExportColorSpace::DisplayP3 => (
            (0.515102, 0.241182, -0.001049),
            (0.291978, 0.692244, 0.041882),
            (0.157120, 0.066574, 0.784067),
        ),
        ExportColorSpace::AdobeRgb => (
            (0.6097559, 0.3111242, 0.0194811),
            (0.2052401, 0.6256560, 0.0608902),
            (0.1492240, 0.0632197, 0.7448387),
        ),
        ExportColorSpace::Rec2020 => (
            (0.673459, 0.279033, -0.001931),
            (0.165661, 0.675338, 0.029979),
            (0.125100, 0.045628, 0.797162),
        ),
    };

    let desc_data = build_desc_tag(description);
    let cprt_data = build_text_tag("Public Domain / Aagedal Photo Agent");
    let wtpt_data = build_xyz_tag(0.9642, 1.0000, 0.8249);
    let chad_data = build_chad_d65_to_d50_tag();
    let rxyz_data = build_xyz_tag(r_xyz.0, r_xyz.1, r_xyz.2);
    let gxyz_data = build_xyz_tag(g_xyz.0, g_xyz.1, g_xyz.2);
    let bxyz_data = build_xyz_tag(b_xyz.0, b_xyz.1, b_xyz.2);

    // 10 tag table entries (rTRC, gTRC, bTRC share the single TRC payload)
    let tag_count = 10u32;
    let header_and_table = 128 + 4 + (tag_count as usize) * 12;

    let mut payloads: Vec<u8> = Vec::new();
    let mut push_aligned = |bytes: &[u8]| -> (u32, u32) {
        let off = (header_and_table + payloads.len()) as u32;
        let len = bytes.len() as u32;
        payloads.extend_from_slice(bytes);
        while payloads.len() % 4 != 0 {
            payloads.push(0);
        }
        (off, len)
    };

    let (desc_off, desc_len) = push_aligned(&desc_data);
    let (cprt_off, cprt_len) = push_aligned(&cprt_data);
    let (wtpt_off, wtpt_len) = push_aligned(&wtpt_data);
    let (chad_off, chad_len) = push_aligned(&chad_data);
    let (rxyz_off, rxyz_len) = push_aligned(&rxyz_data);
    let (gxyz_off, gxyz_len) = push_aligned(&gxyz_data);
    let (bxyz_off, bxyz_len) = push_aligned(&bxyz_data);
    let (trc_off, trc_len) = push_aligned(&trc_data);

    let total_size = (header_and_table + payloads.len()) as u32;
    let mut out = vec![0u8; 128];
    // 0..4: profile size
    out[0..4].copy_from_slice(&total_size.to_be_bytes());
    // 4..8: preferred CMM type ("APPL" / zero)
    // 8..12: version 2.4.0.0
    out[8..12].copy_from_slice(&0x0240_0000u32.to_be_bytes());
    // 12..16: profile/device class = Display ("mntr")
    out[12..16].copy_from_slice(b"mntr");
    // 16..20: color space of data = RGB ("RGB ")
    out[16..20].copy_from_slice(b"RGB ");
    // 20..24: PCS = XYZ ("XYZ ")
    out[20..24].copy_from_slice(b"XYZ ");
    // 24..36: creation date/time (2026-01-01 00:00:00)
    out[24..26].copy_from_slice(&2026u16.to_be_bytes());
    out[26..28].copy_from_slice(&1u16.to_be_bytes());
    out[28..30].copy_from_slice(&1u16.to_be_bytes());
    // 36..40: profile file signature ("acsp")
    out[36..40].copy_from_slice(b"acsp");
    // 40..44: primary platform ("APPL")
    out[40..44].copy_from_slice(b"APPL");
    // 64..68: rendering intent = 0 (Perceptual)
    // 68..80: PCS illuminant D50 (0.9642, 1.0000, 0.8249)
    out[68..72].copy_from_slice(&s15fixed16(0.9642));
    out[72..76].copy_from_slice(&s15fixed16(1.0000));
    out[76..80].copy_from_slice(&s15fixed16(0.8249));
    // 80..84: creator ("APA ")
    out[80..84].copy_from_slice(b"APA ");

    // Tag table
    out.extend_from_slice(&tag_count.to_be_bytes());
    let tags: [(&[u8; 4], u32, u32); 10] = [
        (b"desc", desc_off, desc_len),
        (b"cprt", cprt_off, cprt_len),
        (b"wtpt", wtpt_off, wtpt_len),
        (b"chad", chad_off, chad_len),
        (b"rXYZ", rxyz_off, rxyz_len),
        (b"gXYZ", gxyz_off, gxyz_len),
        (b"bXYZ", bxyz_off, bxyz_len),
        (b"rTRC", trc_off, trc_len),
        (b"gTRC", trc_off, trc_len),
        (b"bTRC", trc_off, trc_len),
    ];
    for (sig, off, len) in tags {
        out.extend_from_slice(sig);
        out.extend_from_slice(&off.to_be_bytes());
        out.extend_from_slice(&len.to_be_bytes());
    }
    out.extend_from_slice(&payloads);
    out
}

/// Parse the human-readable profile description (`desc` ICC v2 or `mluc` ICC v4)
/// from raw ICC profile bytes.
pub fn parse_icc_description(data: &[u8]) -> Option<String> {
    if data.len() < 132 {
        return None;
    }
    // Header bytes 36..40 must be "acsp"
    if &data[36..40] != b"acsp" {
        return None;
    }
    let tag_count = u32::from_be_bytes([data[128], data[129], data[130], data[131]]) as usize;
    let max_tags = tag_count.min(256);
    for i in 0..max_tags {
        let base = 132 + i * 12;
        if base + 12 > data.len() {
            break;
        }
        let sig = &data[base..base + 4];
        if sig != b"desc" {
            continue;
        }
        let offset = u32::from_be_bytes([
            data[base + 4],
            data[base + 5],
            data[base + 6],
            data[base + 7],
        ]) as usize;
        let size = u32::from_be_bytes([
            data[base + 8],
            data[base + 9],
            data[base + 10],
            data[base + 11],
        ]) as usize;
        let end = offset.checked_add(size)?;
        if end > data.len() || size < 12 {
            return None;
        }
        let tag = &data[offset..end];
        let type_sig = &tag[0..4];
        if type_sig == b"desc" && tag.len() >= 12 {
            // ICC v2 textDescriptionType: 4 sig + 4 reserved + 4 ascii_len + ascii_bytes
            let ascii_len = u32::from_be_bytes([tag[8], tag[9], tag[10], tag[11]]) as usize;
            let text_end = (12 + ascii_len).min(tag.len());
            if text_end > 12 {
                let raw = &tag[12..text_end];
                let trimmed = raw
                    .iter()
                    .take_while(|&&b| b != 0)
                    .copied()
                    .collect::<Vec<u8>>();
                let s = String::from_utf8_lossy(&trimmed).trim().to_string();
                if !s.is_empty() {
                    return Some(clean_profile_name(&s));
                }
            }
        } else if type_sig == b"mluc" && tag.len() >= 16 {
            // ICC v4 multiLocalizedUnicodeType:
            // 0..4 "mluc", 4..8 reserved, 8..12 num_records, 12..16 record_size (12)
            let num_rec = u32::from_be_bytes([tag[8], tag[9], tag[10], tag[11]]) as usize;
            let rec_size = u32::from_be_bytes([tag[12], tag[13], tag[14], tag[15]]) as usize;
            if num_rec > 0 && rec_size >= 12 && 16 + rec_size <= tag.len() {
                // Prefer en/US if present, otherwise first record
                let mut best: Option<String> = None;
                for r in 0..num_rec.min(32) {
                    let rpos = 16 + r * rec_size;
                    if rpos + 12 > tag.len() {
                        break;
                    }
                    let lang = &tag[rpos..rpos + 2];
                    let str_len = u32::from_be_bytes([
                        tag[rpos + 4],
                        tag[rpos + 5],
                        tag[rpos + 6],
                        tag[rpos + 7],
                    ]) as usize;
                    let str_off = u32::from_be_bytes([
                        tag[rpos + 8],
                        tag[rpos + 9],
                        tag[rpos + 10],
                        tag[rpos + 11],
                    ]) as usize;
                    let Some(str_end) = str_off.checked_add(str_len) else {
                        continue;
                    };
                    if str_end > tag.len() || str_len < 2 {
                        continue;
                    }
                    let decoded = decode_utf16be(&tag[str_off..str_end]);
                    let trimmed = decoded.trim().to_string();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if lang == b"en" {
                        return Some(clean_profile_name(&trimmed));
                    }
                    if best.is_none() {
                        best = Some(clean_profile_name(&trimmed));
                    }
                }
                if best.is_some() {
                    return best;
                }
            }
        }
    }
    None
}

/// Format CICP / NCLX color primaries and transfer characteristics into a clean name
/// matching SwiftUI `TechnicalMetadata.colorSpaceFromCICPCodes`.
pub fn color_space_from_cicp(primaries: u16, transfer: u16) -> String {
    let gamut = match primaries {
        1 => "sRGB",
        9 => "Rec. 2020",
        11 => "DCI-P3",
        12 => "Display P3",
        _ => return format!("CICP ({primaries}, {transfer})"),
    };
    match transfer {
        16 => format!("{gamut} PQ"),
        18 => format!("{gamut} HLG"),
        8 => format!("{gamut} Linear"),
        _ => gamut.to_string(),
    }
}

pub fn clean_profile_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("sRGB IEC61966-2.1")
        || trimmed.eq_ignore_ascii_case("sRGB built-in")
    {
        return "sRGB".to_string();
    }
    trimmed.to_string()
}

fn decode_utf16be(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Lightweight C2PA Content Credentials inspection from raw JUMBF / box payload.
#[derive(Debug, Clone, Default)]
pub struct C2paSummary {
    pub has_c2pa: bool,
    pub claim_generator: Option<String>,
    pub author: Option<String>,
    pub edited: bool,
}

/// Inspect a raw JUMBF / APP11 / `caBX` / `jumb` / TIFF `0xCD41` byte payload for C2PA markers.
/// Presence is independent of whether every CBOR assertion can be decoded.
pub fn inspect_c2pa_payload(data: &[u8]) -> C2paSummary {
    let mut out = C2paSummary::default();
    if !contains_subslice(data, b"c2pa") {
        return out;
    }
    out.has_c2pa = true;

    // Best-effort extraction of readable ASCII/UTF-8 CBOR strings (`claim_generator`, `parentOf`)
    if contains_subslice(data, b"parentOf") {
        out.edited = true;
    }
    if let Some(generator) = extract_cbor_text_after_key(data, b"claim_generator_info")
        .or_else(|| extract_cbor_text_after_key(data, b"claim_generator"))
    {
        out.claim_generator = Some(generator);
    }
    if let Some(author) = extract_cbor_text_after_key(data, b"author")
        .or_else(|| extract_cbor_text_after_key(data, b"dc:creator"))
    {
        out.author = Some(author);
    }
    out
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Extract a CBOR UTF-8 text string (major type 3: 0x60..=0x79) immediately following `key`.
fn extract_cbor_text_after_key(data: &[u8], key: &[u8]) -> Option<String> {
    let pos = data.windows(key.len()).position(|w| w == key)?;
    let mut p = pos + key.len();
    // Scan up to 32 bytes ahead for a CBOR text string header (e.g. skipping map/array wrapper)
    let limit = (p + 32).min(data.len());
    while p < limit {
        let b = data[p];
        if (0x61..=0x77).contains(&b) {
            let len = (b - 0x60) as usize;
            if p + 1 + len <= data.len()
                && let Ok(s) = std::str::from_utf8(&data[p + 1..p + 1 + len])
                && s.chars().all(|c| !c.is_control())
                && !matches!(s, "name" | "version" | "@type" | "Person")
            {
                return Some(s.trim().to_string());
            }
        } else if b == 0x78 && p + 2 <= data.len() {
            let len = data[p + 1] as usize;
            if len > 0
                && len <= 128
                && p + 2 + len <= data.len()
                && let Ok(s) = std::str::from_utf8(&data[p + 2..p + 2 + len])
                && s.chars().all(|c| !c.is_control())
            {
                return Some(s.trim().to_string());
            }
        }
        p += 1;
    }
    None
}
