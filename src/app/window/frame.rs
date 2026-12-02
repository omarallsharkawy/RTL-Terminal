//! Frame assembly, sidebar entry construction, pane header titles, and `Window::render`.

use std::collections::HashMap;
use std::time::Instant;

use super::super::App;
use super::Window;
use crate::layout::{PaneId, Rect};
use crate::render::scene::window_chrome::{ChromeView, PaneHeaderView};
use crate::render::{PaneFrame, TabLabel};
use crate::session::workspace::Workspace;
use crate::sidebar::{localized_entry_title, pick_tab_agent_status, Entry};
use crate::ui::chrome::{ChromeAction, TopBarLayout, UiLanguage};
use crate::ui::hit::Hit;
use crate::ui::notifications::NotificationHistory;

impl Window {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render(
        &mut self,
        ws: &Workspace,
        panes: &[PaneFrame],
        dividers: &[Rect],
        blink: bool,
        broadcast: bool,
        history: &NotificationHistory,
        pointer: (f64, f64),
        frame_start: Option<Instant>,
    ) {
        let Some(metrics) = self.metrics() else {
            return;
        };
        let Some(layout) = self.layout(ws.tabs().len()) else {
            return;
        };
        let now = Instant::now();
        let ids: Vec<_> = ws.tabs().iter().map(|tab| tab.id).collect();
        self.pane_flash.tick(now);
        self.motion
            .begin_frame(now, ws.active_tab().map(|tab| tab.id), self.chrome_hover);
        self.sidebar_view = layout.sidebar.and_then(|area| {
            let mut entries = sidebar_entries(ws, &self.ports, history, self.language);
            for entry in &mut entries {
                entry.branch = entry.cwd.as_deref().and_then(|p| self.branches.cached(p));
            }
            let scale_bits = metrics.scale.to_bits();
            let cache_hit = self
                .sidebar_cards_cache
                .as_ref()
                .is_some_and(|(bits, cached, _)| *bits == scale_bits && *cached == entries);
            if !cache_hit {
                let directories = entries.iter().filter_map(|e| e.cwd.clone()).collect();
                self.branches.retain(&directories);
                let cards = self.renderer.as_mut()?.sidebar_cards(entries.clone(), area);
                self.sidebar_cards_cache = Some((scale_bits, entries, cards));
            }
            let (_, _, cards) = self.sidebar_cards_cache.as_ref()?;
            let mut view = self.sidebar_scroll.view(
                cards,
                ws.active(),
                area,
                metrics.scale,
                self.sidebar.position,
                self.language,
            );
            self.motion
                .reorder(&mut view, cards, &ids, ws.active(), now);
            view.update_hover(pointer);
            view.drop_target = self
                .sidebar_drag
                .and_then(|drag| drag.target(&view, ws.active(), pointer));
            Some(view)
        });
        if self.sidebar_view.is_none() {
            self.branches.clear();
            self.sidebar_cards_cache = None;
        }
        let hover_tab = match layout.tab_hit(pointer.0, pointer.1) {
            Some(Hit::Tab(i) | Hit::Chrome(ChromeAction::CloseTab(i))) => Some(i),
            _ => None,
        };
        self.motion.apply(
            self.sidebar_view.as_mut(),
            hover_tab,
            &ids,
            now,
            self.occluded,
        );
        let zoomed_id = ws.zoomed_pane();
        let pane_headers = ws
            .active_layout(self)
            .into_iter()
            .filter_map(|(id, rect)| {
                let pane = ws.pane(id)?;
                let layout = self.pane_layout(rect);
                let focused = ws.focused_id() == Some(id);
                let attention = pane.meta.needs_attention() && !(focused && self.is_focused());
                let zoomed = zoomed_id == Some(id);
                let mut flash = self.pane_flash.intensity(id, now);
                if broadcast {
                    flash = flash.max(0.45);
                }
                if layout.header.h == 0.0 && !attention && flash <= 0.0 {
                    return None;
                }
                let (mut title, agent) = pane_header_title(pane);
                if broadcast {
                    title = crate::input::broadcast::format_broadcast_header_title(
                        &title,
                        self.language,
                    );
                }
                Some(PaneHeaderView {
                    id,
                    layout,
                    title,
                    agent,
                    focused,
                    attention,
                    needs_input: pane.meta.waiting_for_input(),
                    zoomed,
                    flash,
                })
            })
            .collect::<Vec<_>>();
        let diff = self.diff(ws);
        let tabs: Vec<_> = (0..layout.tabs.len())
            .map(|i| TabLabel {
                title: ws.tab_title_for_ui(i, self.language),
                active: i == ws.active(),
            })
            .collect();
        let chrome = ChromeView {
            layout: &layout,
            top: TopBarLayout::new_with_agent(
                layout.top_bar,
                metrics.scale,
                diff,
                self.active_cli.as_deref(),
            )
            .with_language(self.language),
            diff,
            unread: history.unseen(),
            sidebar_visible: self.sidebar_view.is_some(),
            agent_open: self.agent_panel_open,
            composer_open: self.composer_open,
            active_cli: self.active_cli.as_deref(),
            hover: self.chrome_hover,
            hover_tab,
            language: self.language,
            panes: &pane_headers,
            tabs: &tabs,
        };
        if let Some(ref mut r) = self.renderer {
            r.set_cursor_blink(blink);
            let motion = self.motion.sample(&ids, broadcast, now);
            let rendered = r.render(
                &chrome,
                &motion,
                panes,
                dividers,
                self.sidebar_view.as_ref(),
                self.perf.as_mut().zip(frame_start),
            );
            self.motion_frame = if self.occluded || self.motion.reduced() {
                None
            } else {
                [
                    r.next_motion_frame(now),
                    self.motion.next_frame(now),
                    self.pane_flash.tick(now),
                ]
                .into_iter()
                .flatten()
                .min()
            };
            if let Err(e) = rendered {
                tracing::error!("render error: {e:?}");
            }
        }
    }
}

fn pane_header_title(pane: &crate::session::pane::Pane) -> (String, bool) {
    let program = pane.pty.as_ref().and_then(|pty| pty.program_name());
    let command = pane
        .meta
        .last_command
        .as_deref()
        .filter(|_| pane.meta.running);
    let agent_name = [
        program,
        command.and_then(|command| command.split_whitespace().next()),
    ]
    .into_iter()
    .flatten()
    .find_map(|command| {
        let name = std::path::Path::new(command).file_stem()?.to_str()?;
        crate::agent::KNOWN_AGENTS
            .iter()
            .copied()
            .find(|agent| name.eq_ignore_ascii_case(agent))
    });
    let title = agent_name
        .or(command)
        .or(pane.title.as_deref())
        .or(program)
        .map(|title| crate::shell_integration::clean_text(title, 256))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| crate::ui::chrome::t("Terminal").to_owned());
    (
        title,
        agent_name.is_some() || pane.meta.agent_status.is_some(),
    )
}

fn sidebar_entries(
    ws: &Workspace,
    ports: &HashMap<PaneId, Vec<u16>>,
    history: &NotificationHistory,
    language: UiLanguage,
) -> Vec<Entry> {
    let history = history.newest_first();
    ws.tabs()
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let focused = ws.pane(tab.focused);
            let panes = tab.root.leaves();
            let mut tab_ports: Vec<u16> = panes
                .iter()
                .filter_map(|id| ports.get(id))
                .flatten()
                .copied()
                .collect();
            tab_ports.sort_unstable();
            tab_ports.dedup();
            let pending = panes
                .iter()
                .filter_map(|&id| Some((id, ws.pane(id)?.meta.attention.as_ref()?)));
            let focused_status = focused.and_then(|p| p.meta.agent_status.as_ref());
            let other_statuses = panes
                .iter()
                .copied()
                .filter(|&id| id != tab.focused)
                .filter_map(|id| ws.pane(id)?.meta.agent_status.as_ref());
            let agent_status = pick_tab_agent_status(focused_status, other_statuses);
            let remote = sidebar_remote(ws, tab);
            let mut entry = Entry::new(
                &localized_sidebar_title(ws, index, language),
                focused
                    .filter(|_| remote.is_none())
                    .and_then(|p| p.meta.cwd.as_deref()),
                focused.is_some_and(|p| p.meta.running),
                focused.and_then(|p| p.meta.last_exit),
                [],
            )
            .with_ports(tab_ports)
            .with_agent_status(agent_status)
            .with_color(tab.color)
            .with_notification_history(&panes, &history, pending);
            entry.remote_state = remote.map(|remote| remote.state);
            entry.last_command = focused
                .and_then(|p| p.meta.last_command.as_deref())
                .filter(|command| !command.trim().is_empty())
                .map(str::to_owned);
            entry
        })
        .collect()
}

pub(in super::super) fn sidebar_title(
    ws: &Workspace,
    index: usize,
    language: UiLanguage,
) -> String {
    localized_sidebar_title(ws, index, language)
}

fn localized_sidebar_title(ws: &Workspace, index: usize, language: UiLanguage) -> String {
    let tab = ws.tabs().get(index);
    if let Some(custom) = tab
        .and_then(|t| t.title.as_deref())
        .map(|s| crate::shell_integration::clean_text(s, 256))
        .filter(|s| !s.is_empty())
    {
        return custom;
    }
    if let Some(remote) = tab.and_then(|tab| sidebar_remote(ws, tab)) {
        return crate::shell_integration::clean_text(remote.target.destination(), 256);
    }
    let pane = tab.and_then(|tab| ws.pane(tab.focused));
    localized_entry_title(
        pane.and_then(|p| p.title.as_deref()),
        pane.and_then(|p| p.pty.as_ref()?.program_name()),
        index,
        language,
    )
}

pub(super) fn sidebar_remote<'a>(
    ws: &'a Workspace,
    tab: &crate::session::workspace::Tab,
) -> Option<&'a crate::remote::RemotePane> {
    std::iter::once(tab.focused)
        .chain(tab.root.leaves())
        .find_map(|id| ws.pane(id)?.remote.as_ref())
}

impl App {
    /// Draw the active tab.
    pub(in super::super) fn redraw(&mut self) {
        self.window.needs_redraw = false;
        if self.window.is_occluded() {
            return;
        }
        let frame_start = self.window.perf.as_ref().map(|_| Instant::now());
        if self.modifiers.control_key() && !self.any_modal_open() {
            self.refresh_pointer_hover();
        }
        // A notification counts as seen once its pane is on screen, focused, in a focused window.
        if self.window_focused {
            if let Some(pane) = self.focused_id().and_then(|id| self.ws.pane_mut(id)) {
                pane.meta.attention = None;
                pane.meta.mark_agent_input_seen();
                self.notification_history.mark_seen(pane.id);
            }
        }
        self.sync_port_watch();
        self.sync_branch_watch();
        let now = Instant::now();
        let views = crate::render::OverlayViews {
            review: self.review_view(),
            agent_panel: self.agent_panel_view(),
            composer: self.composer_view(),
            block_ai: self.block_ai_view(),
            ai_consent: self.ai_consent_view(),
            context_menu: self.context_menu.as_ref().map(|h| h.menu.clone()),
            toasts: self.toasts.visible(),
            tooltip: self.sync_tooltip(now),
        };
        let top_agent_label = self.agent_panel.state.active_cli.as_deref().map(|base| {
            if !self.agent_panel.state.is_open() {
                if self.agent_panel.state.needs_input() {
                    format!("\x02{base}")
                } else if self.agent_panel.state.is_running() || self.agent_panel.has_running_cmd()
                {
                    format!("\x01{base}")
                } else {
                    base.to_owned()
                }
            } else {
                base.to_owned()
            }
        });
        self.window
            .set_top_bar_status(views.composer.is_some(), top_agent_label.as_deref());
        self.window.set_overlays(views);
        let (panes, dividers, images) = self.frame();
        self.window.set_pane_images(images);
        let visible = self.cursor_blink.visible();
        let broadcast = self.active_tab_broadcast();
        self.window.render(
            &self.ws,
            &panes,
            &dividers,
            visible,
            broadcast,
            &self.notification_history,
            if self.pointer.capture.is_none() && self.pointer.drag.is_none() {
                self.pointer.pos
            } else {
                (f64::NEG_INFINITY, f64::NEG_INFINITY)
            },
            frame_start,
        );
    }

    /// Snapshot everything the renderer draws for the active tab.
    fn frame(&self) -> (Vec<PaneFrame>, Vec<Rect>, Vec<twitty_render::ImageDraw>) {
        let Some(r) = self.window.grid() else {
            return (Vec::new(), Vec::new(), Vec::new());
        };
        let focused = self.focused_id();
        let broadcast_status = self.active_tab_broadcast() && !self.window.pane_headers_enabled();
        let metrics = self.window.metrics();
        let mut images = Vec::new();
        let panes = self
            .ws
            .active_layout(r)
            .into_iter()
            .filter_map(|(id, rect)| {
                let pane = self.ws.pane(id)?;
                let grid_rect = self.window.pane_layout(rect).grid;
                if let Some(m) = metrics {
                    for vis in pane.terminal.visible_images() {
                        let x = grid_rect.x + vis.col as f32 * m.char_width;
                        let y = grid_rect.y + vis.row as f32 * m.line_height;
                        let w = vis
                            .cols
                            .map(|c| c as f32 * m.char_width)
                            .unwrap_or(vis.image.width as f32);
                        let h = vis
                            .rows
                            .map(|r| r as f32 * m.line_height)
                            .unwrap_or(vis.image.height as f32);
                        images.push(twitty_render::ImageDraw {
                            id: vis.image.id,
                            width: vis.image.width,
                            height: vis.image.height,
                            rgba: vis.image.rgba,
                            rect: Rect::new(x, y, w, h),
                            clip: grid_rect,
                        });
                    }
                }
                let (lines, cursor) = pane.terminal.snapshot();
                let status = pane
                    .ui
                    .search_query
                    .as_deref()
                    .map(|q| self.search_bar_text(id, q))
                    .or_else(|| pane.ui.hover_target.as_ref().map(|t| format!("→ {t}")))
                    .or_else(|| {
                        (broadcast_status && focused == Some(id))
                            .then(|| crate::input::broadcast::broadcast_status_text().to_owned())
                    });
                Some(PaneFrame {
                    id,
                    rect: grid_rect,
                    lines,
                    cursor,
                    focused: focused == Some(id),
                    status,
                    blocks: pane.blocks.decor(&pane.terminal),
                })
            })
            .collect();
        let dividers = self
            .ws
            .active_dividers(r)
            .into_iter()
            .map(|d| d.rect)
            .collect();
        (panes, dividers, images)
    }
}
