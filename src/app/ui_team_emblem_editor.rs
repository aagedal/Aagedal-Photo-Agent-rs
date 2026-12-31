//! The Teams library editor's "Emblem" section (SwiftUI `TeamEditorView.emblemSection` @
//! ebe7aff1): a grid of layout tiles (plus "no emblem"), a colour well per colour role of the
//! chosen layout, and the current emblem in the header.

use super::color_picker::ColorTarget;
use super::team_emblem_view::{kit_dot_badge, team_emblem};
use super::*;
use crate::l10n::tr;
use crate::team_emblem::{EmblemLayout, TeamEmblem};
use crate::teams::{KitColor, Team};

/// The colours an emblem starts from: its own, then the kit's, then white and navy (SwiftUI
/// `emblemColorDefaults`).
pub(crate) fn emblem_color_defaults(team: &Team) -> [KitColor; 3] {
    let fallback = [
        team.primary_color,
        KitColor::new(1.0, 1.0, 1.0),
        team.secondary_color.unwrap_or(KitColor::new(0.0, 0.13, 0.36)),
    ];
    let own = team.emblem.as_ref().map(|e| e.colors.as_slice()).unwrap_or(&[]);
    std::array::from_fn(|i| own.get(i).copied().unwrap_or(fallback[i]))
}

/// An emblem with `layout` and the first colours it uses (SwiftUI `emblem(_:_:)`).
pub(crate) fn emblem_from(layout: &EmblemLayout, colors: &[KitColor; 3]) -> TeamEmblem {
    TeamEmblem::new(layout.clone(), colors[..layout.color_count().min(3)].to_vec())
}

impl PhotoApp {
    /// The editor's three colours for `team`: kept across layout switches while the team stays
    /// selected, else derived from the team.
    fn team_emblem_colors(&self, team: &Team) -> [KitColor; 3] {
        match &self.teams_names.emblem_colors {
            Some((id, colors)) if *id == team.id => {
                // The saved emblem wins for the colours it has (an MCP or iCloud update).
                let mut colors = *colors;
                if let Some(e) = &team.emblem {
                    for (slot, c) in colors.iter_mut().zip(&e.colors) {
                        *slot = *c;
                    }
                }
                colors
            }
            _ => emblem_color_defaults(team),
        }
    }

    fn set_team_emblem_layout(&mut self, team_id: &str, layout: Option<EmblemLayout>, cx: &mut Context<Self>) {
        let Some(team) = self.team_store.team(team_id) else { return };
        let colors = self.team_emblem_colors(team);
        self.teams_names.emblem_colors = Some((team_id.to_string(), colors));
        let emblem = layout.map(|l| emblem_from(&l, &colors));
        if let Some(team) = self.team_store.team_mut(team_id)
            && team.emblem != emblem
        {
            team.emblem = emblem;
            self.schedule_team_library_save(cx);
        }
        // A colour well for a role the new layout doesn't have would write a hidden colour.
        if matches!(&self.teams_names.color_picker, Some(p) if matches!(p.target, ColorTarget::TeamEmblem { .. })) {
            self.teams_names.color_picker = None;
        }
        cx.notify();
    }

    /// Writes emblem colour `index` (from the colour picker).
    pub(crate) fn set_team_emblem_color(&mut self, team_id: &str, index: usize, color: KitColor, cx: &mut Context<Self>) {
        let Some(team) = self.team_store.team(team_id) else { return };
        let mut colors = self.team_emblem_colors(team);
        let Some(slot) = colors.get_mut(index) else { return };
        *slot = color;
        self.teams_names.emblem_colors = Some((team_id.to_string(), colors));
        if let Some(team) = self.team_store.team_mut(team_id)
            && let Some(layout) = team.emblem.as_ref().map(|e| e.layout.clone())
        {
            let mut emblem = emblem_from(&layout, &colors);
            if let Some(old) = &team.emblem {
                emblem.extra = old.extra.clone();
            }
            team.emblem = Some(emblem);
            self.schedule_team_library_save(cx);
        }
    }

    pub(super) fn render_team_emblem_section(&self, team: &Team, cx: &mut Context<Self>) -> gpui::AnyElement {
        let colors = self.team_emblem_colors(team);
        let current = team.emblem.as_ref();
        let current_layout = current.map(|e| e.layout.clone());

        let tile = |layout: Option<EmblemLayout>, cx: &mut Context<Self>| {
            let selected = current_layout == layout;
            let (help, id_part) = match &layout {
                Some(l) => (tr(l.display_name()).to_string(), l.raw_value().to_string()),
                None => (tr!("No emblem: the kit colour as a dot").to_string(), "none".to_string()),
            };
            let preview = match &layout {
                Some(l) => team_emblem(&emblem_from(l, &colors), 24.0),
                None => kit_dot_badge(team.primary_color, 16.0).w(px(36.0)).h(px(24.0)),
            };
            let tid = team.id.clone();
            div()
                .id(ElementId::Name(format!("tl-emblem-{id_part}").into()))
                .p(px(3.0))
                .rounded(px(5.0))
                .border_2()
                .border_color(if selected { rgb(ACCENT_BLUE) } else { rgba(0x00000000) })
                .when(!selected, |d| d.hover(|s| s.bg(rgba(0xffffff0d))))
                .cursor_pointer()
                .tooltip(make_tooltip(help))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.commit_library_cell();
                    app.set_team_emblem_layout(&tid, layout.clone(), cx);
                }))
                .child(preview)
                .into_any_element()
        };
        let mut tiles = vec![tile(None, cx)];
        for layout in EmblemLayout::ALL {
            tiles.push(tile(Some(layout), cx));
        }
        // A layout from a newer app is shown selected, so picking another is a visible change.
        if let Some(l @ EmblemLayout::Unknown(_)) = &current_layout {
            tiles.push(tile(Some(l.clone()), cx));
        }

        let mut wells: Vec<gpui::AnyElement> = Vec::new();
        if let Some(layout) = &current_layout {
            for (index, role) in layout.color_roles().iter().enumerate() {
                wells.push(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .w(px(150.0))
                                .flex_none()
                                .text_size(px(12.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr(role).to_string()),
                        )
                        .child(self.render_color_well(
                            format!("tl-emblem-color-{index}-{}", team.id),
                            ColorTarget::TeamEmblem { team_id: team.id.clone(), index },
                            colors[index],
                            18.0,
                            None,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr!("Emblem")),
                    )
                    .when_some(current, |d, emblem| {
                        d.child(team_emblem(emblem, 14.0)).child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(emblem.layout.display_name()).to_string()),
                        )
                    }),
            )
            .child(div().flex().flex_wrap().gap(px(8.0)).children(tiles))
            .children(wells)
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("Shown wherever the team is listed. Shirt matching still uses the kit colours.")),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emblem_colours_start_from_the_emblem_then_the_kit() {
        let mut team = Team::new_blank("Norge");
        team.primary_color = KitColor::new(0.7, 0.0, 0.2);
        assert_eq!(
            emblem_color_defaults(&team),
            [team.primary_color, KitColor::new(1.0, 1.0, 1.0), KitColor::new(0.0, 0.13, 0.36)]
        );
        team.secondary_color = Some(KitColor::new(0.1, 0.1, 0.1));
        team.emblem = Some(TeamEmblem::new(EmblemLayout::Solid, vec![KitColor::new(0.0, 1.0, 0.0)]));
        let colors = emblem_color_defaults(&team);
        assert_eq!(colors[0], KitColor::new(0.0, 1.0, 0.0));
        assert_eq!(colors[2], KitColor::new(0.1, 0.1, 0.1));
        let tri = emblem_from(&EmblemLayout::VerticalTriband, &colors);
        assert_eq!(tri.colors.len(), 3);
        assert_eq!(emblem_from(&EmblemLayout::Disc, &colors).colors.len(), 2);
    }
}
