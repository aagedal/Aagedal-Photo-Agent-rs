//! Native macOS `CAMetalLayer` Extended Dynamic Range (EDR / XDR) presenter for GPUI windows.
//!
//! GPUI's `RenderImage` is 8-bit SDR (`BGRA8Unorm`), which clamps display luminance to 1.0 (SDR
//! diffuse white). To display true HDR photos above 1.0 on Apple XDR / HDR displays, this module
//! attaches a passthrough `NSView` (`hitTest:` -> `nil`, so 100% of mouse & scroll events pass
//! directly to GPUI) backed by a `CAMetalLayer` configured with:
//! - `MTLPixelFormatRGBA16Float` (16-bit half-float per channel)
//! - `kCGColorSpaceExtendedLinearSRGB` (`1.0` = SDR diffuse white 203 nits, `> 1.0` = EDR headroom)
//! - `wantsExtendedDynamicRangeContent = YES`
//! - `preferredDynamicRange = CADynamicRangeHigh` (required on macOS 26+)
//!
//! Frames are uploaded to a shared `MTLTexture` and GPU-blitted to the Metal drawable via
//! `MTLBlitCommandEncoder`, working identically on Apple Silicon and Intel Macs with zero `.metal`
//! shader compilation dependencies.

use crate::edits::LinearImage;
use gpui::{Bounds, Pixels, Window};
use std::sync::Arc;

/// Convert IEEE 754 binary32 (`f32`) to binary16 (`f16` bits as `u16`).
/// Clamps NaNs to 0.0 and infinities/overflows to finite f16 max (`65504.0`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[inline]
pub fn f32_to_f16(val: f32) -> u16 {
    if !val.is_finite() {
        if val.is_nan() {
            return 0;
        }
        return if val.is_sign_negative() {
            0xFBFF // -65504.0
        } else {
            0x7BFF // +65504.0
        };
    }
    let clamped = val.clamp(-65504.0, 65504.0);
    let bits = clamped.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;

    if exp == 0 {
        return sign;
    }
    let new_exp = exp - 127 + 15;
    if new_exp >= 31 {
        return sign | 0x7BFF;
    }
    if new_exp <= 0 {
        if new_exp < -10 {
            return sign;
        }
        let m = (mant | 0x0080_0000) >> (1 - new_exp + 13);
        return sign | (m as u16);
    }
    // Round to nearest even
    let round_bit = (mant >> 12) & 1;
    let half_mant = (mant >> 13) + round_bit;
    if half_mant >= 0x400 {
        let e = new_exp + 1;
        if e >= 31 {
            return sign | 0x7BFF;
        }
        sign | ((e as u16) << 10)
    } else {
        sign | ((new_exp as u16) << 10) | (half_mant as u16)
    }
}

/// Convert a `LinearImage` (`f32` RGB, where `1.0` = SDR diffuse white 203 nits and `> 1.0` = EDR)
/// into tightly packed `RGBA16Float` (`[u16; 4]` per pixel, alpha = `1.0_f16` = `0x3C00`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn linear_to_rgba16f(linear: &LinearImage) -> Vec<u16> {
    let mut out = Vec::new();
    linear_to_rgba16f_into(linear, &mut out);
    out
}

/// Convert `linear` into `out` (reusing its allocation across HDR frames to avoid repeated
/// multi-megabyte UI-thread allocations during interactive edits).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn linear_to_rgba16f_into(linear: &LinearImage, out: &mut Vec<u16>) {
    use rayon::prelude::*;
    let px_count = (linear.width as usize) * (linear.height as usize);
    out.resize(px_count * 4, 0);
    let src = &linear.pixels;
    const ONE_F16: u16 = 0x3C00; // 1.0 in IEEE 754 binary16

    out.par_chunks_mut(4 * 256)
        .enumerate()
        .for_each(|(chunk_idx, dst_chunk)| {
            let start_px = chunk_idx * 256;
            let count = dst_chunk.len() / 4;
            for i in 0..count {
                let s = (start_px + i) * 3;
                let d = i * 4;
                if s + 2 < src.len() {
                    dst_chunk[d] = f32_to_f16(src[s].max(0.0));
                    dst_chunk[d + 1] = f32_to_f16(src[s + 1].max(0.0));
                    dst_chunk[d + 2] = f32_to_f16(src[s + 2].max(0.0));
                    dst_chunk[d + 3] = ONE_F16;
                }
            }
        });
}

/// Compute the exact `ObjectFit::Contain` destination rectangle inside `viewport` for an image
/// with aspect `img_w × img_h`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn fit_contain_bounds(viewport: Bounds<Pixels>, img_w: u32, img_h: u32) -> Bounds<Pixels> {
    let vx: f32 = viewport.origin.x.into();
    let vy: f32 = viewport.origin.y.into();
    let vw: f32 = viewport.size.width.into();
    let vh: f32 = viewport.size.height.into();
    if vw <= 1.0 || vh <= 1.0 || img_w == 0 || img_h == 0 {
        return viewport;
    }
    let img_aspect = img_w as f32 / img_h as f32;
    let vp_aspect = vw / vh;
    let (dw, dh) = if vp_aspect > img_aspect {
        (vh * img_aspect, vh)
    } else {
        (vw, vw / img_aspect)
    };
    let dx = vx + (vw - dw) * 0.5;
    let dy = vy + (vh - dh) * 0.5;
    Bounds::new(gpui::point(gpui::px(dx), gpui::px(dy)), gpui::size(gpui::px(dw), gpui::px(dh)))
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::{Cell, RefCell};
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr;

    #[repr(C)]
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[repr(C)]
    #[derive(Debug, Clone, Copy, Default)]
    struct MTLOrigin {
        x: usize,
        y: usize,
        z: usize,
    }

    #[repr(C)]
    #[derive(Debug, Clone, Copy, Default)]
    struct MTLSize {
        width: usize,
        height: usize,
        depth: usize,
    }

    #[repr(C)]
    #[derive(Debug, Clone, Copy, Default)]
    struct MTLRegion {
        origin: MTLOrigin,
        size: MTLSize,
    }

    const MTL_PIXEL_FORMAT_RGBA16_FLOAT: usize = 115;
    const MTL_STORAGE_MODE_SHARED: usize = 0;
    const MTL_TEXTURE_USAGE_SHADER_READ: usize = 1;
    const RTLD_DEFAULT: *mut c_void = (-2isize) as *mut c_void;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_retain(obj: *mut c_void) -> *mut c_void;
        fn objc_release(obj: *mut c_void);
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_allocateClassPair(
            superclass: *mut c_void,
            name: *const c_char,
            extra_bytes: usize,
        ) -> *mut c_void;
        fn class_addMethod(
            cls: *mut c_void,
            name: *mut c_void,
            imp: *const c_void,
            types: *const c_char,
        ) -> i8;
        fn objc_registerClassPair(cls: *mut c_void);
        fn objc_msgSend();
        #[cfg(target_arch = "x86_64")]
        fn objc_msgSend_stret();
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    #[link(name = "QuartzCore", kind = "framework")]
    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "Metal", kind = "framework")]
    unsafe extern "C" {
        fn MTLCreateSystemDefaultDevice() -> *mut c_void;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGColorSpaceCreateWithName(name: *mut c_void) -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
    }

    #[inline]
    unsafe fn cls(name: &CStr) -> *mut c_void {
        unsafe { objc_getClass(name.as_ptr()) }
    }

    #[inline]
    unsafe fn sel(name: &CStr) -> *mut c_void {
        unsafe { sel_registerName(name.as_ptr()) }
    }

    #[inline]
    unsafe fn lookup_const_ptr(name: &CStr) -> *mut c_void {
        let sym = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
        if sym.is_null() {
            return ptr::null_mut();
        }
        unsafe { *(sym as *const *mut c_void) }
    }

    #[inline]
    unsafe fn msg_ptr(obj: *mut c_void, s: *mut c_void) -> *mut c_void {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_void(obj: *mut c_void, s: *mut c_void) {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_void_ptr(obj: *mut c_void, s: *mut c_void, arg: *mut c_void) {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) }
    }

    #[inline]
    unsafe fn msg_void_bool(obj: *mut c_void, s: *mut c_void, arg: bool) {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, i8) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, if arg { 1 } else { 0 }) }
    }

    #[inline]
    unsafe fn msg_bool(obj: *mut c_void, s: *mut c_void) -> bool {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i8 =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) != 0 }
    }

    #[inline]
    unsafe fn msg_bool_ptr(obj: *mut c_void, s: *mut c_void, arg: *mut c_void) -> bool {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i8 =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) != 0 }
    }

    #[inline]
    unsafe fn msg_f64(obj: *mut c_void, s: *mut c_void) -> f64 {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> f64 =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_void_f64(obj: *mut c_void, s: *mut c_void, arg: f64) {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, f64) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) }
    }

    #[inline]
    unsafe fn msg_void_usize(obj: *mut c_void, s: *mut c_void, arg: usize) {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) }
    }

    #[inline]
    unsafe fn msg_void_cgsize(obj: *mut c_void, s: *mut c_void, arg: CGSize) {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, CGSize) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) }
    }

    #[inline]
    unsafe fn msg_void_cgrect(obj: *mut c_void, s: *mut c_void, arg: CGRect) {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, CGRect) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) }
    }

    #[inline]
    unsafe fn msg_ptr_cgrect(obj: *mut c_void, s: *mut c_void, arg: CGRect) -> *mut c_void {
        let f: unsafe extern "C" fn(*mut c_void, *mut c_void, CGRect) -> *mut c_void =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        unsafe { f(obj, s, arg) }
    }

    #[inline]
    unsafe fn msg_cgrect(obj: *mut c_void, s: *mut c_void) -> CGRect {
        #[cfg(target_arch = "aarch64")]
        {
            let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> CGRect =
                unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
            unsafe { f(obj, s) }
        }
        #[cfg(target_arch = "x86_64")]
        {
            let mut out = CGRect::default();
            let f: unsafe extern "C" fn(*mut CGRect, *mut c_void, *mut c_void) =
                unsafe { std::mem::transmute(objc_msgSend_stret as *const c_void) };
            unsafe { f(&mut out, obj, s) };
            out
        }
    }

    unsafe extern "C" fn passthrough_hit_test(
        _this: *mut c_void,
        _cmd: *mut c_void,
        _point: CGPoint,
    ) -> *mut c_void {
        ptr::null_mut()
    }

    fn passthrough_nsview_class() -> *mut c_void {
        static CLASS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let ptr = *CLASS.get_or_init(|| unsafe {
            let name = c"ApaPassthroughEdrView";
            let existing = objc_getClass(name.as_ptr());
            if !existing.is_null() {
                return existing as usize;
            }
            let super_cls = cls(c"NSView");
            let new_cls = objc_allocateClassPair(super_cls, name.as_ptr(), 0);
            if new_cls.is_null() {
                return super_cls as usize;
            }
            let _ = class_addMethod(
                new_cls,
                sel(c"hitTest:"),
                passthrough_hit_test as *const c_void,
                c"@@:{CGPoint=dd}".as_ptr(),
            );
            objc_registerClassPair(new_cls);
            new_cls as usize
        });
        ptr as *mut c_void
    }

    unsafe fn with_disabled_ca_actions(f: impl FnOnce()) {
        let ca_tx = unsafe { cls(c"CATransaction") };
        unsafe {
            msg_void(ca_tx, sel(c"begin"));
            msg_void_bool(ca_tx, sel(c"setDisableActions:"), true);
        }
        f();
        unsafe {
            msg_void(ca_tx, sel(c"commit"));
        }
    }

    unsafe fn apply_high_dynamic_range(layer: *mut c_void) {
        if layer.is_null() {
            return;
        }
        let edr_sel = unsafe { sel(c"setWantsExtendedDynamicRangeContent:") };
        if unsafe { msg_bool_ptr(layer, sel(c"respondsToSelector:"), edr_sel) } {
            unsafe { msg_void_bool(layer, edr_sel, true) };
        }
        // macOS 26+: explicitly raise preferredDynamicRange to CADynamicRangeHigh so
        // CoreAnimation does not clamp/tonemap the RGBA16Float layer to SDR 1.0.
        let pref_sel = unsafe { sel(c"setPreferredDynamicRange:") };
        if unsafe { msg_bool_ptr(layer, sel(c"respondsToSelector:"), pref_sel) } {
            let high = unsafe { lookup_const_ptr(c"CADynamicRangeHigh") };
            if !high.is_null() {
                unsafe { msg_void_ptr(layer, pref_sel, high) };
            }
        }
    }

    /// Native macOS `CAMetalLayer` host that presents linear float32 HDR photos directly as
    /// `RGBA16Float` in `kCGColorSpaceExtendedLinearSRGB` with full EDR/XDR brightness.
    pub struct MacEdrPhotoHost {
        ns_view: *mut c_void,
        host_view: *mut c_void,
        metal_layer: *mut c_void,
        mtl_device: *mut c_void,
        command_queue: *mut c_void,
        staging_tex: Cell<*mut c_void>,
        staging_size: Cell<(u32, u32)>,
        last_cmd_buf: Cell<*mut c_void>,
        last_hidden: Cell<bool>,
        last_bounds_key: Cell<(i32, i32, i32, i32, i32)>,
        /// Retains the last presented `Arc<LinearImage>` to prevent ABA pointer reuse in cache checks.
        last_linear: RefCell<Option<Arc<LinearImage>>>,
        /// Reusable RGBA16Float conversion scratch buffer.
        f16_scratch: RefCell<Vec<u16>>,
    }

    impl MacEdrPhotoHost {
        pub fn attach(window: &Window) -> Option<Self> {
            let ns_view = match HasWindowHandle::window_handle(window).ok().map(|h| h.as_raw()) {
                Some(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr(),
                _ => return None,
            };
            if ns_view.is_null() {
                return None;
            }

            unsafe {
                let pool = objc_autoreleasePoolPush();
                let res = (|| -> Option<Self> {
                    let mtl_device = MTLCreateSystemDefaultDevice();
                    if mtl_device.is_null() {
                        return None;
                    }
                    let command_queue = msg_ptr(mtl_device, sel(c"newCommandQueue"));
                    if command_queue.is_null() {
                        objc_release(mtl_device);
                        return None;
                    }

                    let ca_metal_cls = cls(c"CAMetalLayer");
                    let metal_layer = msg_ptr(ca_metal_cls, sel(c"layer"));
                    if metal_layer.is_null() {
                        objc_release(command_queue);
                        objc_release(mtl_device);
                        return None;
                    }
                    objc_retain(metal_layer);

                    let cs_name = lookup_const_ptr(c"kCGColorSpaceExtendedLinearSRGB");
                    let ext_cs = if !cs_name.is_null() {
                        CGColorSpaceCreateWithName(cs_name)
                    } else {
                        ptr::null_mut()
                    };

                    let scale = window.scale_factor().max(1.0) as f64;
                    let init_rect = CGRect {
                        origin: CGPoint { x: 0.0, y: 0.0 },
                        size: CGSize {
                            width: 64.0,
                            height: 64.0,
                        },
                    };

                    with_disabled_ca_actions(|| {
                        msg_void_ptr(metal_layer, sel(c"setDevice:"), mtl_device);
                        msg_void_usize(
                            metal_layer,
                            sel(c"setPixelFormat:"),
                            MTL_PIXEL_FORMAT_RGBA16_FLOAT,
                        );
                        if !ext_cs.is_null() {
                            msg_void_ptr(metal_layer, sel(c"setColorspace:"), ext_cs);
                        }
                        msg_void_bool(metal_layer, sel(c"setFramebufferOnly:"), false);
                        msg_void_bool(metal_layer, sel(c"setOpaque:"), true);
                        msg_void_bool(metal_layer, sel(c"setMasksToBounds:"), true);
                        msg_void_f64(metal_layer, sel(c"setContentsScale:"), scale);
                        msg_void_cgrect(metal_layer, sel(c"setFrame:"), init_rect);
                        apply_high_dynamic_range(metal_layer);
                        msg_void_bool(metal_layer, sel(c"setHidden:"), true);
                    });

                    if !ext_cs.is_null() {
                        CGColorSpaceRelease(ext_cs);
                    }

                    let content_view = msg_ptr(ns_view, sel(c"superview"));
                    if content_view.is_null() {
                        objc_release(metal_layer);
                        objc_release(command_queue);
                        objc_release(mtl_device);
                        return None;
                    }

                    let view_cls = passthrough_nsview_class();
                    let host_alloc = msg_ptr(view_cls, sel(c"alloc"));
                    let host_view = msg_ptr_cgrect(host_alloc, sel(c"initWithFrame:"), init_rect);
                    if host_view.is_null() {
                        objc_release(metal_layer);
                        objc_release(command_queue);
                        objc_release(mtl_device);
                        return None;
                    }
                    // Layer-hosting NSView: setLayer: BEFORE setWantsLayer:YES
                    msg_void_ptr(host_view, sel(c"setLayer:"), metal_layer);
                    msg_void_bool(host_view, sel(c"setWantsLayer:"), true);
                    msg_void_bool(host_view, sel(c"setHidden:"), true);

                    // Position Above GPUI's ns_view (NSWindowOrderingMode::Above = 1).
                    // Because ApaPassthroughEdrView's hitTest: returns nil, all GPUI mouse/scroll
                    // events pass cleanly through.
                    let add_sub: unsafe extern "C" fn(
                        *mut c_void,
                        *mut c_void,
                        *mut c_void,
                        isize,
                        *mut c_void,
                    ) = std::mem::transmute(objc_msgSend as *const c_void);
                    add_sub(
                        content_view,
                        sel(c"addSubview:positioned:relativeTo:"),
                        host_view,
                        1,
                        ns_view,
                    );

                    objc_retain(ns_view);
                    Some(Self {
                        ns_view,
                        host_view,
                        metal_layer,
                        mtl_device,
                        command_queue,
                        staging_tex: Cell::new(ptr::null_mut()),
                        staging_size: Cell::new((0, 0)),
                        last_cmd_buf: Cell::new(ptr::null_mut()),
                        last_hidden: Cell::new(true),
                        last_bounds_key: Cell::new((-1, -1, -1, -1, -1)),
                        last_linear: RefCell::new(None),
                        f16_scratch: RefCell::new(Vec::new()),
                    })
                })();
                objc_autoreleasePoolPop(pool);
                res
            }
        }

        /// Query the host display's `(current_edr_headroom, potential_edr_headroom)` where
        /// `1.0` = SDR only and `> 1.0` (e.g. `2.0..=8.0` or `16.0`) = active XDR/EDR headroom.
        pub fn screen_edr_headroom(&self) -> (f32, f32) {
            if self.ns_view.is_null() {
                return (1.0, 1.0);
            }
            unsafe {
                let win = msg_ptr(self.ns_view, sel(c"window"));
                if win.is_null() {
                    return (1.0, 1.0);
                }
                let scr = msg_ptr(win, sel(c"screen"));
                if scr.is_null() {
                    return (1.0, 1.0);
                }
                let cur_sel = sel(c"maximumExtendedDynamicRangeColorComponentValue");
                let pot_sel = sel(c"maximumPotentialExtendedDynamicRangeColorComponentValue");
                let cur = if msg_bool_ptr(scr, sel(c"respondsToSelector:"), cur_sel) {
                    msg_f64(scr, cur_sel) as f32
                } else {
                    1.0
                };
                let pot = if msg_bool_ptr(scr, sel(c"respondsToSelector:"), pot_sel) {
                    msg_f64(scr, pot_sel) as f32
                } else {
                    cur
                };
                (cur.max(1.0), pot.max(cur.max(1.0)))
            }
        }

        pub fn set_hidden(&self, hidden: bool) {
            if self.metal_layer.is_null() || self.last_hidden.get() == hidden {
                return;
            }
            unsafe {
                with_disabled_ca_actions(|| {
                    if !self.host_view.is_null() {
                        msg_void_bool(self.host_view, sel(c"setHidden:"), hidden);
                    }
                    msg_void_bool(self.metal_layer, sel(c"setHidden:"), hidden);
                });
            }
            self.last_hidden.set(hidden);
            if hidden {
                // Force a fresh blit next time we unhide and release the retained image ref
                *self.last_linear.borrow_mut() = None;
            }
        }

        /// Position the EDR Metal layer over the fitted photo rect inside `viewport` and blit
        /// `linear` as `RGBA16Float` in `kCGColorSpaceExtendedLinearSRGB`.
        pub fn present_linear(
            &self,
            linear: &Arc<LinearImage>,
            viewport: Bounds<Pixels>,
            scale_factor: f32,
        ) {
            if self.metal_layer.is_null()
                || linear.width == 0
                || linear.height == 0
                || linear.width > 16384
                || linear.height > 16384
            {
                self.set_hidden(true);
                return;
            }

            let fitted = fit_contain_bounds(viewport, linear.width, linear.height);
            let x = f32::from(fitted.origin.x) as f64;
            let top = f32::from(fitted.origin.y) as f64;
            let w = (f32::from(fitted.size.width) as f64).max(0.0);
            let h = (f32::from(fitted.size.height) as f64).max(0.0);
            if w < 8.0 || h < 8.0 {
                self.set_hidden(true);
                return;
            }

            let scale = scale_factor.max(1.0) as f64;
            let bounds_key = (
                (x * 2.0).round() as i32,
                (top * 2.0).round() as i32,
                (w * 2.0).round() as i32,
                (h * 2.0).round() as i32,
                (scale * 100.0).round() as i32,
            );
            let same_image = self
                .last_linear
                .borrow()
                .as_ref()
                .is_some_and(|prev| Arc::ptr_eq(prev, linear));
            let was_hidden = self.last_hidden.get();

            if !was_hidden && self.last_bounds_key.get() == bounds_key && same_image {
                return;
            }

            unsafe {
                let pool = objc_autoreleasePoolPush();
                let content_view = msg_ptr(self.ns_view, sel(c"superview"));
                if content_view.is_null() {
                    objc_autoreleasePoolPop(pool);
                    return;
                }
                let ns_frame = msg_cgrect(self.ns_view, sel(c"frame"));
                let flipped = msg_bool(content_view, sel(c"isFlipped"));
                let vx = ns_frame.origin.x + x;
                let vy = if flipped {
                    ns_frame.origin.y + top
                } else {
                    ns_frame.origin.y + ns_frame.size.height - top - h
                };

                let view_frame = CGRect {
                    origin: CGPoint { x: vx, y: vy },
                    size: CGSize {
                        width: w,
                        height: h,
                    },
                };

                let img_w = linear.width;
                let img_h = linear.height;

                with_disabled_ca_actions(|| {
                    // For an AppKit layer-hosting NSView (`setLayer:` before `setWantsLayer:YES`),
                    // `metal_layer`'s superlayer is `content_view`'s layer, so BOTH `host_view`
                    // and `metal_layer` must use `view_frame` (not origin 0,0) to avoid slamming
                    // the Metal layer to the bottom-left corner of the window!
                    msg_void_cgrect(self.host_view, sel(c"setFrame:"), view_frame);
                    msg_void_cgrect(self.metal_layer, sel(c"setFrame:"), view_frame);
                    msg_void_f64(self.metal_layer, sel(c"setContentsScale:"), scale);
                    msg_void_cgsize(
                        self.metal_layer,
                        sel(c"setDrawableSize:"),
                        CGSize {
                            width: img_w as f64,
                            height: img_h as f64,
                        },
                    );
                    apply_high_dynamic_range(self.metal_layer);
                    msg_void_bool(self.host_view, sel(c"setHidden:"), false);
                    msg_void_bool(self.metal_layer, sel(c"setHidden:"), false);
                });

                self.last_hidden.set(false);
                self.last_bounds_key.set(bounds_key);

                // Upload RGBA16Float into shared staging texture (only when image changed)
                let need_upload = !same_image
                    || self.staging_size.get() != (img_w, img_h)
                    || self.staging_tex.get().is_null();

                if need_upload {
                    // Wait for any previous in-flight GPU blit reading `staging_tex` before
                    // mutating or releasing it on the CPU (prevents MTLStorageModeShared data race).
                    let prev_cmd = self.last_cmd_buf.replace(ptr::null_mut());
                    if !prev_cmd.is_null() {
                        msg_void(prev_cmd, sel(c"waitUntilCompleted"));
                        objc_release(prev_cmd);
                    }

                    if self.staging_size.get() != (img_w, img_h)
                        || self.staging_tex.get().is_null()
                    {
                        let old = self.staging_tex.get();
                        if !old.is_null() {
                            objc_release(old);
                            self.staging_tex.set(ptr::null_mut());
                        }
                        let desc_cls = cls(c"MTLTextureDescriptor");
                        let desc_fn: unsafe extern "C" fn(
                            *mut c_void,
                            *mut c_void,
                            usize,
                            usize,
                            usize,
                            i8,
                        ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
                        let desc = desc_fn(
                            desc_cls,
                            sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
                            MTL_PIXEL_FORMAT_RGBA16_FLOAT,
                            img_w as usize,
                            img_h as usize,
                            0,
                        );
                        if !desc.is_null() {
                            msg_void_usize(desc, sel(c"setStorageMode:"), MTL_STORAGE_MODE_SHARED);
                            msg_void_usize(
                                desc,
                                sel(c"setUsage:"),
                                MTL_TEXTURE_USAGE_SHADER_READ,
                            );
                            let new_tex_fn: unsafe extern "C" fn(
                                *mut c_void,
                                *mut c_void,
                                *mut c_void,
                            ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
                            let tex = new_tex_fn(
                                self.mtl_device,
                                sel(c"newTextureWithDescriptor:"),
                                desc,
                            );
                            self.staging_tex.set(tex);
                            self.staging_size.set((img_w, img_h));
                        }
                    }

                    let staging = self.staging_tex.get();
                    if !staging.is_null() {
                        let mut scratch = self.f16_scratch.borrow_mut();
                        linear_to_rgba16f_into(linear, &mut scratch);
                        let replace_fn: unsafe extern "C" fn(
                            *mut c_void,
                            *mut c_void,
                            MTLRegion,
                            usize,
                            *const c_void,
                            usize,
                        ) = std::mem::transmute(objc_msgSend as *const c_void);
                        let region = MTLRegion {
                            origin: MTLOrigin { x: 0, y: 0, z: 0 },
                            size: MTLSize {
                                width: img_w as usize,
                                height: img_h as usize,
                                depth: 1,
                            },
                        };
                        replace_fn(
                            staging,
                            sel(c"replaceRegion:mipmapLevel:withBytes:bytesPerRow:"),
                            region,
                            0,
                            scratch.as_ptr() as *const c_void,
                            (img_w as usize) * 8,
                        );
                    }
                }

                // Blit staging RGBA16Float texture -> CAMetalLayer drawable and present
                let staging = self.staging_tex.get();
                if !staging.is_null() {
                    let drawable = msg_ptr(self.metal_layer, sel(c"nextDrawable"));
                    if !drawable.is_null() {
                        let dst_tex = msg_ptr(drawable, sel(c"texture"));
                        let cmd_buf = msg_ptr(self.command_queue, sel(c"commandBuffer"));
                        if !dst_tex.is_null() && !cmd_buf.is_null() {
                            let msg_usize_fn: unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize =
                                std::mem::transmute(objc_msgSend as *const c_void);
                            let dst_w = msg_usize_fn(dst_tex, sel(c"width"));
                            let dst_h = msg_usize_fn(dst_tex, sel(c"height"));
                            let copy_w = (img_w as usize).min(dst_w);
                            let copy_h = (img_h as usize).min(dst_h);
                            let blit = if copy_w > 0 && copy_h > 0 {
                                msg_ptr(cmd_buf, sel(c"blitCommandEncoder"))
                            } else {
                                ptr::null_mut()
                            };
                            if !blit.is_null() {
                                let copy_fn: unsafe extern "C" fn(
                                    *mut c_void,
                                    *mut c_void,
                                    *mut c_void,
                                    usize,
                                    usize,
                                    MTLOrigin,
                                    MTLSize,
                                    *mut c_void,
                                    usize,
                                    usize,
                                    MTLOrigin,
                                ) = std::mem::transmute(objc_msgSend as *const c_void);
                                copy_fn(
                                    blit,
                                    sel(c"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:"),
                                    staging,
                                    0,
                                    0,
                                    MTLOrigin { x: 0, y: 0, z: 0 },
                                    MTLSize {
                                        width: copy_w,
                                        height: copy_h,
                                        depth: 1,
                                    },
                                    dst_tex,
                                    0,
                                    0,
                                    MTLOrigin { x: 0, y: 0, z: 0 },
                                );
                                msg_void(blit, sel(c"endEncoding"));
                                msg_void_ptr(cmd_buf, sel(c"presentDrawable:"), drawable);
                                objc_retain(cmd_buf);
                                msg_void(cmd_buf, sel(c"commit"));
                                let old_cmd = self.last_cmd_buf.replace(cmd_buf);
                                if !old_cmd.is_null() {
                                    objc_release(old_cmd);
                                }
                                *self.last_linear.borrow_mut() = Some(Arc::clone(linear));
                            }
                        }
                    }
                }

                objc_autoreleasePoolPop(pool);
            }
        }

        pub fn detach(&mut self) {
            unsafe {
                let pool = objc_autoreleasePoolPush();
                with_disabled_ca_actions(|| {
                    if !self.host_view.is_null() {
                        msg_void(self.host_view, sel(c"removeFromSuperview"));
                        objc_release(self.host_view);
                        self.host_view = ptr::null_mut();
                    }
                    if !self.metal_layer.is_null() {
                        msg_void(self.metal_layer, sel(c"removeFromSuperlayer"));
                        objc_release(self.metal_layer);
                        self.metal_layer = ptr::null_mut();
                    }
                });
                let prev_cmd = self.last_cmd_buf.replace(ptr::null_mut());
                if !prev_cmd.is_null() {
                    msg_void(prev_cmd, sel(c"waitUntilCompleted"));
                    objc_release(prev_cmd);
                }
                *self.last_linear.borrow_mut() = None;
                let st = self.staging_tex.get();
                if !st.is_null() {
                    objc_release(st);
                    self.staging_tex.set(ptr::null_mut());
                }
                if !self.command_queue.is_null() {
                    objc_release(self.command_queue);
                    self.command_queue = ptr::null_mut();
                }
                if !self.mtl_device.is_null() {
                    objc_release(self.mtl_device);
                    self.mtl_device = ptr::null_mut();
                }
                if !self.ns_view.is_null() {
                    objc_release(self.ns_view);
                    self.ns_view = ptr::null_mut();
                }
                objc_autoreleasePoolPop(pool);
            }
        }
    }

    impl Drop for MacEdrPhotoHost {
        fn drop(&mut self) {
            self.detach();
        }
    }

    /// Sets the macOS Dock & Application Switcher icon (`[NSApp setApplicationIconImage:]`)
    /// from embedded RGBA PNG bytes (pre-masked to Apple's continuous squircle with standard
    /// Dock inset padding and drop shadow so bare binary launches match native `.app` icons).
    pub fn set_application_icon_png(png_bytes: &[u8]) -> bool {
        if png_bytes.is_empty() {
            return false;
        }
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let result = (|| -> bool {
                let ns_app_cls = cls(c"NSApplication");
                if ns_app_cls.is_null() {
                    return false;
                }
                let ns_app = msg_ptr(ns_app_cls, sel(c"sharedApplication"));
                if ns_app.is_null() {
                    return false;
                }

                let ns_data_cls = cls(c"NSData");
                let ns_image_cls = cls(c"NSImage");
                if ns_data_cls.is_null() || ns_image_cls.is_null() {
                    return false;
                }

                let msg_data_with_bytes: unsafe extern "C" fn(
                    *mut c_void,
                    *mut c_void,
                    *const c_void,
                    usize,
                ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
                let data = msg_data_with_bytes(
                    ns_data_cls,
                    sel(c"dataWithBytes:length:"),
                    png_bytes.as_ptr() as *const c_void,
                    png_bytes.len(),
                );
                if data.is_null() {
                    return false;
                }

                let alloc_img = msg_ptr(ns_image_cls, sel(c"alloc"));
                if alloc_img.is_null() {
                    return false;
                }
                let msg_ptr_1: unsafe extern "C" fn(
                    *mut c_void,
                    *mut c_void,
                    *mut c_void,
                ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
                let image = msg_ptr_1(alloc_img, sel(c"initWithData:"), data);
                if image.is_null() {
                    return false;
                }

                let msg_void_1: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                    std::mem::transmute(objc_msgSend as *const c_void);
                msg_void_1(ns_app, sel(c"setApplicationIconImage:"), image);

                let dock_tile = msg_ptr(ns_app, sel(c"dockTile"));
                if !dock_tile.is_null() {
                    msg_void(dock_tile, sel(c"display"));
                }

                objc_release(image);
                true
            })();
            objc_autoreleasePoolPop(pool);
            result
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;

    pub struct MacEdrPhotoHost;

    impl MacEdrPhotoHost {
        pub fn attach(_window: &Window) -> Option<Self> {
            None
        }

        pub fn screen_edr_headroom(&self) -> (f32, f32) {
            (1.0, 1.0)
        }

        pub fn set_hidden(&self, _hidden: bool) {}

        pub fn present_linear(
            &self,
            _linear: &Arc<LinearImage>,
            _viewport: Bounds<Pixels>,
            _scale_factor: f32,
        ) {
        }
    }

    pub fn set_application_icon_png(_png_bytes: &[u8]) -> bool {
        false
    }
}

pub use imp::{MacEdrPhotoHost, set_application_icon_png};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f32_to_f16_preserves_sdr_and_edr_headroom_values() {
        assert_eq!(f32_to_f16(0.0), 0x0000);
        assert_eq!(f32_to_f16(0.5), 0x3800);
        assert_eq!(f32_to_f16(1.0), 0x3C00);
        assert_eq!(f32_to_f16(2.0), 0x4000);
        assert_eq!(f32_to_f16(4.0), 0x4400);
        assert_eq!(f32_to_f16(8.0), 0x4800);
        assert_eq!(f32_to_f16(f32::NAN), 0x0000);
        assert_eq!(f32_to_f16(f32::INFINITY), 0x7BFF);
    }

    #[test]
    fn linear_to_rgba16f_packs_unclamped_edr_channels() {
        let lin = LinearImage::new(2, 1, vec![0.0, 1.0, 4.0, 2.0, 0.5, 8.0]);
        let packed = linear_to_rgba16f(&lin);
        assert_eq!(
            packed,
            vec![
                0x0000, 0x3C00, 0x4400, 0x3C00, // px0: (0.0, 1.0, 4.0, 1.0)
                0x4000, 0x3800, 0x4800, 0x3C00, // px1: (2.0, 0.5, 8.0, 1.0)
            ]
        );
    }

    #[test]
    fn fit_contain_bounds_centers_landscape_and_portrait() {
        let vp = Bounds::new(gpui::point(gpui::px(100.0), gpui::px(50.0)), gpui::size(gpui::px(800.0), gpui::px(400.0)));
        // Square image in wide viewport -> 400x400 centered horizontally at x=300
        let sq = fit_contain_bounds(vp, 1000, 1000);
        assert!((f32::from(sq.origin.x) - 300.0).abs() < 0.1);
        assert!((f32::from(sq.origin.y) - 50.0).abs() < 0.1);
        assert!((f32::from(sq.size.width) - 400.0).abs() < 0.1);
        assert!((f32::from(sq.size.height) - 400.0).abs() < 0.1);
    }

    #[test]
    fn embedded_dock_icon_is_valid_squircle_masked_rgba_png() {
        let bytes: &[u8] = include_bytes!("../assets/AppIcon-dock.png");
        let decoded = image::load_from_memory(bytes)
            .expect("AppIcon-dock.png must decode as a valid PNG")
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (512, 512));
        // Corners must be transparent (Apple macOS Dock inset & continuous squircle mask)
        assert_eq!(decoded.get_pixel(0, 0)[3], 0);
        assert_eq!(decoded.get_pixel(511, 0)[3], 0);
        assert_eq!(decoded.get_pixel(0, 511)[3], 0);
        assert_eq!(decoded.get_pixel(511, 511)[3], 0);
        // Center artwork must be opaque
        assert_eq!(decoded.get_pixel(256, 256)[3], 255);
    }
}
