//! Which tiles of the shared filmstrip (Develop, Loupe, Compare, Review) to build. The strip
//! used to build and paint a tile for every photo in the folder each frame, which also
//! uploaded every thumbnail to the GPU when Develop opened; now it builds the tiles within a
//! viewport's width of what it shows and stands in spacers for the rest.

use super::*;
use std::ops::Range;

/// Space between tiles (`gap_2`).
const TILE_GAP: f32 = 8.0;

/// The tiles to build and the spacer widths that stand in for the others.
pub(super) struct FilmstripWindow {
    pub(super) range: Range<usize>,
    pub(super) lead: f32,
    pub(super) trail: f32,
}

impl PhotoApp {
    /// A tile's width: in Develop, the photo's aspect ratio at the tile height (within
    /// bounds); elsewhere a fixed width.
    pub(super) fn filmstrip_tile_width(&self, entry: &PhotoEntry, is_edit_mode: bool) -> f32 {
        if !is_edit_mode {
            return 88.0;
        }
        let aspect = self
            .technical_map
            .get(&entry.path)
            .and_then(|t| (t.width > 0 && t.height > 0).then(|| t.width as f32 / t.height as f32))
            .or_else(|| {
                self.thumbnails
                    .get(&entry.path)
                    .and_then(|t| (t.width > 0 && t.height > 0).then(|| t.width as f32 / t.height as f32))
            })
            .unwrap_or(1.5)
            .clamp(0.65, 1.85);
        (58.0 * aspect).round().clamp(44.0, 108.0)
    }

    /// The tiles of `visible` within a viewport's width either side of the strip's scroll
    /// position (as of the last frame; scrolling re-renders).
    pub(super) fn filmstrip_window(&self, visible: &[usize], is_edit_mode: bool) -> FilmstripWindow {
        let widths: Vec<f32> = visible
            .iter()
            .map(|&idx| self.photos.get(idx).map_or(88.0, |e| self.filmstrip_tile_width(e, is_edit_mode)))
            .collect();
        let viewport = f32::from(self.filmstrip_scroll.bounds().size.width);
        let scroll_x = -f32::from(self.filmstrip_scroll.offset().x);
        window_for(&widths, scroll_x, viewport)
    }
}

/// [`PhotoApp::filmstrip_window`] on plain tile widths. Before the first layout (`viewport`
/// unknown) it assumes a wide window.
fn window_for(widths: &[f32], scroll_x: f32, viewport: f32) -> FilmstripWindow {
    let viewport = if viewport > 1.0 { viewport } else { 4096.0 };
    let total: f32 = widths.iter().sum::<f32>() + TILE_GAP * widths.len().saturating_sub(1) as f32;
    let scroll_x = scroll_x.clamp(0.0, (total - viewport).max(0.0));
    let (lo, hi) = (scroll_x - viewport, scroll_x + 2.0 * viewport);
    let (mut start, mut end) = (widths.len(), widths.len());
    let (mut start_x, mut end_x) = (0.0f32, total);
    let mut x = 0.0f32;
    for (pos, &w) in widths.iter().enumerate() {
        if start == widths.len() && x + w >= lo {
            start = pos;
            start_x = x;
        }
        if x > hi {
            end = pos;
            end_x = x;
            break;
        }
        x += w + TILE_GAP;
    }
    let start = start.min(end);
    // Each spacer sits in the strip's flex row, so the row's gap follows (or precedes) it.
    FilmstripWindow {
        range: start..end,
        lead: if start > 0 { start_x - TILE_GAP } else { 0.0 },
        trail: if end < widths.len() { total - end_x } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spacers_keep_built_tiles_in_place() {
        // 100 tiles of 50 px: each step is 58 px; 5,792 px in all.
        let widths = vec![50.0; 100];
        let w = window_for(&widths, 2900.0, 580.0);
        // Built from a viewport left of 2,900 to two right of it.
        assert_eq!(w.range, 40..71);
        assert_eq!(w.lead, 40.0 * 58.0 - TILE_GAP);
        // Lead spacer + gap puts tile 40 at its own x; tile 70 ends where the trail begins.
        let built: f32 = w.range.clone().map(|i| widths[i]).sum::<f32>() + TILE_GAP * (w.range.len() - 1) as f32;
        assert_eq!(w.lead + TILE_GAP + built + TILE_GAP + w.trail, 5792.0);
    }

    #[test]
    fn short_strips_build_everything() {
        let w = window_for(&[60.0, 70.0], 0.0, 0.0);
        assert_eq!((w.range, w.lead, w.trail), (0..2, 0.0, 0.0));
        let w = window_for(&[], 0.0, 800.0);
        assert_eq!(w.range, 0..0);
    }

    #[test]
    fn scrolling_past_the_end_clamps() {
        let widths = vec![50.0; 100];
        let w = window_for(&widths, 1.0e6, 580.0);
        assert_eq!(w.range.end, 100);
        assert_eq!(w.trail, 0.0);
    }
}
