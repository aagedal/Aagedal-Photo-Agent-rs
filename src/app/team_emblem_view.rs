//! Draws a team's emblem as a small 3:2 flag (SwiftUI `TeamEmblemView` / `TeamBadge`,
//! Views/Teams/TeamEmblemView.swift @ ebe7aff1).

use crate::team_emblem::{EmblemShape, TeamEmblem};
use crate::teams::{KitColor, Team};
use gpui::{
    App, Bounds, ContentMask, ParentElement, PathBuilder, Pixels, Styled, Window, canvas, div,
    point, px, rgba,
};

fn kit_rgba(c: KitColor) -> gpui::Rgba {
    gpui::Rgba { r: c.r as f32, g: c.g as f32, b: c.b as f32, a: 1.0 }
}

/// Paints the emblem's shapes into `bounds`, clipped to them.
fn paint_emblem(emblem: &TeamEmblem, bounds: Bounds<Pixels>, window: &mut Window) {
    let colors: Vec<gpui::Rgba> = emblem.resolved_colors().into_iter().map(kit_rgba).collect();
    let (x0, y0) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let at = |x: f32, y: f32| point(px(x0 + x), px(y0 + y));
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for (shape, index) in emblem.shapes() {
            let color = colors[index.min(colors.len().saturating_sub(1))];
            match shape {
                EmblemShape::Rect { x, y, width, height } => {
                    let rect = Bounds::new(
                        at(x as f32 * w, y as f32 * h),
                        gpui::size(px(width as f32 * w), px(height as f32 * h)),
                    );
                    window.paint_quad(gpui::fill(rect, color));
                }
                EmblemShape::UpperLeftTriangle => {
                    let mut path = PathBuilder::fill();
                    path.add_polygon(&[at(0.0, 0.0), at(w, 0.0), at(0.0, h)], true);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                }
                EmblemShape::Saltire { thickness } => {
                    let mut path = PathBuilder::stroke(px(thickness as f32 * h));
                    path.move_to(at(0.0, 0.0));
                    path.line_to(at(w, h));
                    path.move_to(at(w, 0.0));
                    path.line_to(at(0.0, h));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                }
                EmblemShape::Disc { diameter } => {
                    let r = diameter as f32 * h / 2.0;
                    let (cx, cy) = (w / 2.0, h / 2.0);
                    let points: Vec<_> = (0..48)
                        .map(|i| {
                            let a = i as f32 / 48.0 * std::f32::consts::TAU;
                            at(cx + r * a.cos(), cy + r * a.sin())
                        })
                        .collect();
                    let mut path = PathBuilder::fill();
                    path.add_polygon(&points, true);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                }
            }
        }
    });
}

/// The emblem as a `1.5 × height` flag with a hairline border (SwiftUI `TeamEmblemView`).
pub(crate) fn team_emblem(emblem: &TeamEmblem, height: f32) -> gpui::Div {
    let emblem = emblem.clone();
    let corner = (height * 0.18).max(2.0);
    div()
        .w(px(height * 1.5))
        .h(px(height))
        .flex_none()
        .relative()
        .overflow_hidden()
        .rounded(px(corner))
        .child(
            canvas(|_, _, _| {}, move |bounds, _, window: &mut Window, _: &mut App| paint_emblem(&emblem, bounds, window))
                .size_full(),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(corner))
                .border(px(0.5))
                .border_color(rgba(0xa0a0ad73)),
        )
}

/// A team's mark wherever it is listed: its emblem when it has one, else its kit colour as a
/// dot. Always the emblem's width, so names line up whichever a team has (SwiftUI `TeamBadge`).
pub(crate) fn team_badge(team: &Team, height: f32) -> gpui::Div {
    match &team.emblem {
        Some(emblem) => team_emblem(emblem, height),
        None => kit_dot_badge(team.primary_color, height),
    }
}

/// The kit colour as a dot, centred in an emblem-wide slot.
pub(crate) fn kit_dot_badge(color: KitColor, height: f32) -> gpui::Div {
    div().w(px(height * 1.5)).h(px(height)).flex_none().flex().items_center().justify_center().child(
        div()
            .size(px(height))
            .rounded_full()
            .border_1()
            .border_color(rgba(0xa0a0ad66))
            .bg(kit_rgba(color)),
    )
}

/// Women / Men / Mixed next to a team name; nothing when unspecified (SwiftUI
/// `TeamCategoryBadge`, PR #189).
pub(crate) fn team_category_badge(category: Option<crate::teams::TeamCategory>) -> Option<gpui::Div> {
    let category = category?;
    Some(
        div()
            .flex_none()
            .px(px(5.0))
            .py(px(1.0))
            .rounded_full()
            .bg(rgba(0xffffff12))
            .text_size(px(9.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgba(0xa0a0adff))
            .whitespace_nowrap()
            .child(category.display_name()),
    )
}
