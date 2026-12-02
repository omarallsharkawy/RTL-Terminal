//! The window and its renderer. Every call into the renderer lives under `src/app/window/`.
//!
//! Submodules:
//! - [`frame`]: active-tab frame snapshots, sidebar cards, pane headers, and `Window::render`.
//! - [`chrome`]: appearance syncing (`set_appearance`), focus/zoom/opacity/panel toggles, and tests.

mod chrome;
mod frame;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use crate::vt::{AnsiColor, Rgb, Side};
use winit::event_loop::ActiveEventLoop;
use winit::window::{CursorIcon, UserAttentionType, WindowAttributes};

use super::git_diff;
use crate::blocks::cards::BlockHover;
use crate::config::TwittyConfig;
use crate::layout::{PaneId, Rect, SidebarPosition};
use crate::render::scene::palette::{PaletteIcons, PaletteView};
use crate::render::Renderer;
use crate::session::workspace::{GridGeometry, Workspace};
use crate::sidebar::cards::{Drag, ScrollState, View as SidebarView};
use crate::sidebar::{git::BranchCache, Entry, Notice, Placement};
use crate::ui::chrome::{
    ChromeAction, PaneFlash, PaneHeaderLayout, TopBarLayout, UiLanguage, WindowLayout,
};
use crate::ui::git_diff::DiffStat;
use crate::ui::hit::{hit_test, Hit, HitGeometry};
use crate::ui::motion::ChromeAnimations;

pub(super) use frame::sidebar_title;

pub(super) const WINDOW_TITLE: &str = "Twitty · RTL Terminal";
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
))]
pub(super) const WINDOW_APP_ID: &str = "twitty";

impl GridGeometry for Window {
    fn content_rect(&self, tab_count: usize) -> Rect {
        self.layout(tab_count)
            .map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |layout| layout.content)
    }

    fn gap(&self) -> f32 {
        self.gap()
    }

    fn grid_size(&self, rect: Rect) -> (usize, usize) {
        self.renderer
            .as_ref()
            .map_or((2, 1), |r| r.compute_grid_size(self.pane_layout(rect).grid))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    metrics: crate::render::CellMetrics,
    surface: (f32, f32),
    tab_count: usize,
    sidebar: (SidebarPosition, f32),
    top_bar: bool,
    review_open: bool,
    review_panel_width_tenths: Option<u32>,
    agent_panel_open: bool,
    agent_panel_width_tenths: Option<u32>,
    agent_panel_dock_left: bool,
    language: UiLanguage,
}

/// How the window looks, as the config sets it. Built with `from_config` and applied whole
/// with `Window::set_appearance`; a new look setting is one field here.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Appearance {
    pub palette: crate::color::Palette,
    pub font_family: Option<String>,
    pub font_size: f32,
    pub window_padding: f32,
    pub line_height_scale: f32,
    pub ui_font_family: Option<String>,
    pub ui_accent: Option<crate::color::Rgba>,
    pub opacity: f32,
    pub cursor_style: String,
    pub block_cards: bool,
    pub font_ligatures: bool,
    pub rtl_align: twitty_core::text::shaper::RtlAlignMode,
    pub reduce_motion: bool,
    pub sidebar: SidebarPosition,
    pub sidebar_width: f32,
    pub top_bar: bool,
    pub pane_headers: bool,
}

impl Appearance {
    pub(super) fn from_config(config: &TwittyConfig) -> Self {
        Self {
            palette: config.palette(),
            font_family: config.font_family.clone(),
            font_size: config.font_size,
            window_padding: config.window_padding,
            line_height_scale: config.line_height_scale,
            ui_font_family: config.ui_font_family.clone(),
            ui_accent: config.ui_accent_color(),
            opacity: config.background_opacity,
            cursor_style: config.cursor_style.clone(),
            block_cards: config.block_cards,
            font_ligatures: config.font_ligatures,
            rtl_align: twitty_core::text::shaper::RtlAlignMode::from_config(&config.rtl_align),
            reduce_motion: config.reduce_motion,
            sidebar: config.sidebar.parse().unwrap_or_default(),
            sidebar_width: config.sidebar_width,
            top_bar: config.top_bar,
            pane_headers: config.pane_headers,
        }
    }
}

/// The window, once it is open: its renderer, the pending-redraw flag and the cursor icon.
pub(super) struct Window {
    renderer: Option<Renderer>,
    /// What `set_appearance` last applied (None until the renderer exists).
    appearance: Option<Appearance>,
    perf: Option<crate::perf::Perf>,
    needs_redraw: bool,
    layout_cache: RefCell<Option<(LayoutKey, Rc<WindowLayout>)>>,
    cursor_icon: CursorIcon,
    sidebar: Placement,
    sidebar_width: f32,
    top_bar: bool,
    pane_headers: bool,
    occluded: bool,
    chrome_hover: Option<ChromeAction>,
    tab_hover: Option<usize>,
    pub(super) language: UiLanguage,
    sidebar_view: Option<SidebarView>,
    sidebar_cards_cache: Option<(u32, Vec<Entry>, Vec<crate::sidebar::cards::Card>)>,
    sidebar_drag: Option<Drag>,
    motion: ChromeAnimations,
    motion_frame: Option<Instant>,
    block_hover: Option<BlockHover>,
    tooltip_shown: bool,
    pane_flash: PaneFlash,
    diff: Option<(git_diff::Target, DiffStat)>,
    sidebar_scroll: ScrollState,
    branches: BranchCache,
    notifications: crate::notify::DesktopNotifier,
    /// Listening TCP ports per pane, from the last port scan.
    ports: HashMap<PaneId, Vec<u16>>,
    /// The code review panel is open (it takes the right part of the pane area).
    review_open: bool,
    /// Optional user-dragged logical width for the code review panel.
    review_panel_width: Option<f32>,
    /// The docked Agent side panel is open.
    agent_panel_open: bool,
    /// Optional user-dragged logical width for the Agent side panel.
    agent_panel_width: Option<f32>,
    /// True when the docked Agent side panel sits on the left of the terminal area.
    agent_panel_dock_left: bool,
    /// Whether the Warp-style command composer is currently open.
    composer_open: bool,
    /// Active local coding CLI name displayed in the top bar Agent pill (e.g. `codex`).
    active_cli: Option<String>,
}

impl Window {
    pub(super) fn new(perf: Option<crate::perf::Perf>) -> Self {
        Self {
            renderer: None,
            appearance: None,
            perf,
            needs_redraw: false,
            layout_cache: RefCell::default(),
            cursor_icon: CursorIcon::Default,
            sidebar: Placement::new(SidebarPosition::Right),
            sidebar_width: crate::layout::DEFAULT_SIDEBAR_WIDTH,
            top_bar: true,
            pane_headers: true,
            occluded: false,
            chrome_hover: None,
            tab_hover: None,
            language: {
                let language = UiLanguage::from_environment();
                language.set_current();
                language
            },
            sidebar_view: None,
            sidebar_cards_cache: None,
            sidebar_drag: None,
            motion: ChromeAnimations::default(),
            motion_frame: None,
            block_hover: None,
            tooltip_shown: false,
            pane_flash: PaneFlash::default(),
            diff: None,
            sidebar_scroll: ScrollState::default(),
            branches: BranchCache::default(),
            notifications: crate::notify::DesktopNotifier::default(),
            ports: HashMap::new(),
            review_open: false,
            review_panel_width: None,
            agent_panel_open: false,
            agent_panel_width: None,
            agent_panel_dock_left: false,
            composer_open: false,
            active_cli: None,
        }
    }

    pub(super) fn set_top_bar_status(&mut self, composer_open: bool, active_cli: Option<&str>) {
        self.composer_open = composer_open;
        let next = active_cli
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if self.active_cli != next {
            self.active_cli = next;
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.renderer.is_some()
    }

    /// Create the window and its renderer. On failure the event loop is told to exit.
    pub(super) fn open(&mut self, event_loop: &ActiveEventLoop, config: &TwittyConfig) -> bool {
        let window_attrs = WindowAttributes::default()
            .with_title(WINDOW_TITLE)
            .with_inner_size(winit::dpi::LogicalSize::new(960.0, 580.0))
            .with_transparent(true);
        #[cfg(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
        ))]
        let window_attrs = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            // Sets both Wayland xdg_toplevel app_id and X11 WM_CLASS to match twitty.desktop.
            WindowAttributesExtWayland::with_name(window_attrs, WINDOW_APP_ID, WINDOW_APP_ID)
        };

        let window = match event_loop.create_window(window_attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                tracing::error!("failed to create window: {e:?}");
                event_loop.exit();
                return false;
            }
        };

        window.set_ime_allowed(true);
        window.set_ime_purpose(winit::window::ImePurpose::Terminal);

        let renderer =
            match pollster::block_on(Renderer::new(window, config.font_size, self.perf.as_mut())) {
                Ok(r) => r,
                Err(e) => {
                    tracing::error!("failed to initialize renderer: {e:?}");
                    event_loop.exit();
                    return false;
                }
            };

        self.renderer = Some(renderer);
        self.appearance = None;
        self.set_appearance(Appearance::from_config(config));
        self.language = config.effective_ui_language();
        self.language.set_current();
        true
    }

    pub(super) fn close(&mut self) {
        self.renderer = None;
    }

    pub(super) fn sidebar_visible(&self) -> bool {
        self.sidebar.position != SidebarPosition::Hidden
    }

    pub(super) fn set_sidebar_visible(&mut self, visible: bool) {
        if self.sidebar_visible() != visible {
            self.sidebar.toggle();
        }
    }

    /// Cell metrics, once the window is open.
    pub(super) fn metrics(&self) -> Option<crate::render::CellMetrics> {
        self.renderer.as_ref().map(Renderer::metrics)
    }

    /// Pane geometry, once the window is open.
    pub(super) fn grid(&self) -> Option<&Self> {
        self.renderer.as_ref().map(|_| self)
    }

    fn layout(&self, tab_count: usize) -> Option<Rc<WindowLayout>> {
        let r = self.renderer.as_ref()?;
        let key = LayoutKey {
            metrics: r.metrics(),
            surface: r.surface_size(),
            tab_count,
            sidebar: (self.sidebar.position, self.sidebar_width),
            top_bar: self.top_bar,
            review_open: self.review_open,
            review_panel_width_tenths: self.review_panel_width.map(|w| (w * 10.0).round() as u32),
            agent_panel_open: self.agent_panel_open,
            agent_panel_width_tenths: self.agent_panel_width.map(|w| (w * 10.0).round() as u32),
            agent_panel_dock_left: self.agent_panel_dock_left,
            language: self.language,
        };
        let mut cached = self.layout_cache.borrow_mut();
        if let Some((_, layout)) = cached.as_ref().filter(|(old, _)| *old == key) {
            return Some(Rc::clone(layout));
        }
        let mut layout = WindowLayout::new(
            key.metrics,
            key.surface,
            key.tab_count,
            key.sidebar,
            key.top_bar,
        )
        .with_language(key.language);
        if key.review_open {
            // The review panel takes the right part of what the sidebar leaves to the panes.
            let (content, review) = crate::review::layout::split_content_with_width(
                layout.content,
                key.surface.0,
                key.metrics.scale,
                self.review_panel_width,
            );
            layout.content = content;
            layout.review = review;
        } else if key.agent_panel_open {
            let (content, agent) = crate::ui::agent_panel::split_agent_content_on_side(
                layout.content,
                key.metrics.scale,
                self.agent_panel_width,
                key.agent_panel_dock_left,
            );
            layout.content = content;
            layout.agent_panel = agent;
        }
        let layout = Rc::new(layout);
        *cached = Some((key, Rc::clone(&layout)));
        Some(layout)
    }

    /// Open or close the review panel's area (the caller lays the panes out again).
    pub(super) fn set_review_open(&mut self, open: bool) {
        self.review_open = open;
    }

    /// Set the optional user-dragged logical width for the code review panel.
    pub(super) fn set_review_panel_width(&mut self, width: Option<f32>) {
        self.review_panel_width = width;
    }

    /// Full tab content rectangle (terminal panes + review panel combined) for divider dragging.
    pub(super) fn review_tab_content_rect(&self, ws: &Workspace) -> Option<Rect> {
        let layout = self.layout(ws.tabs().len())?;
        let review = layout.review?;
        Some(Rect::new(
            layout.content.x.min(review.x),
            layout.content.y,
            layout.content.w + review.w,
            layout.content.h,
        ))
    }

    /// Where the review panel is drawn, while it is open and fits.
    pub(super) fn review_rect(&self, ws: &Workspace) -> Option<Rect> {
        self.layout(ws.tabs().len())?.review
    }

    /// Open or close the docked Agent side panel area.
    pub(super) fn set_agent_panel_open(&mut self, open: bool, width: Option<f32>, dock_left: bool) {
        self.agent_panel_open = open;
        self.agent_panel_width = width;
        self.agent_panel_dock_left = dock_left;
    }

    /// Where the Agent side panel is drawn, while open and fitting.
    pub(super) fn agent_panel_rect(&self, ws: &Workspace) -> Option<Rect> {
        self.layout(ws.tabs().len())?.agent_panel
    }

    /// Full tab content rectangle (terminal panes + agent panel combined) for divider dragging.
    pub(super) fn agent_panel_tab_content_rect(&self, ws: &Workspace) -> Option<Rect> {
        let layout = self.layout(ws.tabs().len())?;
        let Some(panel) = layout.agent_panel else {
            return Some(layout.content);
        };
        let left = layout.content.x.min(panel.x);
        let right = layout.content.right().max(panel.right());
        Some(Rect::new(
            left,
            layout.content.y,
            (right - left).max(0.0),
            layout.content.h,
        ))
    }

    /// Where `menu` is drawn, for hit testing (`None` before the renderer exists).
    pub(super) fn context_menu_layout(
        &self,
        menu: &crate::ui::context_menu::ContextMenu,
    ) -> Option<crate::ui::context_menu::MenuLayout> {
        let r = self.renderer.as_ref()?;
        Some(r.context_menu_layout(menu, self.language))
    }

    pub(super) fn ai_consent_hit(&self, x: f64, y: f64) -> crate::render::scene::ai::ConsentHit {
        self.renderer
            .as_ref()
            .map_or(crate::render::scene::ai::ConsentHit::Outside, |r| {
                r.ai_consent_hit(x, y)
            })
    }

    pub(super) fn block_ai_hit(&self, x: f64, y: f64) -> crate::render::scene::ai::BlockAiHit {
        self.renderer
            .as_ref()
            .map_or(crate::render::scene::ai::BlockAiHit::Outside, |r| {
                r.block_ai_hit(x, y)
            })
    }

    pub(super) fn ui_language(&self) -> UiLanguage {
        self.language
    }

    pub(super) fn set_ui_language(&mut self, language: UiLanguage) {
        language.set_current();
        if self.language != language {
            self.language = language;
            self.request_redraw();
        }
    }

    pub(super) fn pane_headers_enabled(&self) -> bool {
        self.pane_headers
    }

    pub(super) fn pane_layout(&self, rect: Rect) -> PaneHeaderLayout {
        PaneHeaderLayout::new(
            rect,
            self.metrics().map_or(1.0, |m| m.scale),
            self.pane_headers,
        )
        .with_language(self.language)
    }

    pub(super) fn diff_visible(&self, tab_count: usize) -> bool {
        let Some(r) = self.renderer.as_ref() else {
            return false;
        };
        let Some(layout) = self.layout(tab_count) else {
            return false;
        };
        !self.occluded && TopBarLayout::can_show_diff(layout.top_bar, r.metrics().scale)
    }

    pub(super) fn is_occluded(&self) -> bool {
        self.occluded
    }

    pub(super) fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
        if occluded {
            self.needs_redraw = false;
            self.motion_frame = None;
            self.motion.suspend();
        } else {
            self.request_redraw();
        }
    }

    pub(super) fn set_diff(&mut self, diff: Option<(git_diff::Target, DiffStat)>) {
        if self.diff != diff {
            self.diff = diff;
            self.request_redraw();
        }
    }

    fn diff(&self, ws: &Workspace) -> Option<DiffStat> {
        let (target, stats) = self.diff.as_ref()?;
        (git_diff::target(ws).as_ref() == Some(target)).then_some(*stats)
    }

    pub(super) fn chrome_hover(&self) -> Option<ChromeAction> {
        self.chrome_hover
    }

    pub(super) fn block_hover(&self) -> Option<BlockHover> {
        self.block_hover
    }

    /// Hand everything drawn over the panes this frame to the renderer.
    pub(super) fn set_overlays(&mut self, views: crate::render::OverlayViews) {
        self.tooltip_shown = views.tooltip.is_some();
        if let Some(ref mut r) = self.renderer {
            r.set_overlays(views);
        }
    }

    /// Hand visible Kitty Graphics inline images for the active tab to the renderer.
    pub(super) fn set_pane_images(&mut self, images: Vec<twitty_render::ImageDraw>) {
        if let Some(ref mut r) = self.renderer {
            r.set_pane_images(images);
        }
    }

    pub(super) fn tooltip_shown(&self) -> bool {
        self.tooltip_shown
    }

    pub(super) fn set_chrome_hover(&mut self, hover: Option<ChromeAction>, tab: Option<usize>) {
        if self.chrome_hover != hover || self.tab_hover != tab {
            self.chrome_hover = hover;
            self.tab_hover = tab;
            self.request_redraw();
        }
    }

    pub(super) fn set_block_hover(&mut self, hover: Option<BlockHover>) {
        if self.block_hover != hover {
            self.block_hover = hover;
            if let Some(ref mut r) = self.renderer {
                r.set_block_hover(hover);
            }
            self.request_redraw();
        }
    }

    pub(super) fn flash_pane(&mut self, id: PaneId) {
        if !self.motion.reduced() {
            self.pane_flash.trigger(id, Instant::now());
            self.request_redraw();
        }
    }

    /// The sidebar is on screen.
    pub(super) fn sidebar_shown(&self, ws: &Workspace) -> bool {
        self.layout(ws.tabs().len())
            .is_some_and(|layout| layout.sidebar.is_some())
    }

    /// Local directories currently displayed in the sidebar, for off-thread git branch lookups.
    pub(super) fn sidebar_branch_dirs(&self, ws: &Workspace) -> Vec<PathBuf> {
        ws.tabs()
            .iter()
            .filter_map(|tab| {
                if frame::sidebar_remote(ws, tab).is_some() {
                    return None;
                }
                ws.pane(tab.focused)?.meta.cwd.clone()
            })
            .collect()
    }

    /// The cached git branch of `dir`, when the sidebar has looked it up.
    pub(super) fn branch_for(&self, dir: &std::path::Path) -> Option<String> {
        self.branches.cached(dir)
    }

    /// Apply git branch lookups produced off the UI thread; returns true when any changed.
    pub(super) fn set_branches(
        &mut self,
        branches: HashMap<PathBuf, Option<String>>,
        now: Instant,
    ) -> bool {
        self.branches.update(branches, now)
    }

    /// New port scan results; true when they differ from what is shown.
    pub(super) fn set_ports(&mut self, ports: HashMap<PaneId, Vec<u16>>) -> bool {
        let changed = ports != self.ports;
        self.ports = ports;
        changed
    }

    pub(super) fn sidebar_contains(&self, ws: &Workspace, x: f64, y: f64) -> bool {
        self.layout(ws.tabs().len())
            .and_then(|layout| layout.sidebar)
            .is_some_and(|area| area.contains(x, y))
    }

    /// Hit rectangle along the inner draggable border of the Tabs Sidebar.
    pub(super) fn sidebar_divider_rect(&self, ws: &Workspace) -> Option<Rect> {
        let layout = self.layout(ws.tabs().len())?;
        let area = layout.sidebar?;
        let scale = self.metrics()?.scale.max(1.0);
        let hit_w = 10.0 * scale;
        let edge_x = match self.sidebar.position {
            SidebarPosition::Left => area.right(),
            SidebarPosition::Right => area.x,
            SidebarPosition::Hidden => return None,
        };
        Some(Rect::new(edge_x - hit_w * 0.5, area.y, hit_w, area.h))
    }

    /// Convert pointer X coordinate into a clamped logical width for the Tabs Sidebar.
    pub(super) fn sidebar_width_from_drag(&self, x: f64) -> Option<f32> {
        let r = self.renderer.as_ref()?;
        let (surface_w, _) = r.surface_size();
        let scale = r.metrics().scale.max(1.0);
        let raw_phys = match self.sidebar.position {
            SidebarPosition::Left => x as f32,
            SidebarPosition::Right => surface_w - x as f32,
            SidebarPosition::Hidden => return None,
        };
        Some(crate::layout::clamp_sidebar_width(raw_phys / scale))
    }

    pub(super) fn set_sidebar_width(&mut self, width: f32) -> bool {
        let clamped = crate::layout::clamp_sidebar_width(width);
        if (self.sidebar_width - clamped).abs() < 0.25 {
            return false;
        }
        self.sidebar_width = clamped;
        true
    }

    pub(super) fn sidebar_width(&self) -> f32 {
        self.sidebar_width
    }

    pub(super) fn notify(
        &mut self,
        enabled: bool,
        id: PaneId,
        notice: &Notice,
        tab_title: impl FnOnce() -> String,
    ) {
        self.notifications.show(enabled, id, notice, tab_title);
    }

    pub(super) fn scroll_sidebar(&mut self, ws: &Workspace, x: f64, y: f64, lines: f64) -> bool {
        if !self.sidebar_contains(ws, x, y) {
            return false;
        }
        if let Some(view) = &self.sidebar_view {
            let line_height = self.line_height().unwrap_or(20.0);
            self.sidebar_scroll
                .scroll((-lines * line_height) as f32, view);
        }
        self.request_redraw();
        true
    }

    pub(super) fn start_sidebar_drag(&mut self, tab_id: u64, y: f64) {
        self.sidebar_drag = Some(Drag::new(tab_id, y));
    }

    pub(super) fn cancel_sidebar_drag(&mut self) {
        if self.sidebar_drag.take().is_some() {
            self.request_redraw();
        }
    }

    pub(super) fn update_sidebar_drag(&mut self) {
        if self.sidebar_drag.is_some() {
            self.request_redraw();
        }
    }

    pub(super) fn sidebar_drop(&mut self, ws: &Workspace, pointer: (f64, f64)) -> Option<usize> {
        let drag = self.sidebar_drag.take()?;
        self.request_redraw();
        let view = self.sidebar_view.as_ref()?;
        let area = self.layout(ws.tabs().len())?.sidebar?;
        if !view.matches(area, ws.tabs().len()) || ws.active_tab()?.id != drag.tab_id {
            return None;
        }
        let target = drag.target(view, ws.active(), pointer)?;
        self.reveal_active_tab();
        Some(target)
    }

    pub(super) fn poll_motion(&mut self, now: Instant) -> Option<Instant> {
        if self.motion_frame.is_some_and(|deadline| now >= deadline) {
            self.motion_frame = None;
            self.request_redraw();
        }
        self.motion_frame
    }

    pub(super) fn poll_perf(&mut self, now: Instant) -> Option<Instant> {
        self.perf.as_mut().map(|perf| perf.poll(now))
    }

    /// Ask for one redraw; repeated requests before it happens are merged.
    pub(super) fn request_redraw(&mut self) {
        if self.occluded {
            return;
        }
        if let Some(ref r) = self.renderer {
            if !self.needs_redraw {
                self.needs_redraw = true;
                r.window().request_redraw();
            }
        }
    }

    /// Ask the system for a redraw directly, bypassing the merge.
    pub(super) fn request_redraw_now(&self) {
        if let Some(ref r) = self.renderer {
            r.window().request_redraw();
        }
    }

    pub(super) fn cursor_icon(&self) -> CursorIcon {
        self.cursor_icon
    }

    pub(super) fn set_cursor_icon(&mut self, icon: CursorIcon) {
        if self.cursor_icon != icon {
            self.cursor_icon = icon;
            if let Some(ref r) = self.renderer {
                r.window().set_cursor(icon);
            }
        }
    }

    pub(super) fn set_title(&self, title: &str) {
        if let Some(ref r) = self.renderer {
            r.window().set_title(title);
        }
    }

    pub(super) fn bell(&self) {
        if let Some(ref r) = self.renderer {
            r.window()
                .request_user_attention(Some(UserAttentionType::Informational));
        }
    }

    pub(super) fn set_preedit(&mut self, preedit: Option<(String, Option<(usize, usize)>)>) {
        if let Some(ref mut r) = self.renderer {
            r.set_preedit(preedit);
        }
    }

    pub(super) fn set_command_palette(&mut self, view: Option<(PaletteView, PaletteIcons)>) {
        if let Some(ref mut r) = self.renderer {
            r.set_command_palette(view);
        }
    }

    pub(super) fn set_settings_panel(
        &mut self,
        view: Option<crate::render::scene::settings::SettingsView>,
    ) {
        if let Some(ref mut r) = self.renderer {
            r.set_settings_panel(view);
        }
    }

    pub(super) fn set_memory_panel(
        &mut self,
        view: Option<crate::render::scene::memory::MemoryView>,
    ) {
        if let Some(ref mut r) = self.renderer {
            r.set_memory_panel(view);
        }
    }

    pub(super) fn set_welcome(&mut self, view: Option<crate::render::scene::welcome::WelcomeView>) {
        if let Some(ref mut r) = self.renderer {
            r.set_welcome(view);
        }
    }

    pub(super) fn font_families(&self) -> (Vec<String>, Vec<String>) {
        self.renderer
            .as_ref()
            .map_or_else(|| (Vec::new(), Vec::new()), Renderer::font_families)
    }

    pub(super) fn surface_size(&self) -> Option<(f32, f32)> {
        self.renderer.as_ref().map(Renderer::surface_size)
    }

    /// Show `palette` without changing the config (theme previews). `set_appearance` leaves a
    /// preview alone until the configured palette itself changes.
    pub(super) fn preview_palette(&mut self, palette: crate::color::Palette) {
        if let Some(ref mut r) = self.renderer {
            r.set_palette(palette);
        }
    }

    pub(super) fn palette_rows(&self, max: usize) -> usize {
        self.renderer.as_ref().map_or(max, |r| r.palette_rows(max))
    }

    pub(super) fn palette_hit(&self, x: f64, y: f64) -> crate::render::scene::palette::PaletteHit {
        self.renderer
            .as_ref()
            .map_or(crate::render::scene::palette::PaletteHit::Outside, |r| {
                r.palette_hit(x, y)
            })
    }

    pub(super) fn reveal_active_tab(&mut self) {
        self.sidebar_scroll.reveal_active();
    }

    /// The window has keyboard focus.
    pub(super) fn is_focused(&self) -> bool {
        self.renderer.as_ref().is_some_and(Renderer::is_focused)
    }

    pub(super) fn set_focused(&mut self, focused: bool) {
        if let Some(ref mut r) = self.renderer {
            r.set_focused(focused);
            r.window().request_redraw();
        }
    }

    pub(super) fn resize(&mut self, width: u32, height: u32) {
        if let Some(ref mut r) = self.renderer {
            r.resize(width, height);
        }
    }

    pub(super) fn set_scale_factor(&mut self, scale: f32) {
        if let Some(ref mut r) = self.renderer {
            r.set_scale_factor(scale);
        }
    }

    /// Pane `id` was closed: drop what the renderer cached for it.
    pub(super) fn forget_pane(&mut self, id: PaneId) {
        self.notifications.forget(id);
        self.pane_flash.forget(id);
        if self.block_hover.is_some_and(|h| h.pane == id) {
            self.block_hover = None;
            if let Some(r) = self.renderer.as_mut() {
                r.set_block_hover(None);
            }
        }
        if let Some(r) = self.renderer.as_mut() {
            r.forget_pane(id);
        }
    }

    /// What lies under `(x, y)` in the window.
    pub(super) fn hit_test(&self, ws: &Workspace, x: f64, y: f64) -> Hit {
        let Some(r) = self.renderer.as_ref() else {
            return Hit::Nothing;
        };
        let n = ws.tabs().len();
        let Some(layout) = self.layout(n) else {
            return Hit::Nothing;
        };
        if layout.review.is_some_and(|area| area.contains(x, y))
            || layout.agent_panel.is_some_and(|area| area.contains(x, y))
        {
            // Docked side panels handle their own pointer input.
            return Hit::Nothing;
        }
        if let Some(hit) = TopBarLayout::new_with_agent(
            layout.top_bar,
            r.metrics().scale,
            self.diff(ws),
            self.active_cli.as_deref(),
        )
        .with_language(self.language)
        .hit(x, y)
        {
            return hit;
        }
        if let Some(area) = layout.sidebar.filter(|area| area.contains(x, y)) {
            return self
                .sidebar_view
                .as_ref()
                .filter(|view| view.matches(area, n))
                .and_then(|view| view.pointer_hit(x, y))
                .unwrap_or(Hit::TabBar);
        }
        if let Some(hit) = layout.tab_hit(x, y) {
            return hit;
        }
        if self.pane_headers && layout.content.contains(x, y) {
            for (id, rect) in ws.active_layout(self) {
                if let Some(action) = self.pane_layout(rect).hit(id, x, y) {
                    return Hit::Chrome(action);
                }
            }
        }
        let geometry = HitGeometry {
            tab_bar_height: 0.0,
            tabs: Vec::new(),
            content: layout.content,
            gap: r.divider_gap(),
            slop: (r.metrics().scale * 3.0).max(2.0),
        };
        let zoomed_root = ws.zoomed_pane().map(crate::layout::Node::Leaf);
        let root = zoomed_root
            .as_ref()
            .or_else(|| ws.active_tab().map(|t| &t.root));
        hit_test(&geometry, root, x, y)
    }

    /// The cell of pane `id` (drawn in `rect`) under `(x, y)`, and which side of it.
    pub(super) fn cell_at(
        &self,
        id: PaneId,
        rect: Rect,
        x: f64,
        y: f64,
    ) -> Option<(usize, usize, Side)> {
        let r = self.renderer.as_ref()?;
        Some(r.pixel_to_visual_cell(id, rect, x, y))
    }

    /// Height of a text line in pixels.
    pub(super) fn line_height(&self) -> Option<f64> {
        self.renderer
            .as_ref()
            .map(|r| r.metrics().line_height as f64)
    }

    /// Cell width and height in pixels.
    pub(super) fn cell_size(&self) -> Option<(u16, u16)> {
        let r = self.renderer.as_ref()?;
        let m = r.metrics();
        Some((m.char_width as u16, m.line_height as u16))
    }

    /// Divider width, for dragging dividers.
    pub(super) fn gap(&self) -> f32 {
        self.renderer.as_ref().map_or(1.0, Renderer::divider_gap)
    }

    /// The color OSC 4/10/11/12 asks for: palette entry `index`, or 256 foreground, 257
    /// background, 258 cursor.
    pub(super) fn palette_rgb(&self, index: usize) -> Option<Rgb> {
        let r = self.renderer.as_ref()?;
        let rgba = match index {
            256 => r.palette().foreground,
            257 => r.palette().background,
            258 => r.palette().cursor,
            i if i < 256 => r.palette().resolve(AnsiColor::Indexed(i as u8), false),
            _ => r.palette().foreground,
        };
        let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Some(Rgb {
            r: to8(rgba.r),
            g: to8(rgba.g),
            b: to8(rgba.b),
        })
    }

    /// The drawn cursor blink phase differs from `visible`.
    pub(super) fn blink_differs(&self, visible: bool) -> bool {
        self.renderer
            .as_ref()
            .is_some_and(|r| r.cursor_blink() != visible)
    }
}
