//! The quads of one terminal row: backgrounds, box geometry and text decorations.

use twitty_core::vt::CellFlags;

use super::boxdraw::{is_box_or_block, try_render_box_or_block};
use crate::row::visual_cell_extents;
use crate::style::{cell_colors, target_color, Quad};
use crate::text::segment::CachedSegment;
use twitty_core::color::{Palette, Rgba};
use twitty_core::terminal::LineData;

/// Backgrounds, box geometry and decorations of a row. Cells inside RTL segments follow the
/// glyphs that hold them; everything else sits on the grid. `metrics` is (cell width, line
/// height, font px).
pub fn build_row_quads(
    palette: &Palette,
    is_srgb: bool,
    metrics: (f32, f32, f32),
    line: &LineData,
    segments: &[CachedSegment],
) -> Vec<Quad> {
    let visual = visual_cell_extents(line, segments, metrics.0);
    quads_with_extents(palette, is_srgb, metrics, line, segments, &visual)
}

pub(super) fn quads_with_extents(
    palette: &Palette,
    is_srgb: bool,
    metrics: (f32, f32, f32),
    line: &LineData,
    segments: &[CachedSegment],
    visual: &[Option<(f32, f32)>],
) -> Vec<Quad> {
    let (cw, lh, font_px) = metrics;
    let target = |rgba: Rgba| target_color(rgba, is_srgb);
    let thickness = (font_px / 14.0).round().max(1.0);
    let underline_y = ((lh + font_px) * 0.5).round().min(lh - thickness);
    let strike_y = (lh * 0.5).round();

    let mut quads = Vec::new();
    for (c, cell) in line.cells.iter().enumerate() {
        let (fg, bg) = cell_colors(palette, cell);
        let shifted_bg = segments
            .iter()
            .find(|s| {
                s.has_rtl
                    && c >= s.seg_start
                    && c < s.seg_end
                    && (s.seg_x - s.seg_start as f32 * cw).abs() > 0.5
            })
            .and_then(|s| {
                let gx = c as f32 * cw;
                (gx + cw <= s.seg_x + 0.5)
                    .then(|| shifted_container_bg(palette, &line.cells, s))
                    .flatten()
            });
        if let Some(container_bg) = shifted_bg {
            // Keep vacated grid cells inside a tinted box/bar seamless without bleeding another
            // sidebar's background into this pane.
            quads.push((c as f32 * cw, 0.0, cw, lh, target(container_bg)));
        }
        let (x, w) = visual[c].map_or((c as f32 * cw, cw), |(l, r)| (l, r - l));
        // Skip re-painting the same container background at the shifted destination, where the
        // destination blank cells already draw it (avoiding double-alpha darkening).
        let skip_dup_container_bg =
            shifted_bg == Some(bg) && !cell.selected && !cell.flags.contains(CellFlags::INVERSE);
        if bg != palette.background && w > 0.0 && !skip_dup_container_bg {
            quads.push((x, 0.0, w, lh, target(bg)));
        }
        let geometry = !cell.flags.contains(CellFlags::HIDDEN) && is_box_or_block(cell.c);
        let decoration = w > 0.0
            && (cell.link_hover
                || cell
                    .flags
                    .intersects(CellFlags::ALL_UNDERLINES | CellFlags::STRIKEOUT));
        if !geometry && !decoration {
            continue;
        }
        let fg_color = target(fg);
        if geometry {
            try_render_box_or_block(cell.c, x, 0.0, w, lh, fg_color, &mut quads);
        }
        if !decoration {
            continue;
        }
        let ul_color = cell
            .underline_color
            .map_or(fg_color, |c| target(palette.resolve(c, false)));
        if cell.flags.contains(CellFlags::DOUBLE_UNDERLINE) {
            quads.push((x, underline_y - thickness * 2.0, w, thickness, ul_color));
            quads.push((x, underline_y, w, thickness, ul_color));
        } else if cell.flags.contains(CellFlags::UNDERCURL) {
            push_undercurl(x, underline_y, w, lh, thickness, ul_color, &mut quads);
        } else if cell.flags.contains(CellFlags::DOTTED_UNDERLINE) {
            let dot = thickness.max(1.0);
            let step = (dot * 2.0).max(2.0);
            let mut px = x;
            while px < x + w {
                let seg = dot.min(x + w - px);
                quads.push((px, underline_y, seg, thickness, ul_color));
                px += step;
            }
        } else if cell.flags.contains(CellFlags::DASHED_UNDERLINE) {
            let dash = (w * 0.36).max(thickness);
            let gap = (w - dash * 2.0).max(thickness);
            quads.push((x, underline_y, dash.min(w), thickness, ul_color));
            let second_x = x + dash + gap;
            if second_x < x + w {
                quads.push((
                    second_x,
                    underline_y,
                    (x + w - second_x).min(dash),
                    thickness,
                    ul_color,
                ));
            }
        } else if cell.link_hover || cell.flags.intersects(CellFlags::ALL_UNDERLINES) {
            quads.push((x, underline_y, w, thickness, ul_color));
        }
        if cell.flags.contains(CellFlags::STRIKEOUT) {
            quads.push((x, strike_y, w, thickness, fg_color));
        }
    }
    quads
}

/// Draw a pixel-snapped wavy underline across `[x, x + w]` without leaving row bounds.
fn push_undercurl(
    x: f32,
    underline_y: f32,
    w: f32,
    lh: f32,
    thickness: f32,
    color: [f32; 4],
    quads: &mut Vec<Quad>,
) {
    let step = thickness.max(1.0);
    let amp = (thickness * 1.1).max(1.0);
    let period = (step * 4.0).max(4.0);
    let max_y = (lh - thickness).max(0.0);
    let mut px = x;
    while px < x + w {
        let seg_w = step.min(x + w - px);
        let phase = (px / period) * std::f32::consts::TAU;
        let offset = (phase.sin() * amp).round();
        let py = (underline_y + offset).clamp(0.0, max_y);
        quads.push((px, py, seg_w, thickness, color));
        px += step;
    }
}

/// Local container background surrounding a right-aligned RTL segment: probes the nearest
/// unshifted blank non-box cell immediately after (or before) the segment so a distant sidebar's
/// background never bleeds into a different pane.
fn shifted_container_bg(
    palette: &Palette,
    cells: &[twitty_core::terminal::CellData],
    seg: &CachedSegment,
) -> Option<Rgba> {
    let probe = |idx: usize| {
        cells
            .get(idx)
            .filter(|c| {
                c.is_blank()
                    && !c.selected
                    && !c.flags.contains(CellFlags::INVERSE)
                    && !is_box_or_block(c.c)
            })
            .map(|c| cell_colors(palette, c).1)
    };
    probe(seg.seg_end)
        .or_else(|| seg.seg_start.checked_sub(1).and_then(probe))
        .filter(|&bg| bg != palette.background)
}
