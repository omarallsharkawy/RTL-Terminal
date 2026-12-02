//! Section drawers for the command composer scene: header bar, editor lines,
//! diagnostic lint strip, AI status banner, and completion popup.

use glyphon::TextBounds;
use twitty_core::layout::Rect;
use twitty_render::icons::Icon;
use twitty_render::shapes::{Border, Shadow, Shape};
use twitty_render::text::labels::UiLabels;
use twitty_render::text::ui::{label_width, UiAlign, UiLabel, UiSize, UiWeight};
use twitty_render::ui_style::{
    UiStyle, OVERLAY_BLUR, OVERLAY_OFFSET, OVERLAY_SHADOW, RADIUS_6, RADIUS_8, SPACE_12, SPACE_8,
};
use twitty_ui::composer::highlight::{line_highlight_spans, TokenKind};
use twitty_ui::composer::lint::{active_lint_for_caret, LintSeverity};
use twitty_ui::ui::chrome::UiLanguage;
use unicode_bidi::{bidi_class, BidiClass};

use super::layout::ComposerLayout;
use super::shaping::{cell_range_spans, push_wavy_underline, shape_composer_line_highlighted};
use super::{ComposerAiBanner, ComposerScene, ComposerText, ComposerView};
use crate::context::DrawContext;

/// Draw the composer header bar: icon, SSH/cwd context title, shortcut hints,
/// mode/model pills, AI Generate/Stop button, and quick-hide chevron.
pub(super) fn draw_header(
    ctx: &mut DrawContext,
    style: UiStyle,
    font: &mut UiLabels<'_>,
    view: &ComposerView,
    layout: &ComposerLayout,
    scene: &mut ComposerScene,
) {
    if layout.header.h <= 0.0 || layout.header.w <= 0.0 {
        return;
    }
    let hash_mode = view.ai.enabled
        && view
            .lines
            .first()
            .is_some_and(|l| l.trim_start().starts_with('#'));

    let icon_side = style.px(13.0).min(layout.header.h);
    let icon_rect = Rect::new(
        layout.header.x,
        layout.header.y + (layout.header.h - icon_side) / 2.0,
        icon_side,
        icon_side,
    );
    let header_icon = if hash_mode {
        Icon::Agent
    } else {
        Icon::Terminal
    };
    header_icon.draw(icon_rect, ctx.color(style.accent), &mut scene.shapes);

    let mut header_right = layout.header.right();
    if let Some(hide_btn) = layout.hide_button {
        scene.shapes.push(Shape::RoundedRect {
            rect: hide_btn,
            radii: [style.px(RADIUS_6); 4],
            fill: ctx.color(style.bg2),
            border: Some(Border {
                width: style.hairline(),
                color: ctx.color(style.border),
            }),
            shadow: None,
        });
        let hi_side = style.px(11.0).min(hide_btn.h - style.px(4.0)).max(0.0);
        let hi_rect = Rect::new(
            hide_btn.x + (hide_btn.w - hi_side) * 0.5,
            hide_btn.y + (hide_btn.h - hi_side) * 0.5,
            hi_side,
            hi_side,
        );
        Icon::ChevronDown.draw(hi_rect, ctx.color(style.text_dim), &mut scene.shapes);
        header_right = hide_btn.x - style.px(SPACE_8);
    }
    if let Some(btn) = layout.generate_button {
        let fill = if hash_mode || matches!(view.ai.banner, ComposerAiBanner::Loading { .. }) {
            style.accent_tint(style.bg2)
        } else {
            style.bg2
        };
        scene.shapes.push(Shape::RoundedRect {
            rect: btn,
            radii: [style.px(RADIUS_6); 4],
            fill: ctx.color(fill),
            border: Some(Border {
                width: style.hairline(),
                color: ctx.color(if hash_mode {
                    style.accent
                } else {
                    style.border
                }),
            }),
            shadow: None,
        });
        let bi_side = style.px(11.0).min(btn.h - style.px(4.0)).max(0.0);
        let bi_rect = Rect::new(
            btn.x + style.px(6.0),
            btn.y + (btn.h - bi_side) / 2.0,
            bi_side,
            bi_side,
        );
        Icon::Agent.draw(bi_rect, ctx.color(style.accent), &mut scene.shapes);
        let label_text = if matches!(view.ai.banner, ComposerAiBanner::Loading { .. }) {
            view.language.t("Stop")
        } else {
            view.language.t("Generate")
        };
        let label_x = bi_rect.right() + style.px(4.0);
        let label_rect = Rect::new(
            label_x,
            btn.y,
            (btn.right() - label_x - style.px(4.0)).max(0.0),
            btn.h,
        );
        let btn_buf = font.fit(
            ctx.font_system,
            UiSize::Small,
            UiWeight::Semibold,
            style.scale,
            label_text,
            label_rect.w,
        );
        scene.labels.push(UiLabel::new(
            btn_buf,
            label_rect,
            UiAlign::Center,
            style.text,
        ));
        header_right = btn.x - style.px(SPACE_8);
    }
    if let (Some(pill), Some(label)) = (layout.model_button, view.ai.provider_label.as_deref()) {
        scene.shapes.push(Shape::RoundedRect {
            rect: pill,
            radii: [style.px(RADIUS_6); 4],
            fill: ctx.color(style.bg2),
            border: Some(Border {
                width: style.hairline(),
                color: ctx.color(style.border),
            }),
            shadow: None,
        });
        let txt = format!("{label} ▾");
        let inner = Rect::new(
            pill.x + style.px(6.0),
            pill.y,
            (pill.w - style.px(12.0)).max(0.0),
            pill.h,
        );
        let buf = font.fit(
            ctx.font_system,
            UiSize::Small,
            UiWeight::Semibold,
            style.scale,
            &txt,
            inner.w,
        );
        scene
            .labels
            .push(UiLabel::new(buf, inner, UiAlign::Center, style.accent));
        header_right = pill.x - style.px(SPACE_8);
    }
    if let (Some(pill), Some(mode_txt)) = (layout.mode_button, view.ai.mode_label.as_deref()) {
        scene.shapes.push(Shape::RoundedRect {
            rect: pill,
            radii: [style.px(RADIUS_6); 4],
            fill: ctx.color(style.bg2),
            border: Some(Border {
                width: style.hairline(),
                color: ctx.color(style.border),
            }),
            shadow: None,
        });
        let txt = format!("{mode_txt} ▾");
        let inner = Rect::new(
            pill.x + style.px(6.0),
            pill.y,
            (pill.w - style.px(12.0)).max(0.0),
            pill.h,
        );
        let buf = font.fit(
            ctx.font_system,
            UiSize::Small,
            UiWeight::Regular,
            style.scale,
            &txt,
            inner.w,
        );
        scene
            .labels
            .push(UiLabel::new(buf, inner, UiAlign::Center, style.text));
        header_right = pill.x - style.px(SPACE_8);
    }

    let title_text = view.language.t("Compose command");
    let full_title = view.context.as_deref().unwrap_or(title_text);
    let is_ssh_title = full_title.starts_with("SSH:");
    let title_color = if is_ssh_title {
        style.accent
    } else {
        style.text_dim
    };
    let title_x = icon_rect.right() + style.px(6.0);
    let avail_w = (header_right - title_x).max(0.0);

    let hint_text = if view.ai.enabled {
        view.language
            .t("Enter Run · # / Ctrl+Enter AI · Tab Complete · Esc Close")
    } else {
        view.language
            .t("Enter Run · Shift+Enter Newline · Tab Complete · Esc Close")
    };
    let hint_buf = font.shape(
        ctx.font_system,
        UiSize::Small,
        UiWeight::Regular,
        style.scale,
        hint_text,
    );
    let hint_w = label_width(&hint_buf).ceil() + style.px(8.0);

    let title_buf_full = font.shape(
        ctx.font_system,
        UiSize::Small,
        UiWeight::Semibold,
        style.scale,
        full_title,
    );
    let title_w_full = label_width(&title_buf_full).ceil() + style.px(8.0);

    if avail_w >= title_w_full + hint_w {
        let title_rect = Rect::new(title_x, layout.header.y, title_w_full, layout.header.h);
        scene.labels.push(UiLabel::new(
            title_buf_full,
            title_rect,
            UiAlign::Left,
            title_color,
        ));
        let hint_rect = Rect::new(
            header_right - hint_w,
            layout.header.y,
            hint_w,
            layout.header.h,
        );
        scene.labels.push(UiLabel::new(
            hint_buf,
            hint_rect,
            UiAlign::Right,
            style.text_faint,
        ));
    } else if avail_w > 0.0 {
        let short_buf = font.fit(
            ctx.font_system,
            UiSize::Small,
            UiWeight::Semibold,
            style.scale,
            full_title,
            avail_w,
        );
        let title_rect = Rect::new(title_x, layout.header.y, avail_w, layout.header.h);
        scene.labels.push(UiLabel::new(
            short_buf,
            title_rect,
            UiAlign::Start,
            title_color,
        ));
    }
}

/// Draw the editor lines (syntax highlights, path underlines, lint waves, selection,
/// IME preedit underline, and blinking caret) and return the caret's global byte offset.
pub(super) fn draw_editor_lines(
    ctx: &mut DrawContext,
    style: UiStyle,
    font: &mut UiLabels<'_>,
    view: &ComposerView,
    layout: &ComposerLayout,
    scene: &mut ComposerScene,
) -> usize {
    let mut line_starts = Vec::with_capacity(view.lines.len());
    let mut acc = 0usize;
    for line in &view.lines {
        line_starts.push(acc);
        acc += line.len() + 1;
    }
    let caret_global_byte = line_starts
        .get(view.caret.0)
        .copied()
        .unwrap_or(0)
        .saturating_add(view.caret.1);

    let all_empty = view.lines.len() == 1 && view.lines[0].is_empty() && view.preedit.is_none();
    let input_bounds = TextBounds {
        left: layout.input.x.floor() as i32,
        top: layout.input.y.floor() as i32,
        right: layout.input.right().ceil() as i32,
        bottom: layout.input.bottom().ceil() as i32,
    };

    let caret_w = style.px(2.0).max(1.5).round();
    if all_empty {
        let placeholder = if view.ai.enabled {
            view.language.t("Type a command or # for AI…")
        } else {
            view.language.t("Type a command…|composer")
        };
        // Start at the input's text inset and leave room for the empty editor's beam.
        // Reserve it during both blink phases so the placeholder never shifts.
        let start = (layout.input.x + caret_w + style.px(2.0)).min(layout.input.right());
        let hint = Rect::new(
            start,
            layout.input.y,
            layout.input.right() - start,
            layout.line_height,
        );
        let ph_buf = font.fit(
            ctx.font_system,
            UiSize::Body,
            UiWeight::Regular,
            style.scale,
            placeholder,
            hint.w,
        );
        scene
            .labels
            .push(UiLabel::new(ph_buf, hint, UiAlign::Left, style.text_faint));
    }

    let visible_end = (layout.scroll_line + layout.visible_lines).min(view.lines.len());
    for (vis_idx, line_idx) in (layout.scroll_line..visible_end).enumerate() {
        let line_text = &view.lines[line_idx];
        let line_start = line_starts[line_idx];
        let line_end = line_start + line_text.len();
        let line_spans = line_highlight_spans(&view.highlights, line_start, line_end);

        let y = layout.input.y + vis_idx as f32 * layout.line_height;
        let is_caret_line = line_idx == view.caret.0;
        let line_caret = is_caret_line.then_some(view.caret.1);
        let line_preedit = is_caret_line
            .then(|| view.preedit.as_ref().map(|(t, c)| (t.as_str(), *c)))
            .flatten();
        let line_ghost = (is_caret_line && line_preedit.is_none() && view.selection.is_none())
            .then(|| view.ghost.as_deref().map(|g| (g, style.text_faint)))
            .flatten();

        let shaped = shape_composer_line_highlighted(
            ctx,
            line_text,
            line_caret,
            style.text,
            &line_spans,
            style,
            line_preedit,
            line_ghost,
        );

        // Horizontal scroll so the caret always stays visible inside `layout.input`, and
        // right-align Arabic-first lines (e.g. Arabic AI prompts) inside the composer box.
        let line_rtl = line_text
            .trim_start_matches('#')
            .chars()
            .find_map(|c| match bidi_class(c) {
                BidiClass::R | BidiClass::AL => Some(true),
                BidiClass::L => Some(false),
                _ => None,
            })
            .unwrap_or(false);
        let row_width = shaped
            .row
            .segments
            .iter()
            .flat_map(|seg| {
                seg.buffer
                    .layout_runs()
                    .flat_map(move |run| run.glyphs.iter().map(move |g| seg.seg_x + g.x + g.w))
            })
            .fold(0.0_f32, f32::max);
        let scroll_x = if is_caret_line && shaped.caret_x > layout.input.w - caret_w {
            (shaped.caret_x - (layout.input.w - caret_w - ctx.metrics.char_width)).max(0.0)
        } else {
            0.0
        };
        let origin_x = if line_rtl && scroll_x == 0.0 && row_width < layout.input.w - caret_w {
            (layout.input.right() - caret_w - row_width).max(layout.input.x)
        } else {
            layout.input.x - scroll_x
        };

        // Selection highlight spans for this line.
        if let Some(((sl, sb), (el, eb))) = view.selection {
            if line_idx >= sl && line_idx <= el {
                let start_byte = if line_idx == sl {
                    sb.min(line_text.len())
                } else {
                    0
                };
                let end_byte = if line_idx == el {
                    eb.min(line_text.len())
                } else {
                    line_text.len()
                };
                let start_cell = shaped.byte_to_cell[start_byte];
                let end_cell = shaped.byte_to_cell[end_byte];
                let sel_color = ctx.color(style.accent_tint(style.bg2));
                for (l, r) in
                    cell_range_spans(&shaped.row, start_cell, end_cell, ctx.metrics.char_width)
                {
                    let x0 = (origin_x + l).max(layout.input.x);
                    let x1 = (origin_x + r).min(layout.input.right());
                    if x1 > x0 {
                        scene.shapes.push(Shape::rounded(
                            Rect::new(x0, y, x1 - x0, layout.line_height),
                            style.px(2.0),
                            sel_color,
                        ));
                    }
                }
            }
        }

        // Subtle underline for existing filesystem paths.
        let path_ul_stroke = style.hairline();
        let path_ul_color = ctx.color(TokenKind::ExistingPath.color(ctx.palette, style));
        for span in &line_spans {
            if !span.kind.underline() {
                continue;
            }
            let sc = shaped.byte_to_cell[span.start.min(line_text.len())];
            let ec = shaped.byte_to_cell[span.end.min(line_text.len())];
            for (l, r) in cell_range_spans(&shaped.row, sc, ec, ctx.metrics.char_width) {
                let x0 = (origin_x + l).max(layout.input.x);
                let x1 = (origin_x + r).min(layout.input.right());
                if x1 > x0 {
                    scene.shapes.push(Shape::rounded(
                        Rect::new(
                            x0,
                            y + layout.line_height - path_ul_stroke - style.px(1.0),
                            x1 - x0,
                            path_ul_stroke,
                        ),
                        0.0,
                        path_ul_color,
                    ));
                }
            }
        }

        // Wavy underlines for pre-run lint marks overlapping this line.
        let wave_y = y + layout.line_height - style.px(2.0);
        for mark in &view.lints {
            if mark.end <= line_start || mark.start > line_end {
                continue;
            }
            if mark.start == line_end && mark.end == line_end {
                continue;
            }
            let rel_s = mark.start.saturating_sub(line_start).min(line_text.len());
            let rel_e = mark.end.saturating_sub(line_start).min(line_text.len());
            let sc = shaped.byte_to_cell[rel_s];
            let ec = shaped.byte_to_cell[rel_e].max(sc + 1);
            let color = ctx.color(match mark.severity {
                LintSeverity::Error => style.danger,
                LintSeverity::Warning => style.warn,
            });
            for (l, r) in cell_range_spans(&shaped.row, sc, ec, ctx.metrics.char_width) {
                let x0 = (origin_x + l).max(layout.input.x);
                let x1 = (origin_x + r).min(layout.input.right());
                push_wavy_underline(x0, x1, wave_y, style.scale, color, &mut scene.shapes);
            }
        }

        // Inline IME preedit underline.
        if let Some((ps, pe)) = shaped.preedit_cells {
            let stroke = ctx.metrics.stroke().max(1.0);
            let ul_color = ctx.color(style.accent);
            for (l, r) in cell_range_spans(&shaped.row, ps, pe, ctx.metrics.char_width) {
                let x0 = (origin_x + l).max(layout.input.x);
                let x1 = (origin_x + r).min(layout.input.right());
                if x1 > x0 {
                    scene.shapes.push(Shape::rounded(
                        Rect::new(x0, y + layout.line_height - stroke, x1 - x0, stroke),
                        0.0,
                        ul_color,
                    ));
                }
            }
        }

        // Visible beam caret (and IME candidate popup anchor).
        if is_caret_line {
            let raw_cx = if shaped.extends_left {
                origin_x + shaped.caret_x - caret_w
            } else {
                origin_x + shaped.caret_x
            };
            let cx = raw_cx.clamp(
                layout.input.x,
                (layout.input.right() - caret_w).max(layout.input.x),
            );
            scene.ime_area = Some((
                cx.round() as i32,
                y.round() as i32,
                ctx.metrics.char_width.ceil().max(1.0) as u32,
                layout.line_height.ceil().max(1.0) as u32,
            ));
            if view.focused && (view.cursor_blink_on || line_preedit.is_some()) {
                scene.shapes.push(Shape::rounded(
                    Rect::new(
                        cx,
                        y + style.px(1.0),
                        caret_w,
                        (layout.line_height - style.px(2.0)).max(1.0),
                    ),
                    style.px(1.0),
                    ctx.color(style.accent),
                ));
            }
        }

        if !shaped.row.segments.is_empty() {
            let line_bounds = TextBounds {
                left: input_bounds.left,
                top: input_bounds.top.max(y.floor() as i32),
                right: input_bounds.right,
                bottom: input_bounds
                    .bottom
                    .min((y + layout.line_height).ceil() as i32),
            };
            scene.texts.push(ComposerText {
                row: shaped.row,
                left: origin_x,
                top: y,
                bounds: line_bounds,
            });
        }
    }

    caret_global_byte
}

/// Draw the pre-run diagnostic tooltip line below the input box when a lint mark overlaps the caret.
pub(super) fn draw_lint_bar(
    ctx: &mut DrawContext,
    style: UiStyle,
    font: &mut UiLabels<'_>,
    view: &ComposerView,
    layout: &ComposerLayout,
    caret_global_byte: usize,
    scene: &mut ComposerScene,
) {
    let (Some(bar), Some(mark)) = (
        layout.lint_bar,
        active_lint_for_caret(&view.lints, caret_global_byte),
    ) else {
        return;
    };
    let color = match mark.severity {
        LintSeverity::Error => style.danger,
        LintSeverity::Warning => style.warn,
    };
    let icon_side = style.px(12.0).min(bar.h);
    let gap = style.px(6.0);
    let (icon_rect, text_rect, align) = match view.language {
        UiLanguage::Arabic => {
            let ix = (bar.right() - icon_side).max(bar.x);
            let ir = Rect::new(ix, bar.y + (bar.h - icon_side) / 2.0, icon_side, icon_side);
            let tr = Rect::new(bar.x, bar.y, (ix - gap - bar.x).max(0.0), bar.h);
            (ir, tr, UiAlign::Right)
        }
        UiLanguage::English => {
            let ir = Rect::new(
                bar.x,
                bar.y + (bar.h - icon_side) / 2.0,
                icon_side,
                icon_side,
            );
            let tx = ir.right() + gap;
            let tr = Rect::new(tx, bar.y, (bar.right() - tx).max(0.0), bar.h);
            (ir, tr, UiAlign::Left)
        }
    };
    Icon::Warning.draw(icon_rect, ctx.color(color), &mut scene.shapes);
    if text_rect.w > 0.0 {
        let msg = mark.message(view.language);
        let buf = font.fit(
            ctx.font_system,
            UiSize::Small,
            UiWeight::Regular,
            style.scale,
            &msg,
            text_rect.w,
        );
        scene
            .labels
            .push(UiLabel::new(buf, text_rect, align, color));
    }
}

/// Draw the optional AI status banner below the input area (spinner, ready review, or error).
pub(super) fn draw_ai_banner(
    ctx: &mut DrawContext,
    style: UiStyle,
    font: &mut UiLabels<'_>,
    view: &ComposerView,
    layout: &ComposerLayout,
    scene: &mut ComposerScene,
) {
    let Some(banner_rect) = layout.banner else {
        return;
    };
    let pad = style.px(SPACE_8);
    match &view.ai.banner {
        ComposerAiBanner::None => {}
        ComposerAiBanner::Loading { phase } => {
            scene.shapes.push(Shape::rounded(
                banner_rect,
                style.px(RADIUS_6),
                ctx.color(style.accent_tint(style.bg2)),
            ));
            let dot_r = style.px(2.5).max(1.5);
            let dot_step = style.px(7.0);
            let dot_y = banner_rect.y + banner_rect.h * 0.5;
            let active = phase % 3;
            for i in 0..3 {
                let dot_x = banner_rect.x + pad + dot_r + i as f32 * dot_step;
                let color = if i == active {
                    style.accent
                } else {
                    style.text_faint
                };
                scene.shapes.push(Shape::rounded(
                    Rect::new(dot_x - dot_r, dot_y - dot_r, dot_r * 2.0, dot_r * 2.0),
                    dot_r,
                    ctx.color(color),
                ));
            }
            let text_x = banner_rect.x + pad + 3.0 * dot_step + style.px(4.0);
            let text_rect = Rect::new(
                text_x,
                banner_rect.y,
                (banner_rect.right() - text_x - pad).max(0.0),
                banner_rect.h,
            );
            let label = twitty_ui::ui::chrome::t("Thinking…");
            let buf = font.fit(
                ctx.font_system,
                UiSize::Small,
                UiWeight::Semibold,
                style.scale,
                label,
                text_rect.w,
            );
            scene
                .labels
                .push(UiLabel::new(buf, text_rect, UiAlign::Start, style.text));
        }
        ComposerAiBanner::Ready { explanation } => {
            scene.shapes.push(Shape::rounded(
                banner_rect,
                style.px(RADIUS_6),
                ctx.color(style.accent_tint(style.bg2)),
            ));
            let icon_side = style.px(12.0).min(banner_rect.h - style.px(4.0)).max(0.0);
            let icon_rect = Rect::new(
                banner_rect.x + pad,
                banner_rect.y + (banner_rect.h - icon_side) / 2.0,
                icon_side,
                icon_side,
            );
            Icon::Agent.draw(icon_rect, ctx.color(style.accent), &mut scene.shapes);

            let review_hint = view.language.t("Enter Run · Esc Discard");
            let hint_buf = font.shape(
                ctx.font_system,
                UiSize::Small,
                UiWeight::Regular,
                style.scale,
                review_hint,
            );
            let hint_w = label_width(&hint_buf).ceil() + style.px(8.0);
            let hint_gap = style.px(12.0);
            let text_x = icon_rect.right() + style.px(6.0);
            let total_w = (banner_rect.right() - text_x - pad).max(0.0);
            let (exp_w, show_hint) = if total_w > hint_w + hint_gap + style.px(80.0) {
                (total_w - hint_w - hint_gap, true)
            } else {
                (total_w, false)
            };
            let exp_rect = Rect::new(text_x, banner_rect.y, exp_w, banner_rect.h);
            let exp_buf = font.fit(
                ctx.font_system,
                UiSize::Small,
                UiWeight::Regular,
                style.scale,
                explanation,
                exp_rect.w,
            );
            scene
                .labels
                .push(UiLabel::new(exp_buf, exp_rect, UiAlign::Start, style.text));
            if show_hint {
                let hint_rect = Rect::new(
                    banner_rect.right() - pad - hint_w,
                    banner_rect.y,
                    hint_w,
                    banner_rect.h,
                );
                scene.labels.push(UiLabel::new(
                    hint_buf,
                    hint_rect,
                    UiAlign::Right,
                    style.text_dim,
                ));
            }
        }
        ComposerAiBanner::Error { message } => {
            scene.shapes.push(Shape::rounded(
                banner_rect,
                style.px(RADIUS_6),
                ctx.color(style.bg2.mix(style.danger, 0.16)),
            ));
            let icon_side = style.px(12.0).min(banner_rect.h - style.px(4.0)).max(0.0);
            let icon_rect = Rect::new(
                banner_rect.x + pad,
                banner_rect.y + (banner_rect.h - icon_side) / 2.0,
                icon_side,
                icon_side,
            );
            Icon::Warning.draw(icon_rect, ctx.color(style.danger), &mut scene.shapes);
            let text_x = icon_rect.right() + style.px(6.0);
            let text_rect = Rect::new(
                text_x,
                banner_rect.y,
                (banner_rect.right() - text_x - pad).max(0.0),
                banner_rect.h,
            );
            let buf = font.fit(
                ctx.font_system,
                UiSize::Small,
                UiWeight::Regular,
                style.scale,
                message,
                text_rect.w,
            );
            scene
                .labels
                .push(UiLabel::new(buf, text_rect, UiAlign::Start, style.text));
        }
    }
}

/// Draw the optional completion popup above the composer card.
pub(super) fn draw_popup(
    ctx: &mut DrawContext,
    style: UiStyle,
    font: &mut UiLabels<'_>,
    view: &ComposerView,
    layout: &ComposerLayout,
    scene: &mut ComposerScene,
) {
    let (Some(popup_rect), Some(popup_view)) = (layout.popup, &view.popup) else {
        return;
    };
    scene.clips.push(popup_rect);
    scene.shapes.push(Shape::RoundedRect {
        rect: popup_rect,
        radii: [style.px(RADIUS_8); 4],
        fill: ctx.color(style.bg1),
        border: Some(Border {
            width: style.px(1.0),
            color: ctx.color(style.border),
        }),
        shadow: Some(Shadow {
            blur: style.px(OVERLAY_BLUR),
            offset: OVERLAY_OFFSET.map(|v| style.px(v)),
            color: ctx.color(OVERLAY_SHADOW),
        }),
    });

    for (i, item) in popup_view.items.iter().take(layout.popup_rows).enumerate() {
        let Some(row) = layout.popup_row(i) else {
            break;
        };
        let selected = i == popup_view.selected;
        if selected {
            scene.shapes.push(Shape::rounded(
                row,
                style.px(RADIUS_6),
                ctx.color(style.accent_tint(style.bg2)),
            ));
        }

        let pad = style.px(SPACE_8);
        let inner = Rect::new(row.x + pad, row.y, (row.w - 2.0 * pad).max(0.0), row.h);

        // Kind badge pill on the right.
        let badge_text = match view.language {
            UiLanguage::Arabic => item.kind.badge_ar(),
            UiLanguage::English => item.kind.badge_en(),
        };
        let badge_buf = font.shape(
            ctx.font_system,
            UiSize::Small,
            UiWeight::Regular,
            style.scale,
            badge_text,
        );
        let badge_w = label_width(&badge_buf).ceil() + style.px(10.0);
        let badge_h = style.px(17.0).min(inner.h);
        let badge_rect = Rect::new(
            inner.right() - badge_w,
            inner.y + (inner.h - badge_h) / 2.0,
            badge_w,
            badge_h,
        );
        let show_badge = badge_w + style.px(40.0) < inner.w;
        if show_badge {
            scene.shapes.push(Shape::rounded(
                badge_rect,
                style.px(RADIUS_6),
                ctx.color(style.bg2),
            ));
            scene.labels.push(UiLabel::new(
                badge_buf,
                badge_rect,
                UiAlign::Center,
                style.text_dim,
            ));
        }

        let content_w = if show_badge {
            (inner.w - badge_w - style.px(SPACE_8)).max(0.0)
        } else {
            inner.w
        };
        let detail = item.detail.as_deref().filter(|d| !d.is_empty());
        if let Some(desc) = detail {
            let full_label_buf = font.shape(
                ctx.font_system,
                UiSize::Caption,
                if selected {
                    UiWeight::Semibold
                } else {
                    UiWeight::Regular
                },
                style.scale,
                &item.label,
            );
            let natural_w = label_width(&full_label_buf).ceil() + style.px(4.0);
            let gap = style.px(SPACE_12);
            let max_label_w = (content_w * 0.55).max(style.px(48.0)).min(content_w);
            let used_label_w = natural_w.min(max_label_w);
            let label_buf = if natural_w <= max_label_w {
                full_label_buf
            } else {
                font.fit(
                    ctx.font_system,
                    UiSize::Caption,
                    if selected {
                        UiWeight::Semibold
                    } else {
                        UiWeight::Regular
                    },
                    style.scale,
                    &item.label,
                    used_label_w,
                )
            };
            scene.labels.push(UiLabel::new(
                label_buf,
                Rect::new(inner.x, inner.y, used_label_w, inner.h),
                UiAlign::Start,
                if selected { style.text } else { style.text_dim },
            ));
            let desc_x = inner.x + used_label_w + gap;
            let desc_w = (inner.x + content_w - desc_x).max(0.0);
            if desc_w >= style.px(32.0) {
                let desc_buf = font.fit(
                    ctx.font_system,
                    UiSize::Small,
                    UiWeight::Regular,
                    style.scale,
                    desc,
                    desc_w,
                );
                scene.labels.push(UiLabel::new(
                    desc_buf,
                    Rect::new(desc_x, inner.y, desc_w, inner.h),
                    UiAlign::Start,
                    if selected {
                        style.text_dim
                    } else {
                        style.text_faint
                    },
                ));
            }
        } else {
            let label_buf = font.fit(
                ctx.font_system,
                UiSize::Caption,
                if selected {
                    UiWeight::Semibold
                } else {
                    UiWeight::Regular
                },
                style.scale,
                &item.label,
                content_w,
            );
            scene.labels.push(UiLabel::new(
                label_buf,
                Rect::new(inner.x, inner.y, content_w, inner.h),
                UiAlign::Start,
                if selected { style.text } else { style.text_dim },
            ));
        }
    }
}
