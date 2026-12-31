//! Text recognition for jersey numbers.
//!
//! [`TextRecognizer`] is the engine seam: on macOS it is Apple Vision's
//! `VNRecognizeTextRequest`, configured exactly like SwiftUI's `JerseyDetectionService`
//! (`.accurate`, no language correction, `["en"]`, top candidate only). Elsewhere it is
//! PaddleOCR through ONNX Runtime ([`paddle`], gap item S20) once its models are downloaded,
//! and [`UnavailableRecognizer`] ("OCR unavailable") until then. The `sports.ocrEngine`
//! setting (Rust-only) can pick PaddleOCR on macOS too.
//!
//! Boxes come back in Vision coordinates (normalised, origin bottom-left) relative to the image
//! passed in, so callers can map tile results into full-frame space like SwiftUI does.

use crate::jersey_data::VisionRect;
use image::RgbaImage;
use std::fmt;

pub mod paddle;

/// One recognised line of text (Vision's top candidate for an observation).
#[derive(Debug, Clone, PartialEq)]
pub struct TextObservation {
    pub text: String,
    /// Engine confidence 0…1 (Vision reports coarse steps: ≈0.3 / 0.5 / 1.0).
    pub confidence: f32,
    /// Vision-normalised box within the recognised image.
    pub bounding_box: VisionRect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrError {
    /// No OCR engine on this platform or build.
    Unavailable,
    /// The engine ran and failed for this image.
    Failed(String),
}

impl fmt::Display for OcrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OcrError::Unavailable => f.write_str(tr!("OCR unavailable")),
            OcrError::Failed(message) => f.write_str(&tr!("Text recognition failed: %@", message)),
        }
    }
}

impl std::error::Error for OcrError {}

/// An OCR engine. Implementations must be thread-safe: the jersey pass calls `recognize` from
/// several worker threads at once.
pub trait TextRecognizer: Send + Sync {
    /// Short engine name for logs ("Apple Vision", "PaddleOCR", …).
    fn engine_name(&self) -> &'static str;

    /// Whether `recognize` can succeed on this machine.
    fn is_available(&self) -> bool {
        true
    }

    /// Recognise text lines in `image`.
    fn recognize(&self, image: &RgbaImage) -> Result<Vec<TextObservation>, OcrError>;

    /// Tile grids the jersey pass reads after the full frame (SwiftUI's 3×3 and 4×4).
    fn tile_grids(&self) -> &'static [u32] {
        &[3, 4]
    }

    /// Recognise text in one tile of a larger frame.
    fn recognize_tile(&self, image: &RgbaImage) -> Result<Vec<TextObservation>, OcrError> {
        self.recognize(image)
    }
}

/// Which engine reads jersey numbers (`sports.ocrEngine`, Rust-only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrEnginePreference {
    /// Apple Vision on macOS, PaddleOCR elsewhere.
    Auto,
    AppleVision,
    Paddle,
}

impl OcrEnginePreference {
    pub const KEY: &'static str = "sports.ocrEngine";
    pub const ALL: [Self; 3] = [Self::Auto, Self::AppleVision, Self::Paddle];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::AppleVision => "appleVision",
            Self::Paddle => "paddle",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::AppleVision => "Apple Vision",
            Self::Paddle => "PaddleOCR",
        }
    }

    pub fn from_raw(raw: &str) -> Self {
        match raw {
            "appleVision" => Self::AppleVision,
            "paddle" => Self::Paddle,
            _ => Self::Auto,
        }
    }

    pub fn current() -> Self {
        crate::swift_defaults::shared().string(Self::KEY).map_or(Self::Auto, |raw| Self::from_raw(&raw))
    }

    pub fn save(self) {
        let _ = crate::swift_defaults::shared().set_string(Self::KEY, self.raw_value());
    }
}

/// Placeholder engine for platforms without OCR.
#[cfg_attr(target_os = "macos", allow(dead_code))]
#[derive(Debug, Default, Clone, Copy)]
pub struct UnavailableRecognizer;

impl TextRecognizer for UnavailableRecognizer {
    fn engine_name(&self) -> &'static str {
        "none"
    }

    fn is_available(&self) -> bool {
        false
    }

    fn recognize(&self, _image: &RgbaImage) -> Result<Vec<TextObservation>, OcrError> {
        Err(OcrError::Unavailable)
    }
}

/// The engine the jersey pass uses: the preference, else the platform's default.
pub fn default_recognizer() -> std::sync::Arc<dyn TextRecognizer> {
    recognizer_for(OcrEnginePreference::current())
}

pub fn recognizer_for(preference: OcrEnginePreference) -> std::sync::Arc<dyn TextRecognizer> {
    #[cfg(target_os = "macos")]
    {
        match preference {
            OcrEnginePreference::Paddle => std::sync::Arc::new(paddle::PaddleRecognizer),
            OcrEnginePreference::Auto | OcrEnginePreference::AppleVision => {
                std::sync::Arc::new(apple_vision::AppleVisionRecognizer)
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = preference;
        if paddle::is_installed() {
            std::sync::Arc::new(paddle::PaddleRecognizer)
        } else {
            std::sync::Arc::new(UnavailableRecognizer)
        }
    }
}

/// Why no jersey pass can run, for the scan's message: SwiftUI's "OCR unavailable", or the
/// model download PaddleOCR needs.
pub fn unavailable_message(recognizer: &dyn TextRecognizer) -> String {
    if recognizer.engine_name() == "PaddleOCR" || recognizer.engine_name() == "none" {
        tr!(
            "Download the jersey OCR model (%.1f MB) in Settings › Transcription & Tools.",
            paddle::total_bytes() as f64 / 1_000_000.0
        )
    } else {
        OcrError::Unavailable.to_string()
    }
}

#[cfg(all(target_os = "macos", test))]
pub use apple_vision::AppleVisionRecognizer;

#[cfg(target_os = "macos")]
mod apple_vision {
    //! Raw Objective-C FFI to `VNRecognizeTextRequest`, following the face detector's pattern in
    //! `src/faces.rs` (owned RGBA bytes → CGImage → VNImageRequestHandler).
    use super::{OcrError, TextObservation, TextRecognizer};
    use crate::jersey_data::VisionRect;
    use image::RgbaImage;
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr;

    type Id = *mut c_void;
    type Sel = *mut c_void;
    type Class = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[link(name = "objc", kind = "dylib")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Class;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_msgSend();
        #[cfg(target_arch = "x86_64")]
        fn objc_msgSend_stret();
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGDataProviderCreateWithData(
            info: *mut c_void,
            data: *const u8,
            size: usize,
            release_data: *const c_void,
        ) -> *mut c_void;
        fn CGDataProviderRelease(provider: *mut c_void);
        fn CGImageCreate(
            width: usize,
            height: usize,
            bits_per_component: usize,
            bits_per_pixel: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
            provider: *mut c_void,
            decode: *const f64,
            should_interpolate: bool,
            intent: i32,
        ) -> *mut c_void;
        fn CGImageRelease(image: *mut c_void);
    }

    // Force-link Vision & Foundation so VNRecognizeTextRequest is registered at runtime.
    #[link(name = "Vision", kind = "framework")]
    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    /// `VNRequestTextRecognitionLevelAccurate`.
    const RECOGNITION_LEVEL_ACCURATE: isize = 0;

    #[inline]
    unsafe fn sel(name: &CStr) -> Sel {
        unsafe { sel_registerName(name.as_ptr()) }
    }

    #[inline]
    unsafe fn msg_id(obj: Id, s: Sel) -> Id {
        let f: unsafe extern "C" fn(Id, Sel) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_void(obj: Id, s: Sel) {
        let f: unsafe extern "C" fn(Id, Sel) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_usize(obj: Id, s: Sel) -> usize {
        let f: unsafe extern "C" fn(Id, Sel) -> usize =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_f32(obj: Id, s: Sel) -> f32 {
        let f: unsafe extern "C" fn(Id, Sel) -> f32 =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s) }
    }

    #[inline]
    unsafe fn msg_id_arg(obj: Id, s: Sel, arg: Id) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s, arg) }
    }

    #[inline]
    unsafe fn msg_void_id(obj: Id, s: Sel, arg: Id) {
        let f: unsafe extern "C" fn(Id, Sel, Id) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s, arg) }
    }

    #[inline]
    unsafe fn msg_void_isize(obj: Id, s: Sel, arg: isize) {
        let f: unsafe extern "C" fn(Id, Sel, isize) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s, arg) }
    }

    /// Objective-C `BOOL` argument: `i8` on x86_64, `bool` on arm64; both travel as an integer.
    #[inline]
    unsafe fn msg_void_bool(obj: Id, s: Sel, arg: bool) {
        let f: unsafe extern "C" fn(Id, Sel, i8) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, s, arg as i8) }
    }

    #[inline]
    unsafe fn msg_cgrect(obj: Id, s: Sel) -> CGRect {
        #[cfg(target_arch = "aarch64")]
        {
            let f: unsafe extern "C" fn(Id, Sel) -> CGRect =
                unsafe { std::mem::transmute(objc_msgSend as *const ()) };
            unsafe { f(obj, s) }
        }
        #[cfg(target_arch = "x86_64")]
        {
            let mut rect = CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize { width: 0.0, height: 0.0 },
            };
            let f: unsafe extern "C" fn(*mut CGRect, Id, Sel) =
                unsafe { std::mem::transmute(objc_msgSend_stret as *const ()) };
            unsafe { f(&mut rect, obj, s) };
            rect
        }
    }

    /// `NSString` → Rust `String` (empty for nil).
    unsafe fn ns_string(obj: Id) -> String {
        if obj.is_null() {
            return String::new();
        }
        let f: unsafe extern "C" fn(Id, Sel) -> *const c_char =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        let p = unsafe { f(obj, sel(c"UTF8String")) };
        if p.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }

    /// Apple Vision OCR (`VNRecognizeTextRequest`).
    #[derive(Debug, Default, Clone, Copy)]
    pub struct AppleVisionRecognizer;

    impl TextRecognizer for AppleVisionRecognizer {
        fn engine_name(&self) -> &'static str {
            "Apple Vision"
        }

        fn is_available(&self) -> bool {
            unsafe { !objc_getClass(c"VNRecognizeTextRequest".as_ptr()).is_null() }
        }

        fn recognize(&self, image: &RgbaImage) -> Result<Vec<TextObservation>, OcrError> {
            let (w, h) = image.dimensions();
            if w < 4 || h < 4 {
                return Ok(Vec::new());
            }
            unsafe {
                let pool = objc_autoreleasePoolPush();
                let result = recognize_in_pool(image.as_raw(), w as usize, h as usize);
                objc_autoreleasePoolPop(pool);
                result
            }
        }
    }

    unsafe fn recognize_in_pool(
        bytes: &[u8],
        w: usize,
        h: usize,
    ) -> Result<Vec<TextObservation>, OcrError> {
        unsafe {
            let req_cls = objc_getClass(c"VNRecognizeTextRequest".as_ptr());
            let handler_cls = objc_getClass(c"VNImageRequestHandler".as_ptr());
            let array_cls = objc_getClass(c"NSArray".as_ptr());
            let dict_cls = objc_getClass(c"NSDictionary".as_ptr());
            let string_cls = objc_getClass(c"NSString".as_ptr());
            if req_cls.is_null()
                || handler_cls.is_null()
                || array_cls.is_null()
                || dict_cls.is_null()
                || string_cls.is_null()
            {
                return Err(OcrError::Unavailable);
            }

            let color_space = CGColorSpaceCreateDeviceRGB();
            if color_space.is_null() {
                return Err(OcrError::Failed("no colour space".into()));
            }
            let owned_bytes: Box<[u8]> = bytes.to_vec().into_boxed_slice();
            let owned_len = owned_bytes.len();
            let owned_ptr = Box::into_raw(owned_bytes);
            extern "C" fn release_boxed_rgba(info: *mut c_void, _data: *const c_void, size: usize) {
                if !info.is_null() {
                    unsafe {
                        let slice_ptr = std::ptr::slice_from_raw_parts_mut(info as *mut u8, size);
                        drop(Box::from_raw(slice_ptr));
                    }
                }
            }
            let provider = CGDataProviderCreateWithData(
                owned_ptr as *mut u8 as *mut c_void,
                owned_ptr as *const u8,
                owned_len,
                release_boxed_rgba as *const c_void,
            );
            if provider.is_null() {
                drop(Box::from_raw(owned_ptr));
                CGColorSpaceRelease(color_space);
                return Err(OcrError::Failed("no data provider".into()));
            }
            // kCGImageAlphaNoneSkipLast (5) | kCGBitmapByteOrderDefault (0)
            let cg_image =
                CGImageCreate(w, h, 8, 32, w * 4, color_space, 5, provider, ptr::null(), false, 0);
            CGDataProviderRelease(provider);
            CGColorSpaceRelease(color_space);
            if cg_image.is_null() {
                return Err(OcrError::Failed("could not create CGImage".into()));
            }

            let sel_alloc = sel(c"alloc");
            let sel_init = sel(c"init");
            let sel_release = sel(c"release");

            let request = msg_id(msg_id(req_cls, sel_alloc), sel_init);
            if request.is_null() {
                CGImageRelease(cg_image);
                return Err(OcrError::Unavailable);
            }
            // SwiftUI JerseyDetectionService.recognizeNumbers configuration.
            msg_void_isize(request, sel(c"setRecognitionLevel:"), RECOGNITION_LEVEL_ACCURATE);
            msg_void_bool(request, sel(c"setUsesLanguageCorrection:"), false);
            let string_with_utf8: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            let en = string_with_utf8(string_cls, sel(c"stringWithUTF8String:"), c"en".as_ptr());
            let languages = msg_id_arg(array_cls, sel(c"arrayWithObject:"), en);
            msg_void_id(request, sel(c"setRecognitionLanguages:"), languages);

            let options = msg_id(dict_cls, sel(c"dictionary"));
            let handler_alloc = msg_id(handler_cls, sel_alloc);
            let init_cg: unsafe extern "C" fn(Id, Sel, *mut c_void, Id) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            let handler = init_cg(handler_alloc, sel(c"initWithCGImage:options:"), cg_image, options);
            if handler.is_null() {
                msg_void(request, sel_release);
                CGImageRelease(cg_image);
                return Err(OcrError::Failed("could not create request handler".into()));
            }

            let req_array = msg_id_arg(array_cls, sel(c"arrayWithObject:"), request);
            // Objective-C BOOL is `i8` on x86_64; never transmute directly to Rust `bool`.
            let mut err: Id = ptr::null_mut();
            let perform_fn: unsafe extern "C" fn(Id, Sel, Id, *mut Id) -> i8 =
                std::mem::transmute(objc_msgSend as *const ());
            let ok = perform_fn(handler, sel(c"performRequests:error:"), req_array, &mut err) != 0;

            let outcome = if ok {
                let mut out = Vec::new();
                let results = msg_id(request, sel(c"results"));
                if !results.is_null() {
                    let count = msg_usize(results, sel(c"count"));
                    let obj_at: unsafe extern "C" fn(Id, Sel, usize) -> Id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let top_candidates: unsafe extern "C" fn(Id, Sel, usize) -> Id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let sel_obj_at = sel(c"objectAtIndex:");
                    let sel_top = sel(c"topCandidates:");
                    let sel_first = sel(c"firstObject");
                    let sel_string = sel(c"string");
                    let sel_conf = sel(c"confidence");
                    let sel_bbox = sel(c"boundingBox");
                    for i in 0..count {
                        let observation = obj_at(results, sel_obj_at, i);
                        if observation.is_null() {
                            continue;
                        }
                        let candidates = top_candidates(observation, sel_top, 1);
                        if candidates.is_null() {
                            continue;
                        }
                        let candidate = msg_id(candidates, sel_first);
                        if candidate.is_null() {
                            continue;
                        }
                        let text = ns_string(msg_id(candidate, sel_string));
                        let confidence = msg_f32(candidate, sel_conf);
                        let rect = msg_cgrect(observation, sel_bbox);
                        out.push(TextObservation {
                            text,
                            confidence,
                            bounding_box: VisionRect::new(
                                rect.origin.x,
                                rect.origin.y,
                                rect.size.width,
                                rect.size.height,
                            ),
                        });
                    }
                }
                Ok(out)
            } else {
                let message = if err.is_null() {
                    "Vision request failed".to_string()
                } else {
                    ns_string(msg_id(err, sel(c"localizedDescription")))
                };
                Err(OcrError::Failed(message))
            };

            msg_void(handler, sel_release);
            msg_void(request, sel_release);
            CGImageRelease(cg_image);
            outcome
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use image::{Rgba, RgbaImage};

    /// 5×7 bitmap digits, row-major, MSB = leftmost column.
    const DIGITS: [[u8; 7]; 10] = [
        [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
    ];

    /// Draw `digits` in a blocky font with its top-left corner at (`x`, `y`), `scale` px per dot.
    pub fn draw_number(img: &mut RgbaImage, digits: &str, x: u32, y: u32, scale: u32, ink: Rgba<u8>) {
        let mut cx = x;
        for ch in digits.chars() {
            let Some(d) = ch.to_digit(10) else { continue };
            for (row, bits) in DIGITS[d as usize].iter().enumerate() {
                for col in 0..5u32 {
                    if bits & (0x10 >> col) != 0 {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                let px = cx + col * scale + dx;
                                let py = y + row as u32 * scale + dy;
                                if px < img.width() && py < img.height() {
                                    img.put_pixel(px, py, ink);
                                }
                            }
                        }
                    }
                }
            }
            cx += 6 * scale;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_engine_reports_swift_style_message() {
        let engine = UnavailableRecognizer;
        assert!(!engine.is_available());
        let err = engine.recognize(&RgbaImage::new(8, 8)).unwrap_err();
        assert_eq!(err.to_string(), "OCR unavailable");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apple_vision_reads_a_generated_number() {
        use image::Rgba;
        let engine = AppleVisionRecognizer;
        if !engine.is_available() {
            return;
        }
        let mut img = RgbaImage::from_pixel(640, 480, Rgba([255, 255, 255, 255]));
        test_support::draw_number(&mut img, "23", 200, 120, 20, Rgba([0, 0, 0, 255]));
        // Vision ignores hard-edged dot-matrix glyphs; a blur makes them read like print.
        let img = image::imageops::blur(&img, 6.0);
        let found = engine.recognize(&img).expect("Vision runs");
        let hit = found.iter().find(|o| o.text.trim() == "23");
        let hit = hit.unwrap_or_else(|| panic!("expected 23, got {found:?}"));
        // The glyphs span x 200…420 and y 120…260 (top-left) → Vision y ≈ 0.46…0.75.
        let b = hit.bounding_box;
        assert!(b.mid_x() > 0.3 && b.mid_x() < 0.7, "{b:?}");
        assert!(b.mid_y() > 0.45 && b.mid_y() < 0.8, "{b:?}");
        assert!(hit.confidence > 0.0);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod real_photo_tests {
    use super::*;

    /// `APA_JERSEY_SAMPLE_PHOTO=/tmp/copy.jpg cargo test real_photo_ocr -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_photo_ocr_prints_observations() {
        let Ok(path) = std::env::var("APA_JERSEY_SAMPLE_PHOTO") else { return };
        let img = image::open(&path).unwrap();
        let img = img.resize(4096, 4096, image::imageops::FilterType::Triangle).to_rgba8();
        let found = AppleVisionRecognizer.recognize(&img).unwrap();
        for o in &found {
            eprintln!("{:?} {:.2} {:?}", o.text, o.confidence, o.bounding_box);
        }
        assert!(!found.is_empty());
    }
}

