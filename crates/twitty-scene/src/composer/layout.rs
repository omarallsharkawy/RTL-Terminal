//! Geometry computation and pointer hit-testing for the docked command composer.

use twitty_core::layout::Rect;
use twitty_render::metrics::CellMetrics;
use twitty_render::ui_style::{SPACE_12, SPACE_4, SPACE_8};

/// Maximum editor lines shown simultaneously before scrolling inside the composer box.
pub const MAX_VISIBLE_LINES: usize = 6;

/// Pointer hit test target on the composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposerHit {
    Outside,
    Card,
    Input,
    ModeButton,
    ModelButton,
    GenerateButton,
    HideButton,
    Popup,
    PopupItem(usize),
}

/// Shared drawing and hit-testing geometry for the composer card and popup (physical pixels).
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerLayout {
    pub card: Rect,
    pub header: Rect,
    pub mode_button: Option<Rect>,
    pub model_button: Option<Rect>,
    pub generate_button: Option<Rect>,
    pub hide_button: Option<Rect>,
    pub input: Rect,
    /// Optional status banner below `input` during/after AI command generation.
    pub banner: Option<Rect>,
    /// Optional diagnostic tooltip strip below `input` when pre-run lint marks exist.
    pub lint_bar: Option<Rect>,
    pub popup: Option<Rect>,
    pub popup_row_height: f32,
    pub popup_rows: usize,
    pub visible_lines: usize,
    pub line_height: f32,
    pub scroll_line: usize,
}

impl ComposerLayout {
    pub fn new(
        pane_rect: Rect,
        metrics: CellMetrics,
        scale: f32,
        line_count: usize,
        caret_line: usize,
        popup_items: usize,
    ) -> Self {
        Self::with_ai_and_lint(
            pane_rect,
            metrics,
            scale,
            line_count,
            caret_line,
            popup_items,
            false,
            false,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_ai(
        pane_rect: Rect,
        metrics: CellMetrics,
        scale: f32,
        line_count: usize,
        caret_line: usize,
        popup_items: usize,
        ai_enabled: bool,
        has_banner: bool,
    ) -> Self {
        Self::with_ai_and_lint(
            pane_rect,
            metrics,
            scale,
            line_count,
            caret_line,
            popup_items,
            ai_enabled,
            has_banner,
            false,
        )
    }

    pub fn with_lint(
        pane_rect: Rect,
        metrics: CellMetrics,
        scale: f32,
        line_count: usize,
        caret_line: usize,
        popup_items: usize,
        has_lint: bool,
    ) -> Self {
        Self::with_ai_and_lint(
            pane_rect,
            metrics,
            scale,
            line_count,
            caret_line,
            popup_items,
            false,
            false,
            has_lint,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_ai_and_lint(
        pane_rect: Rect,
        metrics: CellMetrics,
        scale: f32,
        line_count: usize,
        caret_line: usize,
        popup_items: usize,
        ai_enabled: bool,
        has_banner: bool,
        has_lint: bool,
    ) -> Self {
        Self::with_ai_controls(
            pane_rect,
            metrics,
            scale,
            line_count,
            caret_line,
            popup_items,
            ai_enabled,
            has_banner,
            has_lint,
            false,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_ai_controls(
        pane_rect: Rect,
        metrics: CellMetrics,
        scale: f32,
        line_count: usize,
        caret_line: usize,
        popup_items: usize,
        ai_enabled: bool,
        has_banner: bool,
        has_lint: bool,
        show_model_button: bool,
        show_mode_button: bool,
    ) -> Self {
        let margin = (SPACE_8 * scale)
            .min(pane_rect.w / 8.0)
            .min(pane_rect.h / 8.0);
        let card_w = (pane_rect.w - 2.0 * margin).max(0.0);
        let pad_x = (SPACE_12 * scale).min(card_w / 4.0);
        let pad_y = (SPACE_8 * scale).round();
        let line_height = metrics.line_height.max(1.0);
        let show_header = pane_rect.h >= line_height * 3.5;
        let header_h = if show_header {
            (20.0 * scale).round()
        } else {
            0.0
        };
        let header_gap = if show_header {
            (SPACE_4 * scale).round()
        } else {
            0.0
        };
        let show_banner = has_banner && pane_rect.h >= line_height * 3.0;
        let banner_h = if show_banner {
            (22.0 * scale).round()
        } else {
            0.0
        };
        let banner_gap = if show_banner {
            (SPACE_4 * scale).round()
        } else {
            0.0
        };
        let show_lint = has_lint && pane_rect.h >= line_height * 4.5;
        let lint_gap = if show_lint {
            (SPACE_4 * scale).round()
        } else {
            0.0
        };
        let lint_h = if show_lint {
            (18.0 * scale).round()
        } else {
            0.0
        };

        let footer_h = banner_h + banner_gap + lint_h + lint_gap;
        let max_card_h = (pane_rect.h * 0.48).max(line_height + 2.0 * pad_y + footer_h);
        let max_card_h = max_card_h.min((pane_rect.h - 2.0 * margin).max(0.0));
        let chrome_h = header_h + header_gap + footer_h + 2.0 * pad_y;
        let max_lines = (((max_card_h - chrome_h).max(line_height)) / line_height)
            .floor()
            .clamp(1.0, MAX_VISIBLE_LINES as f32) as usize;
        let line_count = line_count.max(1);
        let visible_lines = line_count.min(max_lines);
        let input_h = visible_lines as f32 * line_height;
        let card_h = (chrome_h + input_h).min((pane_rect.h - margin).max(0.0));

        let card_x = (pane_rect.x + margin).round();
        let card_y = (pane_rect.bottom() - margin - card_h)
            .max(pane_rect.y)
            .round();
        let card = Rect::new(card_x, card_y, card_w.round(), card_h.round());

        let inner_w = (card.w - 2.0 * pad_x).max(0.0);
        let header = Rect::new(card.x + pad_x, card.y + pad_y, inner_w, header_h);
        let hide_button = if show_header && show_mode_button && header.w >= (160.0 * scale) {
            let side = header.h.max((18.0 * scale).round());
            Some(Rect::new(header.right() - side, header.y, side, header.h))
        } else {
            None
        };
        let mut right_edge = hide_button.map_or(header.right(), |r| r.x - (6.0 * scale).round());
        let generate_button =
            if ai_enabled && show_header && (right_edge - header.x) >= (110.0 * scale) {
                let btn_w = if header.w >= (320.0 * scale) {
                    (108.0 * scale).round()
                } else {
                    (76.0 * scale).round()
                }
                .min(header.w * 0.40);
                let btn_h = header.h;
                let r = Rect::new(right_edge - btn_w, header.y, btn_w, btn_h);
                right_edge = r.x - (6.0 * scale).round();
                Some(r)
            } else {
                None
            };
        let model_button = if ai_enabled
            && show_header
            && show_model_button
            && right_edge - header.x >= (220.0 * scale)
        {
            let w = (138.0 * scale).round().min((header.w * 0.28).round());
            let r = Rect::new(right_edge - w, header.y, w, header.h);
            right_edge = r.x - (6.0 * scale).round();
            Some(r)
        } else {
            None
        };
        let mode_button = if ai_enabled
            && show_header
            && show_mode_button
            && right_edge - header.x >= (160.0 * scale)
        {
            let w = (92.0 * scale).round().min((header.w * 0.20).round());
            Some(Rect::new(right_edge - w, header.y, w, header.h))
        } else {
            None
        };

        let input_y = if show_header {
            header.bottom() + header_gap
        } else {
            card.y + pad_y
        };
        let input_bottom_limit = if show_banner || show_lint {
            (card.bottom() - pad_y - footer_h).max(input_y)
        } else {
            (card.bottom() - pad_y).max(input_y)
        };
        let input = Rect::new(
            card.x + pad_x,
            input_y,
            inner_w,
            input_h.min((input_bottom_limit - input_y).max(0.0)),
        );
        let mut cursor_y = input.bottom();
        let lint_bar = if show_lint && inner_w > 0.0 {
            let ly = (cursor_y + lint_gap).round();
            let lh = lint_h.min((card.bottom() - pad_y - ly).max(0.0));
            if lh > 0.0 {
                let rect = Rect::new(card.x + pad_x, ly, inner_w, lh);
                cursor_y = rect.bottom();
                Some(rect)
            } else {
                None
            }
        } else {
            None
        };
        let banner = if show_banner && inner_w > 0.0 {
            let by = (cursor_y + banner_gap).round();
            let bh = banner_h.min((card.bottom() - pad_y - by).max(0.0));
            (bh > 0.0).then_some(Rect::new(card.x + pad_x, by, inner_w, bh))
        } else {
            None
        };

        let scroll_line = if caret_line >= visible_lines {
            caret_line + 1 - visible_lines
        } else {
            0
        };

        let popup_row_height = (26.0 * scale).round().max(1.0);
        let popup_pad = (SPACE_4 * scale).round();
        let popup_gap = (SPACE_4 * scale).round();
        let avail_above = (card.y - pane_rect.y - margin - popup_gap).max(0.0);
        let max_popup_rows =
            ((avail_above - 2.0 * popup_pad).max(0.0) / popup_row_height).floor() as usize;
        let popup_rows = popup_items.min(max_popup_rows);
        let popup = if popup_rows > 0 && card.w > 0.0 {
            let popup_h = popup_rows as f32 * popup_row_height + 2.0 * popup_pad;
            let popup_y = (card.y - popup_gap - popup_h).max(pane_rect.y).round();
            Some(Rect::new(card.x, popup_y, card.w, popup_h.round()))
        } else {
            None
        };

        Self {
            card,
            header,
            mode_button,
            model_button,
            generate_button,
            hide_button,
            input,
            banner,
            lint_bar,
            popup,
            popup_row_height,
            popup_rows,
            visible_lines,
            line_height,
            scroll_line,
        }
    }

    pub fn popup_row(&self, index: usize) -> Option<Rect> {
        let popup = self.popup?;
        if index >= self.popup_rows {
            return None;
        }
        let pad = ((popup.h - self.popup_rows as f32 * self.popup_row_height) / 2.0).max(0.0);
        Some(Rect::new(
            popup.x + pad,
            popup.y + pad + index as f32 * self.popup_row_height,
            (popup.w - 2.0 * pad).max(0.0),
            self.popup_row_height,
        ))
    }

    pub fn hit(&self, x: f64, y: f64) -> ComposerHit {
        if let Some(popup) = self.popup {
            if popup.contains(x, y) {
                for i in 0..self.popup_rows {
                    if self.popup_row(i).is_some_and(|r| r.contains(x, y)) {
                        return ComposerHit::PopupItem(i);
                    }
                }
                return ComposerHit::Popup;
            }
        }
        if self.hide_button.is_some_and(|b| b.contains(x, y)) {
            ComposerHit::HideButton
        } else if self.generate_button.is_some_and(|b| b.contains(x, y)) {
            ComposerHit::GenerateButton
        } else if self.model_button.is_some_and(|b| b.contains(x, y)) {
            ComposerHit::ModelButton
        } else if self.mode_button.is_some_and(|b| b.contains(x, y)) {
            ComposerHit::ModeButton
        } else if self.input.contains(x, y) {
            ComposerHit::Input
        } else if self.card.contains(x, y) {
            ComposerHit::Card
        } else {
            ComposerHit::Outside
        }
    }
}
