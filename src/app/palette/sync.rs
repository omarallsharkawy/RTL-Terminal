//! Building [`PaletteView`] rows for every [`PaletteMode`] and driving incremental
//! cross-pane `search.all` scanning and notification history recording.

use std::time::{Instant, SystemTime};

use twitty_core::en;
use twitty_core::language::fill;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::super::App;
use super::entries::{
    agent_history_entries_for, launch_agent_entries_for, model_picker_entries_for,
    ssh_palette_entries_for,
};
use crate::layout::PaneId;
use crate::pty::Pty;
use crate::render::icons::Icon;
use crate::render::scene::palette::{PaletteIcons, PaletteItem, PaletteView};
use crate::ui::notifications::palette_item;
use crate::ui::palette::{
    matches, visible_window_in, PaletteCmd, PaletteId, PaletteMode, RENAME_TAB_PLACEHOLDER,
};
use crate::ui::search_all::{
    jump_target as search_target, placeholder, PaneInfo, Query, SearchHit, SLICE,
};
use crate::workflows::trust_confirm_view;

impl App {
    /// Hand the current query and results (or the trust confirmation) to the renderer.
    pub(in super::super) fn sync_palette(&mut self) {
        if let Some(open) = self.palette.as_mut() {
            let ws = &self.ws;
            open.search.retain_open(|id| ws.pane(id).is_some());
        }
        let Some(open) = &self.palette else {
            return;
        };
        if let Some(pending) = &open.pending_trust {
            let view = match open.workflows.project() {
                Some(project) => trust_confirm_view(project, pending.confirm.scroll),
                None => PaletteView::default(),
            };
            self.window
                .set_command_palette(Some((view, PaletteIcons::default())));
            self.window.request_redraw();
            return;
        }
        let state = &open.state;
        let mut icons = PaletteIcons {
            leading: match state.mode {
                PaletteMode::Projects => Icon::Project,
                PaletteMode::LaunchAgent | PaletteMode::ModelPicker | PaletteMode::AgentHistory => {
                    Icon::Agent
                }
                PaletteMode::Ssh => Icon::Terminal,
                PaletteMode::SaveLayout | PaletteMode::OpenLayout | PaletteMode::DeleteLayout => {
                    Icon::Layout
                }
                _ => Icon::Search,
            },
            ..PaletteIcons::default()
        };
        let (rows, placeholder): (Vec<PaletteItem>, _) = match state.mode {
            PaletteMode::Commands => {
                let rows = matches(&open.entries, &state.query)
                    .into_iter()
                    .map(|i| {
                        let entry = &open.entries[i];
                        icons.rows.push(match entry.id {
                            PaletteId::Builtin(name) => Icon::for_command(name),
                            PaletteId::Custom(_) => None,
                        });
                        PaletteItem {
                            title_en: entry.title_en.clone(),
                            title_ar: entry.title_ar.clone(),
                            shortcut: entry.shortcut.clone(),
                            dimmed: false,
                        }
                    })
                    .collect();
                (rows, None)
            }
            PaletteMode::Notifications => {
                let list = self.notification_history.newest_first();
                let now = SystemTime::now();
                let rows = matches(&list, &state.query)
                    .into_iter()
                    .map(|i| palette_item(list[i], self.ws.pane(list[i].pane).is_some(), now))
                    .collect();
                (
                    rows,
                    Some(crate::ui::chrome::t("Filter notifications…").to_string()),
                )
            }
            PaletteMode::RenameTab => (
                vec![PaletteItem::text(
                    en!("Save tab name (blank clears it)"),
                    false,
                )],
                Some(crate::ui::chrome::t(RENAME_TAB_PLACEHOLDER).into()),
            ),
            PaletteMode::CloseOtherPanes => (
                vec![
                    PaletteItem::text(en!("Close other panes"), false),
                    PaletteItem::text(en!("Cancel"), false),
                ],
                Some(crate::ui::chrome::t("Close panes with running programs?").into()),
            ),
            PaletteMode::Search => (
                open.search.rows(&state.query),
                Some(placeholder().to_string()),
            ),
            PaletteMode::Projects => {
                let items = self.projects.items();
                let rows = matches(items, &state.query)
                    .into_iter()
                    .map(|i| items[i].to_palette_item())
                    .collect();
                (rows, Some(crate::projects::projects_placeholder().into()))
            }
            PaletteMode::SaveLayout => {
                let cleaned = crate::layouts::clean_layout_name(&state.query);
                let exists = cleaned
                    .as_deref()
                    .is_some_and(|name| self.layouts.get(name).is_some());
                let item = match cleaned {
                    Some(name) => {
                        let template = if exists {
                            en!("Overwrite layout \"{}\"")
                        } else {
                            en!("Save layout \"{}\"")
                        };
                        let mut item = PaletteItem::text(template, false);
                        item.title_en = fill(&item.title_en, &[&name]);
                        item.title_ar = fill(&item.title_ar, &[&name]);
                        item
                    }
                    None => PaletteItem::text(en!("Type a name for the current tab layout"), false),
                };
                (
                    vec![PaletteItem {
                        dimmed: state.query.trim().is_empty(),
                        ..item
                    }],
                    Some(crate::layouts::save_layout_placeholder().into()),
                )
            }
            PaletteMode::OpenLayout => {
                let list = self.layouts.layouts();
                let rows = matches(list, &state.query)
                    .into_iter()
                    .map(|i| list[i].to_palette_item())
                    .collect();
                (rows, Some(crate::layouts::open_layout_placeholder().into()))
            }
            PaletteMode::DeleteLayout => {
                let list = self.layouts.layouts();
                let rows = matches(list, &state.query)
                    .into_iter()
                    .map(|i| list[i].to_palette_item())
                    .collect();
                (
                    rows,
                    Some(crate::layouts::delete_layout_placeholder().into()),
                )
            }
            PaletteMode::LaunchAgent => {
                let entries = launch_agent_entries_for(&self.agent_panel.state);
                let default_tag = self.window.ui_language().t("Default");
                let rows = matches(&entries, &state.query)
                    .into_iter()
                    .map(|i| {
                        let e = &entries[i];
                        PaletteItem {
                            title_en: e.program.clone(),
                            title_ar: e.program.clone(),
                            shortcut: e.active.then(|| default_tag.to_owned()),
                            dimmed: false,
                        }
                    })
                    .collect();
                (
                    rows,
                    Some(
                        crate::ui::chrome::t("Launch coding agent (Enter: split, Alt+Enter: tab)…")
                            .into(),
                    ),
                )
            }
            PaletteMode::Ssh => {
                let entries = ssh_palette_entries_for(
                    &self.recent_ssh,
                    &self.ssh_hosts,
                    &state.query,
                    self.window.ui_language(),
                );
                let rows = matches(&entries, &state.query)
                    .into_iter()
                    .map(|i| {
                        let e = &entries[i];
                        PaletteItem {
                            title_en: e.title_en.clone(),
                            title_ar: e.title_ar.clone(),
                            shortcut: e.tag.clone(),
                            dimmed: false,
                        }
                    })
                    .collect();
                (
                    rows,
                    Some(
                        crate::ui::chrome::t("Connect via SSH (Enter: tab, Alt+Enter: split)…")
                            .into(),
                    ),
                )
            }
            PaletteMode::ModelPicker => {
                let entries = model_picker_entries_for(
                    &self.config,
                    &self.agent_panel.state.available_clis,
                    &self.agent_panel.models_cache,
                    &state.query,
                    self.window.ui_language(),
                );
                let rows = matches(&entries, &state.query)
                    .into_iter()
                    .map(|i| {
                        let e = &entries[i];
                        PaletteItem {
                            title_en: e.title.clone(),
                            title_ar: e.title.clone(),
                            shortcut: e.tag.clone(),
                            dimmed: false,
                        }
                    })
                    .collect();
                (
                    rows,
                    Some(
                        crate::ui::chrome::t(
                            "Select AI model (or type any model ID and press Enter)…",
                        )
                        .into(),
                    ),
                )
            }
            PaletteMode::AgentHistory => {
                let entries = agent_history_entries_for(&open.journals);
                let rows = matches(&entries, &state.query)
                    .into_iter()
                    .map(|i| {
                        let e = &entries[i];
                        PaletteItem {
                            title_en: e.title.clone(),
                            title_ar: e.title.clone(),
                            shortcut: Some(e.tag.clone()),
                            dimmed: false,
                        }
                    })
                    .collect();
                (
                    rows,
                    Some(
                        crate::ui::chrome::t("Select a past agent session to inspect or continue…")
                            .into(),
                    ),
                )
            }
            PaletteMode::Hints => {
                let rows = matches(&open.hints, &state.query)
                    .into_iter()
                    .map(|i| {
                        let h = &open.hints[i];
                        PaletteItem {
                            title_en: h.value.clone(),
                            title_ar: h.value.clone(),
                            shortcut: Some(h.kind.tag().to_owned()),
                            dimmed: false,
                        }
                    })
                    .collect();
                (
                    rows,
                    Some(
                        crate::ui::chrome::t(
                            "Pick a URL, path, or commit (Enter: copy, Shift+Enter: paste)…",
                        )
                        .into(),
                    ),
                )
            }
            PaletteMode::WorkflowParams => {
                if let Some(pending) = &open.pending_params {
                    let preview = pending.preview(&state.query);
                    let param_name = pending
                        .params
                        .get(pending.step)
                        .map_or("", |p| p.name.as_str());
                    let step_num = (pending.step + 1).to_string();
                    let total_num = pending.params.len().to_string();
                    let prompt = fill(
                        self.window
                            .ui_language()
                            .t("Value for {} ({}/{}) — Enter: next · Alt+Enter: Composer"),
                        &[&param_name, &step_num, &total_num],
                    );
                    let item = PaletteItem {
                        title_en: preview.clone(),
                        title_ar: preview,
                        shortcut: Some(pending.workflow.spec.name.clone()),
                        dimmed: false,
                    };
                    (vec![item], Some(prompt))
                } else {
                    (Vec::new(), None)
                }
            }
        };
        let shown = visible_window_in(rows.len(), state.selected, self.palette_capacity());
        let selected = state.selected.min(rows.len().saturating_sub(1)) - shown.start;
        if !icons.rows.is_empty() {
            icons.rows = icons.rows[shown.clone()].to_vec();
        }
        let mut items: Vec<PaletteItem> = rows[shown].to_vec();
        if items.is_empty() && state.query.is_empty() {
            match state.mode {
                PaletteMode::Notifications => {
                    items.push(PaletteItem::text(en!("No notifications yet"), true))
                }
                PaletteMode::Projects => items.push(if self.projects.is_scanning() {
                    PaletteItem::text(en!("Scanning projects…"), true)
                } else {
                    PaletteItem::text(en!("No projects found"), true)
                }),
                PaletteMode::OpenLayout | PaletteMode::DeleteLayout => {
                    items.push(PaletteItem::text(en!("No saved layouts yet"), true))
                }
                PaletteMode::LaunchAgent => items.push(PaletteItem::text(
                    en!("No coding agents found on PATH"),
                    true,
                )),
                PaletteMode::Ssh => items.push(PaletteItem::text(
                    en!("Type user@host or pick from ~/.ssh/config"),
                    true,
                )),
                PaletteMode::ModelPicker => items.push(if self.is_fetching_active_models() {
                    PaletteItem::text(en!("Fetching live models…"), true)
                } else {
                    PaletteItem::text(
                        en!("No live models returned — type a custom model ID"),
                        true,
                    )
                }),
                PaletteMode::AgentHistory => {
                    items.push(PaletteItem::text(en!("No saved agent sessions yet"), true))
                }
                PaletteMode::Hints => items.push(PaletteItem::text(
                    en!("No URLs, paths, or hashes found on screen"),
                    true,
                )),
                _ => {}
            }
        }
        let view = PaletteView {
            query: state.query.clone(),
            items,
            selected,
            placeholder,
        };
        self.window.set_command_palette(Some((view, icons)));
        self.window.request_redraw();
    }

    // ---- search all terminals ----

    /// A key in search mode: arrows choose, Enter jumps (running a waiting scan first so it
    /// answers the query on screen), typing schedules a new scan.
    pub(super) fn search_all_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        modifiers: ModifiersState,
    ) {
        let pending = self.palette.as_ref().is_some_and(|p| p.search.is_pending());
        if pending && *key == Key::Named(NamedKey::Enter) {
            self.finish_search_all();
        }
        let Some(open) = self.palette.as_mut() else {
            return;
        };
        let before = open.state.query.clone();
        match open
            .state
            .key_list(open.search.hits().len(), key, text, modifiers)
        {
            PaletteCmd::Choose(i) => {
                let hit = open.search.hits().get(i).cloned();
                self.jump_to_hit(hit);
            }
            PaletteCmd::Close => self.close_palette(),
            PaletteCmd::None | PaletteCmd::Run(_) => {
                if open.state.query != before {
                    open.search.query_changed(&open.state.query, Instant::now());
                }
                self.sync_palette();
            }
        }
    }

    /// Start the waiting scan once it is due, then run it a slice at a time (input and
    /// drawing go on in between). Returns when it wants to run again.
    pub(in super::super) fn poll_search_all(&mut self, now: Instant) -> Option<Instant> {
        let search = &self.palette.as_ref()?.search;
        if let Some(due) = search.due() {
            if due > now {
                return Some(due);
            }
            self.start_search_all();
        }
        self.step_search_all(Some(now + SLICE));
        let pending = self.palette.as_ref()?.search.is_pending();
        pending.then(Instant::now)
    }

    /// Start or finish the scan now, in one go (Enter while results are still coming).
    fn finish_search_all(&mut self) {
        if self
            .palette
            .as_ref()
            .is_some_and(|p| p.search.due().is_some())
        {
            self.start_search_all();
        }
        self.step_search_all(None);
    }

    /// Start a scan of every pane of every tab for the palette's query: tabs in order, each
    /// pane's newest lines first.
    fn start_search_all(&mut self) {
        let Some(open) = self.palette.as_ref() else {
            return;
        };
        let Some(query) = Query::new(&open.state.query) else {
            return;
        };
        let mut panes = Vec::new();
        let language = self.window.ui_language();
        for (tab, t) in self.ws.tabs().iter().enumerate() {
            let tab_title = super::super::window::sidebar_title(&self.ws, tab, language);
            let leaves = t.root.leaves();
            let split = leaves.len() > 1;
            for id in leaves {
                let pane_title = self.ws.pane(id).filter(|_| split).and_then(|pane| {
                    let program = pane.pty.as_ref().and_then(Pty::program_name);
                    pane.title.as_deref().or(program).map(str::to_owned)
                });
                panes.push(PaneInfo {
                    pane: id,
                    tab,
                    tab_title: tab_title.clone(),
                    pane_title,
                });
            }
        }
        if let Some(open) = self.palette.as_mut() {
            open.search.start(query, panes);
        }
    }

    /// Run the scan in progress until `deadline` (or to its end) and list what it found.
    fn step_search_all(&mut self, deadline: Option<Instant>) {
        let Some(open) = self.palette.as_mut() else {
            return;
        };
        let Some(job) = open.search.job_mut() else {
            return;
        };
        let ws = &mut self.ws;
        job.run_until(
            |id, step| step(ws.pane_mut(id).map(|p| &mut p.terminal)),
            deadline,
        );
        open.search.update();
        self.sync_palette();
    }

    /// Jump to a search result: its tab and pane, scrolled to its line, which the pane's
    /// scrollback search highlights (its bar stays open: Enter goes on to older matches, Esc
    /// back to the shell). A result whose pane was closed is dropped and the list stays.
    pub(super) fn jump_to_hit(&mut self, hit: Option<SearchHit>) {
        let ws = &self.ws;
        let Some(hit) = hit
            .as_ref()
            .and_then(|h| search_target(h, |id| ws.pane(id).is_some()))
            .cloned()
        else {
            self.sync_palette();
            return;
        };
        self.close_palette();
        if self.focus_pane_by_id(hit.pane).is_err() {
            return;
        }
        self.clear_selection(hit.pane);
        if let Some(pane) = self.ws.pane_mut(hit.pane) {
            let line = &hit.line;
            pane.ui.search_query = Some(line.needle.clone());
            pane.terminal
                .focus_search_at(&line.needle, line.pos, line.row, line.column);
        }
        self.window.request_redraw();
    }

    /// Record a notification from pane `id` in the history; it counts as seen when the user
    /// is looking at that pane already.
    pub(in super::super) fn record_notification(
        &mut self,
        id: PaneId,
        title: Option<&str>,
        body: &str,
    ) {
        let Some(tab) = self.ws.tabs().iter().position(|t| t.root.contains(id)) else {
            return;
        };
        let seen = self.window_focused && self.focused_id() == Some(id);
        let tab_title =
            super::super::window::sidebar_title(&self.ws, tab, self.window.ui_language());
        let recorded =
            self.notification_history
                .push(id, title, body, &tab_title, SystemTime::now(), seen);
        if recorded {
            if self.notification_list_open() {
                self.sync_palette();
            }
            self.window.request_redraw();
        }
    }
}
