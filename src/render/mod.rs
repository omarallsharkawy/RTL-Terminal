//! Rendering, split by what each part needs:
//!
//! - `text`: fonts, bidi helpers and row shaping (cosmic-text only).
//! - `row`: a shaped row, its hit testing and caret placement, and the per-pane row cache.
//! - `metrics`: cell size and pane geometry.
//! - `style`, `scene`: the frame laid out on the CPU (quads and text runs), testable headless.
//! - `gpu`: wgpu surface, quad pipeline and glyphon text pipeline.
//!
//! `Renderer` ties them together for the app.

pub use twitty_scene as scene;
pub use twitty_scene::{PaneFrame, TabLabel};

pub use twitty_render::{gpu, icons, metrics, row, shapes, style, text, ui_style};

pub use gpu::text_pipeline::text_color_mode;
pub use metrics::CellMetrics;
pub use row::cache::RowCache;
pub use row::{visual_cell_extents, CachedRow, RowCursor};
pub use scene::boxdraw::try_render_box_or_block;
pub use scene::cursor::{cursor_cell_width, geometry_under_block_cursor};
pub use scene::row_quads::build_row_quads;
pub use style::{cell_colors, Quad};

pub use text::segment::CachedSegment;
pub use text::shaper::{measure_char_width, RowShaper};

use crate::vt::Side;
use cosmic_text::FontSystem;
use std::sync::Arc;
use winit::window::Window;

use crate::blocks::cards::BlockHover;
use crate::color::{Palette, Rgba};
use crate::layout::{PaneId, Rect};
use crate::ui::layers::Layer;
use crate::ui::motion::{AnimatedView, ChromeMotion, HOVER};
use gpu::Gpu;
use scene::blocks::{BlockFades, BlockPaint};
use scene::context::DrawContext;
use scene::frame::{build_frame_base, FrameOptions};
use scene::memory::MemoryView;
use scene::palette::{PaletteIcons, PaletteLayout, PaletteView};
use scene::preedit::PreeditState;
use scene::settings::SettingsView;
use scene::sidebar::LabelCache;
use scene::welcome::WelcomeView;
use scene::window_chrome::ChromeView;
use std::time::{Duration, Instant};
use text::fonts::{
    all_families, installed_family, monospace_families, new_font_system, ui_font_system,
};
use text::labels::{LabelCache as UiLabelCache, UiLabels};
use text::ui::UiFont;
use ui_style::UiStyle;

/// Everything the app shows over the panes in one frame, built once per redraw and handed
/// over in one call (`Renderer::set_overlays`). Overlays opened and closed by events (palette,
/// settings, memory, welcome) are set when they change instead.
#[derive(Default)]
pub(crate) struct OverlayViews {
    pub review: Option<crate::review::panel::View>,
    pub agent_panel: Option<crate::ui::agent_panel::AgentPanelView>,
    pub composer: Option<scene::composer::ComposerView>,
    pub block_ai: Option<scene::ai::BlockAiView>,
    pub ai_consent: Option<scene::ai::ConsentOverlayView>,
    pub context_menu: Option<crate::ui::context_menu::ContextMenu>,
    pub toasts: Vec<crate::ui::toast::Toast>,
    /// Text and the pointer position it follows.
    pub tooltip: Option<(String, (f32, f32))>,
}

/// The terminal renderer: lays out each frame on the CPU (`scene`) and draws it on the GPU
/// (`gpu`). Its state is reached through methods, so the app never depends on its layout.
pub(crate) struct Renderer {
    window: Arc<Window>,
    /// Surface size and format.
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    font_system: FontSystem,
    ui_font_system: FontSystem,
    /// Configured terminal font family (interned once per distinct family; `None` = monospace).
    font_family: Option<&'static str>,
    /// Interned family names so switching fonts repeatedly never leaks duplicates.
    interned_families: Vec<&'static str>,
    palette: Palette,
    ui_accent: Option<Rgba>,
    ui_font: UiFont,
    metrics: CellMetrics,
    window_padding: f32,
    line_height_scale: f32,
    is_srgb: bool,
    /// Whether the window has keyboard focus.
    focused: bool,
    /// Window background opacity (1.0 = solid).
    opacity: f32,
    /// Configured cursor style ("block", "beam"/"bar", "underline").
    cursor_style: String,
    /// Blink phase: while false the cursor is not drawn (and its block glyph is not recolored).
    cursor_blink_on: bool,
    /// Shaped rows of every pane, so a pane that did not change is not reshaped.
    row_cache: RowCache,
    sidebar_labels: LabelCache,
    ui_labels: UiLabelCache,
    /// Input-method composition drawn at the cursor.
    ime: PreeditState,
    reduce_motion: bool,
    /// The command palette, while it is open.
    palette_view: AnimatedView<(PaletteView, PaletteIcons)>,
    /// The docked command composer, while it is visible.
    composer_view: AnimatedView<scene::composer::ComposerView>,
    /// The failed-block AI explanation/fix popover, while it is open.
    block_ai_view: Option<scene::ai::BlockAiView>,
    context_menu: Option<crate::ui::context_menu::ContextMenu>,
    tooltip: Option<(String, (f32, f32))>,
    toasts: Vec<crate::ui::toast::Toast>,
    /// The one-time AI privacy consent modal, while it is open.
    ai_consent_view: Option<scene::ai::ConsentOverlayView>,
    /// The settings panel, while it is open.
    settings_view: Option<SettingsView>,
    /// The project memory overlay, while it is open.
    memory_view: Option<MemoryView>,
    /// Inline Kitty Graphics placements collected for the current frame.
    pane_images: Vec<twitty_render::ImageDraw>,
    /// The first-run welcome wizard, while it is open.
    welcome_view: Option<WelcomeView>,
    /// The code review panel, while it is open.
    review_view: AnimatedView<crate::review::panel::View>,
    review_labels: scene::review::ReviewCache,
    /// The docked Agent side panel, while it is open.
    agent_panel_view: AnimatedView<crate::ui::agent_panel::AgentPanelView>,
    /// Render OSC 133 command blocks as rounded cards with a hover toolbar.
    block_cards: bool,
    /// Block card (and optional toolbar button) currently hovered by the pointer.
    block_hover: Option<BlockHover>,
    block_fades: BlockFades,
}

impl Renderer {
    pub async fn new(
        window: Arc<Window>,
        initial_font_size: f32,
        perf: Option<&mut crate::perf::Perf>,
    ) -> anyhow::Result<Self> {
        let gpu_start = perf.as_ref().map(|_| Instant::now());
        let (gpu, config) = Gpu::new(window.clone()).await?;
        let is_srgb = config.format.is_srgb();

        let scale = window.scale_factor() as f32;
        let font_start = gpu_start.map(|_| Instant::now());
        let font_system = new_font_system();
        let ui_font_system = ui_font_system(&font_system);
        if let Some((perf, (gpu_start, font_start))) = perf.zip(gpu_start.zip(font_start)) {
            perf.startup_phases(font_start - gpu_start, font_start.elapsed());
        }
        let mut renderer = Self {
            window,
            config,
            gpu,
            font_system,
            ui_font_system,
            font_family: None,
            interned_families: Vec::new(),
            palette: Palette::default(),
            ui_accent: None,
            ui_font: UiFont::default(),
            metrics: CellMetrics {
                font_size: initial_font_size,
                scale,
                char_width: 0.0,
                line_height: 0.0,
                padding_left: 0.0,
                padding_top: 0.0,
            },
            window_padding: 8.0,
            line_height_scale: 1.0,
            is_srgb,
            focused: true,
            opacity: 1.0,
            cursor_style: "block".into(),
            cursor_blink_on: true,
            row_cache: RowCache::default(),
            sidebar_labels: LabelCache::default(),
            ui_labels: UiLabelCache::default(),
            ime: Default::default(),
            reduce_motion: false,
            palette_view: AnimatedView::default(),
            composer_view: AnimatedView::default(),
            block_ai_view: None,
            context_menu: None,
            tooltip: None,
            toasts: Vec::new(),
            ai_consent_view: None,
            settings_view: None,
            memory_view: None,
            welcome_view: None,
            review_view: AnimatedView::default(),
            review_labels: Default::default(),
            agent_panel_view: AnimatedView::default(),
            block_cards: true,
            block_hover: None,
            block_fades: BlockFades::default(),
            pane_images: Vec::new(),
        };
        renderer.update_metrics();
        Ok(renderer)
    }

    /// The current cell metrics.
    pub fn metrics(&self) -> CellMetrics {
        self.metrics
    }

    pub fn window(&self) -> &Arc<Window> {
        &self.window
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Use another color theme (cached rows hold colors, so they are rebuilt).
    pub(crate) fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
        self.row_cache.clear();
    }

    /// The configured cursor style ("block", "beam"/"bar", "underline").
    pub(crate) fn set_cursor_style(&mut self, style: String) {
        self.cursor_style = style;
    }

    pub(crate) fn is_focused(&self) -> bool {
        self.focused
    }

    /// The cursor blink phase drawn by the next `render`.
    pub fn cursor_blink(&self) -> bool {
        self.cursor_blink_on
    }

    pub(crate) fn set_cursor_blink(&mut self, on: bool) {
        self.cursor_blink_on = on;
    }

    pub fn surface_size(&self) -> (f32, f32) {
        (self.config.width as f32, self.config.height as f32)
    }

    pub(crate) fn set_ui_font_family(&mut self, family: Option<&str>) {
        self.ui_font = UiFont::new(&mut self.ui_font_system, family);
        self.ui_labels = UiLabelCache::default();
        self.sidebar_labels.clear();
    }

    pub(crate) fn set_ui_accent(&mut self, accent: Option<Rgba>) {
        self.ui_accent = accent;
    }

    pub(crate) fn font_families(&self) -> (Vec<String>, Vec<String>) {
        (
            monospace_families(&self.font_system),
            all_families(&self.ui_font_system),
        )
    }

    pub(crate) fn palette_rows(&self, max: usize) -> usize {
        PaletteLayout::new(self.metrics.scale, self.surface_size(), max).rows()
    }

    /// Recompute cell metrics from the font size, spacing, and scale factor.
    fn update_metrics(&mut self) {
        self.metrics = CellMetrics::measure_with_spacing(
            &mut self.font_system,
            self.font_family,
            self.metrics.font_size,
            self.metrics.scale,
            self.line_height_scale,
            self.window_padding,
        );
        self.row_cache.clear();
    }

    pub(crate) fn set_spacing(&mut self, window_padding: f32, line_height_scale: f32) {
        self.window_padding = window_padding;
        self.line_height_scale = line_height_scale;
        self.update_metrics();
    }

    /// Use `name` for the terminal grid. An uninstalled family falls back to monospace.
    pub(crate) fn set_font_family(&mut self, name: Option<&str>) {
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        self.font_family = match name {
            Some(n) => match installed_family(&self.font_system, n) {
                Some(installed) => {
                    if let Some(&existing) = self
                        .interned_families
                        .iter()
                        .find(|&&f| f == installed.as_str())
                    {
                        Some(existing)
                    } else {
                        let leaked: &'static str = Box::leak(installed.into_boxed_str());
                        self.interned_families.push(leaked);
                        Some(leaked)
                    }
                }
                None => {
                    crate::config::warn(format!(
                        "twitty: font_family {n:?} is not installed, using monospace"
                    ));
                    None
                }
            },
            None => None,
        };
        self.update_metrics();
    }

    pub(crate) fn set_font_size(&mut self, new_size: f32) {
        self.metrics.font_size = new_size;
        self.update_metrics();
    }

    pub(crate) fn set_scale_factor(&mut self, scale: f32) {
        self.metrics.scale = if scale.is_finite() {
            scale.clamp(0.25, 16.0)
        } else {
            1.0
        };
        self.update_metrics();
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    /// Enable or disable command block cards (default true).
    pub(crate) fn set_block_cards(&mut self, enabled: bool) {
        self.block_cards = enabled;
    }

    /// Update the hovered block card / toolbar button.
    pub(crate) fn set_block_hover(&mut self, hover: Option<BlockHover>) {
        self.block_hover = hover;
        let now = Instant::now();
        let duration = if self.reduce_motion {
            Duration::ZERO
        } else {
            HOVER
        };
        self.block_fades.cards.set(
            hover.map(|h| BlockHover { button: None, ..h }),
            now,
            duration,
        );
        self.block_fades
            .buttons
            .set(hover.filter(|h| h.button.is_some()), now, duration);
    }

    /// Forget the cached rows of a closed pane.
    pub(crate) fn forget_pane(&mut self, id: PaneId) {
        self.row_cache.forget(id);
    }

    pub(crate) fn set_reduce_motion(&mut self, reduced: bool) {
        self.reduce_motion = reduced;
    }

    pub(crate) fn next_motion_frame(&self, now: Instant) -> Option<Instant> {
        [
            self.review_view.next_frame(now),
            self.agent_panel_view.next_frame(now),
            self.composer_view.next_frame(now),
            self.palette_view.next_frame(now),
            self.block_fades.cards.next_frame(now),
            self.block_fades.buttons.next_frame(now),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Show the command palette (`Some`) or hide it.
    pub(crate) fn set_command_palette(&mut self, view: Option<(PaletteView, PaletteIcons)>) {
        self.palette_view
            .set(view, Instant::now(), self.reduce_motion);
    }

    /// Show the settings overlay (`Some`) or hide it.
    pub(crate) fn set_settings_panel(&mut self, view: Option<SettingsView>) {
        self.settings_view = view;
    }

    /// Show the project memory overlay (`Some`) or hide it.
    pub(crate) fn set_memory_panel(&mut self, view: Option<MemoryView>) {
        self.memory_view = view;
    }

    /// Show the first-run welcome wizard (`Some`) or hide it.
    pub(crate) fn set_welcome(&mut self, view: Option<WelcomeView>) {
        self.welcome_view = view;
    }

    /// Take everything drawn over the panes this frame.
    pub(crate) fn set_overlays(&mut self, views: OverlayViews) {
        let now = Instant::now();
        let mut composer = views.composer;
        if let Some(view) = composer.as_mut().filter(|_| self.reduce_motion) {
            view.cursor_blink_on = true;
        }
        self.composer_view.set(composer, now, self.reduce_motion);
        self.review_view.set(views.review, now, self.reduce_motion);
        self.agent_panel_view
            .set(views.agent_panel, now, self.reduce_motion);
        self.block_ai_view = views.block_ai;
        self.ai_consent_view = views.ai_consent;
        self.context_menu = views.context_menu;
        self.toasts = views.toasts;
        self.tooltip = views.tooltip;
    }

    /// Where `menu` is drawn in the current surface, for hit testing.
    pub(crate) fn context_menu_layout(
        &self,
        menu: &crate::ui::context_menu::ContextMenu,
        language: crate::ui::chrome::UiLanguage,
    ) -> crate::ui::context_menu::MenuLayout {
        let (w, h) = self.surface_size();
        menu.layout(Rect::new(0.0, 0.0, w, h), self.metrics.scale, language)
    }

    /// Hit-test physical pixel `(x, y)` against the open AI privacy consent modal, if any.
    pub(crate) fn ai_consent_hit(&self, x: f64, y: f64) -> scene::ai::ConsentHit {
        let Some(view) = &self.ai_consent_view else {
            return scene::ai::ConsentHit::Outside;
        };
        scene::ai::ConsentLayout::new(self.metrics.scale, self.surface_size(), view.language)
            .hit(x, y)
    }

    /// Hit-test physical pixel `(x, y)` against the open block AI popover, if any.
    pub(crate) fn block_ai_hit(&self, x: f64, y: f64) -> scene::ai::BlockAiHit {
        let Some(view) = &self.block_ai_view else {
            return scene::ai::BlockAiHit::Outside;
        };
        let has_fix = matches!(
            &view.status,
            crate::ai::BlockAiCardStatus::Ready(reply) if reply.suggested_command.is_some()
        );
        let show_suggest_fix = matches!(&view.status, crate::ai::BlockAiCardStatus::Ready(_))
            && view.mode == crate::ai::BlockAiMode::Explain
            && !has_fix;
        scene::ai::BlockAiLayout::new(
            self.metrics.scale,
            self.surface_size(),
            view.anchor,
            view.command.is_some(),
            has_fix,
            show_suggest_fix,
            view.language,
        )
        .hit(x, y)
    }

    /// Hit-test physical pixel `(x, y)` against the open command palette, if any.
    pub(crate) fn palette_hit(&self, x: f64, y: f64) -> scene::palette::PaletteHit {
        let Some((view, _)) = self.palette_view.live() else {
            return scene::palette::PaletteHit::Outside;
        };
        PaletteLayout::new(self.metrics.scale, self.surface_size(), view.items.len()).hit(x, y)
    }

    /// Set (or clear with `None`) the IME composition drawn inline at the cursor.
    pub(crate) fn set_preedit(&mut self, preedit: Option<(String, Option<(usize, usize)>)>) {
        self.ime.set(preedit);
    }

    pub(crate) fn set_opacity(&mut self, opacity: f32) {
        self.opacity = opacity.clamp(0.2, 1.0);
    }

    pub(crate) fn set_font_ligatures(&mut self, enabled: bool) {
        twitty_core::text::shaper::set_font_ligatures(enabled);
        self.row_cache.clear();
    }

    pub(crate) fn set_rtl_align_mode(&mut self, mode: twitty_core::text::shaper::RtlAlignMode) {
        twitty_core::text::shaper::set_rtl_align_mode(mode);
        self.row_cache.clear();
    }

    pub(crate) fn set_pane_images(&mut self, images: Vec<twitty_render::ImageDraw>) {
        self.pane_images = images;
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            self.gpu.resize(&self.config);
            self.row_cache.clear();
        }
    }

    /// Width of the divider between panes.
    pub(crate) fn divider_gap(&self) -> f32 {
        self.metrics().divider_gap()
    }

    /// Grid size (cols, rows) of a pane occupying `rect`.
    pub(crate) fn compute_grid_size(&self, rect: Rect) -> (usize, usize) {
        self.metrics().grid_size(rect)
    }

    /// Map a pixel to the cell drawn there and its side. Unlike `pixel_to_cell`, this follows
    /// reordered Arabic glyphs, so selections and mouse reports match what is on screen.
    pub(crate) fn pixel_to_visual_cell(
        &self,
        pane: PaneId,
        rect: Rect,
        x: f64,
        y: f64,
    ) -> (usize, usize, Side) {
        self.row_cache.cell_at(pane, self.metrics, rect, x, y)
    }

    pub(crate) fn sidebar_cards(
        &mut self,
        entries: Vec<crate::sidebar::Entry>,
        area: Rect,
    ) -> Vec<crate::sidebar::cards::Card> {
        self.sidebar_labels.cards(
            &self.ui_font,
            &mut self.ui_font_system,
            entries,
            area,
            self.metrics.scale,
        )
    }

    /// Draw the tab bar (with two or more tabs), every pane and the dividers between them.
    pub fn render(
        &mut self,
        chrome: &ChromeView,
        motion: &ChromeMotion<'_>,
        panes: &[PaneFrame],
        dividers: &[Rect],
        sidebar: Option<&crate::sidebar::cards::View>,
        perf: Option<(&mut crate::perf::Perf, Instant)>,
    ) -> anyhow::Result<()> {
        let acquire_start = perf.as_ref().map(|_| Instant::now());
        let Some(surface_texture) = self.gpu.acquire(&self.config, &self.window) else {
            return Ok(());
        };
        let acquire = acquire_start.map(|start| start.elapsed());

        let opts = FrameOptions {
            window_focused: self.focused,
            cursor_style: &self.cursor_style,
            cursor_blink_on: self.cursor_blink_on,
            surface: (self.config.width as f32, self.config.height as f32),
        };
        let mut ctx = DrawContext {
            metrics: self.metrics,
            font_system: &mut self.font_system,
            family: self.font_family,
            palette: &self.palette,
            is_srgb: self.is_srgb,
        };
        let mut frame = build_frame_base(
            &mut ctx,
            &opts,
            &mut self.row_cache,
            &mut self.ime,
            &[],
            panes,
            dividers,
            !self.block_cards,
        );
        let mut ctx = DrawContext {
            font_system: &mut self.ui_font_system,
            ..ctx
        };
        let style = UiStyle::new(&self.palette, self.ui_accent, self.metrics.scale);
        if self.block_cards {
            let paint = BlockPaint {
                hover: self.block_hover,
                fades: Some((&self.block_fades, motion.now)),
            };
            frame.add_block_paint(
                &mut ctx,
                style,
                &self.ui_font,
                panes,
                &paint,
                chrome.language,
            );
        }
        if let Some(view) = sidebar {
            frame.add_sidebar(
                &mut ctx,
                view,
                &mut self.sidebar_labels,
                style,
                &self.ui_font,
            );
        } else {
            self.sidebar_labels.clear();
        }
        frame.add_chrome_motion(
            &mut ctx,
            style,
            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
            chrome,
            Some(motion),
        );
        // Overlays bottom to top, in the one order input also follows (`ui::layers`).
        for layer in Layer::draw_order() {
            match layer {
                Layer::Review => {
                    if let Some((view, opacity, _)) = self.review_view.sample(motion.now) {
                        frame.add_review_motion(
                            &mut ctx,
                            view,
                            &mut self.review_labels,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            chrome.language,
                            opacity,
                        );
                    } else {
                        self.review_labels.clear();
                    }
                }
                Layer::AgentPanel => {
                    if let Some((view, opacity, _)) = self.agent_panel_view.sample(motion.now) {
                        frame.add_agent_panel_motion(
                            &mut ctx,
                            view,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            opacity,
                        );
                    }
                }
                Layer::Composer => {
                    if let Some((view, opacity, open)) = self.composer_view.sample(motion.now) {
                        frame.add_composer_motion(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            view,
                            opacity,
                            open,
                        );
                    }
                }
                Layer::BlockAi => {
                    if let Some(view) = &self.block_ai_view {
                        frame.add_block_ai(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            view,
                        );
                    }
                }
                Layer::Settings => {
                    if let Some(view) = &self.settings_view {
                        frame.add_settings(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            view,
                        );
                    }
                }
                Layer::Memory => {
                    if let Some(view) = &self.memory_view {
                        frame.add_memory(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            view,
                        );
                    }
                }
                Layer::Palette => {
                    if let Some(((view, icons), opacity, _)) = self.palette_view.sample(motion.now)
                    {
                        frame.add_palette_motion(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            view,
                            icons,
                            opacity,
                        );
                    }
                }
                Layer::Welcome => {
                    if let Some(view) = &self.welcome_view {
                        frame.add_welcome(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            view,
                        );
                    }
                }
                Layer::AiConsent => {
                    if let Some(view) = &self.ai_consent_view {
                        frame.add_ai_consent(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            view,
                        );
                    }
                }
                Layer::ContextMenu => {
                    if let Some(menu) = &self.context_menu {
                        let (w, h) = (self.config.width as f32, self.config.height as f32);
                        let layout = menu.layout(
                            Rect::new(0.0, 0.0, w, h),
                            self.metrics.scale,
                            chrome.language,
                        );
                        frame.add_context_menu(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            menu,
                            &layout,
                            chrome.language,
                        );
                    }
                }
                Layer::Toasts => {
                    if !self.toasts.is_empty() {
                        frame.add_toasts(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            &self.toasts,
                            chrome.language,
                        );
                    }
                }
                Layer::Tooltip => {
                    if let Some((text, at)) = &self.tooltip {
                        frame.add_tooltip(
                            &mut ctx,
                            style,
                            UiLabels::cached(&self.ui_font, &mut self.ui_labels),
                            text,
                            *at,
                        );
                    }
                }
            }
        }
        if let Some((x, y, w, h)) = frame.ime_area {
            self.window.set_ime_cursor_area(
                winit::dpi::PhysicalPosition::new(x, y),
                winit::dpi::PhysicalSize::new(w, h),
            );
        }
        let text_layers = frame.text_layers(panes, &self.row_cache, &self.ime);
        let draw_start = acquire.map(|_| Instant::now());
        self.gpu.prepare_images(&self.pane_images);
        self.gpu.draw_layered(
            surface_texture,
            (&frame.quads, &frame.shapes),
            frame.overlay_splits(),
            text_layers,
            &mut self.ui_font_system,
            frame.background,
            self.opacity,
        )?;
        if let Some(((perf, start), (acquire, draw_start))) = perf.zip(acquire.zip(draw_start)) {
            perf.record_frame(
                (draw_start - start).saturating_sub(acquire),
                acquire + draw_start.elapsed(),
            );
        }
        Ok(())
    }
}
