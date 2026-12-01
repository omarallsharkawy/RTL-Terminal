//! Turning terminal rows and labels into shaped cosmic-text buffers.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor};
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping};

use super::bidi::{
    arabic_phrase, arabic_phrase_end, first_strong_is_rtl, is_rtl_char, trails_rtl_neutrals, LRI,
    LRM, PDI, RLI, RLM,
};
use super::fonts::{arabic_family, grid_family, is_arabic_script};
use super::segment::CachedSegment;
use crate::boxdraw::is_box_or_block;
use crate::color::Palette;
use crate::row::RowCursor;
use crate::style::cell_colors;
use crate::terminal::{CellData, LineData};

/// How Arabic-first terminal rows are horizontally aligned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtlAlignMode {
    /// Keep all terminal rows left-aligned (`rtl_align = "left"`).
    Left = 0,
    /// Right-align Arabic-first rows inside their horizontal container across both primary and
    /// alternate screens (`rtl_align = "auto"`).
    Auto = 1,
    /// Right-align Arabic-first rows on the primary screen only, leaving alternate-screen TUIs
    /// (`?1049h`) at their original cell coordinates (`rtl_align = "primary"`).
    PrimaryOnly = 2,
}

impl RtlAlignMode {
    /// Parse the `rtl_align` config string (`"auto"`, `"primary"`, or `"left"`).
    pub fn from_config(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" => Self::Left,
            "primary" => Self::PrimaryOnly,
            _ => Self::Auto,
        }
    }

    /// Whether this alignment mode applies right-alignment to a row from the given screen buffer.
    pub fn applies_to_line(self, alt_screen: bool) -> bool {
        match self {
            Self::Left => false,
            Self::Auto => true,
            Self::PrimaryOnly => !alt_screen,
        }
    }
}

static FONT_LIGATURES: AtomicBool = AtomicBool::new(false);
static RTL_ALIGN_MODE: AtomicU8 = AtomicU8::new(RtlAlignMode::Left as u8);

/// Enable or disable OpenType programming font ligatures (`->`, `!=`, `===`) on LTR runs.
pub fn set_font_ligatures(enabled: bool) {
    FONT_LIGATURES.store(enabled, Ordering::Relaxed);
}

/// Whether OpenType programming font ligatures are currently enabled.
pub fn font_ligatures() -> bool {
    FONT_LIGATURES.load(Ordering::Relaxed)
}

/// Set the Arabic row alignment policy (`Auto`, `PrimaryOnly`, or `Left`).
pub fn set_rtl_align_mode(mode: RtlAlignMode) {
    RTL_ALIGN_MODE.store(mode as u8, Ordering::Relaxed);
}

/// Current Arabic row alignment policy.
pub fn rtl_align_mode() -> RtlAlignMode {
    match RTL_ALIGN_MODE.load(Ordering::Relaxed) {
        1 => RtlAlignMode::Auto,
        2 => RtlAlignMode::PrimaryOnly,
        _ => RtlAlignMode::Left,
    }
}

/// Enable or disable automatic right-alignment of Arabic-first terminal rows (`rtl_align = "auto"`).
pub fn set_rtl_right_align(enabled: bool) {
    set_rtl_align_mode(if enabled {
        RtlAlignMode::Auto
    } else {
        RtlAlignMode::Left
    });
}

/// Whether Arabic-first terminal rows automatically right-align to the pane's right edge.
pub fn rtl_right_align() -> bool {
    rtl_align_mode() != RtlAlignMode::Left
}

/// Turns terminal rows into shaped text segments. Kept apart from the GPU state so the
/// bidi/cursor logic can be tested without a window.
pub struct RowShaper<'a> {
    pub font_system: &'a mut FontSystem,
    pub palette: &'a Palette,
    /// Font size in physical pixels.
    pub font_px: f32,
    pub char_width: f32,
    pub line_height: f32,
    /// Configured font family; `None` is the generic monospace.
    pub family: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct ShapeOpts {
    has_rtl: bool,
    typing: bool,
    ligatures: bool,
    force_rtl_base: bool,
}

impl RowShaper<'_> {
    fn shape_buffer(
        &mut self,
        text: &str,
        spans: &[(usize, Attrs<'static>)],
        shaping: Shaping,
    ) -> Buffer {
        let metrics = Metrics::new(self.font_px, self.line_height);
        let default_attrs = Attrs::new().family(grid_family(self.family));
        let mut buf = Buffer::new_empty(metrics);
        buf.set_rich_text(
            spans.iter().enumerate().map(|(i, (start, attrs))| {
                let end = spans.get(i + 1).map_or(text.len(), |(end, _)| *end);
                (&text[*start..end], attrs.clone())
            }),
            &default_attrs,
            shaping,
            None,
        );
        buf.shape_until_scroll(self.font_system, false);
        buf
    }

    /// Shape cells `range` (`[start, end)`) into one buffer. Returns the buffer plus each cell's byte offset.
    fn shape_cells(
        &mut self,
        cells: &[CellData],
        range: std::ops::Range<usize>,
        cursor: Option<RowCursor>,
        opts: ShapeOpts,
    ) -> (Buffer, Vec<usize>) {
        let (start, end) = (range.start, range.end);
        let (has_rtl, typing, ligatures) = (opts.has_rtl, opts.typing, opts.ligatures);
        let mut text = String::with_capacity(end - start);
        let mut spans: Vec<(usize, Attrs<'static>)> = Vec::new();
        let mut cell_bytes = Vec::with_capacity(end - start);
        let mut complex = has_rtl;
        let arabic = if has_rtl {
            arabic_family(self.font_system, self.family).map(Family::Name)
        } else {
            None
        };
        // Where the Arabic phrase starts and whether it reads right to left (see `arabic_phrase`).
        let phrase = if has_rtl {
            if opts.force_rtl_base {
                Some(start)
            } else {
                arabic_phrase(&cells[start..end], typing).map(|p| start + p)
            }
        } else {
            None
        };
        let rtl_base = phrase == Some(start);
        if has_rtl {
            let mark = if rtl_base { RLM } else { LRM };
            let lead_family = if rtl_base {
                arabic.unwrap_or_else(|| grid_family(self.family))
            } else {
                grid_family(self.family)
            };
            spans.push((0, Attrs::new().family(lead_family)));
            text.push_str(mark);
        }
        // A phrase after a left-to-right lead (a prompt, `echo `) is isolated right to left,
        // up to where its Arabic ends (`phrase_end`, exclusive).
        let phrase_isolate = phrase.filter(|&p| p > start);
        let phrase_end = phrase_isolate.map_or(end, |p| {
            start + arabic_phrase_end(&cells[start..end], p - start, typing)
        });

        // Words (runs of non-blank cells) with Latin letters or digits and no Arabic. Neighbouring
        // ones share one isolate so "world 123" keeps its order inside right-to-left text.
        let mut isolate = Vec::new();
        if has_rtl {
            isolate.resize(end - start, (false, false));
            let mut open: Option<usize> = None;
            let mut last_end = start;
            let mut c = start;
            while c < end {
                if cells[c].is_word_break() {
                    c += 1;
                    continue;
                }
                let word_start = c;
                while c < end && !cells[c].is_word_break() {
                    c += 1;
                }
                // Latin runs never straddle the end of the Arabic phrase (isolates must nest).
                if word_start >= phrase_end && open.is_some_and(|o| o < phrase_end) {
                    if let Some(o) = open.take() {
                        isolate[o - start].0 = true;
                        isolate[last_end - 1 - start].1 = true;
                    }
                }
                let word = &cells[word_start..c];
                if word.iter().any(|w| w.c.is_ascii_alphanumeric())
                    && !word.iter().any(|w| is_rtl_char(w.c))
                {
                    open.get_or_insert(word_start);
                    last_end = c;
                } else if let Some(o) = open.take() {
                    isolate[o - start].0 = true;
                    isolate[last_end - 1 - start].1 = true;
                }
            }
            if let Some(o) = open {
                isolate[o - start].0 = true;
                isolate[last_end - 1 - start].1 = true;
            }
        }

        // Words (runs of non-blank cells) holding an Arabic letter — plus non-isolated cells
        // inside an RTL Arabic phrase (spaces and trailing neutrals/punctuation like `/`, `!`,
        // `؟`) — share the Arabic font span: cosmic-text misorders RTL runs whose font attributes
        // split across spaces and trailing punctuation (e.g. `> هلا وسهلا    /`).
        let mut arabic_word = Vec::new();
        if arabic.is_some() {
            arabic_word.resize(end - start, false);
            let mut c = start;
            while c < end {
                let word_start = c;
                while c < end && !cells[c].is_word_break() {
                    c += 1;
                }
                if cells[word_start..c].iter().any(|w| is_arabic_script(w.c)) {
                    arabic_word[word_start - start..c - start].fill(true);
                }
                c += 1;
            }
            if let Some(p) = phrase {
                let mut in_ltr_isolate = false;
                for col in start..end {
                    let (opens, closes) = isolate.get(col - start).copied().unwrap_or_default();
                    if opens {
                        in_ltr_isolate = true;
                    }
                    if col >= p && col < phrase_end && !in_ltr_isolate {
                        arabic_word[col - start] = true;
                    }
                    if closes {
                        in_ltr_isolate = false;
                    }
                }
            }
        }

        for (col, cell) in cells.iter().enumerate().take(end).skip(start) {
            let (opens, closes) = isolate.get(col - start).copied().unwrap_or_default();
            let span_start = text.len();
            if phrase_isolate == Some(col) {
                text.push_str(RLI);
            }
            if opens {
                text.push_str(LRI);
            }
            cell_bytes.push(text.len());
            cell.push_text(&mut text);
            if closes {
                text.push_str(PDI);
            }
            if phrase_isolate.is_some() && col + 1 == phrase_end && phrase_end < end {
                text.push_str(PDI);
            }
            if text.len() == span_start {
                continue;
            }
            complex |= !cell.c.is_ascii() || cell.has_shaped_marks();

            let (mut fg, bg) = cell_colors(self.palette, cell);
            if cursor.is_some_and(|c| c.block && c.col == col) {
                // Text under a block cursor takes the cell's background so it stays legible.
                fg = bg;
            }
            // Concealed text (`\e[8m`) is drawn fully transparent: painting it in the background
            // color would still show it over a see-through window.
            let color = if cell.flags.contains(CellFlags::HIDDEN) && fg == bg {
                cosmic_text::Color::rgba(0, 0, 0, 0)
            } else {
                fg.to_glyphon()
            };
            // Arabic letters go straight to the Arabic font instead of through font fallback.
            let family = match arabic {
                Some(f) if arabic_word[col - start] => f,
                _ => grid_family(self.family),
            };
            let mut attrs = Attrs::new().family(family).color(color);
            if cell.flags.contains(CellFlags::BOLD) {
                attrs = attrs.weight(cosmic_text::Weight::BOLD);
            }
            if cell.flags.contains(CellFlags::ITALIC) {
                attrs = attrs.style(cosmic_text::Style::Italic);
            }

            if !spans.last().is_some_and(|(_, a)| {
                a.color_opt == attrs.color_opt
                    && a.family == attrs.family
                    && a.weight == attrs.weight
                    && a.style == attrs.style
            }) {
                spans.push((span_start, attrs));
            }
        }

        // Spaces and punctuation after the last Arabic letter — or trailing spaces typed inside an
        // active RTL phrase after an embedded English word (`تمام ineeed `) — belong to the RTL
        // phrase so they sit on its left instead of colliding rightward into the preceding Arabic.
        let trails_phrase_space =
            phrase.is_some() && phrase_end == end && cells[end - 1].is_blank();
        if has_rtl && (trails_rtl_neutrals(&cells[start..end]) || trails_phrase_space) {
            text.push_str(RLM);
        }
        if phrase_isolate.is_some() && phrase_end == end {
            text.push_str(PDI);
        }

        let shaping = if complex || ligatures {
            Shaping::Advanced
        } else {
            Shaping::Basic
        };
        (self.shape_buffer(&text, &spans, shaping), cell_bytes)
    }

    /// True when every sized glyph of an LTR buffer starts at its cell's grid column.
    /// Zero-width marks (combining accents, variation selectors) are positioned relative to their
    /// base glyph by HarfBuzz and have no column advance of their own.
    fn is_grid_aligned(&self, buffer: &Buffer, cell_bytes: &[usize]) -> bool {
        buffer.layout_runs().all(|run| {
            run.glyphs
                .iter()
                .filter(|glyph| glyph.w > 0.0)
                .all(|glyph| {
                    let cell = cell_bytes
                        .partition_point(|&b| b <= glyph.start)
                        .saturating_sub(1);
                    (glyph.x - cell as f32 * self.char_width).abs() < 0.5
                })
        })
    }

    pub fn build_row(&mut self, line: &LineData, cursor: Option<RowCursor>) -> Vec<CachedSegment> {
        self.build_row_with_options(
            line,
            cursor,
            font_ligatures(),
            rtl_align_mode().applies_to_line(line.alt_screen),
        )
    }

    /// Like [`Self::build_row`], explicitly overriding whether LTR runs enable OpenType ligatures.
    pub fn build_row_with_ligatures(
        &mut self,
        line: &LineData,
        cursor: Option<RowCursor>,
        ligatures: bool,
    ) -> Vec<CachedSegment> {
        self.build_row_with_options(
            line,
            cursor,
            ligatures,
            rtl_align_mode().applies_to_line(line.alt_screen),
        )
    }

    /// Like [`Self::build_row`], explicitly controlling both ligatures and RTL row right-alignment.
    pub fn build_row_with_options(
        &mut self,
        line: &LineData,
        cursor: Option<RowCursor>,
        ligatures: bool,
        right_align_rtl: bool,
    ) -> Vec<CachedSegment> {
        let cells = &line.cells;
        let cols = cells.len();
        let mut segments = Vec::new();
        let mut row_has_program_cursor = false;
        let mut col = 0;
        while col < cols {
            while col < cols && (is_box_or_block(cells[col].c) || cells[col].is_blank()) {
                col += 1;
            }
            if col >= cols {
                break;
            }

            // Grow the segment, keeping space runs so bidi context spans whole phrases.
            // On an active input line (hardware cursor or TUI inverse-video cursor ahead in the
            // same region), do not split at 8 spaces when the user typed plain spaces — otherwise
            // typing 7-8+ spaces inside an Arabic TUI prompt jumps the next word across the box.
            let start = col;
            let mut end = col;
            let mut has_program_cursor = false;
            while end < cols && !is_box_or_block(cells[end].c) {
                if end > start && is_region_boundary(cells, end) {
                    break;
                }
                if cells[end].is_blank() && !is_inverse_blank(&cells[end]) {
                    let mut peek = end;
                    while peek < cols
                        && cells[peek].is_blank()
                        && !is_inverse_blank(&cells[peek])
                        && !is_box_or_block(cells[peek].c)
                        && !(peek > start && is_region_boundary(cells, peek))
                    {
                        peek += 1;
                    }
                    if peek == cols
                        || is_box_or_block(cells[peek].c)
                        || (peek > start && is_region_boundary(cells, peek))
                    {
                        break;
                    }
                    let has_tab = cells[end..peek].iter().any(|c| c.c == '\t');
                    if peek - end >= 8 {
                        let typing_past_gap = !has_tab
                            && (cursor.is_some_and(|c| c.col >= peek)
                                || is_single_inverse_cursor(cells, peek)
                                || has_program_cursor_ahead(cells, peek));
                        if !typing_past_gap {
                            break;
                        }
                    }
                }
                if is_single_inverse_cursor(cells, end) {
                    has_program_cursor = true;
                }
                end += 1;
            }
            while end > start
                && cells[end - 1].is_blank()
                && !is_single_inverse_cursor(cells, end - 1)
            {
                end -= 1;
            }
            // Spaces the user just typed after Arabic text (or after an embedded English word
            // inside an active RTL phrase like `تمام ineeed `) stay part of the RTL phrase so the
            // trailing space and caret sit on its left instead of walking rightward over the
            // preceding Arabic word.
            let continues_rtl_phrase = is_rtl_char(cells[end - 1].c)
                || trails_rtl_neutrals(&cells[start..end])
                || (line.has_rtl
                    && arabic_phrase(&cells[start..end], true).is_some_and(|p| {
                        arabic_phrase_end(&cells[start..end], p, true) == end - start
                    }));
            if let Some(c) = cursor {
                if c.col > end
                    && c.col <= cols
                    && continues_rtl_phrase
                    && cells[end..c.col].iter().enumerate().all(|(off, cell)| {
                        let idx = end + off;
                        cell.is_blank()
                            && !is_box_or_block(cell.c)
                            && !(idx > start && is_region_boundary(cells, idx))
                    })
                {
                    end = c.col;
                }
            }
            // Many TUIs hide the cursor and draw their own: an inverse-video blank right after
            // the text (opencode, claude, agy, pi, omp). After Arabic it belongs to the text too
            // — even across multiple spaces — so it stays on the text's left instead of jumping
            // across the input box.
            if let Some(block) = program_cursor_after(cells, start, end) {
                if continues_rtl_phrase {
                    end = block + 1;
                    has_program_cursor = true;
                }
            }
            col = end;

            row_has_program_cursor |= has_program_cursor;
            let has_rtl = line.has_rtl && cells[start..end].iter().any(|c| is_rtl_char(c.c));
            let typing = cursor.is_some() || has_program_cursor;
            let (buffer, cell_bytes) = self.shape_cells(
                cells,
                start..end,
                cursor,
                ShapeOpts {
                    has_rtl,
                    typing,
                    ligatures,
                    force_rtl_base: false,
                },
            );

            if has_rtl || self.is_grid_aligned(&buffer, &cell_bytes) {
                segments.push(CachedSegment {
                    seg_start: start,
                    seg_end: end,
                    seg_x: start as f32 * self.char_width,
                    buffer,
                    has_rtl,
                    cell_bytes,
                });
                continue;
            }

            // A fallback glyph (icon, emoji, CJK…) has a different advance. Coalesce contiguous
            // plain ASCII runs into single segments so one emoji does not force cell-by-cell
            // HarfBuzz shaping across the entire row, locking only non-ASCII/misaligned cells.
            let mut c = start;
            while c < end {
                if cells[c].is_blank() || cells[c].is_spacer() {
                    c += 1;
                    continue;
                }
                if cells[c].c.is_ascii() && !cells[c].has_shaped_marks() {
                    let run_start = c;
                    while c < end
                        && !cells[c].is_blank()
                        && !cells[c].is_spacer()
                        && cells[c].c.is_ascii()
                        && !cells[c].has_shaped_marks()
                    {
                        c += 1;
                    }
                    let (buffer, cell_bytes) = self.shape_cells(
                        cells,
                        run_start..c,
                        cursor,
                        ShapeOpts {
                            has_rtl: false,
                            typing: false,
                            ligatures,
                            force_rtl_base: false,
                        },
                    );
                    if self.is_grid_aligned(&buffer, &cell_bytes) {
                        segments.push(CachedSegment {
                            seg_start: run_start,
                            seg_end: c,
                            seg_x: run_start as f32 * self.char_width,
                            buffer,
                            has_rtl: false,
                            cell_bytes,
                        });
                        continue;
                    }
                    for col_idx in run_start..c {
                        let (buffer, cell_bytes) = self.shape_cells(
                            cells,
                            col_idx..(col_idx + 1),
                            cursor,
                            ShapeOpts {
                                has_rtl: false,
                                typing: false,
                                ligatures: false,
                                force_rtl_base: false,
                            },
                        );
                        segments.push(CachedSegment {
                            seg_start: col_idx,
                            seg_end: col_idx + 1,
                            seg_x: col_idx as f32 * self.char_width,
                            buffer,
                            has_rtl: false,
                            cell_bytes,
                        });
                    }
                    continue;
                }
                let (buffer, cell_bytes) = self.shape_cells(
                    cells,
                    c..(c + 1),
                    cursor,
                    ShapeOpts {
                        has_rtl: false,
                        typing: false,
                        ligatures: false,
                        force_rtl_base: false,
                    },
                );
                segments.push(CachedSegment {
                    seg_start: c,
                    seg_end: c + 1,
                    seg_x: c as f32 * self.char_width,
                    buffer,
                    has_rtl: false,
                    cell_bytes,
                });
                c += 1;
            }
        }
        if right_align_rtl {
            let typing = cursor.is_some() || row_has_program_cursor;
            for seg in &mut segments {
                if !seg.has_rtl {
                    continue;
                }
                let (seg_start, seg_end) = (seg.seg_start, seg.seg_end);
                let Some((region_start, region_end)) =
                    rtl_container_bounds(cells, seg_start, seg_end)
                else {
                    continue;
                };
                let slice = &cells[seg_start..seg_end];
                // Right-align every standalone RTL-first segment inside its own horizontal
                // container (full row, bordered TUI box, tinted panel, or sidebar) while keeping
                // Latin-led lines (`> hello مرحبا`, `~/Projects > هلا`, quoted Arabic names in
                // English error messages) and multi-column tables left-aligned.
                let is_rtl_first = first_strong_is_rtl(slice)
                    && !(starts_with_quote(slice) && arabic_phrase(slice, typing).is_none());
                if !is_rtl_first {
                    continue;
                }
                if arabic_phrase(slice, typing) != Some(0) {
                    let (buffer, cell_bytes) = self.shape_cells(
                        cells,
                        seg_start..seg_end,
                        cursor,
                        ShapeOpts {
                            has_rtl: true,
                            typing,
                            ligatures,
                            force_rtl_base: true,
                        },
                    );
                    seg.buffer = buffer;
                    seg.cell_bytes = cell_bytes;
                }
                let seg_w = buffer_visual_width(&seg.buffer);
                let left_pad = (seg_start - region_start) as f32 * self.char_width;
                let min_x = seg_start as f32 * self.char_width;
                let region_right = region_end as f32 * self.char_width;
                seg.seg_x = (region_right - seg_w - left_pad).max(min_x);
            }
        }
        segments
    }
}

/// Returns the column bounds `[region_start, region_end)` of the horizontal container holding
/// `seg_start..seg_end` when it is the sole text segment in that container (a full row, a bordered
/// TUI box like `┃ ...`, a centered tinted panel like OpenCode's input box, or a sidebar). Returns
/// `None` if another text run shares the same open container (borderless tables / status bars) or
/// if the container is too narrow to right-align meaningfully.
fn rtl_container_bounds(
    cells: &[CellData],
    seg_start: usize,
    seg_end: usize,
) -> Option<(usize, usize)> {
    let cols = cells.len();
    let container_bg = cells
        .get(seg_end)
        .filter(|c| {
            c.is_blank() && !is_box_or_block(c.c) && !is_single_inverse_cursor(cells, seg_end)
        })
        .or_else(|| {
            seg_start
                .checked_sub(1)
                .and_then(|i| cells.get(i))
                .filter(|c| c.is_blank() && !is_box_or_block(c.c))
        })
        .map(region_bg)
        .unwrap_or_else(|| region_bg(&cells[seg_start]));

    let mut region_start = seg_start;
    while region_start > 0 {
        let prev = region_start - 1;
        let cell = &cells[prev];
        if is_box_or_block(cell.c) || region_bg(cell) != container_bg {
            break;
        }
        if !cell.is_blank() {
            return None;
        }
        region_start = prev;
    }

    let mut region_end = seg_end;
    while region_end < cols {
        let cell = &cells[region_end];
        if is_box_or_block(cell.c) || region_bg(cell) != container_bg {
            break;
        }
        if !cell.is_blank() {
            return None;
        }
        region_end += 1;
    }

    if region_end.saturating_sub(region_start) < 12 {
        return None;
    }
    Some((region_start, region_end))
}

fn buffer_visual_width(buffer: &Buffer) -> f32 {
    buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.iter())
        .map(|g| g.x + g.w)
        .fold(0.0_f32, f32::max)
}

fn starts_with_quote(cells: &[CellData]) -> bool {
    matches!(
        cells.first().map(|c| c.c),
        Some('"' | '\'' | '`' | '\u{201C}' | '\u{2018}')
    )
}

fn is_inverse_blank(c: &CellData) -> bool {
    c.is_blank() && c.flags.contains(CellFlags::INVERSE) && !c.selected
}

fn is_single_inverse_cursor(cells: &[CellData], col: usize) -> bool {
    let Some(cell) = cells.get(col) else {
        return false;
    };
    if is_inverse_blank(cell)
        && cells
            .get(col + 1)
            .is_none_or(|next| !next.flags.contains(CellFlags::INVERSE))
        && col
            .checked_sub(1)
            .and_then(|prev| cells.get(prev))
            .is_none_or(|prev| !prev.flags.contains(CellFlags::INVERSE))
    {
        return true;
    }
    // Also recognize explicit-RGB software block cursors drawn as a single contrasting blank
    // cell between two neighbors sharing the same background (used by Ink/BubbleTea/OpenCode).
    if cell.is_blank() && !cell.selected && col > 0 && col + 1 < cells.len() {
        let bg = region_bg(cell);
        let prev_bg = region_bg(&cells[col - 1]);
        let next_bg = region_bg(&cells[col + 1]);
        if bg != prev_bg
            && prev_bg == next_bg
            && !matches!(bg, AnsiColor::Named(NamedColor::Background))
            && cells[col + 1].is_blank()
        {
            return true;
        }
    }
    false
}

fn has_program_cursor_ahead(cells: &[CellData], from: usize) -> bool {
    for c in from..cells.len() {
        if is_box_or_block(cells[c].c) || (c > from && is_region_boundary(cells, c)) {
            return false;
        }
        if is_single_inverse_cursor(cells, c) {
            return true;
        }
    }
    false
}

/// A cursor a program draws itself after text ending at `end`: a single inverse-video blank
/// separated from the text only by plain spaces within the same UI region. Returns its column.
fn program_cursor_after(cells: &[CellData], start: usize, end: usize) -> Option<usize> {
    for c in end..cells.len() {
        if is_box_or_block(cells[c].c) || (c > start && is_region_boundary(cells, c)) {
            return None;
        }
        if is_single_inverse_cursor(cells, c) {
            return Some(c);
        }
        if !cells[c].is_blank() || cells[c].c == '\t' {
            return None;
        }
    }
    None
}

/// Background of a cell as drawn, ignoring selection and search (which must never reorder text).
fn region_bg(cell: &CellData) -> AnsiColor {
    if cell.flags.contains(CellFlags::INVERSE) {
        cell.fg
    } else {
        cell.bg
    }
}

/// True when column `col` starts a different UI region than `col - 1`: the background changes
/// and the new or the old side is padded with at least two blank cells. TUI popups, panels and
/// status bars look like that (opencode's command palette over an Arabic prompt), while a word
/// highlighted inside a sentence does not, so the sentence keeps its bidi context.
fn is_region_boundary(cells: &[CellData], col: usize) -> bool {
    // A single inverse-video software cursor cell (drawn by TUIs like opencode/claude/agy)
    // is never a separate UI region, even after 2+ spaces of user input.
    if is_single_inverse_cursor(cells, col) || is_single_inverse_cursor(cells, col - 1) {
        return false;
    }
    let (before, after) = (region_bg(&cells[col - 1]), region_bg(&cells[col]));
    if before == after {
        return false;
    }
    let padded = |range: &mut dyn Iterator<Item = &CellData>, bg: AnsiColor| {
        range
            .take(2)
            .filter(|c| c.is_blank() && region_bg(c) == bg)
            .count()
            == 2
    };
    padded(&mut cells[col..].iter(), after) || padded(&mut cells[..col].iter().rev(), before)
}

/// Measure the advance of one monospace cell at the given pixel size.
pub fn measure_char_width(
    font_system: &mut FontSystem,
    family: Option<&'static str>,
    font_px: f32,
    line_height: f32,
) -> f32 {
    let mut buffer = Buffer::new_empty(Metrics::new(font_px, line_height));
    buffer.set_text(
        "MMMMMMMMMM",
        &Attrs::new().family(grid_family(family)),
        Shaping::Basic,
        None,
    );
    buffer.shape_until_scroll(font_system, false);
    buffer
        .layout_runs()
        .filter_map(|run| run.glyphs.first().map(|g| g.w))
        .find(|w| *w > 0.0)
        .unwrap_or((font_px * 0.6).round())
}

/// Shape a one-line label (status line, tab title, preedit) in the grid font with full
/// shaping, so Arabic in it joins and reorders. Bidi controls, control characters and
/// non-shaping invisible marks are dropped (tabs become spaces), as in terminal cells.
#[doc(hidden)]
pub fn shape_label(
    font_system: &mut FontSystem,
    family: Option<&'static str>,
    (font_px, line_height): (f32, f32),
    text: &str,
) -> Buffer {
    let text: String = text
        .chars()
        .filter_map(|c| {
            if c == '\t' {
                Some(' ')
            } else if crate::terminal::is_ignored_mark(c) {
                None
            } else {
                Some(c)
            }
        })
        .collect();
    let mut buffer = Buffer::new_empty(Metrics::new(font_px, line_height));
    buffer.set_text(
        &text,
        &Attrs::new().family(grid_family(family)),
        Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(font_system, false);
    buffer
}
