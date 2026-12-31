//! The thumbnail display controls beside the size slider (SwiftUI `BrowserThumbnailScaleSlider`):
//! Uniform grid and Proportional rows buttons, and the options menu (Show Filenames; Color
//! Labels: Swatch Below / Border Around; Star Ratings: Separate / Compact). The settings are the
//! same fields SwiftUI's defaults keys map to (`browserGridLayoutMode`, `browserShowFilenames`,
//! `browserColorLabelStyle`, `browserStarRatingStyle`). Rust-only display toggles stay in the
//! toolbar's Framing popover.

use super::context_menu::CtxItem;
use super::*;

impl PhotoApp {
    fn set_proportional_rows(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.browser_proportional_rows != on {
            self.browser_proportional_rows = on;
            self.save_workspace_settings();
        }
        cx.notify();
    }

    fn open_thumbnail_options_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let set = |f: fn(&mut PhotoApp)| {
            move |app: &mut PhotoApp, _: &mut Window, cx: &mut Context<PhotoApp>| {
                f(app);
                app.save_workspace_settings();
                cx.notify();
            }
        };
        let items = vec![
            CtxItem::action(tr!("Show Filenames"), set(|app| app.show_filename = !app.show_filename))
                .checked(self.show_filename),
            CtxItem::Separator,
            CtxItem::submenu(
                tr!("Color Labels"),
                vec![
                    CtxItem::action(tr!("Swatch Below Thumbnail"), set(|app| app.thumb_color_border = false))
                        .checked(!self.thumb_color_border),
                    CtxItem::action(tr!("Border Around Thumbnail"), set(|app| app.thumb_color_border = true))
                        .checked(self.thumb_color_border),
                ],
            ),
            CtxItem::submenu(
                tr!("Star Ratings"),
                vec![
                    CtxItem::action(tr!("Separate Stars"), set(|app| app.thumb_compact_stars = false))
                        .checked(!self.thumb_compact_stars),
                    CtxItem::action(tr!("Compact Star with Number"), set(|app| app.thumb_compact_stars = true))
                        .checked(self.thumb_compact_stars),
                ],
            ),
        ];
        // Opens upwards from the footer.
        let anchor = point(position.x - px(200.0), position.y - px(110.0));
        self.open_context_menu(anchor, items, window, cx);
    }

    pub(super) fn render_thumbnail_layout_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mode_button = |id: &'static str, icon: &'static [u8], active: bool, tip: &'static str| {
            div()
                .id(id)
                .p(px(3.0))
                .rounded_sm()
                .cursor_pointer()
                .when(active, |d| d.bg(rgba(0x3b82f629)))
                .tooltip(make_tooltip(tip))
                .child(icons::icon(icon, 11.0, if active { ACCENT_BLUE } else { TEXT_MUTED }))
        };
        let customized = !self.show_filename || self.thumb_color_border || self.thumb_compact_stars;
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(
                mode_button("btn-grid-uniform", icons::VIEW_GRID, !self.browser_proportional_rows, tr!("Uniform grid"))
                    .on_click(cx.listener(|app, _, _, cx| app.set_proportional_rows(false, cx))),
            )
            .child(
                mode_button(
                    "btn-grid-proportional",
                    icons::ASPECT_RATIO,
                    self.browser_proportional_rows,
                    tr!("Proportional rows — equal spacing by aspect ratio"),
                )
                .on_click(cx.listener(|app, _, _, cx| app.set_proportional_rows(true, cx))),
            )
            .child(
                div()
                    .id("btn-thumb-options")
                    .px(px(4.0))
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(if customized { rgb(ACCENT_BLUE) } else { rgb(TEXT_MUTED) })
                    .hover(|s| s.bg(rgb(0x2a2a31)))
                    .tooltip(make_tooltip(tr!("Thumbnail display options (filenames, color labels, star ratings)")))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            app.open_thumbnail_options_menu(ev.position, window, cx);
                        }),
                    )
                    .child("•••"),
            )
            .child(div().w(px(1.0)).h(px(14.0)).mx_1().bg(rgb(0x3a3a43)))
    }
}
