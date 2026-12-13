use crate::decoder::{
    DecodedWorking, PhotoDecoder, PhotoEntry, RawlerDecoder, bgra8_to_render_image,
    ensure_demo_folder, scan_directory,
};
use crate::edits::{EditSettings, Histogram};
use gpui::prelude::FluentBuilder;
use gpui::{
    Bounds, Context, ElementId, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement,
    PathPromptOptions, Pixels, Render, RenderImage, SharedString, StatefulInteractiveElement,
    Styled, StyledImage, Window, canvas, div, img, px, relative, rgb, rgba,
};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

// Neutral darkroom palette (inspired by Greycard / Lightroom Classic)
const BG_CANVAS: u32 = 0x141416;
const BG_SURFACE: u32 = 0x1d1d21;
const BG_CARD: u32 = 0x26262b;
const BG_CARD_HOVER: u32 = 0x303036;
const BORDER_SUBTLE: u32 = 0x34343c;
const TEXT_PRIMARY: u32 = 0xeaeaf0;
const TEXT_SECONDARY: u32 = 0x9898a4;
const TEXT_MUTED: u32 = 0x6c6c78;
const ACCENT_BLUE: u32 = 0x4c8bf5;
const ACCENT_RAW: u32 = 0xd98a36;
const ACCENT_EDITED: u32 = 0x52c484;

const THUMB_MAX_EDGE: u32 = 380;
const WORKING_MAX_EDGE: u32 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Browser,
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterMode {
    All,
    RawOnly,
    EditedOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridSize {
    Small,
    Medium,
    Large,
}

impl GridSize {
    fn card_width(self) -> f32 {
        match self {
            GridSize::Small => 168.0,
            GridSize::Medium => 224.0,
            GridSize::Large => 300.0,
        }
    }

    fn thumb_height(self) -> f32 {
        match self {
            GridSize::Small => 116.0,
            GridSize::Medium => 156.0,
            GridSize::Large => 210.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SliderParam {
    Exposure,
    Contrast,
    Highlights,
    Shadows,
    Temperature,
    Tint,
    Vibrance,
    Saturation,
}

impl SliderParam {
    fn label(self) -> &'static str {
        match self {
            Self::Exposure => "Exposure",
            Self::Contrast => "Contrast",
            Self::Highlights => "Highlights",
            Self::Shadows => "Shadows",
            Self::Temperature => "Temperature",
            Self::Tint => "Tint",
            Self::Vibrance => "Vibrance",
            Self::Saturation => "Saturation",
        }
    }

    fn range(self) -> (f32, f32) {
        match self {
            Self::Exposure => (-5.0, 5.0),
            _ => (-100.0, 100.0),
        }
    }

    fn step(self) -> f32 {
        match self {
            Self::Exposure => 0.1,
            _ => 5.0,
        }
    }

    fn get(self, s: &EditSettings) -> f32 {
        match self {
            Self::Exposure => s.exposure,
            Self::Contrast => s.contrast,
            Self::Highlights => s.highlights,
            Self::Shadows => s.shadows,
            Self::Temperature => s.temperature,
            Self::Tint => s.tint,
            Self::Vibrance => s.vibrance,
            Self::Saturation => s.saturation,
        }
    }

    fn set(self, s: &mut EditSettings, value: f32) {
        let (min, max) = self.range();
        let clamped = value.clamp(min, max);
        let rounded = match self {
            Self::Exposure => (clamped * 100.0).round() / 100.0,
            _ => clamped.round(),
        };
        match self {
            Self::Exposure => s.exposure = rounded,
            Self::Contrast => s.contrast = rounded,
            Self::Highlights => s.highlights = rounded,
            Self::Shadows => s.shadows = rounded,
            Self::Temperature => s.temperature = rounded,
            Self::Tint => s.tint = rounded,
            Self::Vibrance => s.vibrance = rounded,
            Self::Saturation => s.saturation = rounded,
        }
    }

    fn format_value(self, value: f32) -> String {
        match self {
            Self::Exposure => {
                if value > 0.005 {
                    format!("+{value:.2} EV")
                } else if value < -0.005 {
                    format!("{value:.2} EV")
                } else {
                    "0.00 EV".to_string()
                }
            }
            _ => {
                let v = value.round() as i32;
                if v > 0 {
                    format!("+{v}")
                } else {
                    format!("{v}")
                }
            }
        }
    }

    fn track_tint(self) -> Option<(u32, u32)> {
        match self {
            Self::Temperature => Some((0x3b72c4, 0xd49a3a)),
            Self::Tint => Some((0x3ea668, 0xb84aa8)),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct ActiveSliderDrag {
    param: SliderParam,
    bounds: Bounds<Pixels>,
}

struct ThumbnailEntry {
    image: Arc<RenderImage>,
    elapsed_ms: f32,
    source_kind: &'static str,
}

pub struct PhotoApp {
    focus_handle: FocusHandle,
    decoder: Arc<dyn PhotoDecoder>,

    mode: ViewMode,
    filter: FilterMode,
    grid_size: GridSize,

    current_dir: Option<PathBuf>,
    photos: Vec<PhotoEntry>,
    selected_index: Option<usize>,

    // Per-photo thumbnail cache (keyed by path)
    thumbnails: HashMap<PathBuf, ThumbnailEntry>,
    thumb_load_gen: u64,
    thumb_loaded_count: usize,
    thumb_total_ms: f32,
    thumb_embedded_count: usize,

    // Per-photo non-destructive edit state (persisted to JSON sidecars)
    edits: HashMap<PathBuf, EditSettings>,

    // Active editor state
    edit_load_gen: u64,
    editing_path: Option<PathBuf>,
    working: Option<DecodedWorking>,
    is_developing_raw: bool,
    rendered_preview: Option<Arc<RenderImage>>,
    histogram: Option<Histogram>,
    last_edit_ms: f32,
    show_before: bool,

    // Interactive slider bounds & drag tracking
    slider_bounds: HashMap<SliderParam, Rc<Cell<Bounds<Pixels>>>>,
    active_drag: Option<ActiveSliderDrag>,

    status_message: String,
}

impl PhotoApp {
    pub fn new(initial_dir: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let mut slider_bounds = HashMap::new();
        for param in [
            SliderParam::Exposure,
            SliderParam::Contrast,
            SliderParam::Highlights,
            SliderParam::Shadows,
            SliderParam::Temperature,
            SliderParam::Tint,
            SliderParam::Vibrance,
            SliderParam::Saturation,
        ] {
            slider_bounds.insert(param, Rc::new(Cell::new(Bounds::default())));
        }

        let mut app = Self {
            focus_handle,
            decoder: Arc::new(RawlerDecoder::new()),
            mode: ViewMode::Browser,
            filter: FilterMode::All,
            grid_size: GridSize::Medium,
            current_dir: None,
            photos: Vec::new(),
            selected_index: None,
            thumbnails: HashMap::new(),
            thumb_load_gen: 0,
            thumb_loaded_count: 0,
            thumb_total_ms: 0.0,
            thumb_embedded_count: 0,
            edits: HashMap::new(),
            edit_load_gen: 0,
            editing_path: None,
            working: None,
            is_developing_raw: false,
            rendered_preview: None,
            histogram: None,
            last_edit_ms: 0.0,
            show_before: false,
            slider_bounds,
            active_drag: None,
            status_message:
                "Open a folder of RAW/JPEG photos or click Demo Samples to test the pipeline."
                    .to_string(),
        };

        if let Some(dir) = initial_dir {
            app.load_directory(dir, window, cx);
        }

        app
    }

    fn visible_indices(&self) -> Vec<usize> {
        self.photos
            .iter()
            .enumerate()
            .filter(|(_, entry)| match self.filter {
                FilterMode::All => true,
                FilterMode::RawOnly => entry.is_raw,
                FilterMode::EditedOnly => self
                    .edits
                    .get(&entry.path)
                    .map(|e| !e.is_identity())
                    .unwrap_or(false),
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn open_folder_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Photo Folder".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, window, cx| {
                    app.load_directory(dir, window, cx);
                });
            }
        })
        .detach();
    }

    fn load_demo_samples(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status_message = "Generating high-dynamic-range demo photos...".to_string();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { ensure_demo_folder() })
                .await;
            let _ = this.update_in(cx, |app, window, cx| match res {
                Ok(dir) => app.load_directory(dir, window, cx),
                Err(err) => {
                    app.status_message = format!("Failed to generate demo photos: {err}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn load_directory(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Drop previous GPU textures cleanly
        for (_, thumb) in self.thumbnails.drain() {
            let _ = window.drop_image(thumb.image);
        }
        if let Some(prev) = self.rendered_preview.take() {
            let _ = window.drop_image(prev);
        }

        self.thumb_load_gen += 1;
        let generation = self.thumb_load_gen;
        self.thumb_loaded_count = 0;
        self.thumb_total_ms = 0.0;
        self.thumb_embedded_count = 0;
        self.working = None;
        self.editing_path = None;
        self.histogram = None;
        self.mode = ViewMode::Browser;

        match scan_directory(&dir) {
            Ok(entries) => {
                let raw_count = entries.iter().filter(|e| e.is_raw).count();
                self.edits.clear();
                for entry in &entries {
                    if let Some(sidecar) = EditSettings::load_sidecar(&entry.path) {
                        self.edits.insert(entry.path.clone(), sidecar);
                    }
                }
                self.selected_index = if entries.is_empty() { None } else { Some(0) };
                self.status_message = format!(
                    "Found {} photos ({} RAW) in {} — loading thumbnails...",
                    entries.len(),
                    raw_count,
                    dir.display()
                );
                self.current_dir = Some(dir);
                self.photos = entries;
                cx.notify();

                self.spawn_thumbnail_loader(generation, window, cx);
            }
            Err(err) => {
                self.status_message = format!("Error scanning folder: {err}");
                cx.notify();
            }
        }
    }

    fn spawn_thumbnail_loader(
        &self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<PathBuf> = self.photos.iter().map(|p| p.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        let decoder = self.decoder.clone();

        // Load thumbnails in parallel batches on background threads for responsive progressive UI
        cx.spawn_in(window, async move |this, cx| {
            let chunk_size = 4;
            for chunk in paths.chunks(chunk_size) {
                let chunk_paths = chunk.to_vec();
                let dec = decoder.clone();
                let batch_results = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        chunk_paths
                            .into_par_iter()
                            .filter_map(|path| {
                                dec.load_thumbnail(&path, THUMB_MAX_EDGE)
                                    .ok()
                                    .map(|thumb| (path, thumb))
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;

                let should_continue = this
                    .update_in(cx, |app, _window, cx| {
                        if app.thumb_load_gen != generation {
                            return false;
                        }
                        for (path, thumb) in batch_results {
                            if let Some(render_img) =
                                bgra8_to_render_image(thumb.width, thumb.height, thumb.bgra)
                            {
                                app.thumb_loaded_count += 1;
                                app.thumb_total_ms += thumb.elapsed_ms;
                                if thumb.source_kind.starts_with("embedded") {
                                    app.thumb_embedded_count += 1;
                                }
                                app.thumbnails.insert(
                                    path,
                                    ThumbnailEntry {
                                        image: Arc::new(render_img),
                                        elapsed_ms: thumb.elapsed_ms,
                                        source_kind: thumb.source_kind,
                                    },
                                );
                            }
                        }
                        if app.thumb_loaded_count > 0 {
                            let avg = app.thumb_total_ms / (app.thumb_loaded_count as f32);
                            app.status_message = format!(
                                "Thumbnails: {}/{} loaded • avg {:.1} ms ({} embedded RAW previews)",
                                app.thumb_loaded_count,
                                app.photos.len(),
                                avg,
                                app.thumb_embedded_count
                            );
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);

                if !should_continue {
                    break;
                }
            }
        })
        .detach();
    }

    fn open_in_editor(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.photos.get(index).cloned() else {
            return;
        };
        self.selected_index = Some(index);
        self.mode = ViewMode::Edit;
        self.show_before = false;

        if self.editing_path.as_ref() == Some(&entry.path) && self.working.is_some() {
            self.reprocess_preview(window, cx);
            return;
        }

        self.editing_path = Some(entry.path.clone());
        self.working = None;
        self.edit_load_gen += 1;
        let generation = self.edit_load_gen;
        self.is_developing_raw = entry.is_raw;
        self.status_message = if entry.is_raw {
            format!("Opening {} — showing preview while developing linear RAW...", entry.file_name)
        } else {
            format!("Loading {}...", entry.file_name)
        };
        cx.notify();

        let decoder = self.decoder.clone();
        let path = entry.path.clone();
        let is_raw = entry.is_raw;

        cx.spawn_in(window, async move |this, cx| {
            // Stage 1: For RAW files, grab embedded JPEG preview immediately (~5-15ms)
            // so the user sees the photo right away while full RAW demosaic runs.
            if is_raw {
                let dec_fast = decoder.clone();
                let p_fast = path.clone();
                let fast_res = cx
                    .background_executor()
                    .spawn(async move { dec_fast.load_fast_preview(&p_fast, 1600) })
                    .await;

                if let Ok(fast_working) = fast_res {
                    let keep_going = this
                        .update_in(cx, |app, window, cx| {
                            if app.edit_load_gen != generation {
                                return false;
                            }
                            app.working = Some(fast_working);
                            app.reprocess_preview(window, cx);
                            true
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        return;
                    }
                }
            }

            // Stage 2: Full scene-referred linear RAW decode + demosaic via `rawler`
            let dec_full = decoder.clone();
            let p_full = path.clone();
            let full_res = cx
                .background_executor()
                .spawn(async move { dec_full.load_linear_working(&p_full, WORKING_MAX_EDGE) })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                if app.edit_load_gen != generation {
                    return;
                }
                app.is_developing_raw = false;
                match full_res {
                    Ok(decoded) => {
                        app.status_message = format!(
                            "Developed {} ({}x{} linear proxy) in {:.0} ms [unpack {:.0}ms + develop {:.0}ms + proxy {:.0}ms]",
                            entry.file_name,
                            decoded.linear.width,
                            decoded.linear.height,
                            decoded.total_ms,
                            decoded.unpack_ms,
                            decoded.develop_ms,
                            decoded.downscale_ms
                        );
                        app.working = Some(decoded);
                        app.reprocess_preview(window, cx);
                    }
                    Err(err) => {
                        app.status_message = format!("Decode error for {}: {err}", entry.file_name);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn current_edits(&self) -> EditSettings {
        self.editing_path
            .as_ref()
            .and_then(|p| self.edits.get(p).copied())
            .unwrap_or_default()
    }

    fn update_current_edits(
        &mut self,
        mutate: impl FnOnce(&mut EditSettings),
        persist_sidecar: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let entry = self.edits.entry(path.clone()).or_default();
        mutate(entry);
        let updated = *entry;
        if persist_sidecar {
            let _ = updated.save_sidecar(&path);
        }
        self.show_before = false;
        self.reprocess_preview(window, cx);
    }

    fn persist_current_sidecar(&self) {
        if let Some(path) = &self.editing_path {
            let settings = self.edits.get(path).copied().unwrap_or_default();
            let _ = settings.save_sidecar(path);
        }
    }

    fn reprocess_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(working) = &self.working else {
            return;
        };

        let settings = if self.show_before {
            EditSettings::default()
        } else {
            self.current_edits()
        };

        let start = Instant::now();
        let bgra = working.linear.render_bgra8(&settings);
        let hist = Histogram::from_bgra8(&bgra);
        let elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;

        if let Some(render_img) =
            bgra8_to_render_image(working.linear.width, working.linear.height, bgra)
        {
            if let Some(old) = self.rendered_preview.replace(Arc::new(render_img)) {
                let _ = window.drop_image(old);
            }
        }
        self.histogram = Some(hist);
        self.last_edit_ms = elapsed_ms;
        cx.notify();
    }

    fn export_current_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(photo_path) = self.editing_path.clone() else {
            return;
        };
        let parent = photo_path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let stem = photo_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("photo");
        let suggested = format!("{stem}_edited.jpg");

        let receiver = cx.prompt_for_new_path(&parent, Some(&suggested));
        let decoder = self.decoder.clone();
        let settings = self.current_edits();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(out_path))) = receiver.await else {
                return;
            };

            let _ = this.update(cx, |app, cx| {
                app.status_message = format!("Exporting full resolution to {}...", out_path.display());
                cx.notify();
            });

            let export_res = cx
                .background_executor()
                .spawn(async move {
                    let start = Instant::now();
                    let full = decoder.load_linear_full(&photo_path)?;
                    let rgb8 = full.render_rgb8(&settings);
                    let img = image::RgbImage::from_raw(full.width, full.height, rgb8)
                        .ok_or_else(|| anyhow::anyhow!("failed to construct export image"))?;
                    img.save(&out_path)?;
                    Ok::<(PathBuf, u32, u32, f32), anyhow::Error>((
                        out_path,
                        full.width,
                        full.height,
                        start.elapsed().as_secs_f32() * 1000.0,
                    ))
                })
                .await;

            let _ = this.update(cx, |app, cx| {
                match export_res {
                    Ok((path, w, h, ms)) => {
                        app.status_message =
                            format!("Exported {w}x{h} to {} in {:.0} ms", path.display(), ms);
                    }
                    Err(err) => {
                        app.status_message = format!("Export failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_relative(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            return;
        }
        let current_pos = self
            .selected_index
            .and_then(|sel| visible.iter().position(|&idx| idx == sel))
            .unwrap_or(0);
        let next_pos = (current_pos as isize + delta).clamp(0, (visible.len() - 1) as isize) as usize;
        let next_idx = visible[next_pos];
        self.selected_index = Some(next_idx);
        if self.mode == ViewMode::Edit {
            self.open_in_editor(next_idx, window, cx);
        } else {
            cx.notify();
        }
    }

    fn apply_slider_pointer(
        &mut self,
        param: SliderParam,
        bounds: Bounds<Pixels>,
        mouse_x: Pixels,
        persist_sidecar: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width: f32 = bounds.size.width.into();
        if width <= 1.0 {
            return;
        }
        let origin_x: f32 = bounds.origin.x.into();
        let x: f32 = mouse_x.into();
        let t = ((x - origin_x) / width).clamp(0.0, 1.0);
        let (min, max) = param.range();
        let val = min + t * (max - min);
        self.update_current_edits(|s| param.set(s, val), persist_sidecar, window, cx);
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        match key {
            "left" => self.select_relative(-1, window, cx),
            "right" => self.select_relative(1, window, cx),
            "enter" => {
                if self.mode == ViewMode::Browser
                    && let Some(idx) = self.selected_index
                {
                    self.open_in_editor(idx, window, cx);
                }
            }
            "escape" | "g" => {
                if self.mode == ViewMode::Edit {
                    self.persist_current_sidecar();
                    self.mode = ViewMode::Browser;
                    cx.notify();
                }
            }
            "d" => {
                if self.mode == ViewMode::Browser {
                    let target = self
                        .selected_index
                        .or_else(|| self.visible_indices().first().copied());
                    if let Some(idx) = target {
                        self.open_in_editor(idx, window, cx);
                    }
                }
            }
            "\\" => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.show_before = !self.show_before;
                    self.reprocess_preview(window, cx);
                }
            }
            "r" => {
                if self.mode == ViewMode::Edit && self.editing_path.is_some() {
                    self.update_current_edits(|s| *s = EditSettings::default(), true, window, cx);
                    self.status_message = "Reset edits to default".to_string();
                }
            }
            "o" => self.open_folder_picker(window, cx),
            "e" => {
                if self.mode == ViewMode::Edit && self.editing_path.is_some() {
                    self.export_current_photo(window, cx);
                }
            }
            _ => {}
        }
    }

    // -------------------------------------------------------------------------
    // Rendering helpers
    // -------------------------------------------------------------------------

    fn render_top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let raw_count = self.photos.iter().filter(|p| p.is_raw).count();
        let dir_label = self
            .current_dir
            .as_ref()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()))
            .map(|name| format!("{name}  •  {} photos ({} RAW)", self.photos.len(), raw_count))
            .unwrap_or_else(|| "No folder open".to_string());

        let is_browser = self.mode == ViewMode::Browser;
        let is_edit = self.mode == ViewMode::Edit;
        let has_photos = !self.photos.is_empty();
        let show_before = self.show_before;

        div()
            .h(px(46.0))
            .w_full()
            .px_4()
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(BG_SURFACE))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            // Left: brand + mode switch
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .size(px(10.0))
                                    .rounded_full()
                                    .bg(rgb(ACCENT_RAW)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("LumenRAW"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .bg(rgb(BG_CANVAS))
                            .rounded_md()
                            .p(px(2.0))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .child(
                                div()
                                    .id("mode-browser")
                                    .px_3()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if is_browser {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CANVAS)
                                    })
                                    .text_color(if is_browser {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.persist_current_sidecar();
                                        app.mode = ViewMode::Browser;
                                        cx.notify();
                                    }))
                                    .child("Browser"),
                            )
                            .child(
                                div()
                                    .id("mode-edit")
                                    .px_3()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if is_edit {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CANVAS)
                                    })
                                    .text_color(if is_edit {
                                        rgb(0xffffff)
                                    } else if has_photos {
                                        rgb(TEXT_SECONDARY)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        if let Some(idx) = app
                                            .selected_index
                                            .or_else(|| app.visible_indices().first().copied())
                                        {
                                            app.open_in_editor(idx, window, cx);
                                        }
                                    }))
                                    .child("Edit"),
                            ),
                    ),
            )
            // Center: folder info
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(dir_label),
            )
            // Right: actions
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(is_edit && self.working.is_some(), |row| {
                        row.child(
                            div()
                                .id("btn-before-after")
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .border_1()
                                .border_color(if show_before {
                                    rgb(ACCENT_RAW)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .bg(if show_before {
                                    rgb(0x3a2c1c)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.show_before = !app.show_before;
                                    app.reprocess_preview(window, cx);
                                }))
                                .child(if show_before { "Original" } else { "Before / After" }),
                        )
                        .child(
                            div()
                                .id("btn-reset-all")
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .bg(rgb(BG_CARD))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.update_current_edits(
                                        |s| *s = EditSettings::default(),
                                        true,
                                        window,
                                        cx,
                                    );
                                    app.status_message = "Reset edits to default".to_string();
                                }))
                                .child("Reset"),
                        )
                        .child(
                            div()
                                .id("btn-export")
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .bg(rgb(ACCENT_BLUE))
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.export_current_photo(window, cx);
                                }))
                                .child("Export JPG"),
                        )
                    })
                    .child(
                        div()
                            .id("btn-demo")
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .bg(rgb(BG_CARD))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.load_demo_samples(window, cx);
                            }))
                            .child("Demo Samples"),
                    )
                    .child(
                        div()
                            .id("btn-open-folder")
                            .px_3()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .bg(rgb(BG_CARD))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.open_folder_picker(window, cx);
                            }))
                            .child("Open Folder"),
                    ),
            )
    }

    fn render_browser_mode(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.photos.is_empty() {
            return div()
                .flex_1()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_4()
                .bg(rgb(BG_CANVAS))
                .child(
                    div()
                        .text_xl()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child("Pure-Rust RAW Browser & Editor Prototype"),
                )
                .child(
                    div()
                        .max_w(px(520.0))
                        .text_sm()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child("GPUI 0.3 + rawler (scene-referred linear f32 pipeline, embedded RAW preview culling, JSON sidecars). Open a folder of CR2/CR3/NEF/ARW/RAF/DNG/JPG photos or load Demo Samples."),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .mt_2()
                        .child(
                            div()
                                .id("empty-open-folder")
                                .px_4()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(ACCENT_BLUE))
                                .text_sm()
                                .text_color(rgb(0xffffff))
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.open_folder_picker(window, cx);
                                }))
                                .child("Open Photo Folder"),
                        )
                        .child(
                            div()
                                .id("empty-demo")
                                .px_4()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .text_sm()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.load_demo_samples(window, cx);
                                }))
                                .child("Load Demo Samples"),
                        ),
                )
                .into_any_element();
        }

        let visible = self.visible_indices();
        let card_w = self.grid_size.card_width();
        let thumb_h = self.grid_size.thumb_height();

        let filter_btn = |id: &'static str, label: &'static str, target: FilterMode, cx: &mut Context<Self>| {
            let active = self.filter == target;
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded_sm()
                .text_xs()
                .cursor_pointer()
                .bg(if active { rgb(BG_CARD_HOVER) } else { rgb(BG_SURFACE) })
                .text_color(if active { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.filter = target;
                    cx.notify();
                }))
                .child(label)
        };

        let size_btn = |id: &'static str, label: &'static str, target: GridSize, cx: &mut Context<Self>| {
            let active = self.grid_size == target;
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded_sm()
                .text_xs()
                .cursor_pointer()
                .bg(if active { rgb(BG_CARD_HOVER) } else { rgb(BG_SURFACE) })
                .text_color(if active { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.grid_size = target;
                    cx.notify();
                }))
                .child(label)
        };

        let toolbar = div()
            .h(px(36.0))
            .w_full()
            .px_4()
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(BG_SURFACE))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(filter_btn("f-all", "All", FilterMode::All, cx))
                    .child(filter_btn("f-raw", "RAW Only", FilterMode::RawOnly, cx))
                    .child(filter_btn("f-edited", "Edited", FilterMode::EditedOnly, cx))
                    .child(
                        div()
                            .ml_3()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!("Showing {} of {}", visible.len(), self.photos.len())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().text_xs().text_color(rgb(TEXT_MUTED)).mr_1().child("Grid:"))
                    .child(size_btn("sz-s", "S", GridSize::Small, cx))
                    .child(size_btn("sz-m", "M", GridSize::Medium, cx))
                    .child(size_btn("sz-l", "L", GridSize::Large, cx)),
            );

        let grid = div()
            .id("browser-grid-scroll")
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .p_4()
            .bg(rgb(BG_CANVAS))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .children(visible.into_iter().map(|idx| {
                        let entry = &self.photos[idx];
                        let is_selected = self.selected_index == Some(idx);
                        let is_edited = self
                            .edits
                            .get(&entry.path)
                            .map(|e| !e.is_identity())
                            .unwrap_or(false);
                        let thumb = self.thumbnails.get(&entry.path);
                        let size_mb = (entry.file_size_bytes as f64) / (1024.0 * 1024.0);
                        let badge_bg = if entry.is_raw { ACCENT_RAW } else { 0x45454f };
                        let thumb_timing = thumb
                            .map(|t| format!("{:.1}ms ({})", t.elapsed_ms, t.source_kind))
                            .unwrap_or_else(|| "loading...".to_string());

                        div()
                            .id(ElementId::Name(SharedString::from(format!("card-{idx}"))))
                            .w(px(card_w))
                            .flex()
                            .flex_col()
                            .rounded_md()
                            .overflow_hidden()
                            .bg(rgb(BG_CARD))
                            .border_2()
                            .border_color(if is_selected {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    app.selected_index = Some(idx);
                                    if ev.click_count >= 2 {
                                        app.open_in_editor(idx, window, cx);
                                    } else {
                                        cx.notify();
                                    }
                                }),
                            )
                            // Thumbnail viewport
                            .child(
                                div()
                                    .w_full()
                                    .h(px(thumb_h))
                                    .bg(rgb(0x111114))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .relative()
                                    .child(match thumb {
                                        Some(t) => img(t.image.clone())
                                            .size_full()
                                            .object_fit(ObjectFit::Contain)
                                            .into_any_element(),
                                        None => div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("Decoding...")
                                            .into_any_element(),
                                    })
                                    // Top-left format badge
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(6.0))
                                            .left(px(6.0))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(badge_bg))
                                            .text_color(rgb(0xffffff))
                                            .text_xs()
                                            .child(entry.extension.clone()),
                                    )
                                    // Top-right edited indicator
                                    .when(is_edited, |box_div| {
                                        box_div.child(
                                            div()
                                                .absolute()
                                                .top(px(8.0))
                                                .right(px(8.0))
                                                .size(px(8.0))
                                                .rounded_full()
                                                .bg(rgb(ACCENT_EDITED)),
                                        )
                                    }),
                            )
                            // Caption footer
                            .child(
                                div()
                                    .p_2()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(entry.file_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!("{size_mb:.1} MB"))
                                            .child(thumb_timing),
                                    ),
                            )
                    })),
            );

        div()
            .flex_1()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(toolbar)
            .child(grid)
            .into_any_element()
    }

    fn render_histogram(&self) -> impl IntoElement {
        let Some(hist) = &self.histogram else {
            return div()
                .h(px(74.0))
                .w_full()
                .rounded_md()
                .bg(rgb(BG_CANVAS))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child("Histogram")
                .into_any_element();
        };

        div()
            .h(px(78.0))
            .w_full()
            .p_1()
            .rounded_md()
            .bg(rgb(BG_CANVAS))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .flex()
            .items_end()
            .gap(px(1.0))
            .children((0..64).map(|i| {
                let rh = (hist.bins_r[i] * 66.0).clamp(1.0, 66.0);
                let gh = (hist.bins_g[i] * 66.0).clamp(1.0, 66.0);
                let bh = (hist.bins_b[i] * 66.0).clamp(1.0, 66.0);
                div()
                    .flex_1()
                    .h_full()
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(rh))
                            .bg(rgba(0xe0525270)),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(gh))
                            .bg(rgba(0x4ec47470)),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(bh))
                            .bg(rgba(0x4c8bf570)),
                    )
            }))
            .into_any_element()
    }

    fn render_slider(&self, param: SliderParam, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.current_edits();
        let value = param.get(&settings);
        let (min, max) = param.range();
        let norm = ((value - min) / (max - min)).clamp(0.0, 1.0);
        let center = (0.0 - min) / (max - min);
        let is_non_zero = value.abs() > 1e-3;
        let bounds_cell = self.slider_bounds[&param].clone();
        let bounds_for_down = bounds_cell.clone();

        // Fill bar from center (0.0) toward current thumb position
        let fill_left = norm.min(center);
        let fill_width = (norm - center).abs();

        let track_color = match param.track_tint() {
            Some((left_c, right_c)) => {
                if value < 0.0 {
                    left_c
                } else if value > 0.0 {
                    right_c
                } else {
                    ACCENT_BLUE
                }
            }
            None => ACCENT_BLUE,
        };

        div()
            .flex()
            .flex_col()
            .gap_1()
            .py_1()
            // Label + numeric value + quick nudge
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "lbl-{param:?}"
                            ))))
                            .text_xs()
                            .text_color(if is_non_zero {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    if ev.click_count >= 2 {
                                        app.update_current_edits(
                                            |s| param.set(s, 0.0),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }
                                }),
                            )
                            .child(param.label()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "dec-{param:?}"
                                    ))))
                                    .px_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        let cur = param.get(&app.current_edits());
                                        app.update_current_edits(
                                            |s| param.set(s, cur - param.step()),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("-"),
                            )
                            .child(
                                div()
                                    .w(px(54.0))
                                    .text_xs()
                                    .text_color(if is_non_zero {
                                        rgb(TEXT_PRIMARY)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child(param.format_value(value)),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "inc-{param:?}"
                                    ))))
                                    .px_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        let cur = param.get(&app.current_edits());
                                        app.update_current_edits(
                                            |s| param.set(s, cur + param.step()),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("+"),
                            ),
                    ),
            )
            // Interactive track
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "track-{param:?}"
                    ))))
                    .h(px(18.0))
                    .w_full()
                    .relative()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                            if ev.click_count >= 2 {
                                app.update_current_edits(|s| param.set(s, 0.0), true, window, cx);
                                return;
                            }
                            let b = bounds_for_down.get();
                            app.active_drag = Some(ActiveSliderDrag { param, bounds: b });
                            app.apply_slider_pointer(param, b, ev.position.x, false, window, cx);
                        }),
                    )
                    // Bounds probe canvas
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                bounds_cell.set(bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    // Base rail
                    .child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded_full()
                            .bg(rgb(0x32323a))
                            .relative()
                            // Center tick
                            .child(
                                div()
                                    .absolute()
                                    .top(px(-2.0))
                                    .left(relative(center))
                                    .w(px(1.0))
                                    .h(px(8.0))
                                    .bg(rgb(0x555562)),
                            )
                            // Active fill from 0 to current value
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(relative(fill_left))
                                    .w(relative(fill_width))
                                    .rounded_full()
                                    .bg(rgb(track_color)),
                            ),
                    )
                    // Thumb knob
                    .child(
                        div()
                            .absolute()
                            .left(relative(norm))
                            .ml(px(-6.0))
                            .size(px(12.0))
                            .rounded_full()
                            .bg(rgb(0xf0f0f5))
                            .border_1()
                            .border_color(rgb(0x161618)),
                    ),
            )
    }

    fn render_edit_mode(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();

        let viewport = div()
            .flex_1()
            .w_full()
            .bg(rgb(BG_CANVAS))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(match &self.rendered_preview {
                Some(img_arc) => img(img_arc.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                None => div()
                    .text_sm()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Decoding photo...")
                    .into_any_element(),
            })
            // Overlay status pill (Before / Developing RAW)
            .when(self.show_before || self.is_developing_raw, |vp| {
                let text = if self.show_before {
                    "ORIGINAL (Before)"
                } else {
                    "Preview ready • Developing full linear RAW..."
                };
                vp.child(
                    div()
                        .absolute()
                        .top(px(12.0))
                        .left(px(12.0))
                        .px_2p5()
                        .py_1()
                        .rounded_sm()
                        .bg(rgba(0x141416d8))
                        .border_1()
                        .border_color(rgb(ACCENT_RAW))
                        .text_xs()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(text),
                )
            });

        // Bottom filmstrip for instant switching between photos inside Edit mode
        let filmstrip = div()
            .id("edit-filmstrip")
            .h(px(86.0))
            .w_full()
            .bg(rgb(BG_SURFACE))
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .overflow_x_scroll()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_2()
            .children(visible.into_iter().map(|idx| {
                let entry = &self.photos[idx];
                let selected = self.selected_index == Some(idx);
                let thumb = self.thumbnails.get(&entry.path);
                let edited = self
                    .edits
                    .get(&entry.path)
                    .map(|e| !e.is_identity())
                    .unwrap_or(false);

                div()
                    .id(ElementId::Name(SharedString::from(format!("strip-{idx}"))))
                    .w(px(84.0))
                    .h(px(64.0))
                    .flex_shrink_0()
                    .rounded_sm()
                    .overflow_hidden()
                    .bg(rgb(0x111114))
                    .border_2()
                    .border_color(if selected {
                        rgb(ACCENT_BLUE)
                    } else {
                        rgb(BORDER_SUBTLE)
                    })
                    .relative()
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.persist_current_sidecar();
                        app.open_in_editor(idx, window, cx);
                    }))
                    .child(match thumb {
                        Some(t) => img(t.image.clone())
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element(),
                        None => div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(entry.extension.clone())
                            .into_any_element(),
                    })
                    .when(edited, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(4.0))
                                .size(px(6.0))
                                .rounded_full()
                                .bg(rgb(ACCENT_EDITED)),
                        )
                    })
            }));

        // Right inspector panel
        let meta_section = match &self.working {
            Some(w) => {
                let file_name = self
                    .editing_path
                    .as_ref()
                    .and_then(|p| p.file_name().and_then(|s| s.to_str()))
                    .unwrap_or("")
                    .to_string();
                let exif = w.meta.exif_line();
                let mp = (w.meta.orig_width as f32 * w.meta.orig_height as f32) / 1_000_000.0;
                div()
                    .p_2p5()
                    .rounded_md()
                    .bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .overflow_hidden()
                                    .child(file_name),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .rounded_sm()
                                    .bg(if w.meta.is_raw {
                                        rgb(ACCENT_RAW)
                                    } else {
                                        rgb(0x45454f)
                                    })
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .child(w.meta.format_label.clone()),
                            ),
                    )
                    .when_some(w.meta.camera.clone(), |d, cam| {
                        d.child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(cam))
                    })
                    .when_some(w.meta.lens.clone(), |d, lens| {
                        d.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(lens))
                    })
                    .when(!exif.is_empty(), |d| {
                        d.child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(exif))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!(
                                "{}×{} ({:.1} MP) • proxy {}×{}",
                                w.meta.orig_width,
                                w.meta.orig_height,
                                mp,
                                w.linear.width,
                                w.linear.height
                            )),
                    )
                    .child(
                        div()
                            .mt_1()
                            .pt_1()
                            .border_t_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .justify_between()
                            .text_xs()
                            .text_color(rgb(ACCENT_EDITED))
                            .child(format!("Decode: {:.0} ms", w.total_ms))
                            .child(format!("Edit pass: {:.1} ms", self.last_edit_ms)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!("Backend: {}", w.backend)),
                    )
            }
            None => div()
                .p_2p5()
                .rounded_md()
                .bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child("Loading metadata..."),
        };

        let section_header = |title: &'static str| {
            div()
                .mt_2()
                .pb_1()
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_SECONDARY))
                .child(title)
        };

        let inspector = div()
            .id("edit-inspector")
            .w(px(306.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(BG_SURFACE))
            .border_l_1()
            .border_color(rgb(BORDER_SUBTLE))
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.render_histogram())
            .child(meta_section)
            .child(section_header("LIGHT"))
            .child(self.render_slider(SliderParam::Exposure, cx))
            .child(self.render_slider(SliderParam::Contrast, cx))
            .child(self.render_slider(SliderParam::Highlights, cx))
            .child(self.render_slider(SliderParam::Shadows, cx))
            .child(section_header("WHITE BALANCE"))
            .child(self.render_slider(SliderParam::Temperature, cx))
            .child(self.render_slider(SliderParam::Tint, cx))
            .child(section_header("COLOR"))
            .child(self.render_slider(SliderParam::Vibrance, cx))
            .child(self.render_slider(SliderParam::Saturation, cx))
            .child(
                div()
                    .mt_2()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Tip: Double-click any slider to reset. Edits auto-save to .edits.json sidecars."),
            );

        div()
            .flex_1()
            .w_full()
            .flex()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(viewport)
                    .child(filmstrip),
            )
            .child(inspector)
            .into_any_element()
    }

    fn render_status_bar(&self) -> impl IntoElement {
        div()
            .h(px(26.0))
            .w_full()
            .px_4()
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(BG_SURFACE))
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .text_xs()
            .child(
                div()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(self.status_message.clone()),
            )
            .child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .child("G: Browser   D: Edit   \\: Before/After   R: Reset   O: Open   E: Export   ←/→: Navigate"),
            )
    }
}

impl Render for PhotoApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root-app")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG_CANVAS))
            .text_color(rgb(TEXT_PRIMARY))
            .on_key_down(cx.listener(|app, ev, window, cx| {
                app.handle_key_down(ev, window, cx);
            }))
            .on_mouse_move(cx.listener(|app, ev: &MouseMoveEvent, window, cx| {
                if let Some(drag) = app.active_drag.clone() {
                    if ev.dragging() {
                        app.apply_slider_pointer(
                            drag.param,
                            drag.bounds,
                            ev.position.x,
                            false,
                            window,
                            cx,
                        );
                    } else {
                        app.active_drag = None;
                        app.persist_current_sidecar();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, _ev: &MouseUpEvent, _window, _cx| {
                    if app.active_drag.take().is_some() {
                        app.persist_current_sidecar();
                    }
                }),
            )
            .child(self.render_top_bar(cx))
            .child(match self.mode {
                ViewMode::Browser => self.render_browser_mode(cx).into_any_element(),
                ViewMode::Edit => self.render_edit_mode(cx).into_any_element(),
            })
            .child(self.render_status_bar())
    }
}
