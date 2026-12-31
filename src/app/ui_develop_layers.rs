//! Develop layer controls shared by masks and the Global layer: SwiftUI's Redact anonymizer.
//!
//! Labels and structure follow SwiftUI's `AnonymizerControls`: an on/off switch, the three
//! layer switches (Distortion, Blur, Mosaic) with their strengths, mosaic cell shape, Blur
//! After Mosaic, Frosted Glass, noise/desaturate, Black Out and a new random pattern (seed).

use super::*;
use crate::anonymizer::{AnonymizerSettings, RedactParameters};
use crate::layer_id::LayerId;
use gpui::AnyElement;

/// Which anonymizer a control edits.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum AnonymizerTarget {
    Global,
    Layer(LayerId),
}

impl AnonymizerTarget {
    fn key(self) -> String {
        match self {
            Self::Global => "global".to_string(),
            Self::Layer(id) => id.to_string(),
        }
    }
}

impl PhotoApp {
    fn anonymizer_for(&self, target: AnonymizerTarget) -> Option<AnonymizerSettings> {
        let s = self.current_edits();
        match target {
            AnonymizerTarget::Global => s.anonymizer.clone().filter(|a| !a.is_empty()),
            AnonymizerTarget::Layer(id) => {
                s.layers.iter().find(|l| l.id == id).and_then(|l| l.anonymizer_settings())
            }
        }
    }

    /// Replaces the anonymizer of `target` with `change(current)`.
    pub(super) fn update_anonymizer(
        &mut self,
        target: AnonymizerTarget,
        change: impl FnOnce(Option<AnonymizerSettings>) -> Option<AnonymizerSettings>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_current_edits(
            |s| match target {
                AnonymizerTarget::Global => {
                    let next = change(s.anonymizer.clone());
                    s.anonymizer = next.filter(|a| !a.is_empty());
                }
                AnonymizerTarget::Layer(id) => {
                    if let Some(l) = s.layers.iter_mut().find(|l| l.id == id) {
                        let next = change(l.anonymizer_settings());
                        l.set_anonymizer(next);
                    }
                }
            },
            true,
            window,
            cx,
        );
    }

    fn anonymizer_toggle_chip(
        &self,
        id: String,
        label: &'static str,
        tooltip: &'static str,
        on: bool,
        target: AnonymizerTarget,
        flip: fn(&mut AnonymizerSettings),
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(ElementId::Name(SharedString::from(id)))
            .px_1p5()
            .py(px(2.0))
            .rounded_sm()
            .cursor_pointer()
            .text_size(px(10.0))
            .bg(if on { rgb(ACCENT_BLUE) } else { rgb(0x26262e) })
            .text_color(if on { rgb(0xffffff) } else { rgb(TEXT_MUTED) })
            .tooltip(make_tooltip(tooltip))
            .on_click(cx.listener(move |app, _, window, cx| {
                app.update_anonymizer(
                    target,
                    |cur| {
                        let mut a = cur.unwrap_or_else(|| {
                            AnonymizerSettings::redact_defaults(AnonymizerSettings::random_seed())
                        });
                        flip(&mut a);
                        Some(a)
                    },
                    window,
                    cx,
                );
            }))
            .child(label)
    }

    /// The Anonymizer section for a mask layer or the Global layer.
    pub(super) fn render_anonymizer_controls(
        &self,
        target: AnonymizerTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let settings = self.anonymizer_for(target);
        let on = settings.is_some();
        let key = target.key();
        let p: RedactParameters = settings
            .as_ref()
            .map(|a| a.redact_parameters())
            .unwrap_or_default();
        let black_out = settings.as_ref().is_some_and(|a| a.is_black_out());
        let legacy = settings.as_ref().is_some_and(|a| a.is_legacy_strength_only());

        let header = div()
            .id(ElementId::Name(SharedString::from(format!("anon-toggle-{key}"))))
            .flex()
            .items_center()
            .gap_1p5()
            .cursor_pointer()
            .tooltip(make_tooltip(if on {
                tr!("Turn the Anonymizer off")
            } else {
                tr!("Anonymize this area with SwiftUI's Redact chain (distortion, blur, mosaic)")
            }))
            .on_click(cx.listener(move |app, _, window, cx| {
                app.update_anonymizer(
                    target,
                    |cur| match cur {
                        Some(_) => None,
                        None => Some(AnonymizerSettings::redact_defaults(
                            AnonymizerSettings::random_seed(),
                        )),
                    },
                    window,
                    cx,
                );
            }))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(tr!("Anonymizer")),
            )
            .child(
                div()
                    .size(px(14.0))
                    .rounded_sm()
                    .bg(if on { rgb(ACCENT_BLUE) } else { rgb(0x2e2e36) })
                    .border_1()
                    .border_color(if on { rgb(ACCENT_BLUE) } else { rgb(0x4a4a55) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(on, |b| b.child(icons::icon(icons::CHECK, 9.5, 0xffffff))),
            );

        let mut col = div()
            .mt(px(4.0))
            .pt(px(4.0))
            .border_t_1()
            .border_color(rgb(0x2a2a30))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(header);
        if !on {
            return col.into_any_element();
        }

        let layer_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(self.anonymizer_toggle_chip(
                format!("anon-distort-{key}"),
                tr!("Distortion"),
                tr!("Random spatial distortion"),
                p.distortion_enabled && !black_out,
                target,
                |a| a.update_parameters(|p| p.distortion_enabled = !p.distortion_enabled),
                cx,
            ))
            .child(self.anonymizer_toggle_chip(
                format!("anon-blur-{key}"),
                tr!("Blur"),
                tr!("Gaussian blur"),
                p.blur_enabled && !black_out,
                target,
                |a| a.update_parameters(|p| p.blur_enabled = !p.blur_enabled),
                cx,
            ))
            .child(self.anonymizer_toggle_chip(
                format!("anon-mosaic-{key}"),
                tr!("Mosaic"),
                tr!("Mosaic cells with seeded noise"),
                p.mosaic_enabled && !black_out,
                target,
                |a| a.update_parameters(|p| p.mosaic_enabled = !p.mosaic_enabled),
                cx,
            ))
            .child(self.anonymizer_toggle_chip(
                format!("anon-blackout-{key}"),
                tr!("Black Out"),
                tr!("Replace the area with black"),
                black_out,
                target,
                |a| a.black_out = if a.is_black_out() { None } else { Some(true) },
                cx,
            ));
        col = col.child(layer_row);
        if legacy {
            col = col.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("Single-strength anonymizer from an older version; editing converts it.")),
            );
        }
        if black_out {
            return col.into_any_element();
        }
        if p.mosaic_enabled {
            let shapes = [
                (MosaicShape::Square, tr!("Square")),
                (MosaicShape::Triangle, tr!("Triangle")),
                (MosaicShape::Hexagon, tr!("Hexagon")),
            ];
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(9.5))
                    .child(div().text_color(rgb(TEXT_MUTED)).child(tr!("Shape:")))
                    .children(shapes.into_iter().map(|(shape, label)| {
                        let active = p.mosaic_shape == shape;
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "anon-shape-{key}-{label}"
                            ))))
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if active { rgb(ACCENT_BLUE) } else { rgb(0x26262e) })
                            .text_color(if active { rgb(0xffffff) } else { rgb(TEXT_MUTED) })
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.update_anonymizer(
                                    target,
                                    |cur| {
                                        cur.map(|mut a| {
                                            a.update_parameters(|p| p.mosaic_shape = shape);
                                            a
                                        })
                                    },
                                    window,
                                    cx,
                                );
                            }))
                            .child(label)
                    })),
            );
        }
        let order_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(self.anonymizer_toggle_chip(
                format!("anon-bam-{key}"),
                tr!("Blur After Mosaic"),
                tr!("Blur the mosaic instead of mosaicking the blur"),
                p.blur_after_mosaic,
                target,
                |a| {
                    a.update_parameters(|p| {
                        p.blur_after_mosaic = !p.blur_after_mosaic;
                        // SwiftUI switches between the two blur defaults.
                        use crate::anonymizer::defaults::{BLUR_AFTER_MOSAIC_RADIUS, BLUR_RADIUS};
                        if p.blur_after_mosaic && p.blur_radius == BLUR_RADIUS {
                            p.blur_radius = BLUR_AFTER_MOSAIC_RADIUS;
                        } else if !p.blur_after_mosaic && p.blur_radius == BLUR_AFTER_MOSAIC_RADIUS {
                            p.blur_radius = BLUR_RADIUS;
                        }
                    })
                },
                cx,
            ))
            .child(self.anonymizer_toggle_chip(
                format!("anon-frost-{key}"),
                tr!("Frosted Glass"),
                tr!("Frosted glass finish"),
                p.frosted_glass,
                target,
                |a| a.update_parameters(|p| p.frosted_glass = !p.frosted_glass),
                cx,
            ))
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("anon-seed-{key}"))))
                    .px_1p5()
                    .py(px(2.0))
                    .rounded_sm()
                    .cursor_pointer()
                    .text_size(px(10.0))
                    .bg(rgb(0x26262e))
                    .text_color(rgb(TEXT_MUTED))
                    .tooltip(make_tooltip(tr!("Pick a new random distortion and noise pattern")))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.update_anonymizer(
                            target,
                            |cur| {
                                cur.map(|mut a| {
                                    let p = a.redact_parameters();
                                    a.store(&p, Some(AnonymizerSettings::random_seed()));
                                    a
                                })
                            },
                            window,
                            cx,
                        );
                    }))
                    .child(tr!("Seed %lld", p.seed)),
            );
        col = col.child(order_row);
        if p.distortion_enabled {
            col = col
                .child(self.render_slider(SliderParam::AnonDistortionAmount, cx))
                .child(self.render_slider(SliderParam::AnonDistortionScale, cx));
        }
        if p.blur_enabled {
            col = col.child(self.render_slider(SliderParam::AnonBlurRadius, cx));
        }
        if p.mosaic_enabled {
            col = col
                .child(self.render_slider(SliderParam::AnonMosaicSize, cx))
                .child(self.render_slider(SliderParam::AnonCellNoise, cx))
                .child(self.render_slider(SliderParam::AnonColorNoise, cx));
        }
        col = col.child(self.render_slider(SliderParam::AnonDesaturate, cx));
        if p.frosted_glass {
            col = col.child(self.render_slider(SliderParam::AnonFrostAmount, cx));
        }
        col.into_any_element()
    }
}

/// A mask layer card being dragged to a new place in the layer strip (SwiftUI `onDrag`).
#[derive(Clone)]
pub(super) struct LayerDrag {
    pub(super) id: LayerId,
    pub(super) name: String,
}

pub(super) struct LayerDragPreview {
    name: String,
    offset: Point<Pixels>,
}

impl Render for LayerDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .left(self.offset.x - px(24.0))
            .top(self.offset.y - px(21.0))
            .w(px(48.0))
            .h(px(42.0))
            .rounded_md()
            .border_2()
            .border_color(rgb(ACCENT_BLUE))
            .bg(rgb(BG_CARD))
            .opacity(0.85)
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .text_size(px(9.0))
            .text_color(rgb(TEXT_PRIMARY))
            .child(self.name.clone())
    }
}

impl LayerDrag {
    pub(super) fn preview(&self, offset: Point<Pixels>, cx: &mut gpui::App) -> gpui::Entity<LayerDragPreview> {
        let name = self.name.clone();
        cx.new(|_| LayerDragPreview { name, offset })
    }
}

impl PhotoApp {
    /// Drops mask `dragged` onto mask `target`'s place (SwiftUI "Reorder Layers").
    pub(super) fn drop_layer_on(
        &mut self,
        dragged: LayerId,
        target: LayerId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::edits::LayerRef;
        let mut changed = false;
        self.update_current_edits(
            |s| {
                changed = crate::swift_layers::reorder_layer(
                    s,
                    LayerRef::Mask(dragged),
                    LayerRef::Mask(target),
                );
            },
            true,
            window,
            cx,
        );
        if changed {
            self.status_message = tr!("Reordered layers").to_string();
            cx.notify();
        }
    }
}
