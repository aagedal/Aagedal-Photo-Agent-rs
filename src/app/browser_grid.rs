//! The active pane's photo grid as rows of a virtualised list. Every card has one height, with
//! room for the filename and the rating row whether or not a photo has a rating (like
//! SwiftUI's fixed-height thumbnail cells, and the inactive panes' grids), so a frame builds
//! only the rows in view instead of every card in the folder.

use super::*;
use gpui::ScrollStrategy;
use std::ops::Range;

/// Space between cards, across and down.
pub(super) const GRID_GAP: f32 = 14.0;

/// The visible photos packed into grid rows.
pub(super) struct BrowserGridRows {
    /// One range of positions in the visible list per row.
    pub(super) rows: Vec<Range<usize>>,
    /// Card height; a row is this plus [`GRID_GAP`].
    pub(super) card_h: f32,
}

impl PhotoApp {
    /// A card's width: the thumbnail size, or with proportional rows the photo's aspect ratio
    /// at the thumbnail height (within bounds).
    pub(super) fn browser_card_width(&self, path: &Path) -> f32 {
        let card_w = self.thumb_card_width;
        if !self.browser_proportional_rows {
            return card_w;
        }
        let aspect = self
            .technical_map
            .get(path)
            .and_then(|t| (t.width > 0 && t.height > 0).then(|| t.width as f32 / t.height as f32))
            .unwrap_or(1.42)
            .clamp(0.62, 1.85);
        (self.thumb_height() * aspect + 8.0).clamp(card_w * 0.58, card_w * 1.65)
    }

    /// Packs `visible` into rows the way the wrapping grid did: as many cards per row as fit
    /// the last measured grid width.
    pub(super) fn browser_grid_rows(&self, visible: &[usize]) -> BrowserGridRows {
        let (_, _, pitch) = self.pane_card_metrics();
        let card_h = pitch - GRID_GAP;
        let rows = if self.browser_proportional_rows {
            let available = (self.grid_width.get() - 2.0 * GRID_GAP).max(self.thumb_card_width);
            let widths = visible
                .iter()
                .map(|&idx| self.photos.get(idx).map_or(self.thumb_card_width, |p| self.browser_card_width(&p.path)));
            pack_rows(widths, available)
        } else {
            let cols = self.grid_columns().max(1);
            (0..visible.len()).step_by(cols).map(|s| s..(s + cols).min(visible.len())).collect()
        };
        BrowserGridRows { rows, card_h }
    }

    /// Where the active grid is scrolled to.
    pub(super) fn browser_grid_offset(&self) -> Point<Pixels> {
        self.browser_scroll_handle.0.borrow().base_handle.offset()
    }

    pub(super) fn set_browser_grid_offset(&self, offset: Point<Pixels>) {
        self.browser_scroll_handle.0.borrow().base_handle.set_offset(offset);
    }

    /// Scrolls the active grid so the row holding visible position `pos` is in view.
    pub(super) fn scroll_browser_grid_to(&self, visible: &[usize], pos: usize) {
        let layout = self.browser_grid_rows(visible);
        if let Some(row) = layout.rows.iter().position(|r| r.contains(&pos)) {
            self.browser_scroll_handle.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }
}

/// Greedy line breaking, as a wrapping flex row does it: a card joins the row while the row
/// (cards plus gaps) still fits `available`; a card wider than that gets a row of its own.
fn pack_rows(widths: impl Iterator<Item = f32>, available: f32) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let (mut start, mut end, mut line) = (0, 0, 0.0f32);
    for (pos, w) in widths.enumerate() {
        if pos == start {
            line = w;
        } else if line + GRID_GAP + w > available {
            rows.push(start..pos);
            start = pos;
            line = w;
        } else {
            line += GRID_GAP + w;
        }
        end = pos + 1;
    }
    if start < end {
        rows.push(start..end);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::pack_rows;

    #[test]
    fn rows_fill_like_a_wrapping_grid() {
        let pack = |widths: &[f32], available| pack_rows(widths.iter().copied(), available);
        assert_eq!(pack(&[100.0, 100.0, 100.0], 328.0), vec![0..3]);
        assert_eq!(pack(&[100.0, 100.0, 100.0], 327.0), vec![0..2, 2..3]);
        assert_eq!(pack(&[500.0, 100.0], 300.0), vec![0..1, 1..2]);
        assert_eq!(pack(&[80.0, 200.0, 60.0, 60.0], 300.0), vec![0..2, 2..4]);
        assert!(pack(&[], 300.0).is_empty());
    }
}
