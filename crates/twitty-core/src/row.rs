//! A terminal row after shaping: its segments, quads and where each cell is drawn, plus the
//! hit testing and caret placement that follow reordered right-to-left text.

use alacritty_terminal::index::Side;

use super::style::Quad;
use super::text::bidi::is_rtl_char;
use super::text::segment::CachedSegment;
use crate::terminal::{CellData, LineData};

#[derive(Clone, Default)]
pub struct CachedRow {
    pub hash: u64,
    /// Visual extents of cells in RTL segments (see `visual_cell_extents`), for hit testing.
    pub visual: Vec<Option<(f32, f32)>>,
    /// Cells whose character is right-to-left (their left and right halves are swapped).
    pub rtl_cells: Vec<bool>,
    /// Cells holding a plain space (see `CellData::is_blank`).
    pub blank_cells: Vec<bool>,
    pub segments: Vec<CachedSegment>,
    /// Backgrounds, box drawing and text decorations, relative to the row origin.
    pub quads: Vec<Quad>,
}

/// Cursor details that change how a row is drawn (the glyph under a block cursor is recolored).
#[derive(Clone, Copy, PartialEq, Hash)]
pub struct RowCursor {
    pub col: usize,
    pub block: bool,
}

impl CachedRow {
    /// A row built from its shaped `segments` and `quads`, with the per-cell data hit testing
    /// needs.
    pub fn new(
        hash: u64,
        line: &LineData,
        segments: Vec<CachedSegment>,
        quads: Vec<Quad>,
        char_width: f32,
    ) -> Self {
        let visual = visual_cell_extents(line, &segments, char_width);
        Self::with_extents(hash, line, segments, quads, visual)
    }

    #[doc(hidden)]
    pub fn with_extents(
        hash: u64,
        line: &LineData,
        segments: Vec<CachedSegment>,
        quads: Vec<Quad>,
        visual: Vec<Option<(f32, f32)>>,
    ) -> Self {
        CachedRow {
            hash,
            visual,
            rtl_cells: line.cells.iter().map(|c| is_rtl_char(c.c)).collect(),
            blank_cells: line.cells.iter().map(CellData::is_blank).collect(),
            segments,
            quads,
        }
    }

    /// The cell drawn under `x` (relative to the row origin) and which side of it, so mouse
    /// selection and mouse reports follow what is on screen even where Arabic is reordered.
    pub fn hit_test(&self, x: f32, char_width: f32, cols: usize) -> (usize, Side) {
        let is_rtl = |c: usize| self.rtl_cells.get(c).copied().unwrap_or(false);
        let sized = || {
            self.visual
                .iter()
                .enumerate()
                .filter_map(|(c, e)| e.filter(|(l, r)| r > l).map(|e| (c, e)))
        };
        let in_rtl_segment = |x: f32| {
            self.segments.iter().any(|s| {
                if !s.has_rtl {
                    return false;
                }
                let grid_l = s.seg_start as f32 * char_width;
                let grid_r = s.seg_end as f32 * char_width;
                let shifted = (s.seg_x - grid_l).abs() > 0.5;
                let (l, r) = if shifted {
                    let seg_w = s
                        .buffer
                        .layout_runs()
                        .flat_map(|run| run.glyphs.iter())
                        .map(|g| g.x + g.w)
                        .fold(0.0_f32, f32::max);
                    (s.seg_x, s.seg_x + seg_w.max(char_width))
                } else {
                    (grid_l, grid_r)
                };
                x >= l && x < r
            })
        };
        let hit = sized().find(|(_, (l, r))| x >= *l && x < *r).or_else(|| {
            // Inside an RTL segment but between glyphs: take the nearest drawn cell.
            in_rtl_segment(x).then(|| {
                sized().min_by(|(_, a), (_, b)| {
                    let d = |(l, r): (f32, f32)| (l - x).abs().min((r - x).abs());
                    d(*a).total_cmp(&d(*b))
                })
            })?
        });
        if let Some((col, (l, r))) = hit {
            let left_half = x < (l + r) / 2.0;
            let side = if left_half != is_rtl(col) {
                Side::Left
            } else {
                Side::Right
            };
            return (col, side);
        }
        let rel = (x / char_width).max(0.0);
        let col = (rel as usize).min(cols.saturating_sub(1));
        let side = if rel.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        (col, side)
    }

    /// Where the cursor goes (relative to the left padding), and whether it should extend to the
    /// left of that point. After Arabic text the caret sits on the text's left, where the next
    /// Arabic letter will appear; after Latin text it sits on the right.
    pub fn cursor_anchor(&self, col: usize, char_width: f32) -> (f32, bool) {
        let row = self;
        let grid_x = col as f32 * char_width;
        let glyph_of = |seg: &CachedSegment, c: usize| {
            let target = seg.cell_bytes[c - seg.seg_start];
            seg.buffer.layout_runs().find_map(|run| {
                run.glyphs
                    .iter()
                    .find(|g| target >= g.start && target < g.end)
                    .map(|g| (seg.seg_x + g.x, seg.seg_x + g.x + g.w, g.level.is_rtl()))
            })
        };
        for (i, seg) in row.segments.iter().enumerate() {
            if !seg.has_rtl {
                continue;
            }
            if col >= seg.seg_start && col < seg.seg_end {
                // Inside the text: the insertion point is the cell's leading edge.
                return match glyph_of(seg, col) {
                    Some((_, right, true)) => (right, true),
                    Some((left, _, false)) => (left, false),
                    None => (grid_x, false),
                };
            }
            let next_start = row.segments.get(i + 1).map_or(usize::MAX, |s| s.seg_start);
            // Only spaces may separate the caret from the text it follows; past a border or
            // other content it stays on its own cell.
            let only_spaces = || (seg.seg_end..col).all(|c| row.blank_cells.get(c) == Some(&true));
            if col >= seg.seg_end && col < next_start && only_spaces() {
                let gap = (col - seg.seg_end) as f32 * char_width;
                let min_x = if (seg.seg_x - seg.seg_start as f32 * char_width).abs() > 0.5 {
                    seg.seg_start as f32 * char_width
                } else {
                    seg.seg_x
                };
                return match glyph_of(seg, seg.seg_end - 1) {
                    Some((left, _, true)) => ((left - gap).max(min_x), true),
                    Some((_, right, false)) => {
                        // When an embedded LTR word sits to the left of preceding Arabic text
                        // (e.g. `تمام ineeed` -> visual `ineeed تمام`), spaces after it must move
                        // left of the segment rather than walking rightward across the Arabic word.
                        let seg_bounds = seg
                            .buffer
                            .layout_runs()
                            .flat_map(|run| run.glyphs.iter())
                            .fold((f32::MAX, f32::MIN), |(l, r), g| {
                                (l.min(seg.seg_x + g.x), r.max(seg.seg_x + g.x + g.w))
                            });
                        if gap > 0.0 && seg_bounds.1 > right + 1.0 {
                            ((seg_bounds.0 - gap).max(min_x), true)
                        } else {
                            (right + gap, false)
                        }
                    }
                    None => (grid_x, false),
                };
            }
        }
        (grid_x, false)
    }
}

/// Where each cell of a row is drawn, relative to the row origin: `Some((left, right))` for
/// cells inside RTL segments (they follow their glyphs), `None` for cells on the grid.
pub fn visual_cell_extents(
    line: &LineData,
    segments: &[CachedSegment],
    cw: f32,
) -> Vec<Option<(f32, f32)>> {
    let mut visual: Vec<Option<(f32, f32)>> = vec![None; line.cells.len()];
    for seg in segments.iter().filter(|s| s.has_rtl) {
        let mut extents = seg.cell_extents(&line.cells);
        let (grid_l, grid_r) = (seg.seg_start as f32 * cw, seg.seg_end as f32 * cw);
        let right_aligned = (seg.seg_x - grid_l).abs() > 0.5;
        if !right_aligned {
            // Arabic glyphs are usually narrower than the cells they occupy: pin the visually
            // outermost cells to the segment's grid edges, so colored backgrounds (selections, TUI
            // highlights) don't leave unpainted holes at the end of the text.
            let sized = |e: &Option<(f32, f32)>| e.filter(|(l, r)| r > l);
            if let Some(i) = (0..extents.len())
                .filter(|&i| sized(&extents[i]).is_some())
                .max_by(|&a, &b| extents[a].unwrap().1.total_cmp(&extents[b].unwrap().1))
            {
                if let Some((_, r)) = extents[i].as_mut() {
                    *r = grid_r;
                }
            }
            if let Some(i) = (0..extents.len())
                .filter(|&i| sized(&extents[i]).is_some())
                .min_by(|&a, &b| extents[a].unwrap().0.total_cmp(&extents[b].unwrap().0))
            {
                if let Some((l, _)) = extents[i].as_mut() {
                    *l = grid_l;
                }
            }
            // Glyphs a little wider than their cells (some Arabic letters) must not push a
            // background past the segment onto the next cell's.
            for (l, r) in extents.iter_mut().flatten() {
                *l = l.clamp(grid_l, grid_r);
                *r = r.clamp(grid_l, grid_r);
            }
        } else {
            let max_r = line.cells.len() as f32 * cw;
            for (l, r) in extents.iter_mut().flatten() {
                *l = l.clamp(0.0, max_r);
                *r = r.clamp(0.0, max_r);
            }
        }
        for (i, ext) in extents.into_iter().enumerate() {
            let c = seg.seg_start + i;
            visual[c] = if line.cells[c].is_spacer() {
                let x = c as f32 * cw;
                Some((x, x))
            } else {
                ext
            };
        }
    }
    visual
}

/// Hash of everything that changes how a row is shaped and drawn; the row cache key. The
/// line's own key already covers its cells and highlights.
#[doc(hidden)]
pub fn hash_row(line: &LineData, cursor: Option<RowCursor>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    line.hash.hash(&mut hasher);
    cursor.hash(&mut hasher);
    hasher.finish()
}
