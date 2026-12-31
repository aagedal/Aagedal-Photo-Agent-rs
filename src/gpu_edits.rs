use crate::edits::{EditSettings, LinearImage, PrecomputedParams, ToneMappingMode};
use bytemuck::{Pod, Zeroable};
use std::sync::{Mutex, OnceLock};

/// Minimum pixel count before dispatching to the GPU (tiny swatches stay on CPU Rayon).
const GPU_MIN_PIXELS: usize = 64 * 64;

/// GPU-side uniform block matching `DevelopUniforms` in `DEVELOP_SHADER_WGSL` (16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DevelopUniforms {
    dims: [u32; 4],            // width, height, flags_bitmask, tone_mapping_mode (0=Std, 1=AgX)
    exposure_wb: [f32; 4],     // exposure_mult, wb_r, wb_g, wb_b
    tone_a: [f32; 4],          // contrast_factor, highlights, shadows, whites
    tone_b: [f32; 4],          // blacks, dehaze, highlight_recovery, _pad
    color_a: [f32; 4],         // sat_factor, vibrance, density, split_balance
    split_sh: [f32; 4],        // split_sh_r, split_sh_g, split_sh_b, split_sh_sat
    split_hi: [f32; 4],        // split_hi_r, split_hi_g, split_hi_b, split_hi_sat
    vignette: [f32; 4],        // vig_amt, vig_mid, vig_feather, has_vignette (0 or 1)
    hsl: [[f32; 4]; 8],        // 8 channels: [hue, sat, lum, 0.0]
    lin_f: [f32; 4],           // linear kernel: hdr_peak (roll-off ceiling), hdr_peak_display, _, _
    lin_u: [u32; 4],           // linear kernel: lin_flags, lin_step, lin_out_w, lin_out_h
}

// Linear-kernel flag bits packed into `lin_u[0]`
const LIN_CURVES: u32 = 1 << 0;
const LIN_HDR: u32 = 1 << 1;
const LIN_HDR_VISUALIZE: u32 = 1 << 2;
const LIN_SOFT_SDR: u32 = 1 << 3;
const LIN_AGX: u32 = 1 << 4;

/// Stride of one channel's table in the linear curve LUT buffer: 4097 samples + `white_end` + pad.
const LIN_LUT_STRIDE: usize = 4100;

// Flag bits packed into `dims[2]`
const FLAG_APPLY_TONE: u32 = 1 << 0;
const FLAG_APPLY_COLOR: u32 = 1 << 1;
const FLAG_APPLY_SOFT_CLIP: u32 = 1 << 2;
const FLAG_BLACK_AND_WHITE: u32 = 1 << 3;
const FLAG_HAS_HSL: u32 = 1 << 4;
const FLAG_HAS_SPLIT: u32 = 1 << 5;
const FLAG_CURVE_RGB: u32 = 1 << 6;
const FLAG_CURVE_R: u32 = 1 << 7;
const FLAG_CURVE_G: u32 = 1 << 8;
const FLAG_CURVE_B: u32 = 1 << 9;

/// Shared WGSL prelude: uniforms, source/destination bindings, colour helpers and the unclipped
/// global develop pass (exposure/WB, highlight recovery, tone, HSL, saturation, split toning).
const DEVELOP_COMMON_WGSL: &str = r#"
struct DevelopUniforms {
    dims: vec4<u32>,
    exposure_wb: vec4<f32>,
    tone_a: vec4<f32>,
    tone_b: vec4<f32>,
    color_a: vec4<f32>,
    split_sh: vec4<f32>,
    split_hi: vec4<f32>,
    vignette: vec4<f32>,
    hsl: array<vec4<f32>, 8>,
    lin_f: vec4<f32>,
    lin_u: vec4<u32>,
};

@group(0) @binding(0) var<storage, read> src_pixels: array<f32>;
@group(0) @binding(1) var<storage, read_write> dst_bgra: array<u32>;
@group(0) @binding(2) var<uniform> u: DevelopUniforms;

fn sstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn recover_highlights(c: vec3<f32>, strength: f32) -> vec3<f32> {
    let max_c = max(max(c.x, c.y), c.z);
    if (strength <= 0.0001 || max_c <= 0.55) {
        return c;
    }
    var r = c.x;
    var g = c.y;
    var b = c.z;
    let blend = sstep(0.55, 1.35, max_c) * strength;

    let rb_min = min(r, b);
    let magenta = max(rb_min - g, 0.0);
    if (magenta > 0.0) {
        let target_g = rb_min * 0.80 + ((r + b) * 0.5) * 0.20;
        let fix = max(target_g - g, 0.0);
        let mag_w = sstep(0.0, 0.25, magenta / max_c);
        g = g + fix * blend * mag_w;
    }

    let new_max = max(max(r, g), b);
    let min_c = min(min(r, g), b);
    let knee = sstep(0.70, 1.85, new_max) * strength;
    if (knee > 0.0) {
        let neutrality = clamp(min_c / max(new_max, 0.00001), 0.0, 1.0);
        let core_burn = sstep(0.90, 2.8, new_max);
        let desat = clamp(knee * (neutrality * 0.70 + core_burn * 0.30), 0.0, 1.0);
        let luma = max(0.2126 * r + 0.7152 * g + 0.0722 * b, min_c);
        let neutral_val = max(luma, new_max * 0.85);
        r = mix(r, neutral_val, desat);
        g = mix(g, neutral_val, desat);
        b = mix(b, neutral_val, desat);
    }
    return vec3<f32>(r, g, b);
}

fn agx_contrast(x: f32) -> f32 {
    let x2 = x * x;
    let x4 = x2 * x2;
    return clamp(
        15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2
            + 0.1191 * x - 0.00232,
        0.0,
        1.0
    );
}

fn agx_tonemap(c: vec3<f32>) -> vec3<f32> {
    let p = max(c, vec3<f32>(0.0));
    let ir = 0.84247906 * p.x + 0.07843360 * p.y + 0.07922375 * p.z;
    let ig = 0.04232824 * p.x + 0.87846864 * p.y + 0.07916613 * p.z;
    let ib = 0.04237565 * p.x + 0.07843360 * p.y + 0.87914297 * p.z;

    let min_ev = -12.47393;
    let inv_range = 1.0 / (4.026069 - min_ev);
    let lr = clamp((log2(max(ir, 1e-10)) - min_ev) * inv_range, 0.0, 1.0);
    let lg = clamp((log2(max(ig, 1e-10)) - min_ev) * inv_range, 0.0, 1.0);
    let lb = clamp((log2(max(ib, 1e-10)) - min_ev) * inv_range, 0.0, 1.0);

    let cr = agx_contrast(lr);
    let cg = agx_contrast(lg);
    let cb = agx_contrast(lb);

    let or_ = clamp(1.19687901 * cr - 0.09802088 * cg - 0.09902974 * cb, 0.0, 1.0);
    let og_ = clamp(-0.05289685 * cr + 1.15190313 * cg - 0.09896118 * cb, 0.0, 1.0);
    let ob_ = clamp(-0.05297164 * cr - 0.09804345 * cg + 1.15107367 * cb, 0.0, 1.0);

    return vec3<f32>(
        select(0.0, pow(or_, 2.2), or_ > 0.0),
        select(0.0, pow(og_, 2.2), og_ > 0.0),
        select(0.0, pow(ob_, 2.2), ob_ > 0.0),
    );
}

fn soft_clip_ch(x: f32) -> f32 {
    if (x <= 0.96) {
        return x;
    }
    let d = x - 0.96;
    return 0.96 + 0.04 * (d / (0.04 + d));
}

fn rgb_to_hsv(c: vec3<f32>) -> vec3<f32> {
    let max_c = max(max(c.x, c.y), c.z);
    let min_c = min(min(c.x, c.y), c.z);
    let delta = max_c - min_c;
    let s = select(0.0, delta / max_c, max_c > 1e-6);
    var h = 0.0;
    if (delta >= 1e-6) {
        if (max_c == c.x) {
            var q = (c.y - c.z) / delta;
            q = q - 6.0 * floor(q / 6.0);
            h = 60.0 * q;
        } else if (max_c == c.y) {
            h = 60.0 * (((c.z - c.x) / delta) + 2.0);
        } else {
            h = 60.0 * (((c.x - c.y) / delta) + 4.0);
        }
    }
    return vec3<f32>(h, s, max_c);
}

fn hsv_to_rgb(hsv: vec3<f32>) -> vec3<f32> {
    let h_wrap = hsv.x - 360.0 * floor(hsv.x / 360.0);
    let h60 = h_wrap / 60.0;
    let c = hsv.z * hsv.y;
    let x = c * (1.0 - abs(h60 - 2.0 * floor(h60 * 0.5) - 1.0));
    let seg = u32(h60);
    var rgb1 = vec3<f32>(c, 0.0, x);
    if (seg == 0u) {
        rgb1 = vec3<f32>(c, x, 0.0);
    } else if (seg == 1u) {
        rgb1 = vec3<f32>(x, c, 0.0);
    } else if (seg == 2u) {
        rgb1 = vec3<f32>(0.0, c, x);
    } else if (seg == 3u) {
        rgb1 = vec3<f32>(0.0, x, c);
    } else if (seg == 4u) {
        rgb1 = vec3<f32>(x, 0.0, c);
    }
    let m = hsv.z - c;
    return rgb1 + vec3<f32>(m);
}

fn sample_hsl(h_deg: f32) -> vec3<f32> {
    let h = h_deg - 360.0 * floor(h_deg / 360.0);
    var i0 = 7u;
    var i1 = 0u;
    var t = (h - 320.0) / 40.0;
    if (h < 30.0) {
        i0 = 0u; i1 = 1u; t = h / 30.0;
    } else if (h < 60.0) {
        i0 = 1u; i1 = 2u; t = (h - 30.0) / 30.0;
    } else if (h < 120.0) {
        i0 = 2u; i1 = 3u; t = (h - 60.0) / 60.0;
    } else if (h < 180.0) {
        i0 = 3u; i1 = 4u; t = (h - 120.0) / 60.0;
    } else if (h < 240.0) {
        i0 = 4u; i1 = 5u; t = (h - 180.0) / 60.0;
    } else if (h < 280.0) {
        i0 = 5u; i1 = 6u; t = (h - 240.0) / 40.0;
    } else if (h < 320.0) {
        i0 = 6u; i1 = 7u; t = (h - 280.0) / 40.0;
    }
    let w1 = t * t * (3.0 - 2.0 * t);
    let w0 = 1.0 - w1;
    let a = u.hsl[i0].xyz;
    let b = u.hsl[i1].xyz;
    return a * w0 + b * w1;
}

fn linear_to_srgb_u8(v: f32) -> u32 {
    let c = clamp(v, 0.0, 1.0);
    var s: f32;
    if (c <= 0.0031308) {
        s = c * 12.92;
    } else {
        s = 1.055 * pow(c, 1.0 / 2.4) - 0.055;
    }
    return u32(clamp(round(s * 255.0), 0.0, 255.0));
}

fn eval_vignette(dist: f32, amount: f32, midpoint: f32, feather: f32) -> f32 {
    let start = clamp(midpoint - feather * 0.55, 0.0, 0.95);
    let end = clamp(midpoint + feather * 0.65, start + 0.05, 1.4);
    let t = clamp((dist - start) / (end - start), 0.0, 1.0);
    let sm = t * t * (3.0 - 2.0 * t);
    if (amount < 0.0) {
        return max(exp2(amount * 2.4 * sm), 0.02);
    }
    return exp2(amount * 1.4 * sm);
}

fn develop_unclipped(src: vec3<f32>) -> vec3<f32> {
    let flags = u.dims.z;
    var c = max(src * u.exposure_wb.x * u.exposure_wb.yzw, vec3<f32>(0.0));

    if (u.tone_b.z > 0.0001) {
        c = recover_highlights(c, u.tone_b.z);
    }

    if ((flags & 1u) != 0u) {
        let dehaze = u.tone_b.y;
        if (dehaze != 0.0) {
            c = max(c - vec3<f32>(dehaze * 0.045), vec3<f32>(0.0));
        }
        let luma = max(0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z, 1e-6);
        var tl = luma;
        let blacks = u.tone_b.x;
        if (blacks != 0.0) {
            let bw = 1.0 - min(luma / 0.14, 1.0);
            tl = max(tl + blacks * 0.06 * bw * bw, 1e-6);
        }
        let shadows = u.tone_a.z;
        if (shadows != 0.0) {
            let sw = 1.0 - min(luma / 0.35, 1.0);
            tl = tl * pow(2.0, shadows * 1.4 * sw * sw);
        }
        let highlights = u.tone_a.y;
        if (highlights != 0.0) {
            let ht = clamp((luma - 0.20) / 0.80, 0.0, 1.5);
            let hw = (ht * ht) / (1.0 + ht * ht);
            tl = tl * pow(2.0, highlights * 1.5 * hw);
        }
        let whites = u.tone_a.w;
        if (whites != 0.0) {
            let wt = clamp((luma - 0.50) / 0.50, 0.0, 1.5);
            tl = tl * pow(2.0, whites * 0.9 * wt * wt);
        }
        let contrast = u.tone_a.x;
        if (abs(contrast - 1.0) > 0.0001) {
            tl = 0.18 * pow(max(tl / 0.18, 1e-6), contrast);
        }
        let ratio = clamp(tl / luma, 0.0, 16.0);
        c = c * ratio;
    }

    if ((flags & 2u) != 0u) {
        if ((flags & 16u) != 0u) {
            let hdr_peak = max(max(c.x, c.y), max(c.z, 1.0));
            let c_norm = c / hdr_peak;
            let hsv = rgb_to_hsv(c_norm);
            if (hsv.y > 0.015) {
                let adj = sample_hsl(hsv.x);
                let chroma_w = clamp(hsv.y * 2.5, 0.0, 1.0);
                let nh = hsv.x + (adj.x / 100.0) * 35.0;
                let ns = clamp(hsv.y * (1.0 + adj.y / 100.0), 0.0, 1.0);
                let lum_m = pow(2.0, (adj.z / 100.0) * 0.95 * chroma_w);
                c = hsv_to_rgb(vec3<f32>(nh, ns, hsv.z * lum_m)) * hdr_peak;
            }
        }
        let luma = 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
        if ((flags & 8u) != 0u) {
            c = vec3<f32>(luma);
        } else {
            let max_c = max(max(c.x, c.y), c.z);
            let min_c = min(min(c.x, c.y), c.z);
            let chroma = select(0.0, (max_c - min_c) / max_c, max_c > 1e-5);
            let sat = max(u.color_a.x + u.color_a.y * (1.0 - chroma), 0.0);
            c = max(vec3<f32>(luma) + (c - vec3<f32>(luma)) * sat, vec3<f32>(0.0));
            let density = u.color_a.z;
            if (density != 0.0) {
                let dm = clamp(1.0 - density * 0.28 * chroma, 0.4, 1.6);
                c = c * dm;
            }
        }
        if ((flags & 32u) != 0u) {
            let luma2 = clamp(0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z, 0.0, 1.5);
            let pivot = clamp(0.22 + u.color_a.w * 0.16, 0.04, 0.55);
            let hi_t = clamp(luma2 / (pivot * 2.0), 0.0, 1.0);
            let hi_w = select(0.0, pow(hi_t, 1.2), hi_t > 0.0);
            let sh_w = 1.0 - hi_w;
            let sh_amt = u.split_sh.w * sh_w * 0.35;
            let hi_amt = u.split_hi.w * hi_w * 0.35;
            if (sh_amt > 0.0001) {
                c = mix(c, u.split_sh.xyz * luma2, sh_amt);
            }
            if (hi_amt > 0.0001) {
                c = mix(c, u.split_hi.xyz * luma2, hi_amt);
            }
        }
    }

    return max(c, vec3<f32>(0.0));
}

fn read_src(idx: u32) -> vec3<f32> {
    let o = idx * 3u;
    return vec3<f32>(src_pixels[o], src_pixels[o + 1u], src_pixels[o + 2u]);
}

"#;

/// SDR base kernel: unclipped develop -> AgX / soft clip -> vignette -> sRGB -> 8-bit curve LUTs.
const DEVELOP_BASE_MAIN_WGSL: &str = r#"
@group(0) @binding(3) var<storage, read> curve_luts: array<u32, 256>;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u.dims.x;
    let h = u.dims.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let idx = gid.y * w + gid.x;
    let flags = u.dims.z;
    let tm_mode = u.dims.w;

    var c = develop_unclipped(read_src(idx));
    c = max(c, vec3<f32>(0.0));
    if (tm_mode == 1u) {
        c = agx_tonemap(c);
    } else if ((flags & 4u) != 0u && (c.x > 0.96 || c.y > 0.96 || c.z > 0.96)) {
        c = vec3<f32>(soft_clip_ch(c.x), soft_clip_ch(c.y), soft_clip_ch(c.z));
    } else {
        // Match CPU `process_pixel` clamping before vignette when soft_clip is inactive
        c = min(c, vec3<f32>(1.0));
    }

    if (u.vignette.w > 0.5) {
        let inv_w = select(0.0, 1.0 / f32(w - 1u), w > 1u);
        let inv_h = select(0.0, 1.0 / f32(h - 1u), h > 1u);
        let nx = f32(gid.x) * inv_w * 2.0 - 1.0;
        let ny = f32(gid.y) * inv_h * 2.0 - 1.0;
        let dist = sqrt(nx * nx + ny * ny) * 0.70710678;
        let vm = eval_vignette(dist, u.vignette.x, u.vignette.y, u.vignette.z);
        c = clamp(c * vm, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    var sr = linear_to_srgb_u8(c.x);
    var sg = linear_to_srgb_u8(c.y);
    var sb = linear_to_srgb_u8(c.z);

    if ((flags & 64u) != 0u) {
        sr = curve_luts[sr] & 255u;
        sg = curve_luts[sg] & 255u;
        sb = curve_luts[sb] & 255u;
    }
    if ((flags & 128u) != 0u) {
        sr = (curve_luts[sr] >> 8u) & 255u;
    }
    if ((flags & 256u) != 0u) {
        sg = (curve_luts[sg] >> 16u) & 255u;
    }
    if ((flags & 512u) != 0u) {
        sb = (curve_luts[sb] >> 24u) & 255u;
    }

    dst_bgra[idx] = sb | (sg << 8u) | (sr << 16u) | (255u << 24u);
}
"#;

/// Linear/HDR kernel mirroring `LinearImage::render_linear_pipeline` + `encode_linear_to_display_bgra`:
/// unclipped develop -> linear vignette -> linear curve LUTs -> HDR roll-off, written to an
/// (optionally decimated) float linear buffer, then encoded for display.
const DEVELOP_LINEAR_MAIN_WGSL: &str = r#"
@group(0) @binding(3) var<storage, read> lin_luts: array<f32>;
@group(0) @binding(4) var<storage, read_write> lin_out: array<f32>;

const LUT_STRIDE: u32 = 4100u;

fn eval_lin_lut(ch: u32, v: f32) -> f32 {
    let base = ch * LUT_STRIDE;
    if (v <= 0.0) {
        return lin_luts[base];
    }
    if (v <= 1.0) {
        let pos = v * 4096.0;
        let i0 = min(u32(pos), 4095u);
        let f = pos - f32(i0);
        let a = lin_luts[base + i0];
        return a + (lin_luts[base + i0 + 1u] - a) * f;
    }
    return lin_luts[base + 4097u] * v;
}

fn soft_clip_at(x: f32, knee: f32, ceil: f32) -> f32 {
    if (x <= knee) {
        return x;
    }
    let range = max(ceil - knee, 1e-4);
    return knee + range * ((x - knee) / (range + (x - knee)));
}

fn pack_bgra(r: u32, g: u32, b: u32) -> u32 {
    return b | (g << 8u) | (r << 16u) | (255u << 24u);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u.dims.x;
    let h = u.dims.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let idx = gid.y * w + gid.x;
    let lf = u.lin_u.x;

    var c = develop_unclipped(read_src(idx));

    if (u.vignette.w > 0.5) {
        let inv_w = select(0.0, 1.0 / f32(w - 1u), w > 1u);
        let inv_h = select(0.0, 1.0 / f32(h - 1u), h > 1u);
        let nx = f32(gid.x) * inv_w * 2.0 - 1.0;
        let ny = f32(gid.y) * inv_h * 2.0 - 1.0;
        let dist = sqrt(nx * nx + ny * ny) * 0.70710678;
        c = c * eval_vignette(dist, u.vignette.x, u.vignette.y, u.vignette.z);
    }
    if ((lf & 1u) != 0u) {
        c = vec3<f32>(eval_lin_lut(0u, c.x), eval_lin_lut(1u, c.y), eval_lin_lut(2u, c.z));
    }
    let hdr_mode = (lf & 2u) != 0u;
    if (hdr_mode) {
        let peak = u.lin_f.x;
        let knee = peak * 0.90;
        c = vec3<f32>(soft_clip_at(c.x, knee, peak), soft_clip_at(c.y, knee, peak), soft_clip_at(c.z, knee, peak));
    }
    c = max(c, vec3<f32>(0.0));

    // Linear output: full resolution (step 1) or a point-sampled grid for scopes/telemetry.
    let step = u.lin_u.y;
    if (gid.x % step == 0u && gid.y % step == 0u) {
        let ox = gid.x / step;
        let oy = gid.y / step;
        if (ox < u.lin_u.z && oy < u.lin_u.w) {
            let o = (oy * u.lin_u.z + ox) * 3u;
            lin_out[o] = c.x;
            lin_out[o + 1u] = c.y;
            lin_out[o + 2u] = c.z;
        }
    }

    // Display encode (matches `encode_linear_to_display_bgra`).
    var r = c.x;
    var g = c.y;
    var b = c.z;
    if (hdr_mode && (lf & 4u) != 0u) {
        let peak_c = max(max(r, g), b);
        if (peak_c > 1.005) {
            let stops = log2(peak_c);
            var band = vec3<u32>(232u, 121u, 249u);
            if (stops < 1.0) {
                band = vec3<u32>(56u, 189u, 248u);
            } else if (stops < 2.0) {
                band = vec3<u32>(52u, 211u, 153u);
            } else if (stops < 3.0) {
                band = vec3<u32>(251u, 191u, 36u);
            } else if (stops < 4.0) {
                band = vec3<u32>(249u, 115u, 22u);
            }
            dst_bgra[idx] = pack_bgra(band.x, band.y, band.z);
        } else {
            let luma = clamp(0.2126 * r + 0.7152 * g + 0.0722 * b, 0.0, 1.0);
            dst_bgra[idx] = pack_bgra(
                linear_to_srgb_u8(luma * 0.65 + r * 0.35),
                linear_to_srgb_u8(luma * 0.65 + g * 0.35),
                linear_to_srgb_u8(luma * 0.65 + b * 0.35),
            );
        }
        return;
    }
    if (hdr_mode) {
        let hdr_peak = u.lin_f.y;
        let luma = max(0.2126 * r + 0.7152 * g + 0.0722 * b, 1e-6);
        if (luma > 0.72) {
            let excess = luma - 0.72;
            let max_ex = max(hdr_peak - 0.72, 0.28);
            let mapped = 0.72 + 0.28 * (excess / (excess + max_ex * 0.42))
                * ((max_ex + max_ex * 0.42) / max_ex);
            let scale = clamp(min(mapped, 1.0) / luma, 0.0, 1.0);
            r = r * scale;
            g = g * scale;
            b = b * scale;
        }
        let mx = max(max(r, g), b);
        if (mx > 1.0) {
            r = r / mx;
            g = g / mx;
            b = b / mx;
        }
    } else if ((lf & 16u) != 0u) {
        let a = agx_tonemap(vec3<f32>(r, g, b));
        r = a.x;
        g = a.y;
        b = a.z;
    } else if ((lf & 8u) != 0u && (r > 0.96 || g > 0.96 || b > 0.96)) {
        r = soft_clip_ch(r);
        g = soft_clip_ch(g);
        b = soft_clip_ch(b);
    }
    dst_bgra[idx] = pack_bgra(linear_to_srgb_u8(r), linear_to_srgb_u8(g), linear_to_srgb_u8(b));
}
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
struct CachedSourceKey {
    width: u32,
    height: u32,
    ptr: usize,
    sample_hash: u64,
}

/// A GPU buffer that is reused across renders and only reallocated when it needs to grow.
struct GrowBuffer {
    label: &'static str,
    usage: wgpu::BufferUsages,
    buf: Option<(wgpu::Buffer, u64)>,
}

impl GrowBuffer {
    const fn new(label: &'static str, usage: wgpu::BufferUsages) -> Self {
        Self { label, usage, buf: None }
    }

    fn ensure(&mut self, device: &wgpu::Device, size: u64) -> &wgpu::Buffer {
        let size = size.max(16);
        let grow = self.buf.as_ref().is_none_or(|(_, cap)| *cap < size);
        if grow {
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size,
                usage: self.usage,
                mapped_at_creation: false,
            });
            self.buf = Some((buf, size));
        }
        &self.buf.as_ref().expect("allocated above").0
    }
}

/// How much of the edited float linear buffer the GPU linear kernel should hand back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuLinearOutput {
    /// Every pixel (HDR presentation, gamut proof, HDR clipping, privacy mirroring).
    Full,
    /// A point-sampled grid whose long edge is at most this many pixels (scopes & telemetry).
    Decimated(u32),
}

/// Output of [`render_linear_display_gpu`].
pub(crate) struct GpuLinearRender {
    pub bgra: Vec<u8>,
    pub linear: LinearImage,
}

struct GpuDevelopEngine {
    backend_label: &'static str,
    device: wgpu::Device,
    queue: wgpu::Queue,
    base_pipeline: wgpu::ComputePipeline,
    base_layout: wgpu::BindGroupLayout,
    linear_pipeline: wgpu::ComputePipeline,
    linear_layout: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    curve_buf: wgpu::Buffer,
    lin_lut_buf: wgpu::Buffer,
    max_binding: u64,
    // Resident per-image source, reused across interactive slider drags until the source changes
    cached_key: Option<CachedSourceKey>,
    src: GrowBuffer,
    dst: GrowBuffer,
    dst_staging: GrowBuffer,
    lin: GrowBuffer,
    lin_staging: GrowBuffer,
}

static GPU_ENGINE: OnceLock<Option<Mutex<GpuDevelopEngine>>> = OnceLock::new();

fn engine() -> Option<&'static Mutex<GpuDevelopEngine>> {
    GPU_ENGINE
        .get_or_init(|| GpuDevelopEngine::init().map(Mutex::new))
        .as_ref()
}

/// Human-readable compute backend name (e.g. `"Metal (GPU)"`, `"Vulkan (GPU)"`, `"CPU (Rayon)"`).
#[allow(dead_code)]
pub fn gpu_backend_label() -> &'static str {
    engine()
        .and_then(|m| m.lock().ok().map(|e| e.backend_label))
        .unwrap_or("CPU (Rayon)")
}

fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn build_pipeline(
    device: &wgpu::Device,
    label: &str,
    main_wgsl: &str,
    entries: &[wgpu::BindGroupLayoutEntry],
) -> Option<(wgpu::ComputePipeline, wgpu::BindGroupLayout)> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let source = format!("{DEVELOP_COMMON_WGSL}\n{main_wgsl}");
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let info = pollster::block_on(shader.get_compilation_info());
    if info
        .messages
        .iter()
        .any(|m| m.message_type == wgpu::CompilationMessageType::Error)
    {
        for m in &info.messages {
            eprintln!("[gpu_edits] {label} shader: {}", m.message);
        }
        let _ = pollster::block_on(scope.pop());
        return None;
    }
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        module: &shader,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    if let Some(err) = pollster::block_on(scope.pop()) {
        eprintln!("[gpu_edits] {label} pipeline: {err}");
        return None;
    }
    Some((pipeline, layout))
}

impl GpuDevelopEngine {
    fn init() -> Option<Self> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        }))
        .ok()?;

        let info = adapter.get_info();
        let backend_label = match info.backend {
            wgpu::Backend::Metal => "Metal (GPU)",
            wgpu::Backend::Vulkan => "Vulkan (GPU)",
            wgpu::Backend::Dx12 => "DX12 (GPU)",
            wgpu::Backend::Gl => "OpenGL (GPU)",
            _ => "WGPU (GPU)",
        };

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("apa-develop-gpu"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults()
                .using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::Performance,
            ..Default::default()
        }))
        .ok()?;

        let (base_pipeline, base_layout) = build_pipeline(
            &device,
            "apa-develop-base",
            DEVELOP_BASE_MAIN_WGSL,
            &[
                storage_entry(0, true),
                storage_entry(1, false),
                uniform_entry(2),
                storage_entry(3, true),
            ],
        )?;
        let (linear_pipeline, linear_layout) = build_pipeline(
            &device,
            "apa-develop-linear",
            DEVELOP_LINEAR_MAIN_WGSL,
            &[
                storage_entry(0, true),
                storage_entry(1, false),
                uniform_entry(2),
                storage_entry(3, true),
                storage_entry(4, false),
            ],
        )?;

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("apa-develop-uniforms"),
            size: std::mem::size_of::<DevelopUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let curve_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("apa-develop-curves"),
            size: 256 * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lin_lut_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("apa-develop-linear-luts"),
            size: (LIN_LUT_STRIDE * 3 * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let max_binding = device.limits().max_storage_buffer_binding_size;

        Some(Self {
            backend_label,
            device,
            queue,
            base_pipeline,
            base_layout,
            linear_pipeline,
            linear_layout,
            uniform_buf,
            curve_buf,
            lin_lut_buf,
            max_binding,
            cached_key: None,
            src: GrowBuffer::new(
                "apa-develop-src",
                wgpu::BufferUsages::STORAGE.union(wgpu::BufferUsages::COPY_DST),
            ),
            dst: GrowBuffer::new(
                "apa-develop-dst",
                wgpu::BufferUsages::STORAGE.union(wgpu::BufferUsages::COPY_SRC),
            ),
            dst_staging: GrowBuffer::new(
                "apa-develop-dst-staging",
                wgpu::BufferUsages::MAP_READ.union(wgpu::BufferUsages::COPY_DST),
            ),
            lin: GrowBuffer::new(
                "apa-develop-linear",
                wgpu::BufferUsages::STORAGE.union(wgpu::BufferUsages::COPY_SRC),
            ),
            lin_staging: GrowBuffer::new(
                "apa-develop-linear-staging",
                wgpu::BufferUsages::MAP_READ.union(wgpu::BufferUsages::COPY_DST),
            ),
        })
    }

    /// Upload the packed RGB32F source once per distinct image (keyed by buffer address, size and
    /// a sparse content hash), so slider drags only re-send the tiny uniform block.
    fn ensure_source(&mut self, image: &LinearImage) -> bool {
        let pixel_count = (image.width as usize).saturating_mul(image.height as usize);
        if pixel_count == 0 || image.pixels.len() < pixel_count * 3 {
            return false;
        }
        let src_bytes = (pixel_count * 12) as u64;
        let dst_bytes = (pixel_count * 4) as u64;
        if src_bytes > self.max_binding || dst_bytes > self.max_binding {
            return false;
        }
        let key = source_key(image);
        if self.cached_key == Some(key) && self.src.buf.is_some() {
            return true;
        }
        let src = self.src.ensure(&self.device, src_bytes);
        self.queue
            .write_buffer(src, 0, bytemuck::cast_slice(&image.pixels[..pixel_count * 3]));
        self.cached_key = Some(key);
        true
    }

    fn dispatch(
        &self,
        pipeline: &wgpu::ComputePipeline,
        bind_group: &wgpu::BindGroup,
        width: u32,
        height: u32,
        copies: &[(&wgpu::Buffer, &wgpu::Buffer, u64)],
    ) -> Option<wgpu::SubmissionIndex> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("apa-develop-encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("apa-develop-pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.dispatch_workgroups(width.div_ceil(16), height.div_ceil(16), 1);
        }
        for (from, to, bytes) in copies {
            encoder.copy_buffer_to_buffer(from, 0, to, 0, *bytes);
        }
        self.queue.submit(Some(encoder.finish()))
    }

    /// Map `bytes` of each staging buffer, wait for the submission, and copy them out.
    fn read_back(&self, sub_idx: Option<wgpu::SubmissionIndex>, reads: &[(&wgpu::Buffer, u64)]) -> Option<Vec<Vec<u8>>> {
        let mut receivers = Vec::with_capacity(reads.len());
        for (buf, bytes) in reads {
            let (tx, rx) = std::sync::mpsc::channel();
            buf.slice(0..*bytes).map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            receivers.push(rx);
        }
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: sub_idx,
            timeout: None,
        });
        let mut ok = true;
        for rx in &receivers {
            if !matches!(rx.recv(), Ok(Ok(()))) {
                ok = false;
            }
        }
        let mut out = Vec::with_capacity(reads.len());
        for (buf, bytes) in reads {
            if ok {
                match buf.slice(0..*bytes).get_mapped_range() {
                    Ok(mapped) => out.push(mapped.to_vec()),
                    Err(_) => ok = false,
                }
            }
            buf.unmap();
        }
        ok.then_some(out)
    }

    fn render_base(
        &mut self,
        image: &LinearImage,
        settings: &EditSettings,
        params: &PrecomputedParams,
    ) -> Option<Vec<u8>> {
        if !self.ensure_source(image) {
            return None;
        }
        let uniforms = build_uniforms(image.width, image.height, settings, params);
        let packed_curves = pack_curve_luts(params);
        self.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniforms));
        self.queue
            .write_buffer(&self.curve_buf, 0, bytemuck::cast_slice(&packed_curves));

        let out_bytes = (image.width as u64) * (image.height as u64) * 4;
        let device = self.device.clone();
        let dst = self.dst.ensure(&device, out_bytes).clone();
        let staging = self.dst_staging.ensure(&device, out_bytes).clone();
        let src = self.src.buf.as_ref()?.0.clone();
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("apa-develop-base-bg"),
            layout: &self.base_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: src.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: dst.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.uniform_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: self.curve_buf.as_entire_binding() },
            ],
        });
        let sub_idx = self.dispatch(
            &self.base_pipeline,
            &bind_group,
            image.width,
            image.height,
            &[(&dst, &staging, out_bytes)],
        );
        self.read_back(sub_idx, &[(&staging, out_bytes)])?.pop()
    }

    fn render_linear(
        &mut self,
        image: &LinearImage,
        settings: &EditSettings,
        params: &PrecomputedParams,
        lin_luts: Option<&[f32]>,
        hdr_visualize_headroom: bool,
        linear_out: GpuLinearOutput,
    ) -> Option<GpuLinearRender> {
        if !self.ensure_source(image) {
            return None;
        }
        let (w, h) = (image.width, image.height);
        let step = match linear_out {
            GpuLinearOutput::Full => 1,
            GpuLinearOutput::Decimated(max_edge) => w.max(h).div_ceil(max_edge.max(1)).max(1),
        };
        let (lw, lh) = (w.div_ceil(step), h.div_ceil(step));
        let lin_bytes = (lw as u64) * (lh as u64) * 12;
        if lin_bytes > self.max_binding {
            return None;
        }

        let mut uniforms = build_uniforms(w, h, settings, params);
        let mut lin_flags = 0u32;
        if lin_luts.is_some() {
            lin_flags |= LIN_CURVES;
        }
        if settings.hdr_enabled {
            lin_flags |= LIN_HDR;
            if hdr_visualize_headroom {
                lin_flags |= LIN_HDR_VISUALIZE;
            }
        } else if params.tone_mapping == ToneMappingMode::AgX {
            lin_flags |= LIN_AGX;
        } else if params.apply_soft_clip {
            lin_flags |= LIN_SOFT_SDR;
        }
        uniforms.lin_f = [
            settings.hdr_peak_linear(),
            settings.hdr_peak_linear().max(1.01),
            0.0,
            0.0,
        ];
        uniforms.lin_u = [lin_flags, step, lw, lh];
        self.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniforms));
        if let Some(luts) = lin_luts {
            self.queue
                .write_buffer(&self.lin_lut_buf, 0, bytemuck::cast_slice(luts));
        }

        let out_bytes = (w as u64) * (h as u64) * 4;
        let device = self.device.clone();
        let dst = self.dst.ensure(&device, out_bytes).clone();
        let dst_staging = self.dst_staging.ensure(&device, out_bytes).clone();
        let lin = self.lin.ensure(&device, lin_bytes).clone();
        let lin_staging = self.lin_staging.ensure(&device, lin_bytes).clone();
        let src = self.src.buf.as_ref()?.0.clone();
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("apa-develop-linear-bg"),
            layout: &self.linear_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: src.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: dst.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.uniform_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: self.lin_lut_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: lin.as_entire_binding() },
            ],
        });
        let sub_idx = self.dispatch(
            &self.linear_pipeline,
            &bind_group,
            w,
            h,
            &[(&dst, &dst_staging, out_bytes), (&lin, &lin_staging, lin_bytes)],
        );
        let mut outs = self.read_back(sub_idx, &[(&dst_staging, out_bytes), (&lin_staging, lin_bytes)])?;
        let lin_raw = outs.pop()?;
        let bgra = outs.pop()?;
        let pixels: Vec<f32> = bytemuck::pod_collect_to_vec(&lin_raw);
        Some(GpuLinearRender {
            bgra,
            linear: LinearImage::new(lw, lh, pixels),
        })
    }
}

fn source_key(image: &LinearImage) -> CachedSourceKey {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let step = (image.pixels.len() / 64).max(1);
    for &f in image.pixels.iter().step_by(step) {
        hash ^= f.to_bits() as u64;
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    CachedSourceKey {
        width: image.width,
        height: image.height,
        ptr: image.pixels.as_ptr() as usize,
        sample_hash: hash,
    }
}

fn pack_curve_luts(p: &PrecomputedParams) -> [u32; 256] {
    let mut out = [0u32; 256];
    for i in 0..256 {
        out[i] = (p.curve_lut[i] as u32)
            | ((p.curve_r_lut[i] as u32) << 8)
            | ((p.curve_g_lut[i] as u32) << 16)
            | ((p.curve_b_lut[i] as u32) << 24);
    }
    out
}

fn build_uniforms(
    width: u32,
    height: u32,
    s: &EditSettings,
    p: &PrecomputedParams,
) -> DevelopUniforms {
    let mut flags = 0u32;
    if p.apply_tone {
        flags |= FLAG_APPLY_TONE;
    }
    if p.apply_color {
        flags |= FLAG_APPLY_COLOR;
    }
    if p.apply_soft_clip {
        flags |= FLAG_APPLY_SOFT_CLIP;
    }
    if p.black_and_white {
        flags |= FLAG_BLACK_AND_WHITE;
    }
    if p.has_hsl {
        flags |= FLAG_HAS_HSL;
    }
    if p.has_split_toning {
        flags |= FLAG_HAS_SPLIT;
    }
    if p.has_rgb_curve {
        flags |= FLAG_CURVE_RGB;
    }
    if p.has_r_curve {
        flags |= FLAG_CURVE_R;
    }
    if p.has_g_curve {
        flags |= FLAG_CURVE_G;
    }
    if p.has_b_curve {
        flags |= FLAG_CURVE_B;
    }

    let has_vignette = s.vignette_amount.abs() > 0.25;
    let mut hsl = [[0.0f32; 4]; 8];
    for i in 0..8 {
        hsl[i] = [p.hsl[i].hue, p.hsl[i].saturation, p.hsl[i].luminance, 0.0];
    }

    DevelopUniforms {
        dims: [
            width,
            height,
            flags,
            u32::from(p.tone_mapping == ToneMappingMode::AgX),
        ],
        exposure_wb: [p.exposure_mult, p.wb_r, p.wb_g, p.wb_b],
        tone_a: [p.contrast_factor, p.highlights, p.shadows, p.whites],
        tone_b: [p.blacks, p.dehaze, p.highlight_recovery, 0.0],
        color_a: [p.sat_factor, p.vibrance, p.density, p.split_balance],
        split_sh: [p.split_sh_rgb.0, p.split_sh_rgb.1, p.split_sh_rgb.2, p.split_sh_sat],
        split_hi: [p.split_hi_rgb.0, p.split_hi_rgb.1, p.split_hi_rgb.2, p.split_hi_sat],
        vignette: [
            s.vignette_amount / 100.0,
            (s.vignette_midpoint / 100.0).clamp(0.05, 0.98),
            (s.vignette_feather / 100.0).clamp(0.05, 1.0),
            if has_vignette { 1.0 } else { 0.0 },
        ],
        hsl,
        lin_f: [0.0; 4],
        lin_u: [0, 1, 0, 0],
    }
}

/// Attempt to render the base linear-to-BGRA8 develop pass on the GPU via `wgpu` compute.
/// Returns `None` if the image is tiny or no GPU compute adapter is available, allowing a
/// transparent fallback to the Rayon CPU renderer.
pub(crate) fn render_base_bgra8_gpu(
    image: &LinearImage,
    settings: &EditSettings,
    params: &PrecomputedParams,
) -> Option<Vec<u8>> {
    let pixel_count = (image.width as usize).saturating_mul(image.height as usize);
    if pixel_count < GPU_MIN_PIXELS || settings.hdr_enabled {
        return None;
    }
    let mutex = engine()?;
    let mut guard = mutex.lock().ok()?;
    guard.render_base(image, settings, params)
}

/// Render the linear/HDR develop pipeline (global develop, linear vignette, linear curve LUTs,
/// HDR roll-off) plus display encoding on the GPU. `lin_luts` holds the three composed linear
/// curve tables (`LIN_LUT_STRIDE` floats each: 4097 samples then `white_end`) when any tone curve
/// is active. Local tonal mask layers are not handled here: callers keep those on the CPU path.
/// Returns `None` (CPU fallback) for tiny images or when no GPU adapter is available.
pub(crate) fn render_linear_display_gpu(
    image: &LinearImage,
    settings: &EditSettings,
    params: &PrecomputedParams,
    lin_luts: Option<&[f32]>,
    hdr_visualize_headroom: bool,
    linear_out: GpuLinearOutput,
) -> Option<GpuLinearRender> {
    let pixel_count = (image.width as usize).saturating_mul(image.height as usize);
    if pixel_count < GPU_MIN_PIXELS {
        return None;
    }
    if lin_luts.is_some_and(|l| l.len() != LIN_LUT_STRIDE * 3) {
        return None;
    }
    let mutex = engine()?;
    let mut guard = mutex.lock().ok()?;
    guard.render_linear(image, settings, params, lin_luts, hdr_visualize_headroom, linear_out)
}

/// Floats per channel in the `lin_luts` slice passed to [`render_linear_display_gpu`].
pub(crate) const LINEAR_LUT_STRIDE: usize = LIN_LUT_STRIDE;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::HslAdjustment;

    #[test]
    fn uniform_layout_is_16_byte_aligned_and_curve_packing_roundtrips() {
        assert_eq!(std::mem::size_of::<DevelopUniforms>() % 16, 0);
        let mut s = EditSettings::default();
        s.tone_curve = [0.0, 0.2, 0.55, 0.82, 1.0];
        s.tone_curve_r = [0.05, 0.3, 0.5, 0.75, 0.95];
        let p = PrecomputedParams::from_settings(&s);
        let packed = pack_curve_luts(&p);
        for i in 0..256 {
            assert_eq!(packed[i] & 0xff, p.curve_lut[i] as u32);
            assert_eq!((packed[i] >> 8) & 0xff, p.curve_r_lut[i] as u32);
            assert_eq!((packed[i] >> 16) & 0xff, p.curve_g_lut[i] as u32);
            assert_eq!((packed[i] >> 24) & 0xff, p.curve_b_lut[i] as u32);
        }
    }

    #[test]
    fn gpu_develop_matches_cpu_when_adapter_available() {
        let (w, h) = (96u32, 64u32);
        let mut pixels = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let u = x as f32 / (w - 1) as f32;
                let v = y as f32 / (h - 1) as f32;
                pixels.push(u * 1.4);
                pixels.push(v * 1.1);
                pixels.push(((1.0 - u) * 0.8 + v * 0.6).min(1.5));
            }
        }
        let img = LinearImage {
            width: w,
            height: h,
            pixels,
        };
        let mut s = EditSettings {
            exposure: 0.35,
            contrast: 18.0,
            highlights: -30.0,
            shadows: 25.0,
            highlight_recovery: 65.0,
            tone_mapping: ToneMappingMode::AgX,
            temperature: 20.0,
            tint: -8.0,
            vibrance: 22.0,
            vignette_amount: -25.0,
            tone_curve: [0.0, 0.22, 0.52, 0.78, 1.0],
            ..EditSettings::default()
        };
        s.hsl[0] = HslAdjustment {
            hue: 12.0,
            saturation: 15.0,
            luminance: -5.0,
        };

        let params = PrecomputedParams::from_settings(&s);
        let cpu = img.render_base_bgra8_cpu(&s, &params);
        let has_hw_adapter = pollster::block_on(
            wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                ..Default::default()
            }),
        )
        .is_ok();
        let gpu_opt = render_base_bgra8_gpu(&img, &s, &params);
        if has_hw_adapter {
            assert!(
                gpu_opt.is_some(),
                "GPU adapter is available but GPU develop shader/engine failed to initialize"
            );
        }
        if let Some(gpu) = gpu_opt {
            assert_eq!(gpu.len(), cpu.len());
            let mut max_diff = 0i32;
            for (g, c) in gpu.iter().zip(cpu.iter()) {
                max_diff = max_diff.max((*g as i32 - *c as i32).abs());
            }
            assert!(
                max_diff <= 2,
                "GPU ({}) vs CPU max channel delta exceeded 2: {max_diff}",
                gpu_backend_label()
            );
        }
    }
}
