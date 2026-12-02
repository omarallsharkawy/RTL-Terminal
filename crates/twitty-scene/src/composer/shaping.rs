//! Text shaping, visual caret positioning, selection intervals, and lint wave geometry
//! for composer lines using `RowShaper` (identical bidi rules to the terminal grid).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use twitty_core::color::Rgba;
use twitty_core::terminal::{CellData, LineData, MAX_DRAWN_MARKS};
use twitty_core::vt::{AnsiColor, CellFlags};
use twitty_render::row::{CachedRow, RowCursor};
use twitty_render::shapes::Shape;
use twitty_render::ui_style::UiStyle;
use twitty_ui::composer::highlight::HighlightSpan;
use unicode_bidi::{bidi_class, BidiClass};
use unicode_width::UnicodeWidthChar;

use crate::context::DrawContext;
use crate::helpers::rgb8;

/// Cap wavy underline segments per lint mark to avoid excessive shape geometry on huge lines.
const MAX_WAVE_SEGMENTS: usize = 120;

/// Result of shaping one composer line with `RowShaper`, exposed for headless visual-caret tests.
pub struct ShapedComposerLine {
    pub row: CachedRow,
    /// Visual caret X relative to the line's left origin.
    pub caret_x: f32,
    /// True when the caret sits in a right-to-left run (extends left from `caret_x`).
    pub extends_left: bool,
    /// Cell index for each UTF-8 byte offset `0..=line_text.len()`.
    pub byte_to_cell: Vec<usize>,
    /// Cell index range of the spliced IME preedit, if any.
    pub preedit_cells: Option<(usize, usize)>,
}

/// Shape one logical composer line using Twitty's `RowShaper` (identical bidi rules to the
/// terminal grid) and compute the exact visual caret anchor.
pub fn shape_composer_line(
    ctx: &mut DrawContext,
    line_text: &str,
    caret_byte: Option<usize>,
    fg: Rgba,
    preedit: Option<(&str, Option<(usize, usize)>)>,
    ghost: Option<(&str, Rgba)>,
) -> ShapedComposerLine {
    let style = UiStyle::new(ctx.palette, None, ctx.metrics.scale);
    shape_composer_line_highlighted(ctx, line_text, caret_byte, fg, &[], style, preedit, ghost)
}

/// Shape one logical composer line with per-token syntax highlighting spans.
///
/// Adjacent characters with identical [`twitty_ui::composer::highlight::TokenKind`] receive identical `fg` and flags so `RowShaper`
/// merges them into a single shaping span and preserves Arabic joining and bidi order.
#[allow(clippy::too_many_arguments)]
pub fn shape_composer_line_highlighted(
    ctx: &mut DrawContext,
    line_text: &str,
    caret_byte: Option<usize>,
    fg: Rgba,
    line_spans: &[HighlightSpan],
    style: UiStyle,
    preedit: Option<(&str, Option<(usize, usize)>)>,
    ghost: Option<(&str, Rgba)>,
) -> ShapedComposerLine {
    let default_fg = AnsiColor::Spec(rgb8(fg));
    let mut cells: Vec<CellData> = Vec::with_capacity(line_text.len() + 16);
    let mut has_rtl = false;
    let mut byte_to_cell = vec![0usize; line_text.len() + 1];
    let mut preedit_cells = None;
    let mut preedit_caret_cell = None;

    let push_text = |text: &str,
                     color: AnsiColor,
                     flags: CellFlags,
                     cells: &mut Vec<CellData>,
                     has_rtl: &mut bool| {
        for c in text.chars() {
            if c == '\t' {
                for _ in 0..4 {
                    cells.push(CellData {
                        c: ' ',
                        fg: color,
                        flags,
                        ..CellData::blank()
                    });
                }
                continue;
            }
            if matches!(bidi_class(c), BidiClass::R | BidiClass::AL) {
                *has_rtl = true;
            }
            match c.width() {
                Some(0) | None => {
                    if let Some(base) = cells.iter_mut().rev().find(|cell| !cell.is_spacer()) {
                        if base.zerowidth.len() < MAX_DRAWN_MARKS {
                            base.zerowidth.push(c);
                        }
                    }
                }
                Some(2) => {
                    cells.push(CellData {
                        c,
                        fg: color,
                        flags: flags | CellFlags::WIDE_CHAR,
                        ..CellData::blank()
                    });
                    cells.push(CellData {
                        flags: CellFlags::WIDE_CHAR_SPACER,
                        ..CellData::blank()
                    });
                }
                Some(_) => {
                    cells.push(CellData {
                        c,
                        fg: color,
                        flags,
                        ..CellData::blank()
                    });
                }
            }
        }
    };

    let caret_pos = caret_byte.map(|b| b.min(line_text.len()));
    let mut spliced_preedit = false;
    let mut span_idx = 0usize;

    for (byte_idx, c) in line_text.char_indices() {
        if !spliced_preedit && caret_pos == Some(byte_idx) {
            if let Some((pre_text, pre_cursor)) = preedit {
                let start_cell = cells.len();
                let pre_byte = pre_cursor.map_or(pre_text.len(), |(a, _)| a.min(pre_text.len()));
                let pre_byte = clamp_char_boundary(pre_text, pre_byte);
                push_text(
                    &pre_text[..pre_byte],
                    default_fg,
                    CellFlags::UNDERLINE,
                    &mut cells,
                    &mut has_rtl,
                );
                preedit_caret_cell = Some(cells.len());
                push_text(
                    &pre_text[pre_byte..],
                    default_fg,
                    CellFlags::UNDERLINE,
                    &mut cells,
                    &mut has_rtl,
                );
                preedit_cells = Some((start_cell, cells.len()));
                spliced_preedit = true;
            }
        }
        while span_idx < line_spans.len() && line_spans[span_idx].end <= byte_idx {
            span_idx += 1;
        }
        let (char_color, char_flags) = match line_spans.get(span_idx) {
            Some(span) if byte_idx >= span.start && byte_idx < span.end => {
                let col = AnsiColor::Spec(rgb8(span.kind.color(ctx.palette, style)));
                let mut fl = CellFlags::empty();
                if span.kind.italic() {
                    fl |= CellFlags::ITALIC;
                }
                (col, fl)
            }
            _ => (default_fg, CellFlags::empty()),
        };

        let cell_start = cells.len();
        for slot in &mut byte_to_cell[byte_idx..byte_idx + c.len_utf8()] {
            *slot = cell_start;
        }
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        push_text(s, char_color, char_flags, &mut cells, &mut has_rtl);
    }

    let end_cell_before_preedit = cells.len();
    byte_to_cell[line_text.len()] = end_cell_before_preedit;

    if !spliced_preedit && caret_pos == Some(line_text.len()) {
        if let Some((pre_text, pre_cursor)) = preedit {
            let start_cell = cells.len();
            let pre_byte = pre_cursor.map_or(pre_text.len(), |(a, _)| a.min(pre_text.len()));
            let pre_byte = clamp_char_boundary(pre_text, pre_byte);
            push_text(
                &pre_text[..pre_byte],
                default_fg,
                CellFlags::UNDERLINE,
                &mut cells,
                &mut has_rtl,
            );
            preedit_caret_cell = Some(cells.len());
            push_text(
                &pre_text[pre_byte..],
                default_fg,
                CellFlags::UNDERLINE,
                &mut cells,
                &mut has_rtl,
            );
            preedit_cells = Some((start_cell, cells.len()));
        }
    }

    if let Some((ghost_text, ghost_rgba)) = ghost {
        let ghost_color = AnsiColor::Spec(rgb8(ghost_rgba));
        push_text(
            ghost_text,
            ghost_color,
            CellFlags::empty(),
            &mut cells,
            &mut has_rtl,
        );
    }

    let caret_cell = preedit_caret_cell.or_else(|| caret_pos.map(|b| byte_to_cell[b]));

    let mut hasher = DefaultHasher::new();
    line_text.hash(&mut hasher);
    caret_cell.hash(&mut hasher);
    for sp in line_spans {
        sp.start.hash(&mut hasher);
        sp.end.hash(&mut hasher);
        (sp.kind as u8).hash(&mut hasher);
    }
    let line_data = LineData {
        cells: cells.into(),
        has_rtl,
        alt_screen: false,
        hash: hasher.finish(),
    };

    let row_cursor = caret_cell.map(|col| RowCursor { col, block: false });
    let segments = ctx
        .shaper()
        .build_row_with_options(&line_data, row_cursor, false, false);
    let row = CachedRow::new(
        line_data.hash,
        &line_data,
        segments,
        Vec::new(),
        ctx.metrics.char_width,
    );
    let (caret_x, extends_left) = caret_cell.map_or((0.0, false), |col| {
        row.cursor_anchor(col, ctx.metrics.char_width)
    });

    ShapedComposerLine {
        row,
        caret_x,
        extends_left,
        byte_to_cell,
        preedit_cells,
    }
}

/// Visual horizontal intervals `(left, right)` covering cells `start_cell..end_cell` (following
/// reordered RTL glyph extents where present).
pub fn cell_range_spans(
    row: &CachedRow,
    start_cell: usize,
    end_cell: usize,
    char_width: f32,
) -> Vec<(f32, f32)> {
    if start_cell >= end_cell {
        return Vec::new();
    }
    let mut intervals: Vec<(f32, f32)> = Vec::new();
    for c in start_cell..end_cell {
        let (l, r) = row
            .visual
            .get(c)
            .and_then(|&v| v)
            .unwrap_or((c as f32 * char_width, (c + 1) as f32 * char_width));
        if r > l {
            intervals.push((l, r));
        }
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (l, r) in intervals {
        if let Some(last) = merged.last_mut() {
            if l <= last.1 + 1.0 {
                last.1 = last.1.max(r);
                continue;
            }
        }
        merged.push((l, r));
    }
    merged
}

/// Emit crisp DPI-scaled wavy underline capsules across `[x0, x1]` near `y_base`.
pub(super) fn push_wavy_underline(
    x0: f32,
    x1: f32,
    y_base: f32,
    scale: f32,
    color: [f32; 4],
    out: &mut Vec<Shape>,
) {
    if x1 <= x0 {
        return;
    }
    let half_wave = (3.0 * scale).max(2.0);
    let amp = (1.25 * scale).max(1.0);
    let stroke = (1.25 * scale).max(1.0);
    let mut x = x0;
    let mut up = true;
    let mut count = 0usize;
    while x < x1 && count < MAX_WAVE_SEGMENTS {
        let next_x = (x + half_wave).min(x1);
        let y0 = if up { y_base + amp } else { y_base - amp };
        let y1 = if up { y_base - amp } else { y_base + amp };
        out.push(Shape::Capsule {
            from: [x, y0],
            to: [next_x, y1],
            width: stroke,
            color,
        });
        x = next_x;
        up = !up;
        count += 1;
    }
}

fn clamp_char_boundary(s: &str, mut byte: usize) -> usize {
    byte = byte.min(s.len());
    while byte > 0 && !s.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}
