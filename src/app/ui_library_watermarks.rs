//! Library watermark layers (SwiftUI `watermarkLayerControls`): which Watermarks-library image,
//! size (px/% × width/height), margin (px/%), placement and opacity. The image itself is managed
//! in Photo Agent for Mac's Settings ▸ Watermarks; this app reads that library.

use super::context_menu::CtxItem;
use super::*;
use crate::layer_id::LayerId;
use crate::swift_watermarks::{self as swm, LibraryAsset, WatermarkDimension, WatermarkUnit};
use gpui::AnyElement;

/// Where a placement chip puts the centre, as UV of the safe area (0 = left/top edge).
const PLACEMENTS: [(&str, f64, f64); 9] = [
    ("↖", 0.0, 0.0),
    ("↑", 0.5, 0.0),
    ("↗", 1.0, 0.0),
    ("←", 0.0, 0.5),
    ("•", 0.5, 0.5),
    ("→", 1.0, 0.5),
    ("↙", 0.0, 1.0),
    ("↓", 0.5, 1.0),
    ("↘", 1.0, 1.0),
];

impl PhotoApp {
    /// The selected watermark layer when it places a library asset.
    pub(super) fn selected_library_watermark(&self) -> Option<WatermarkLayer> {
        let s = self.current_edits();
        let id = self
            .selected_wm_layer_id
            .filter(|id| s.watermarks.iter().any(|w| w.id == *id))
            .or_else(|| s.watermarks.first().map(|w| w.id))?;
        s.watermarks.iter().find(|w| w.id == id && w.library.is_some()).cloned()
    }

    /// Full-resolution size of the turned image, before the crop.
    fn watermark_canvas_px(&self) -> Option<(f64, f64)> {
        let turns = self.current_edits().rotation_quarter_turns;
        self.editing_path
            .as_ref()
            .and_then(|p| self.technical_map.get(p))
            .and_then(crate::metadata::develop_xmp::DevelopGeometry::from_technical)
            .map(|g| g.display_dims(turns))
    }

    /// Pixel size of the frame watermarks are placed in: the crop of the turned image.
    fn watermark_output_px(&self) -> (f64, f64) {
        let s = self.current_edits();
        let (w, h) = self.watermark_canvas_px().unwrap_or((3000.0, 2000.0));
        (w * s.crop.w.max(0.01) as f64, h * s.crop.h.max(0.01) as f64)
    }

    fn asset_aspect(id: uuid::Uuid) -> f64 {
        swm::library_asset(id).map(|a| a.aspect()).unwrap_or(1.0)
    }

    /// Edits library watermark `id`, then keeps its centre inside the margin (SwiftUI re-clamps
    /// on every size and margin change).
    pub(super) fn edit_library_watermark(
        &mut self,
        id: LayerId,
        change: impl FnOnce(&mut WatermarkLayer),
        persist_xmp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (ow, oh) = self.watermark_output_px();
        self.update_current_edits(
            |s| {
                if let Some(w) = s.watermarks.iter_mut().find(|w| w.id == id) {
                    change(w);
                    if let Some(lib) = w.library.as_mut() {
                        lib.clamp_center(Self::asset_aspect(lib.asset_id), ow, oh);
                    }
                }
            },
            persist_xmp,
            window,
            cx,
        );
    }

    /// Adds a layer placing `asset` with its default placement (bottom right).
    pub(super) fn add_library_watermark(
        &mut self,
        asset: LibraryAsset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = self.current_edits();
        if cur.watermarks.len() >= 4 {
            self.status_message = tr!("Maximum of 4 Watermark layers per photo reached").to_string();
            cx.notify();
            return;
        }
        let canvas = self.watermark_canvas_px().map(|(w, h)| (w as u32, h as u32));
        let layer = asset.new_layer(cur.watermarks.len(), canvas, self.watermark_output_px());
        let id = layer.id;
        self.update_current_edits(|s| s.watermarks.push(layer), true, window, cx);
        self.show_watermarks_panel = true;
        self.selected_wm_layer_id = Some(id);
        self.status_message = tr!("Added watermark “%@”", asset.name);
        cx.notify();
    }

    /// The library as a menu: adds a layer, or swaps the image of layer `target`.
    pub(super) fn open_watermark_library_menu(
        &mut self,
        target: Option<LayerId>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = target.and_then(|id| {
            self.current_edits()
                .watermarks
                .iter()
                .find(|w| w.id == id)
                .and_then(|w| w.library.as_ref().map(|l| l.asset_id))
        });
        let assets = swm::library_assets();
        let items: Vec<CtxItem> = if assets.is_empty() {
            vec![CtxItem::action(tr!("No Watermarks in Library"), |_, _, _| {}).enabled(false)]
        } else {
            assets
                .iter()
                .map(|asset| {
                    let label = if swm::asset_available(asset.id) {
                        asset.name.clone()
                    } else {
                        tr!("%@ (missing image)", asset.name)
                    };
                    let asset = asset.clone();
                    let checked = current == Some(asset.id);
                    CtxItem::action(label, move |app, window, cx| match target {
                        Some(id) => {
                            let picked = asset.clone();
                            app.edit_library_watermark(
                                id,
                                move |w| {
                                    if let Some(lib) = w.library.as_mut() {
                                        lib.asset_id = picked.id;
                                    }
                                },
                                true,
                                window,
                                cx,
                            );
                        }
                        None => app.add_library_watermark(asset.clone(), window, cx),
                    })
                    .checked(checked)
                })
                .collect()
        };
        self.open_context_menu(position, items, window, cx);
    }

    fn wm_segment(
        id: String,
        label: &'static str,
        active: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(ElementId::Name(SharedString::from(id)))
            .flex_1()
            .py(px(1.5))
            .rounded_sm()
            .flex()
            .justify_center()
            .text_size(px(9.5))
            .cursor_pointer()
            .bg(if active { rgb(0x253858) } else { rgb(BG_CARD) })
            .border_1()
            .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_SUBTLE) })
            .text_color(rgb(TEXT_PRIMARY))
            .on_click(cx.listener(move |app, _, window, cx| on_click(app, window, cx)))
            .child(label)
    }

    fn wm_heading(label: &'static str) -> gpui::Div {
        div()
            .pt(px(2.0))
            .text_size(px(10.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(TEXT_SECONDARY))
            .child(label)
    }

    /// Controls for a watermark layer that places a library asset.
    pub(super) fn render_library_watermark_controls(
        &self,
        wm: &WatermarkLayer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(lib) = wm.library.clone() else {
            return div().into_any_element();
        };
        let wid = wm.id;
        let assets = swm::library_assets();
        let asset = assets.iter().find(|a| a.id == lib.asset_id);
        let missing = !swm::asset_available(lib.asset_id);
        let image_label = match asset {
            Some(a) if missing => tr!("%@ (missing image)", a.name),
            Some(a) => a.name.clone(),
            None => tr!("Missing Watermark").to_string(),
        };

        let mut col = div().flex().flex_col().gap(px(4.0)).child(Self::wm_heading(tr!("Watermark")));
        if missing {
            col = col.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(ACCENT_ORANGE))
                    .child(
                        tr!("Missing watermark — this image was deleted from the library or hasn't \
                         synced yet. It won't appear in the preview or exports until you pick \
                         another image."),
                    ),
            );
        }
        if assets.is_empty() {
            col = col.child(
                div().text_size(px(9.5)).text_color(rgb(ACCENT_ORANGE)).child(
                    tr!("No watermarks in your library yet — import a PNG in Photo Agent for Mac, \
                     Settings \u{2192} Watermarks."),
                ),
            );
        } else {
            col = col.child(
                div()
                    .id("wm-lib-image")
                    .px_1p5()
                    .py(px(2.0))
                    .rounded_sm()
                    .bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT_PRIMARY))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .tooltip(make_tooltip(tr!("Image")))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                            app.open_watermark_library_menu(Some(wid), ev.position, window, cx);
                        }),
                    )
                    .child(format!("{image_label}  ▾")),
            );
        }

        // Size: unit × dimension, then the value.
        let size_unit = lib.size_unit;
        let size_dim = lib.size_dimension;
        let unit_row = |prefix: &'static str, unit: WatermarkUnit, margin: bool, cx: &mut Context<Self>| {
            div()
                .flex()
                .gap(px(2.0))
                .w(px(70.0))
                .children([(WatermarkUnit::Pixel, "px"), (WatermarkUnit::Percent, "%")].map(
                    |(u, label)| {
                        Self::wm_segment(format!("wm-{prefix}-{label}"), label, unit == u, cx, move |app, window, cx| {
                            app.edit_library_watermark(
                                wid,
                                move |w| {
                                    if let Some(lib) = w.library.as_mut() {
                                        if margin {
                                            if lib.margin_unit != u {
                                                lib.margin_unit = u;
                                                let (lo, hi) = u.margin_range();
                                                lib.margin_value = lib.margin_value.clamp(lo, hi);
                                            }
                                        } else if lib.size_unit != u {
                                            lib.size_unit = u;
                                            let (lo, hi) = u.size_range();
                                            lib.size_value = lib.size_value.clamp(lo, hi);
                                        }
                                    }
                                },
                                true,
                                window,
                                cx,
                            );
                        })
                    },
                ))
        };
        col = col.child(Self::wm_heading(tr!("Size"))).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(unit_row("size", size_unit, false, cx))
                .child(div().flex_1().flex().gap(px(2.0)).children(
                    [(WatermarkDimension::Width, tr!("Width")), (WatermarkDimension::Height, tr!("Height"))].map(
                        |(d, label)| {
                            Self::wm_segment(format!("wm-dim-{label}"), label, size_dim == d, cx, move |app, window, cx| {
                                app.edit_library_watermark(
                                    wid,
                                    move |w| {
                                        if let Some(lib) = w.library.as_mut() {
                                            lib.size_dimension = d;
                                        }
                                    },
                                    true,
                                    window,
                                    cx,
                                );
                            })
                        },
                    ),
                )),
        );
        col = col.child(self.render_slider(
            if size_unit == WatermarkUnit::Percent {
                SliderParam::WmSizePercent
            } else {
                SliderParam::WmSizePixel
            },
            cx,
        ));

        // Margin.
        col = col
            .child(Self::wm_heading(tr!("Margin")))
            .child(
                div()
                    .text_size(px(9.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("Restricts how close to the image edge the watermark can be placed.")),
            )
            .child(unit_row("margin", lib.margin_unit, true, cx))
            .child(self.render_slider(
                if lib.margin_unit == WatermarkUnit::Percent {
                    SliderParam::WmMarginPercent
                } else {
                    SliderParam::WmMarginPixel
                },
                cx,
            ));

        // Placement inside the margin (SwiftUI drags the centre; here it snaps to nine spots).
        let (ow, oh) = self.watermark_output_px();
        let aspect = asset.map(|a| a.aspect()).unwrap_or(1.0);
        let (x0, x1, y0, y1) = lib.safe_area(aspect, ow, oh);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
        col = col.child(Self::wm_heading(tr!("Position"))).child(
            div().flex().flex_wrap().gap(px(2.0)).w(px(90.0)).children(PLACEMENTS.iter().enumerate().map(
                |(i, &(glyph, u, v))| {
                    let (cx_uv, cy_uv) = (x0 + (x1 - x0) * u, y0 + (y1 - y0) * v);
                    let active = near(lib.center_x, cx_uv) && near(lib.center_y, cy_uv);
                    div()
                        .id(ElementId::Name(SharedString::from(format!("wm-place-{i}"))))
                        .size(px(26.0))
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.0))
                        .cursor_pointer()
                        .bg(if active { rgb(0x253858) } else { rgb(BG_CARD) })
                        .border_1()
                        .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_SUBTLE) })
                        .text_color(rgb(TEXT_PRIMARY))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.edit_library_watermark(
                                wid,
                                move |w| {
                                    if let Some(lib) = w.library.as_mut() {
                                        lib.center_x = cx_uv;
                                        lib.center_y = cy_uv;
                                    }
                                },
                                true,
                                window,
                                cx,
                            );
                        }))
                        .child(glyph)
                },
            )),
        );

        col.child(Self::wm_heading(tr!("Opacity")))
            .child(self.render_slider(SliderParam::WmOpacity, cx))
            .into_any_element()
    }
}

impl PhotoApp {
    /// The selected library watermark's card: show/hide and remove, then its controls.
    pub(super) fn render_library_watermark_panel(
        &self,
        wm: &WatermarkLayer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wid = wm.id;
        let enabled = wm.enabled;
        let buttons = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .id("btn-wm-layer-vis")
                    .size(px(22.0))
                    .rounded_sm()
                    .bg(if enabled { rgb(0x1f3b2c) } else { rgb(BG_CARD) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .tooltip(make_tooltip(if enabled { tr!("Hide watermark") } else { tr!("Show watermark") }))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.edit_library_watermark(wid, |w| w.enabled = !w.enabled, true, window, cx);
                    }))
                    .child(icons::icon(
                        if enabled { icons::EYE } else { icons::EYE_OFF },
                        12.0,
                        if enabled { 0x86efac } else { TEXT_MUTED },
                    )),
            )
            .child(
                div()
                    .id("btn-wm-layer-del")
                    .size(px(22.0))
                    .rounded_sm()
                    .bg(rgb(0x3b1d20))
                    .hover(|s| s.bg(rgb(0x522128)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .tooltip(make_tooltip(tr!("Remove watermark layer")))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.update_current_edits(
                            |s| {
                                s.watermarks.retain(|w| w.id != wid);
                                s.layer_order.retain(|r| *r != crate::edits::LayerRef::Watermark(wid));
                            },
                            true,
                            window,
                            cx,
                        );
                        app.selected_wm_layer_id = None;
                    }))
                    .child(icons::icon(icons::TRASH, 11.5, 0xfca5a5)),
            );
        div()
            .p_2()
            .rounded_md()
            .bg(rgb(0x232329))
            .border_1()
            .border_color(rgb(0x32323b))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(buttons)
            .child(self.render_library_watermark_controls(wm, cx))
            .into_any_element()
    }
}
