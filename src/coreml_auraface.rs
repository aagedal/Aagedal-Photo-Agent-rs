//! SwiftUI's Core ML copy of AuraFace (`AuraFaceR100.mlmodelc`), reused on macOS so a Mac
//! that already has the SwiftUI app needs no 261 MB `glintr100.onnx` download.
//!
//! The Core ML package is SwiftUI's reviewed conversion of the same pinned `glintr100.onnx`
//! (Apache-2.0), checked against it by cosine similarity, so its embeddings share the ONNX
//! model's space (`componentID` `auraface-r100-coreml`, embedding-space version 3).
//!
//! SwiftUI keeps the model in two places, and prefers the first, as this module does:
//! 1. the downloaded component, `<SwiftUI Application Support>/Components/AuraFace/current/`,
//!    with its `pinned-revision.json` receipt;
//! 2. the app bundle, `Aagedal Photo Agent.app/Contents/Resources/AuraFaceR100.mlmodelc`.
//!
//! Nothing here writes into SwiftUI's folders; the model is loaded in place.

use std::path::{Path, PathBuf};

use serde_json::Value;

pub const COMPONENT_ID: &str = "auraface-r100-coreml";
pub const MODEL_VERSION: &str = "AuraFace-v1/glintr100";
pub const EMBEDDING_VERSION: i64 = 3;
const COMPILED_DIR: &str = "AuraFaceR100.mlmodelc";
const RECEIPT_FILE: &str = "pinned-revision.json";
const SWIFTUI_APP_NAME: &str = "Aagedal Photo Agent.app";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreMlModelSource {
    /// SwiftUI's downloaded, receipt-pinned component.
    DownloadedComponent,
    /// The copy bundled inside the SwiftUI app.
    AppBundle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedCoreMlModel {
    pub path: PathBuf,
    pub source: CoreMlModelSource,
}

/// `AuraFaceComponentStore.current`.
pub fn component_dir() -> PathBuf {
    crate::app_paths::swift_app_support_dir().join("Components/AuraFace/current")
}

/// Where the SwiftUI app may be installed. Skipped when tests redirect the data folder, so
/// they never pick up a real installation.
fn app_bundle_candidates() -> Vec<PathBuf> {
    if crate::app_paths::data_dir_override().is_some() {
        return Vec::new();
    }
    let mut out = vec![PathBuf::from("/Applications").join(SWIFTUI_APP_NAME)];
    if let Some(home) = std::env::var_os("HOME") {
        out.push(PathBuf::from(home).join("Applications").join(SWIFTUI_APP_NAME));
    }
    out
}

/// The compiled model's files exist and are non-empty. Core ML itself rejects a corrupt model
/// at load time; this only screens out half-copied or missing folders cheaply.
pub fn is_compiled_model_dir(dir: &Path) -> bool {
    let non_empty = |rel: &str| {
        std::fs::metadata(dir.join(rel))
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false)
    };
    non_empty("model.mil") && non_empty("coremldata.bin") && non_empty("weights/weight.bin")
}

/// SwiftUI's `pinned-revision.json` names this exact component, model and embedding space.
pub fn receipt_matches(receipt: &Value) -> bool {
    receipt.get("componentID").and_then(Value::as_str) == Some(COMPONENT_ID)
        && receipt.get("modelVersion").and_then(Value::as_str) == Some(MODEL_VERSION)
        && receipt.get("embeddingVersion").and_then(Value::as_i64) == Some(EMBEDDING_VERSION)
}

fn downloaded_component_in(dir: &Path) -> Option<PathBuf> {
    let receipt: Value =
        serde_json::from_slice(&std::fs::read(dir.join(RECEIPT_FILE)).ok()?).ok()?;
    let compiled = dir.join(COMPILED_DIR);
    (receipt_matches(&receipt) && is_compiled_model_dir(&compiled)).then_some(compiled)
}

fn bundled_model_in(app: &Path) -> Option<PathBuf> {
    let compiled = app.join("Contents/Resources").join(COMPILED_DIR);
    is_compiled_model_dir(&compiled).then_some(compiled)
}

/// Finds SwiftUI's Core ML AuraFace, preferring the downloaded component as SwiftUI does.
/// Always `None` off macOS. Only cheap file checks; safe to call from the UI thread.
pub fn locate() -> Option<LocatedCoreMlModel> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    if let Some(path) = downloaded_component_in(&component_dir()) {
        return Some(LocatedCoreMlModel { path, source: CoreMlModelSource::DownloadedComponent });
    }
    app_bundle_candidates().iter().find_map(|app| {
        bundled_model_in(app)
            .map(|path| LocatedCoreMlModel { path, source: CoreMlModelSource::AppBundle })
    })
}

/// 512-d L2-normalized embedding of a prepared `[1, 3, 112, 112]` RGB input (normalized
/// `(x − 127.5) / 127.5`), through SwiftUI's Core ML model. `None` when the model is missing,
/// failed to load, or the prediction failed; the caller then falls back to ONNX.
pub fn embed(input: &[f32]) -> Option<Vec<f32>> {
    #[cfg(target_os = "macos")]
    {
        let model = coreml::shared_model()?;
        let mut vec = model.predict(input)?;
        let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !norm.is_finite() || norm <= 1e-12 {
            return None;
        }
        vec.iter_mut().for_each(|v| *v /= norm);
        Some(vec)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = input;
        None
    }
}

#[cfg(target_os = "macos")]
mod coreml {
    use std::ffi::{CStr, c_char, c_void};
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::{Arc, Mutex, OnceLock};

    type Id = *mut c_void;
    type Sel = *mut c_void;

    #[link(name = "objc", kind = "dylib")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_msgSend();
    }

    #[link(name = "CoreML", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    /// `MLMultiArrayDataTypeFloat32`.
    const ML_FLOAT32: isize = 0x10000 | 32;
    /// `MLComputeUnitsAll`.
    const ML_COMPUTE_UNITS_ALL: isize = 2;
    const INPUT_LEN: usize = 3 * 112 * 112;

    unsafe fn sel(name: &CStr) -> Sel {
        unsafe { sel_registerName(name.as_ptr()) }
    }

    unsafe fn class(name: &CStr) -> Id {
        unsafe { objc_getClass(name.as_ptr()) }
    }

    unsafe fn msg0(obj: Id, s: &CStr) -> Id {
        let f: unsafe extern "C" fn(Id, Sel) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, sel(s)) }
    }

    unsafe fn msg1(obj: Id, s: &CStr, a: Id) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, sel(s), a) }
    }

    unsafe fn msg_err(obj: Id, s: &CStr, a: Id) -> Id {
        let mut err: Id = ptr::null_mut();
        let f: unsafe extern "C" fn(Id, Sel, Id, *mut Id) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(obj, sel(s), a, &mut err) }
    }

    unsafe fn nsstring(text: &str) -> Id {
        let c = std::ffi::CString::new(text).unwrap_or_default();
        let f: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(class(c"NSString"), sel(c"stringWithUTF8String:"), c.as_ptr()) }
    }

    unsafe fn nsnumber(value: isize) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, isize) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { f(class(c"NSNumber"), sel(c"numberWithInteger:"), value) }
    }

    /// A loaded `MLModel`, retained for the process lifetime of this value.
    pub struct Model {
        model: Id,
        /// Core ML predictions on one `MLModel` are serialized, as Rust's ONNX session is.
        lock: Mutex<()>,
    }

    // SAFETY: the `MLModel` is only messaged under `lock`, and retain/release are thread-safe.
    unsafe impl Send for Model {}
    unsafe impl Sync for Model {}

    impl Drop for Model {
        fn drop(&mut self) {
            unsafe {
                let f: unsafe extern "C" fn(Id, Sel) =
                    std::mem::transmute(objc_msgSend as *const ());
                f(self.model, sel(c"release"));
            }
        }
    }

    impl Model {
        pub fn load(path: &Path) -> Option<Self> {
            let path = path.to_str()?;
            unsafe {
                let pool = objc_autoreleasePoolPush();
                let model = (|| {
                    let url_fn: unsafe extern "C" fn(Id, Sel, Id, i8) -> Id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let url = url_fn(
                        class(c"NSURL"),
                        sel(c"fileURLWithPath:isDirectory:"),
                        nsstring(path),
                        1,
                    );
                    let config = msg0(msg0(class(c"MLModelConfiguration"), c"alloc"), c"init");
                    if url.is_null() || config.is_null() {
                        return None;
                    }
                    let set_units: unsafe extern "C" fn(Id, Sel, isize) =
                        std::mem::transmute(objc_msgSend as *const ());
                    set_units(config, sel(c"setComputeUnits:"), ML_COMPUTE_UNITS_ALL);
                    let mut err: Id = ptr::null_mut();
                    let load: unsafe extern "C" fn(Id, Sel, Id, Id, *mut Id) -> Id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let model = load(
                        class(c"MLModel"),
                        sel(c"modelWithContentsOfURL:configuration:error:"),
                        url,
                        config,
                        &mut err,
                    );
                    msg0(config, c"release");
                    if model.is_null() {
                        return None;
                    }
                    Some(msg0(model, c"retain"))
                })();
                objc_autoreleasePoolPop(pool);
                model.map(|model| Model { model, lock: Mutex::new(()) })
            }
        }

        /// Raw (not yet normalized) `embedding` output for one prepared input.
        pub fn predict(&self, input: &[f32]) -> Option<Vec<f32>> {
            if input.len() != INPUT_LEN {
                return None;
            }
            let _guard = self.lock.lock().ok()?;
            unsafe {
                let pool = objc_autoreleasePoolPush();
                let out = (|| {
                    let dims = [nsnumber(1), nsnumber(3), nsnumber(112), nsnumber(112)];
                    let array_fn: unsafe extern "C" fn(Id, Sel, *const Id, usize) -> Id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let shape = array_fn(
                        class(c"NSArray"),
                        sel(c"arrayWithObjects:count:"),
                        dims.as_ptr(),
                        dims.len(),
                    );
                    let mut err: Id = ptr::null_mut();
                    let init_array: unsafe extern "C" fn(Id, Sel, Id, isize, *mut Id) -> Id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let multi = init_array(
                        msg0(class(c"MLMultiArray"), c"alloc"),
                        sel(c"initWithShape:dataType:error:"),
                        shape,
                        ML_FLOAT32,
                        &mut err,
                    );
                    if multi.is_null() {
                        return None;
                    }
                    // A freshly made MLMultiArray is contiguous row-major, as SwiftUI assumes.
                    let data = msg0(multi, c"dataPointer") as *mut f32;
                    if data.is_null() {
                        msg0(multi, c"release");
                        return None;
                    }
                    ptr::copy_nonoverlapping(input.as_ptr(), data, INPUT_LEN);

                    let value = msg1(class(c"MLFeatureValue"), c"featureValueWithMultiArray:", multi);
                    msg0(multi, c"release");
                    let dict_fn: unsafe extern "C" fn(Id, Sel, Id, Id) -> Id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let dict = dict_fn(
                        class(c"NSDictionary"),
                        sel(c"dictionaryWithObject:forKey:"),
                        value,
                        nsstring("input"),
                    );
                    let provider = msg_err(
                        msg0(class(c"MLDictionaryFeatureProvider"), c"alloc"),
                        c"initWithDictionary:error:",
                        dict,
                    );
                    if value.is_null() || dict.is_null() || provider.is_null() {
                        return None;
                    }
                    let output = msg_err(self.model, c"predictionFromFeatures:error:", provider);
                    msg0(provider, c"release");
                    if output.is_null() {
                        return None;
                    }
                    let feature = msg1(output, c"featureValueForName:", nsstring("embedding"));
                    let result = if feature.is_null() {
                        ptr::null_mut()
                    } else {
                        msg0(feature, c"multiArrayValue")
                    };
                    if result.is_null() {
                        return None;
                    }
                    let count_fn: unsafe extern "C" fn(Id, Sel) -> isize =
                        std::mem::transmute(objc_msgSend as *const ());
                    let count = count_fn(result, sel(c"count"));
                    if count != 512 {
                        return None;
                    }
                    // `objectAtIndexedSubscript:` reads by linear index whatever the element
                    // type (Float16/32, Double), like SwiftUI's non-contiguous fallback.
                    let at: unsafe extern "C" fn(Id, Sel, isize) -> Id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let float_value: unsafe extern "C" fn(Id, Sel) -> f32 =
                        std::mem::transmute(objc_msgSend as *const ());
                    let mut vec = Vec::with_capacity(512);
                    for i in 0..count {
                        let n = at(result, sel(c"objectAtIndexedSubscript:"), i);
                        if n.is_null() {
                            return None;
                        }
                        vec.push(float_value(n, sel(c"floatValue")));
                    }
                    vec.iter().all(|v| v.is_finite()).then_some(vec)
                })();
                objc_autoreleasePoolPop(pool);
                out
            }
        }
    }

    enum Slot {
        Unloaded,
        Loaded(PathBuf, Arc<Model>),
        /// Loading this path failed; not retried unless the located path changes.
        Failed(PathBuf),
    }

    fn slot() -> &'static Mutex<Slot> {
        static SLOT: OnceLock<Mutex<Slot>> = OnceLock::new();
        SLOT.get_or_init(|| Mutex::new(Slot::Unloaded))
    }

    pub fn shared_model() -> Option<Arc<Model>> {
        let path = super::locate()?.path;
        let mut slot = slot().lock().ok()?;
        match &*slot {
            Slot::Loaded(loaded, model) if *loaded == path => return Some(Arc::clone(model)),
            Slot::Failed(failed) if *failed == path => return None,
            _ => {}
        }
        match Model::load(&path) {
            Some(model) => {
                let model = Arc::new(model);
                *slot = Slot::Loaded(path, Arc::clone(&model));
                Some(model)
            }
            None => {
                eprintln!("[apa-faces] Core ML could not load {}", path.display());
                *slot = Slot::Failed(path);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write_compiled(dir: &Path) {
        std::fs::create_dir_all(dir.join("weights")).unwrap();
        for rel in ["model.mil", "coremldata.bin", "weights/weight.bin"] {
            std::fs::write(dir.join(rel), b"x").unwrap();
        }
    }

    #[test]
    fn receipt_must_name_this_component_model_and_space() {
        let good = json!({
            "componentID": COMPONENT_ID, "modelVersion": MODEL_VERSION, "embeddingVersion": 3,
        });
        assert!(receipt_matches(&good));
        for (key, value) in [
            ("componentID", json!("other")),
            ("modelVersion", json!("AuraFace-v2")),
            ("embeddingVersion", json!(4)),
        ] {
            let mut bad = good.clone();
            bad[key] = value;
            assert!(!receipt_matches(&bad), "{key}");
        }
    }

    #[test]
    fn finds_a_downloaded_component_only_with_its_receipt_and_files() {
        let tmp = std::env::temp_dir().join(format!("apa-coreml-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let current = tmp.join("current");
        write_compiled(&current.join(COMPILED_DIR));
        assert_eq!(downloaded_component_in(&current), None, "no receipt");
        std::fs::write(
            current.join(RECEIPT_FILE),
            json!({"componentID": COMPONENT_ID, "modelVersion": MODEL_VERSION, "embeddingVersion": 3})
                .to_string(),
        )
        .unwrap();
        assert_eq!(downloaded_component_in(&current), Some(current.join(COMPILED_DIR)));
        std::fs::remove_file(current.join(COMPILED_DIR).join("weights/weight.bin")).unwrap();
        assert_eq!(downloaded_component_in(&current), None, "half-copied model");

        let app = tmp.join(SWIFTUI_APP_NAME);
        assert_eq!(bundled_model_in(&app), None);
        write_compiled(&app.join("Contents/Resources").join(COMPILED_DIR));
        assert_eq!(bundled_model_in(&app), Some(app.join("Contents/Resources").join(COMPILED_DIR)));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Runs only where SwiftUI's model is installed: Core ML and ONNX AuraFace must agree on
    /// the same aligned face, or the two apps' face data would drift apart.
    #[test]
    fn coreml_matches_onnx_when_both_are_installed() {
        let Some(located) = locate_real() else { return };
        if !crate::face_models::is_model_installed(&crate::face_models::AURAFACE_SPEC) {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let model = coreml::Model::load(&located.path).expect("Core ML loads SwiftUI's model");
            let mut face = image::RgbImage::new(112, 112);
            for (x, y, px) in face.enumerate_pixels_mut() {
                *px = image::Rgb([(x * 2) as u8, (y * 2) as u8, ((x + y) % 256) as u8]);
            }
            let input = crate::face_models::prepare_auraface_input(&face);
            let mut coreml = model.predict(&input).expect("Core ML predicts");
            let norm: f32 = coreml.iter().map(|v| v * v).sum::<f32>().sqrt();
            coreml.iter_mut().for_each(|v| *v /= norm);
            let onnx = crate::face_models::embed_face_auraface_onnx(&face).expect("ONNX embeds");
            let cosine: f32 = coreml.iter().zip(&onnx).map(|(a, b)| a * b).sum();
            eprintln!("Core ML vs ONNX cosine: {cosine}");
            assert!(cosine > 0.99, "Core ML vs ONNX cosine {cosine}");
        }
        #[cfg(not(target_os = "macos"))]
        let _ = located;
    }

    /// `locate()` ignoring the test data-dir override, so the real installation is found.
    fn locate_real() -> Option<LocatedCoreMlModel> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let component = home.join("Library/Application Support/Aagedal Photo Agent/Components/AuraFace/current");
        if let Some(path) = downloaded_component_in(&component) {
            return Some(LocatedCoreMlModel { path, source: CoreMlModelSource::DownloadedComponent });
        }
        bundled_model_in(&PathBuf::from("/Applications").join(SWIFTUI_APP_NAME))
            .map(|path| LocatedCoreMlModel { path, source: CoreMlModelSource::AppBundle })
    }
}
