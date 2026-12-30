use super::*;
use gpui::{Context, Entity, FocusHandle, Render, Subscription, Window};

/// Standalone Clean Feed secondary-display output window (matching SwiftUI `CleanFeedWindow`).
/// Displays the active photo (live developed preview in Develop, or active Loupe/Browser image)
/// edge-to-edge on a pure black background with zero chrome.
/// Keyboard shortcuts: `F` toggles fullscreen, `I` toggles minimal filename HUD, `Esc`/`Cmd+W` closes.
pub struct CleanFeedWindow {
    app: Entity<PhotoApp>,
    _app_sub: Subscription,
    focus_handle: FocusHandle,
    show_hud: bool,
}

impl CleanFeedWindow {
    pub fn new(app: Entity<PhotoApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let _app_sub = cx.observe(&app, |_, _, cx| {
            cx.notify();
        });
        Self {
            app,
            _app_sub,
            focus_handle,
            show_hud: false,
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if key == "escape" || crate::keyboard::is_command_chord(&event.keystroke, "w") {
            cx.stop_propagation();
            self.app.update(cx, |app, cx| {
                app.clean_feed_window = None;
                cx.notify();
            });
            window.remove_window();
            return;
        }
        if key.eq_ignore_ascii_case("i") {
            self.show_hud = !self.show_hud;
            cx.notify();
        } else if key.eq_ignore_ascii_case("f") {
            window.toggle_fullscreen();
        }
    }
}

impl Render for CleanFeedWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (image_opt, title, rating, color_label, is_edited, mode_label) = {
            let app = self.app.read(cx);
            // A review queue's photo comes first (`CleanFeedController.setReviewPreview`).
            let review = app.review_preview_image();
            let active_path = if let Some((path, _)) = &review {
                Some(path.clone())
            } else if app.mode == ViewMode::Edit {
                app.editing_path.clone()
            } else {
                app.primary_index
                    .and_then(|i| app.photos.get(i))
                    .map(|p| p.path.clone())
            };
            let img = if let Some((_, image)) = review {
                image
            } else if app.mode == ViewMode::Edit {
                app.rendered_preview.clone()
            } else {
                active_path.as_ref().and_then(|p| {
                    app.preview_cache
                        .get(p)
                        .map(|(_, _, arc)| arc.clone())
                        .or_else(|| app.thumbnails.get(p).map(|t| t.image.clone()))
                })
            };
            let fname = active_path
                .as_ref()
                .and_then(|p| p.file_name().and_then(|s| s.to_str()))
                .unwrap_or("No Photo Selected")
                .to_string();
            let meta = active_path
                .as_ref()
                .and_then(|p| app.metadata_map.get(p));
            let rating = meta.map(|m| m.rating).unwrap_or(0);
            let label = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
            let edited = active_path
                .as_ref()
                .and_then(|p| app.edits.get(p))
                .is_some_and(|e| !e.is_identity());
            let mode_str = if app.mode == ViewMode::Edit {
                "Develop Live"
            } else {
                "Clean Feed"
            };
            (img, fname, rating, label, edited, mode_str)
        };

        div()
            .id("clean-feed-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(0x000000))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(if let Some(render_img) = image_opt {
                img(render_img)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element()
            } else {
                div()
                    .text_sm()
                    .text_color(rgb(0x666670))
                    .child("Clean Feed — select a photo in Organize, Review, or Develop")
                    .into_any_element()
            })
            .when(self.show_hud, |root| {
                let stars = if rating > 0 {
                    "★".repeat(rating as usize)
                } else {
                    String::new()
                };
                root.child(
                    div()
                        .absolute()
                        .bottom(px(16.0))
                        .left(px(16.0))
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(rgba(0x000000b8))
                        .border_1()
                        .border_color(rgba(0xffffff22))
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(rgb(0xf4f4f6))
                        .child(
                            div()
                                .text_color(rgb(0x93c5fd))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(mode_label),
                        )
                        .child(title)
                        .when(!stars.is_empty(), |r| {
                            r.child(div().text_color(rgb(ACCENT_STAR)).child(stars))
                        })
                        .when(color_label != ColorLabel::None, |r| {
                            r.child(
                                div()
                                    .size(px(8.0))
                                    .rounded_full()
                                    .bg(rgb(color_label.rgb_hex())),
                            )
                        })
                        .when(is_edited, |r| {
                            r.child(
                                div()
                                    .px_1p5()
                                    .rounded_sm()
                                    .bg(rgba(0x3b82f644))
                                    .text_color(rgb(0x93c5fd))
                                    .child("Edited"),
                            )
                        })
                        .child(
                            div()
                                .text_color(rgb(0x9ca3af))
                                .child("I HUD · F Fullscreen · Esc Close"),
                        ),
                )
            })
    }
}

impl PhotoApp {
    pub(super) fn is_clean_feed_open(&self) -> bool {
        self.clean_feed_window.is_some()
    }

    pub(super) fn toggle_clean_feed_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.clean_feed_window.take() {
            let _ = handle.update(cx, |_, win, _| {
                win.remove_window();
            });
            self.status_message = "Closed Clean Feed window".to_string();
            cx.notify();
            return;
        }

        let app_entity = cx.entity();
        let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Clean Feed — Aagedal Photo Agent".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            ..Default::default()
        };
        let open_task = cx.open_window(options, move |win, cx| {
            win.set_window_title("Clean Feed — Aagedal Photo Agent");
            cx.new(|cx| CleanFeedWindow::new(app_entity, win, cx))
        });

        self.status_message = "Opened Clean Feed window (press F for fullscreen, I for HUD)".to_string();
        cx.notify();

        cx.spawn(async move |this, cx| {
            if let Ok(handle) = open_task.await {
                let _ = this.update(cx, |app, cx| {
                    app.clean_feed_window = Some(handle);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
