//! The command palette: opening it, acting on chosen rows, workflow execution,
//! Agent session history restoration, keyboard URL/path hints, scrollback pager, and toasts.
//!
//! Submodules:
//! - [`entries`]: searchable row adapters for LaunchAgent, SSH, ModelPicker, and AgentHistory.
//! - [`sync`]: building [`PaletteView`] rows and driving incremental cross-pane `search.all`.
//! - [`input`]: keyboard, IME, wheel, and mouse press handling while the palette is open.

mod entries;
mod input;
mod sync;

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use crate::vt::TermMode;
use twitty_ai::engine::{list_recent_journals, load_journal_records, EngineConfig, JournalSummary};
use twitty_core::language::fill;

use super::App;
use crate::commands;
use crate::layout::{PaneId, SplitDir};
use crate::pty::{Pty, SpawnOptions};
use crate::session::workspace::CloseOthers;
use crate::ui::hints::{extract_hints, TerminalHint};
use crate::ui::palette::{PaletteEntry, PaletteId, PaletteMode, PaletteState};
use crate::ui::search_all::SearchAll;
use crate::workflows::{
    encode_insert, resolve_run_cwd, run_shell_argv, CommandMode, TrustConfirmState, TrustStore,
    Workflow, WorkflowSet,
};

static PAGER_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) struct OpenPalette {
    pub(super) state: PaletteState,
    /// Custom commands found when the palette opened (commands mode).
    pub(super) workflows: WorkflowSet,
    /// Built-in and custom commands, in palette order.
    pub(super) entries: Vec<PaletteEntry>,
    pub(super) pending_trust: Option<PendingTrust>,
    pub(super) pending_params: Option<PendingWorkflowParams>,
    pub(super) close_others: Option<CloseOthers>,
    pub(super) rename_tab: Option<u64>,
    /// Results of searching every pane (search mode).
    pub(super) search: SearchAll,
    /// Persisted Agent session journals loaded when `PaletteMode::AgentHistory` opens.
    pub(super) journals: Vec<JournalSummary>,
    /// Extracted URL/path/address/commit hints when `PaletteMode::Hints` opens.
    pub(super) hints: Vec<TerminalHint>,
    /// Accumulated fractional wheel deltas for smooth mouse/trackpad scrolling.
    pub(super) scroll_steps: crate::input::mouse::StepAccumulator,
}

pub(super) struct PendingTrust {
    pub(super) workflow_index: usize,
    pub(super) confirm: TrustConfirmState,
}

pub(super) struct PendingWorkflowParams {
    pub(super) workflow: Workflow,
    pub(super) params: Vec<crate::workflows::WorkflowParam>,
    pub(super) values: Vec<String>,
    pub(super) step: usize,
}

impl PendingWorkflowParams {
    pub(super) fn preview(&self, current_query: &str) -> String {
        let pairs: Vec<(&str, &str)> = self
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let val = if i == self.step {
                    current_query
                } else {
                    self.values.get(i).map_or("", String::as_str)
                };
                (p.name.as_str(), val)
            })
            .collect();
        crate::workflows::substitute_workflow_params(&self.workflow.spec.command, &pairs)
    }
}

impl App {
    pub(super) fn palette_open(&self) -> bool {
        self.palette.is_some()
    }

    /// Working directory of pane `id`: the shell's own first, else OSC 7.
    pub(super) fn pane_cwd(&self, id: PaneId) -> Option<PathBuf> {
        let pane = self.ws.pane(id)?;
        if pane.remote.is_some() {
            return None;
        }
        pane.pty
            .as_ref()
            .and_then(Pty::cwd)
            .or_else(|| pane.meta.cwd.clone())
    }

    /// Open the palette listing `mode` (a no-op when it already does, so `command.run
    /// palette.open` never closes it).
    pub(super) fn open_palette(&mut self, mode: PaletteMode) {
        if self.palette.as_ref().is_some_and(|p| p.state.mode == mode) {
            return;
        }
        self.close_settings();
        self.close_welcome();
        self.close_memory();
        self.close_context_menu();
        self.reset_pointer_gesture();
        let (workflows, entries) = if mode == PaletteMode::Commands {
            let cwd = self.focused_id().and_then(|id| self.pane_cwd(id));
            let workflows = self.cached_workflows(cwd.as_deref());
            let entries = workflows.palette_entries_with(&self.keybindings);
            self.request_workflows_load(cwd);
            (workflows, entries)
        } else {
            (WorkflowSet::default(), Vec::new())
        };
        let journals = if mode == PaletteMode::AgentHistory {
            let dir = EngineConfig::default().journal_dir;
            list_recent_journals(&dir, 40)
        } else {
            Vec::new()
        };
        let hints = if mode == PaletteMode::Hints {
            self.focused_id()
                .and_then(|id| self.ws.pane(id))
                .map(|p| extract_hints(&p.terminal.recent_lines(300), 80))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if mode == PaletteMode::Projects {
            self.start_project_scan();
        } else if mode == PaletteMode::LaunchAgent {
            self.sync_agent_panel_active_cli();
            self.spawn_cli_agents_probe();
        } else if mode == PaletteMode::Ssh {
            self.spawn_ssh_hosts_load();
        } else if mode == PaletteMode::ModelPicker {
            self.spawn_ai_models_discovery(false);
        } else if matches!(
            mode,
            PaletteMode::SaveLayout | PaletteMode::OpenLayout | PaletteMode::DeleteLayout
        ) {
            self.reload_layouts();
        }
        self.palette = Some(OpenPalette {
            state: PaletteState {
                mode,
                ..PaletteState::default()
            },
            workflows,
            entries,
            pending_trust: None,
            pending_params: None,
            close_others: None,
            rename_tab: self
                .ws
                .active_tab()
                .map(|tab| tab.id)
                .filter(|_| mode == PaletteMode::RenameTab),
            search: SearchAll::default(),
            journals,
            hints,
            scroll_steps: Default::default(),
        });
        self.sync_palette();
    }

    /// Refresh open Command Palette entries when off-thread project workflows finish loading.
    pub(super) fn on_palette_workflows_loaded(&mut self, workflows: WorkflowSet) {
        if let Some(open) = self.palette.as_mut() {
            if open.state.mode == PaletteMode::Commands {
                open.entries = workflows.palette_entries_with(&self.keybindings);
                open.workflows = workflows;
                self.sync_palette();
            }
        }
    }

    pub(super) fn open_close_others_confirmation(&mut self, plan: CloseOthers) {
        self.open_palette(PaletteMode::CloseOtherPanes);
        if let Some(open) = self.palette.as_mut() {
            open.close_others = Some(plan);
        }
        self.sync_palette();
    }

    /// The palette's own shortcuts: open `mode`, or close the palette when it already lists it.
    pub(super) fn toggle_palette_mode(&mut self, mode: PaletteMode) {
        if self.palette.as_ref().is_some_and(|p| p.state.mode == mode) {
            self.close_palette();
        } else {
            self.open_palette(mode);
        }
    }

    pub(super) fn close_palette(&mut self) {
        if self.palette.take().is_some() {
            self.window.set_command_palette(None);
            self.refresh_pointer_hover();
            self.window.request_redraw();
        }
    }

    /// The notification list is on screen (it is refreshed when a notification arrives).
    pub(super) fn notification_list_open(&self) -> bool {
        self.palette
            .as_ref()
            .is_some_and(|p| p.state.mode == PaletteMode::Notifications)
    }

    /// The project switcher is on screen (refreshed when the background scan finishes).
    pub(super) fn projects_palette_open(&self) -> bool {
        self.palette
            .as_ref()
            .is_some_and(|p| p.state.mode == PaletteMode::Projects)
    }

    /// The coding-agent launcher is on screen (refreshed when the background PATH probe finishes).
    pub(super) fn launch_agent_palette_open(&self) -> bool {
        self.palette
            .as_ref()
            .is_some_and(|p| p.state.mode == PaletteMode::LaunchAgent)
    }

    /// The SSH connection palette is on screen (refreshed when `~/.ssh/config` finishes loading).
    pub(super) fn ssh_palette_open(&self) -> bool {
        self.palette
            .as_ref()
            .is_some_and(|p| p.state.mode == PaletteMode::Ssh)
    }

    /// The live AI model picker palette is on screen (refreshed when model discovery completes).
    pub(super) fn model_picker_palette_open(&self) -> bool {
        self.palette
            .as_ref()
            .is_some_and(|p| p.state.mode == PaletteMode::ModelPicker)
    }

    pub(super) fn palette_capacity(&self) -> usize {
        self.window.palette_rows(crate::ui::palette::MAX_RESULTS)
    }

    pub(super) fn save_tab_title(&mut self, title: Option<String>) {
        let tab = self.palette.as_ref().and_then(|open| open.rename_tab);
        self.close_palette();
        if let Some(index) = tab.and_then(|id| self.ws.tab_index_by_id(id)) {
            self.ws.rename_tab(index, title);
            self.refresh_window_title();
        }
    }

    pub(super) fn confirm_close_others(&mut self) {
        let plan = self
            .palette
            .as_mut()
            .and_then(|open| open.close_others.take());
        self.close_palette();
        if let Some(plan) = plan {
            self.close_other_panes(plan, true);
        }
    }

    /// Load a persisted `.jsonl` Agent session into the Agent side panel (opening it if hidden).
    pub(super) fn restore_agent_journal(&mut self, path: PathBuf) {
        let Ok(records) = load_journal_records(&path) else {
            self.toast(
                crate::ui::toast::ToastKind::Error,
                self.window.ui_language().t("Could not load agent session"),
            );
            return;
        };
        if !self.agent_panel.state.is_open() {
            self.toggle_agent_panel();
        }
        self.agent_panel.state.load_journal_session(&records);
        self.sync_agent_needs_input();
        self.toast(
            crate::ui::toast::ToastKind::Info,
            self.window.ui_language().t("Restored agent session"),
        );
        self.window.request_redraw();
    }

    /// Act on a chosen terminal hint: copy to clipboard (or paste into the focused pane on Shift).
    pub(super) fn activate_terminal_hint(&mut self, hint: TerminalHint, paste_to_pane: bool) {
        if paste_to_pane {
            if let Some(id) = self.focused_id() {
                let bracketed = self.mode_of(id).contains(TermMode::BRACKETED_PASTE);
                let bytes = encode_insert(&hint.value, bracketed);
                self.send_input(id, &bytes);
                self.cursor_blink.reset(Instant::now());
            }
            return;
        }
        self.clipboard.set_text(hint.value.clone());
        let preview: String = hint.value.chars().take(64).collect();
        let msg = fill(self.window.ui_language().t("Copied: {}"), &[&preview]);
        self.toast(crate::ui::toast::ToastKind::Info, &msg);
    }

    /// Dump the focused pane's scrollback into a private temporary file and view it in `$PAGER`.
    pub(super) fn open_scrollback_in_pager(&mut self, id: PaneId) {
        let max_lines = self.config.scrollback_lines.max(10_000);
        let text = self
            .ws
            .pane(id)
            .map(|p| p.terminal.recent_lines(max_lines))
            .unwrap_or_default();
        if text.trim().is_empty() {
            self.toast(
                crate::ui::toast::ToastKind::Info,
                self.window
                    .ui_language()
                    .t("No scrollback to open in pager"),
            );
            return;
        }
        let seq = PAGER_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "twitty-scrollback-{}-{seq}.txt",
            std::process::id()
        ));
        let write_result = write_private_temp_file(&path, text.as_bytes());
        if write_result.is_err() {
            self.toast(
                crate::ui::toast::ToastKind::Error,
                self.window
                    .ui_language()
                    .t("Could not open scrollback in pager"),
            );
            return;
        }
        let mut argv = pager_argv();
        argv.push(path.to_string_lossy().into_owned());
        let options = SpawnOptions {
            cwd: self.pane_cwd(id),
            command: argv,
            env: Vec::new(),
            shell: false,
        };
        let spawned = if self.can_split_focused(SplitDir::Horizontal) {
            self.split_focused_with(SplitDir::Horizontal, options).ok()
        } else if self.can_split_focused(SplitDir::Vertical) {
            self.split_focused_with(SplitDir::Vertical, options).ok()
        } else {
            self.new_tab_with(options)
        };
        if let Some(new_id) = spawned {
            if let Some(pane) = self.ws.pane_mut(new_id) {
                pane.title = Some("Scrollback".to_owned());
            }
        } else {
            let _ = std::fs::remove_file(&path);
            self.toast(
                crate::ui::toast::ToastKind::Error,
                self.window
                    .ui_language()
                    .t("Could not open scrollback in pager"),
            );
        }
    }

    /// Run the chosen command palette entry. Returns true when the window should close.
    pub(super) fn activate_palette_id(&mut self, id: PaletteId) -> bool {
        match id {
            PaletteId::Builtin(name) => {
                self.close_palette();
                // Choosing "palette.open" from the palette just closes it.
                name != "palette.open" && self.run_command(name)
            }
            PaletteId::Custom(index) => {
                let Some(open) = self.palette.as_mut() else {
                    return false;
                };
                let Some(workflow) = open.workflows.get(index).cloned() else {
                    self.close_palette();
                    return false;
                };
                if !workflow.trusted {
                    open.pending_trust = Some(PendingTrust {
                        workflow_index: index,
                        confirm: TrustConfirmState::default(),
                    });
                    self.sync_palette();
                    return false;
                }
                self.activate_trusted_workflow(workflow);
                false
            }
        }
    }

    pub(super) fn activate_trusted_workflow(&mut self, workflow: Workflow) {
        let params = crate::workflows::extract_workflow_params(&workflow.spec.command);
        if !params.is_empty() {
            let values: Vec<String> = params
                .iter()
                .map(|p| p.default.clone().unwrap_or_default())
                .collect();
            let initial_query = values.first().cloned().unwrap_or_default();
            if let Some(open) = self.palette.as_mut() {
                open.pending_trust = None;
                open.state.mode = PaletteMode::WorkflowParams;
                open.state.query = initial_query;
                open.state.selected = 0;
                open.pending_params = Some(PendingWorkflowParams {
                    workflow,
                    params,
                    values,
                    step: 0,
                });
                self.sync_palette();
                return;
            }
        }
        self.close_palette();
        if let Some(pane_id) = self.focused_id() {
            if let Err(err) = self.run_workflow(pane_id, &workflow) {
                self.show_pane_warning(pane_id, &err);
            }
        }
    }

    pub(super) fn advance_workflow_params(&mut self, open_in_composer: bool) {
        let finished = {
            let Some(open) = self.palette.as_mut() else {
                return;
            };
            let Some(pending) = open.pending_params.as_mut() else {
                self.close_palette();
                return;
            };
            if let Some(slot) = pending.values.get_mut(pending.step) {
                *slot = open.state.query.clone();
            }
            if !open_in_composer && pending.step + 1 < pending.params.len() {
                pending.step += 1;
                open.state.query = pending
                    .values
                    .get(pending.step)
                    .cloned()
                    .unwrap_or_default();
                None
            } else {
                let resolved_cmd = pending.preview(&open.state.query);
                let mut wf = pending.workflow.clone();
                wf.spec.command = resolved_cmd;
                Some(wf)
            }
        };
        let Some(workflow) = finished else {
            self.sync_palette();
            return;
        };
        self.close_palette();
        if open_in_composer {
            self.open_composer_with_command(&workflow.spec.command);
        } else if let Some(pane_id) = self.focused_id() {
            if let Err(err) = self.run_workflow(pane_id, &workflow) {
                self.show_pane_warning(pane_id, &err);
            }
        }
    }

    /// Trust the project file shown in the confirmation (keyed by directory and the hash of the
    /// content that was read and shown) and run the chosen command.
    pub(super) fn confirm_pending_trust(&mut self) {
        let Some((project, mut workflow)) = self.palette.as_ref().and_then(|open| {
            let pending = open.pending_trust.as_ref()?;
            let project = open.workflows.project()?.clone();
            let workflow = open.workflows.get(pending.workflow_index)?.clone();
            Some((project, workflow))
        }) else {
            self.close_palette();
            return;
        };

        let mut store = TrustStore::load_default();
        store.trust(&project.root, &project.sha256);
        if let Err(err) = store.save_default() {
            self.close_palette();
            if let Some(pane_id) = self.focused_id() {
                self.show_pane_warning(
                    pane_id,
                    &format!(
                        "{}: {err}",
                        crate::ui::chrome::t("Could not save the trust list")
                    ),
                );
            }
            return;
        }
        workflow.trusted = true;
        self.activate_trusted_workflow(workflow);
    }

    pub(super) fn jump_or_stay(&mut self, target: Option<PaneId>) {
        match target {
            Some(id) => {
                self.close_palette();
                self.jump_to_notification(id);
            }
            // A closed pane: nothing to jump to, the list stays open.
            None => self.sync_palette(),
        }
    }

    /// Run a built-in command by its stable name on the focused pane. Returns true when the
    /// window should close.
    pub(super) fn run_command(&mut self, name: &str) -> bool {
        match (commands::action(name), self.focused_id()) {
            (Some(action), Some(id)) => self.run_action(id, action),
            _ => false,
        }
    }

    /// Run a trusted custom workflow command on pane `id`.
    pub(super) fn run_workflow(&mut self, id: PaneId, workflow: &Workflow) -> Result<(), String> {
        if !workflow.trusted {
            return Err(format!(
                "{} {:?}",
                crate::ui::chrome::t("Refusing to run an untrusted project command:"),
                workflow.spec.name
            ));
        }
        match workflow.spec.mode {
            CommandMode::Insert => {
                let bracketed = self.mode_of(id).contains(TermMode::BRACKETED_PASTE);
                let bytes = encode_insert(&workflow.spec.command, bracketed);
                self.send_input(id, &bytes);
                self.cursor_blink.reset(Instant::now());
                Ok(())
            }
            CommandMode::Run => {
                let pane_cwd = self.pane_cwd(id);
                let cwd = resolve_run_cwd(workflow, pane_cwd.as_deref())?;
                let options = SpawnOptions {
                    cwd,
                    command: run_shell_argv(&workflow.spec.command),
                    env: Vec::new(),
                    shell: false,
                };
                let spawned = if self.can_split_focused(SplitDir::Horizontal) {
                    self.split_focused_with(SplitDir::Horizontal, options).ok()
                } else if self.can_split_focused(SplitDir::Vertical) {
                    self.split_focused_with(SplitDir::Vertical, options).ok()
                } else {
                    self.new_tab_with(options)
                };
                if spawned.is_none() {
                    return Err(crate::ui::chrome::t("failed to start custom command").into());
                }
                Ok(())
            }
        }
    }

    /// Tell the user something went wrong while acting on pane `id`, as a notice over the
    /// window (not text printed into the terminal).
    pub(super) fn show_pane_warning(&mut self, _id: PaneId, message: &str) {
        self.toast(crate::ui::toast::ToastKind::Error, message);
    }

    /// Float a short notice over the window.
    pub(super) fn toast(&mut self, kind: crate::ui::toast::ToastKind, text: &str) {
        self.toasts.push(kind, text, Instant::now());
        self.window.request_redraw();
    }

    /// Drop expired notices; returns when the next one expires.
    pub(super) fn poll_toasts(&mut self, now: Instant) -> Option<Instant> {
        if self.toasts.prune(now) {
            self.window.request_redraw();
        }
        self.toasts.next_deadline()
    }
}

fn write_private_temp_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)
}

fn pager_argv() -> Vec<String> {
    if let Ok(env_pager) = std::env::var("PAGER") {
        let parts: Vec<String> = env_pager
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if !parts.is_empty() {
            return parts;
        }
    }
    #[cfg(unix)]
    {
        vec!["less".to_owned(), "-R".to_owned(), "+G".to_owned()]
    }
    #[cfg(not(unix))]
    {
        vec!["more".to_owned()]
    }
}

/// Sanitize a user-facing pane warning (which may embed paths or config values) so it cannot
/// inject terminal control sequences.
pub fn format_pane_warning(message: &str) -> Option<String> {
    let clean = crate::shell_integration::clean_text(message, 512);
    (!clean.is_empty()).then(|| format!("\r\n\x1b[33mTwitty: {clean}\x1b[0m\r\n"))
}
