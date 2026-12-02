//! Window appearance syncing, focus/zoom/opacity/panel chrome controls, and layout tests.

use std::time::Instant;

use super::super::App;
use super::{Appearance, Window, WINDOW_TITLE};
use crate::layout::PaneId;
use crate::sidebar::Placement;
use crate::ui::motion::ChromeAnimations;
use crate::ui::settings::{clamp_font_size, step_opacity};

impl Window {
    /// Apply how the window looks. Only what differs from what is shown reaches the renderer.
    /// Returns true when the panes must be laid out again (cell size or chrome changed).
    pub(in super::super) fn set_appearance(&mut self, next: Appearance) -> bool {
        let Some(r) = self.renderer.as_mut() else {
            return false;
        };
        let old = self.appearance.take();
        macro_rules! changed {
            ($field:ident) => {
                old.as_ref().is_none_or(|o| o.$field != next.$field)
            };
        }
        let mut layout = false;
        if changed!(palette) {
            r.set_palette(next.palette.clone());
        }
        if changed!(font_family) {
            r.set_font_family(next.font_family.as_deref());
            layout = true;
        }
        if changed!(font_size) {
            r.set_font_size(next.font_size);
            layout = true;
        }
        if changed!(window_padding) || changed!(line_height_scale) {
            r.set_spacing(next.window_padding, next.line_height_scale);
            layout = true;
        }
        if changed!(ui_font_family) {
            r.set_ui_font_family(next.ui_font_family.as_deref());
        }
        if changed!(ui_accent) {
            r.set_ui_accent(next.ui_accent);
        }
        if changed!(opacity) {
            r.set_opacity(next.opacity);
        }
        if changed!(cursor_style) {
            r.set_cursor_style(next.cursor_style.clone());
        }
        if changed!(block_cards) {
            r.set_block_cards(next.block_cards);
        }
        if changed!(font_ligatures) {
            r.set_font_ligatures(next.font_ligatures);
        }
        if changed!(rtl_align) {
            r.set_rtl_align_mode(next.rtl_align);
        }
        if changed!(reduce_motion) {
            r.set_reduce_motion(next.reduce_motion);
            self.motion = ChromeAnimations::new(next.reduce_motion);
        }
        // The sidebar can also be toggled from the chrome, so compare with what is shown.
        if old.is_none() || self.sidebar.position != next.sidebar {
            self.sidebar = Placement::new(next.sidebar);
            layout = true;
        }
        let width = crate::layout::clamp_sidebar_width(next.sidebar_width);
        layout |= self.sidebar_width != width
            || self.top_bar != next.top_bar
            || self.pane_headers != next.pane_headers;
        self.sidebar_width = width;
        self.top_bar = next.top_bar;
        self.pane_headers = next.pane_headers;
        self.appearance = Some(next);
        layout
    }
}

impl App {
    /// The window gained or lost keyboard focus.
    pub(in super::super) fn on_window_focus(&mut self, focused: bool) {
        // The release of a drag that ends outside the window may never arrive.
        if !focused {
            let selecting: Vec<PaneId> = self
                .ws
                .panes()
                .filter(|p| p.ui.selection.selecting)
                .map(|p| p.id)
                .collect();
            for id in selecting {
                self.finish_selection(id);
            }
            self.release_held_buttons();
            self.pointer.cancel();
            self.window.cancel_sidebar_drag();
        }
        self.cursor_blink.set_focused(Instant::now(), focused);
        self.window.set_focused(focused);
        self.window_focused = focused;
        self.window.request_redraw();
        if let Some(id) = self.focused_id() {
            self.report_focus(id, focused);
        }
    }

    pub(in super::super) fn update_preedit(
        &mut self,
        preedit: Option<(String, Option<(usize, usize)>)>,
    ) {
        self.preedit_active = preedit.is_some();
        self.window.set_preedit(preedit);
        self.window.request_redraw();
    }

    /// Zoom by `steps` points.
    pub(in super::super) fn zoom_by(&mut self, steps: i32) {
        let size = self.config.font_size + steps as f32;
        self.update_font_size(size);
    }

    pub(in super::super) fn toggle_sidebar(&mut self) {
        self.reset_pointer_gesture();
        self.config.sidebar = self.window.sidebar.toggle().as_str().to_owned();
        self.schedule_config_save();
        self.apply_layout();
    }

    /// Hide every open side panel (Tabs Sidebar, Agent Panel, Code Review) at once, or restore
    /// the previously open set when all of them are currently hidden.
    pub(in super::super) fn toggle_all_side_panels(&mut self) {
        let sidebar = self.window.sidebar_visible();
        let agent = self.agent_panel.state.is_open();
        let review = self.review.is_open();
        if sidebar || agent || review {
            self.panel_chrome.hidden_panels = Some((sidebar, agent, review));
            if agent {
                self.close_agent_panel();
            }
            if review {
                self.close_review();
            }
            if sidebar {
                self.set_sidebar_shown(false);
            }
        } else {
            let (restore_sidebar, restore_agent, restore_review) = self
                .panel_chrome
                .hidden_panels
                .take()
                .unwrap_or((true, false, false));
            if restore_sidebar {
                self.set_sidebar_shown(true);
            }
            if restore_agent {
                self.toggle_agent_panel();
            } else if restore_review {
                self.toggle_review();
            }
        }
    }

    pub(in super::super) fn set_sidebar_shown(&mut self, visible: bool) {
        if self.window.sidebar_visible() != visible {
            self.toggle_sidebar();
        }
    }

    pub(in super::super) fn update_font_size(&mut self, new_size: f32) {
        let clamped = clamp_font_size(new_size);
        self.config.font_size = clamped;
        // Written once on exit instead of on every zoom step.
        self.persistence.config_dirty = true;
        self.window
            .set_appearance(Appearance::from_config(&self.config));
        self.apply_layout();
    }

    /// Change the background opacity by `steps` wheel notches.
    pub(in super::super) fn step_opacity_by(&mut self, steps: i32) {
        let opacity = step_opacity(self.config.background_opacity, steps);
        self.config.background_opacity = opacity;
        self.persistence.config_dirty = true;
        self.window
            .set_appearance(Appearance::from_config(&self.config));
        self.window.request_redraw();
    }

    /// The window title follows the focused pane.
    pub(in super::super) fn refresh_window_title(&self) {
        let title = self
            .ws
            .focused_title()
            .unwrap_or_else(|| WINDOW_TITLE.to_owned());
        self.window.set_title(&title);
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::layout::{sidebar_layout, SidebarPosition};
    use crate::render::CellMetrics;
    use crate::session::{pane::Pane, workspace::PaneFactory};
    use crate::terminal::Terminal;
    use std::cell::Cell;
    use std::path::PathBuf;

    struct TestGrid {
        sidebar: Placement,
        metrics: CellMetrics,
        sizes: Cell<usize>,
    }

    impl GridGeometry for TestGrid {
        fn content_rect(&self, tabs: usize) -> Rect {
            let size = (800.0, 600.0);
            sidebar_layout(
                self.metrics.content_rect(0, size),
                self.metrics.content_rect(tabs, size),
                self.sidebar.position,
                180.0,
                1.0,
            )
            .0
        }

        fn gap(&self) -> f32 {
            1.0
        }

        fn grid_size(&self, rect: Rect) -> (usize, usize) {
            self.sizes.set(self.sizes.get() + 1);
            self.metrics.grid_size(rect)
        }
    }

    struct TestPanes;

    impl PaneFactory for TestPanes {
        fn spawn(
            &mut self,
            id: PaneId,
            cols: usize,
            rows: usize,
            _: Option<PathBuf>,
        ) -> Option<Pane> {
            Some(Pane::new(
                id,
                Terminal::new(cols, rows, |_| {}),
                None,
                (cols, rows),
            ))
        }
    }

    #[test]
    fn one_layout_pass_per_toggle_resizes_active_and_inactive_tabs() {
        let mut grid = TestGrid {
            sidebar: Placement::new(SidebarPosition::Left),
            metrics: CellMetrics {
                font_size: 14.0,
                scale: 1.0,
                char_width: 10.0,
                line_height: 20.0,
                padding_left: 0.0,
                padding_top: 0.0,
            },
            sizes: Cell::new(0),
        };
        let mut ws = Workspace::new();
        let one = ws.new_tab(&grid, &mut TestPanes).unwrap();
        let two = ws.new_tab(&grid, &mut TestPanes).unwrap();
        for (side, size, origin) in [
            (SidebarPosition::Hidden, (80, 29), (0.0, 20.0)),
            (SidebarPosition::Left, (62, 30), (180.0, 0.0)),
        ] {
            assert_eq!(grid.sidebar.toggle(), side);
            grid.sizes.set(0);
            ws.apply_layout(&grid);
            assert_eq!(grid.sizes.get(), 2);
            assert_eq!(ws.pane(one).unwrap().size, size);
            assert_eq!(ws.pane(two).unwrap().size, size);
            let rect = ws.pane_rect(&grid, two).unwrap();
            assert_eq!((rect.x, rect.y), origin);
        }
    }

    #[test]
    fn closed_window_layout_returns_none_without_panicking() {
        let win = Window::new(None);
        let ws = Workspace::new();
        assert!(win.layout(0).is_none());
        assert!(win.layout(2).is_none());
        assert_eq!(win.content_rect(1), Rect::new(0.0, 0.0, 0.0, 0.0));
        assert!(win.review_rect(&ws).is_none());
        assert!(!win.diff_visible(0));
        assert!(!win.sidebar_shown(&ws));
        assert!(!win.sidebar_contains(&ws, 0.0, 0.0));
        assert_eq!(win.hit_test(&ws, 0.0, 0.0), Hit::Nothing);
    }
}
