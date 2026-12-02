//! Command composer CPU-side layout and rendering.
//!
//! Draws a rounded Warp-style card docked at the bottom of the focused pane using `UiStyle`
//! tokens, with multi-line syntax-highlighted text shaped by `RowShaper` (the exact same bidi
//! rules as the terminal grid), visual caret placement, RTL-accurate selection highlights,
//! wavy lint underlines and a bilingual diagnostic tooltip line, inline IME preedit, faint ghost
//! suggestion, and an optional completion popup above the box.

mod draw;
mod layout;
mod shaping;

use glyphon::TextBounds;

use super::context::DrawContext;
use super::preedit::ImeArea;
use twitty_core::layout::Rect;
use twitty_render::row::CachedRow;
use twitty_render::shapes::{Border, Shadow, Shape};
use twitty_render::text::labels::UiLabels;
use twitty_render::text::ui::UiLabel;
use twitty_render::ui_style::{
    UiStyle, OVERLAY_BLUR, OVERLAY_OFFSET, OVERLAY_SHADOW, RADIUS_12, RADIUS_8, SPACE_4,
};
use twitty_ui::composer::complete::CompletionKind;
use twitty_ui::composer::highlight::HighlightSpan;
use twitty_ui::composer::lint::LintMark;
use twitty_ui::ui::chrome::UiLanguage;

pub use layout::{ComposerHit, ComposerLayout, MAX_VISIBLE_LINES};
pub use shaping::{
    cell_range_spans, shape_composer_line, shape_composer_line_highlighted, ShapedComposerLine,
};

/// One item in the composer's completion popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerPopupItem {
    pub kind: CompletionKind,
    pub label: String,
    pub detail: Option<String>,
}

/// Visible slice of the completion popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerPopupView {
    pub items: Vec<ComposerPopupItem>,
    pub selected: usize,
}

/// Status banner shown inside the composer during or after AI command generation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ComposerAiBanner {
    #[default]
    None,
    /// Waiting on the non-interactive coding agent (`phase` animates the spinner dots).
    Loading { phase: usize },
    /// A generated command is in the editor awaiting review (never auto-run).
    Ready { explanation: String },
    /// Bilingual error message from the last AI attempt.
    Error { message: String },
}

/// Built-in AI UI state rendered inside the command composer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposerAiView {
    pub enabled: bool,
    pub banner: ComposerAiBanner,
    /// Optional clickable provider/model badge shown in the composer header (e.g. `opencode`).
    pub provider_label: Option<String>,
    /// Optional clickable Enter-mode badge shown in the composer header (`Shell`, `AI command`, `Ask agent`).
    pub mode_label: Option<String>,
}

impl ComposerAiView {
    pub fn has_banner(&self) -> bool {
        !matches!(self.banner, ComposerAiBanner::None)
    }
}

/// Everything the renderer needs to draw the docked command composer.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerView {
    /// Grid rect of the focused pane (physical pixels).
    pub pane_rect: Rect,
    /// Logical lines of the editor buffer (at least one).
    pub lines: Vec<String>,
    /// Caret `(line_idx, byte_offset_within_line)`.
    pub caret: (usize, usize),
    /// Active selection `((start_line, start_byte), (end_line, end_byte))`.
    pub selection: Option<((usize, usize), (usize, usize))>,
    /// Active IME composition to render inline at the caret.
    pub preedit: Option<(String, Option<(usize, usize)>)>,
    /// Faint inline ghost suffix rendered after the caret line when at end of buffer.
    pub ghost: Option<String>,
    /// Syntax highlight spans covering byte offsets in the full buffer (`lines.join("\n")`).
    pub highlights: Vec<HighlightSpan>,
    /// Pre-run lint marks covering byte offsets in the full buffer.
    pub lints: Vec<LintMark>,
    /// Whether the composer owns keyboard focus.
    pub focused: bool,
    /// Cursor blink phase.
    pub cursor_blink_on: bool,
    /// Optional completion popup above the box.
    pub popup: Option<ComposerPopupView>,
    /// System UI language for chrome hints, descriptions, and lint tooltips.
    pub language: UiLanguage,
    /// Built-in AI button and thinking/review/error banner.
    pub ai: ComposerAiView,
    /// Where the command will run, shown in the header: `~/src/app · main`.
    pub context: Option<String>,
}

/// One shaped editor line inside the composer.
pub struct ComposerText {
    pub row: CachedRow,
    pub left: f32,
    pub top: f32,
    pub bounds: TextBounds,
}

/// CPU-side scene output for the composer, attached to `Frame`.
pub struct ComposerScene {
    pub shapes: Vec<Shape>,
    pub texts: Vec<ComposerText>,
    pub labels: Vec<UiLabel>,
    /// Rectangles covered by the composer (card + optional popup) whose underlying terminal text
    /// must be clipped.
    pub clips: Vec<Rect>,
    /// Caret rectangle in physical pixels for OS IME candidate window positioning.
    pub ime_area: Option<ImeArea>,
}

/// Build the full CPU-side scene for the composer card, syntax-highlighted text lines, caret,
/// selection, lint underlines + tooltip line, preedit, ghost suggestion, and completion popup.
pub fn build<'a>(
    ctx: &mut DrawContext,
    style: UiStyle,
    font: impl Into<UiLabels<'a>>,
    view: &ComposerView,
) -> ComposerScene {
    let mut font = font.into();
    let popup_count = view.popup.as_ref().map_or(0, |p| p.items.len());
    let has_lint = !view.lints.is_empty();
    let layout = ComposerLayout::with_ai_controls(
        view.pane_rect,
        ctx.metrics,
        style.scale,
        view.lines.len(),
        view.caret.0,
        popup_count,
        view.ai.enabled,
        view.ai.has_banner(),
        has_lint,
        view.ai.provider_label.is_some(),
        view.ai.mode_label.is_some(),
    );
    let mut scene = ComposerScene {
        shapes: Vec::new(),
        texts: Vec::new(),
        labels: Vec::new(),
        clips: Vec::new(),
        ime_area: None,
    };
    if layout.card.w <= 0.0 || layout.card.h <= 0.0 {
        return scene;
    }
    scene.clips.push(layout.card);

    // 1. Composer card background + border + shadow.
    let border_color = if view.focused {
        style.accent
    } else {
        style.border
    };
    scene.shapes.push(Shape::RoundedRect {
        rect: layout.card,
        radii: [style.px(RADIUS_12); 4],
        fill: ctx.color(style.bg1),
        border: Some(Border {
            width: style.px(if view.focused { 1.5 } else { 1.0 }),
            color: ctx.color(border_color),
        }),
        shadow: Some(Shadow {
            blur: style.px(OVERLAY_BLUR),
            offset: OVERLAY_OFFSET.map(|v| style.px(v)),
            color: ctx.color(OVERLAY_SHADOW),
        }),
    });

    // 2. Subtle inner input surface.
    let input_bg = Rect::new(
        (layout.input.x - style.px(SPACE_4)).max(layout.card.x + style.px(2.0)),
        (layout.input.y - style.px(2.0)).max(layout.card.y + style.px(2.0)),
        (layout.input.w + 2.0 * style.px(SPACE_4)).min(layout.card.w - style.px(4.0)),
        (layout.input.h + style.px(4.0)).min(layout.card.bottom() - layout.input.y + style.px(2.0)),
    );
    scene.shapes.push(Shape::rounded(
        input_bg,
        style.px(RADIUS_8),
        ctx.color(style.bg2),
    ));

    // 3. Header bar, 4. Editor lines + lint bar + AI banner, 5. Completion popup.
    draw::draw_header(ctx, style, &mut font, view, &layout, &mut scene);
    let caret_global_byte =
        draw::draw_editor_lines(ctx, style, &mut font, view, &layout, &mut scene);
    draw::draw_lint_bar(
        ctx,
        style,
        &mut font,
        view,
        &layout,
        caret_global_byte,
        &mut scene,
    );
    draw::draw_ai_banner(ctx, style, &mut font, view, &layout, &mut scene);
    draw::draw_popup(ctx, style, &mut font, view, &layout, &mut scene);

    scene
}
