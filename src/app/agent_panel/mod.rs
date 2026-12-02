//! App hooks for the Twitty Agent side panel (`docs/design/AGENT.md` §1):
//! opening/closing (`agent.panel`, `Ctrl+Shift+.`), mutual exclusion with Code review,
//! draggable divider resizing, lazy engine spawning over `AgentHandle` channels, and
//! `"Needs input"` status syncing on pane headers & sidebar cards.
//!
//! Submodules:
//! - [`models`]: background CLI detection, live model catalog discovery, provider/model selectors.
//! - [`input`]: keyboard, IME, pointer, wheel, and [`AgentPanelAction`] dispatch.
//! - [`runner`]: live terminal/SSH command execution, POSIX exit-code sentinel polling, and Ctrl+C cancel.

mod input;
mod models;
mod runner;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Instant;

use twitty_ai::context::{AssembleInput, SelectedBlock, DEFAULT_BUDGET_TOKENS};
use twitty_ai::engine::model::{AgentCommand, AgentEvent, AgentHandle, ContextBundle, SessionId};
use twitty_ai::engine::{EngineConfig, ModelCatalogCache};
use twitty_store::SecretStore;

use super::event::AppEvent;
use super::App;
use crate::layout::PaneId;
use crate::ui::agent_panel::{
    AgentEngineSpawner, AgentPanelLayout, AgentPanelState, AgentPanelView,
};
use runner::RunningAgentCommand;

/// The real engine (`twitty_ai::engine`), with API keys read from the system keyring.
struct BuiltInEngine;

impl AgentEngineSpawner for BuiltInEngine {
    fn spawn(&self, config: EngineConfig) -> Result<AgentHandle, String> {
        let secrets = Arc::new(twitty_store::SystemSecretStore::new());
        Ok(twitty_ai::engine::spawn(config, secrets))
    }
}

/// Window-wide Agent panel host owned by `App`.
pub(super) struct AgentPanelHost {
    pub state: AgentPanelState,
    spawner: Box<dyn AgentEngineSpawner>,
    cmd_tx: Option<mpsc::Sender<AgentCommand>>,
    engine_starting: bool,
    engine_generation: u64,
    pending_cmds: Vec<AgentCommand>,
    running_cmd: Option<RunningAgentCommand>,
    waiting_status_pane: Option<PaneId>,
    dragging_divider: bool,
    context_generation: u64,
    /// Disk-cached + live-fetched AI model catalogs keyed by provider (`cli:agy`, `openai`, …).
    pub(super) models_cache: ModelCatalogCache,
    /// Provider keys currently being probed in the background.
    models_fetching: HashSet<String>,
}

impl Default for AgentPanelHost {
    fn default() -> Self {
        Self::with_spawner(Box::new(BuiltInEngine))
    }
}

impl AgentPanelHost {
    pub fn with_spawner(spawner: Box<dyn AgentEngineSpawner>) -> Self {
        Self {
            state: AgentPanelState::new(),
            spawner,
            cmd_tx: None,
            engine_starting: false,
            engine_generation: 0,
            pending_cmds: Vec::new(),
            running_cmd: None,
            waiting_status_pane: None,
            dragging_divider: false,
            context_generation: 0,
            models_cache: ModelCatalogCache::load_default(),
            models_fetching: HashSet::new(),
        }
    }

    pub fn has_running_cmd(&self) -> bool {
        self.running_cmd.is_some()
    }
}

impl App {
    /// `agent.panel` (`Ctrl+Shift+.`): toggle the docked Agent side panel.
    /// Review and Agent never show at once: opening one closes the other.
    pub(super) fn toggle_agent_panel(&mut self) {
        if self.agent_panel.state.is_open() {
            self.close_agent_panel();
            return;
        }
        if self.review.is_open() {
            self.close_review();
        }
        self.reset_pointer_gesture();
        if let Some(id) = self.focused_id() {
            if let Some(ssh_label) = self.pane_ssh_label(id) {
                self.agent_panel.state.project_name = ssh_label;
                self.agent_panel.state.cwd = PathBuf::new();
            } else if let Some(cwd) = self.pane_cwd(id) {
                self.agent_panel.state.set_project_context(cwd);
            }
        }
        self.agent_panel.state.language = self.window.ui_language();
        self.sync_agent_panel_active_cli();
        if self.agent_panel.state.available_clis.is_empty() {
            self.spawn_cli_agents_probe();
        }
        self.agent_panel.state.open();
        let dock_left = self
            .agent_panel
            .state
            .side
            .is_left(self.window.ui_language());
        self.window
            .set_agent_panel_open(true, self.agent_panel.state.custom_width, dock_left);
        self.apply_layout();
        self.refresh_agent_context();
        self.sync_agent_needs_input();
        self.cursor_blink.reset(Instant::now());
        self.window.request_redraw();
    }

    /// Open Twitty's built-in Agent panel (closing Review if open) and pre-fill the composer with
    /// `draft` for the user to review/edit before submitting.
    pub(super) fn open_agent_panel_with_draft(&mut self, draft: String) {
        if !self.agent_panel.state.is_open() {
            self.toggle_agent_panel();
        }
        self.agent_panel.state.composer.set_text(draft);
        self.agent_panel.state.focus = crate::ui::agent_panel::AgentFocus::Composer;
        self.agent_panel.state.inspector_open = false;
        self.agent_panel.state.edit_mode = None;
        self.cursor_blink.reset(Instant::now());
        self.window.request_redraw();
    }

    pub(super) fn close_agent_panel(&mut self) {
        if !self.agent_panel.state.is_open() {
            return;
        }
        self.agent_panel.state.close();
        self.agent_panel.dragging_divider = false;
        let dock_left = self
            .agent_panel
            .state
            .side
            .is_left(self.window.ui_language());
        self.window
            .set_agent_panel_open(false, self.agent_panel.state.custom_width, dock_left);
        self.sync_agent_needs_input();
        self.apply_layout();
        self.refresh_pointer_hover();
    }

    pub(super) fn agent_panel_view(&self) -> Option<AgentPanelView> {
        if !self.agent_panel.state.is_open() {
            return None;
        }
        let rect = self.window.agent_panel_rect(&self.ws)?;
        Some(self.agent_panel.state.view(
            rect,
            self.window.ui_language(),
            self.cursor_blink.visible(),
        ))
    }

    fn agent_panel_layout(&self) -> Option<AgentPanelLayout> {
        let view = self.agent_panel_view()?;
        let metrics = self.window.metrics()?;
        Some(AgentPanelLayout::build(&view, metrics))
    }

    /// True while the Agent panel owns keyboard input.
    pub(super) fn agent_panel_has_keys(&self) -> bool {
        self.agent_panel.state.is_focused() && self.window.agent_panel_rect(&self.ws).is_some()
    }

    /// Start probing `$PATH` and system keyring off the UI thread to build [`EngineConfig`].
    fn start_agent_engine_init(&mut self) {
        if self.agent_panel.engine_starting {
            return;
        }
        self.agent_panel.engine_generation = self.agent_panel.engine_generation.wrapping_add(1);
        let generation = self.agent_panel.engine_generation;
        self.agent_panel.engine_starting = true;
        let app_config = self.config.clone();
        let proxy = self.proxy.clone();
        if let Err(err) = thread::Builder::new()
            .name("twitty-agent-init".into())
            .spawn(move || {
                let detected = crate::ui::settings_ai::detect_cli_agents_on_path();
                let keyring = twitty_store::SystemSecretStore::new();
                let config = crate::ui::settings_ai::engine_config(
                    &app_config,
                    &detected,
                    |account| matches!(keyring.get(account), Ok(Some(v)) if !v.is_empty()),
                );
                let _ = proxy.send_event(AppEvent::AgentEngineConfigReady {
                    generation,
                    config: Box::new(config),
                    detected_cli_agents: detected,
                });
            })
        {
            tracing::warn!("twitty agent init thread failed to start: {err}");
            self.agent_panel.engine_starting = false;
            self.agent_panel.pending_cmds.clear();
        }
    }

    /// Receive the off-thread [`EngineConfig`], spawn the engine, and flush any queued commands.
    pub(super) fn on_agent_engine_config_ready(
        &mut self,
        generation: u64,
        config: EngineConfig,
        detected_cli_agents: Vec<String>,
    ) {
        self.agent_panel.state.available_clis = detected_cli_agents;
        self.sync_agent_panel_active_cli();
        if generation != self.agent_panel.engine_generation {
            return;
        }
        self.agent_panel.engine_starting = false;
        let pending = std::mem::take(&mut self.agent_panel.pending_cmds);
        match self.agent_panel.spawner.spawn(config) {
            Ok(handle) => {
                let proxy = self.proxy.clone();
                let rx = handle.events;
                if let Err(err) = thread::Builder::new()
                    .name("twitty-agent-events".into())
                    .spawn(move || {
                        while let Ok(ev) = rx.recv() {
                            if proxy.send_event(AppEvent::Agent(ev)).is_err() {
                                break;
                            }
                        }
                    })
                {
                    tracing::warn!("twitty agent event forwarder failed to start: {err}");
                    return;
                }
                let tx = handle.commands;
                for cmd in pending {
                    if tx.send(cmd).is_err() {
                        return;
                    }
                }
                self.agent_panel.cmd_tx = Some(tx);
            }
            Err(err) => {
                tracing::warn!("twitty agent engine failed to start: {err}");
            }
        }
    }

    /// Shut down the background agent engine cleanly when the application exits.
    pub(super) fn shutdown_agent_panel(&mut self) {
        self.agent_panel.running_cmd = None;
        self.agent_panel.cmd_tx = None;
        self.agent_panel.engine_starting = false;
        self.agent_panel.engine_generation = self.agent_panel.engine_generation.wrapping_add(1);
        self.agent_panel.pending_cmds.clear();
    }

    /// Settings → AI changed (provider, keys, caps, allow-lists): the next request starts a
    /// fresh engine with the new configuration. A run in progress keeps its engine.
    pub(super) fn restart_agent_engine_when_idle(&mut self) {
        if !self.agent_panel.state.is_running() {
            self.agent_panel.cmd_tx = None;
            self.agent_panel.engine_starting = false;
            self.agent_panel.engine_generation = self.agent_panel.engine_generation.wrapping_add(1);
            self.agent_panel.pending_cmds.clear();
        }
    }

    pub(super) fn send_agent_command(&mut self, cmd: AgentCommand) {
        if let Some(tx) = &self.agent_panel.cmd_tx {
            match tx.send(cmd) {
                Ok(()) => return,
                Err(mpsc::SendError(unsent)) => {
                    self.agent_panel.cmd_tx = None;
                    self.agent_panel.pending_cmds.push(unsent);
                    self.start_agent_engine_init();
                    return;
                }
            }
        }
        self.agent_panel.pending_cmds.push(cmd);
        self.start_agent_engine_init();
    }

    /// Receive an off-thread assembled [`ContextBundle`] for the Agent panel inspector.
    pub(super) fn on_agent_context_assembled(&mut self, generation: u64, bundle: ContextBundle) {
        if generation != self.agent_panel.context_generation {
            return;
        }
        self.agent_panel.state.set_context_bundle(bundle);
        self.window.request_redraw();
    }

    /// Collect the focused local pane's selected block (or up to 2 recent finished blocks)
    /// for `twitty_ai::context::assemble`.
    fn collect_agent_selected_blocks(&self) -> Vec<SelectedBlock> {
        let Some(id) = self.focused_id() else {
            return Vec::new();
        };
        let Some(pane) = self.ws.pane(id) else {
            return Vec::new();
        };
        if pane.remote.is_some() {
            return Vec::new();
        }
        let ids: Vec<u64> = if let Some(sel) = pane.blocks.selected() {
            vec![sel.id()]
        } else {
            pane.blocks
                .blocks()
                .rev()
                .filter(|b| b.finished.is_some())
                .take(2)
                .map(|b| b.id())
                .collect()
        };
        ids.into_iter()
            .filter_map(|bid| pane.blocks.block_text_by_id(bid, &pane.terminal))
            .map(|bt| SelectedBlock {
                command: bt.command,
                exit_code: bt.exit,
                output: bt.output,
            })
            .collect()
    }

    /// Re-assemble the panel's [`ContextBundle`] off the UI thread using `twitty_ai::context::assemble`,
    /// honoring `config.memory_exclude`, live terminal/SSH screen capture, and inspector overrides.
    pub(super) fn refresh_agent_context(&mut self) {
        self.agent_panel.context_generation = self.agent_panel.context_generation.wrapping_add(1);
        let generation = self.agent_panel.context_generation;
        if let Some(id) = self.focused_id() {
            if let Some(ssh) = self.pane_ssh_label(id) {
                self.agent_panel.state.project_name = ssh;
                self.agent_panel.state.cwd = PathBuf::new();
            } else if let Some(cwd) = self.pane_cwd(id) {
                self.agent_panel.state.set_project_context(cwd);
            }
        }
        let cwd = (!self.agent_panel.state.cwd.as_os_str().is_empty())
            .then(|| self.agent_panel.state.cwd.clone());
        let request = self.agent_panel.state.composer.text().to_owned();
        let excludes = self.config.memory_exclude.clone();
        let selected_blocks = self.collect_agent_selected_blocks();
        let live_terminal = self
            .capture_live_terminal_context_item(self.config.ai_include_screen_lines.clamp(0, 200));
        let overrides = self.agent_panel.state.context_overrides.clone();
        let proxy = self.proxy.clone();
        let _ = thread::Builder::new()
            .name("twitty-agent-context".into())
            .spawn(move || {
                let store = twitty_store::Store::open_default().ok();
                let mut bundle = twitty_ai::context::assemble(&AssembleInput {
                    cwd: cwd.as_deref(),
                    project_root: None,
                    request: &request,
                    budget_tokens: DEFAULT_BUDGET_TOKENS,
                    memory_exclude: &excludes,
                    store: store.as_ref(),
                    selected_blocks: &selected_blocks,
                    included_overrides: &overrides,
                });
                if let Some(mut item) = live_terminal {
                    if let Some((_, inc)) = overrides.iter().find(|(l, _)| *l == item.label) {
                        item.included = *inc;
                    }
                    bundle.items.insert(0, item);
                }
                let _ = proxy.send_event(AppEvent::AgentContext(generation, bundle));
            });
    }

    /// Assemble a fresh [`ContextBundle`] for `AgentCommand::Start` off the UI thread using
    /// `twitty_ai::context::assemble` (including live terminal/SSH screen and inspector toggles),
    /// update the inspector snapshot, and deliver `Start` to the engine.
    pub(super) fn send_agent_start_with_assembled_context(
        &mut self,
        session: SessionId,
        request: String,
        cwd: PathBuf,
    ) {
        if self.agent_panel.cmd_tx.is_none() {
            self.start_agent_engine_init();
        }
        self.agent_panel.context_generation = self.agent_panel.context_generation.wrapping_add(1);
        let generation = self.agent_panel.context_generation;
        let cwd_opt = (!cwd.as_os_str().is_empty()).then(|| cwd.clone());
        let excludes = self.config.memory_exclude.clone();
        let selected_blocks = self.collect_agent_selected_blocks();
        let live_terminal = self
            .capture_live_terminal_context_item(self.config.ai_include_screen_lines.clamp(0, 200));
        let overrides = self.agent_panel.state.context_overrides.clone();
        let proxy = self.proxy.clone();
        if let Err(err) = thread::Builder::new()
            .name("twitty-agent-start-context".into())
            .spawn(move || {
                let store = twitty_store::Store::open_default().ok();
                let mut context = twitty_ai::context::assemble(&AssembleInput {
                    cwd: cwd_opt.as_deref(),
                    project_root: None,
                    request: &request,
                    budget_tokens: DEFAULT_BUDGET_TOKENS,
                    memory_exclude: &excludes,
                    store: store.as_ref(),
                    selected_blocks: &selected_blocks,
                    included_overrides: &overrides,
                });
                if let Some(mut item) = live_terminal {
                    if let Some((_, inc)) = overrides.iter().find(|(l, _)| *l == item.label) {
                        item.included = *inc;
                    }
                    context.items.insert(0, item);
                }
                let _ = proxy.send_event(AppEvent::AgentStartReady {
                    generation,
                    session,
                    request,
                    cwd,
                    context,
                });
            })
        {
            tracing::warn!("twitty agent start-context thread failed to start: {err}");
        }
    }

    pub(super) fn on_agent_start_ready(
        &mut self,
        generation: u64,
        session: SessionId,
        request: String,
        cwd: PathBuf,
        context: ContextBundle,
    ) {
        if generation == self.agent_panel.context_generation {
            self.agent_panel.state.set_context_bundle(context.clone());
        }
        self.send_agent_command(AgentCommand::Start {
            session,
            request,
            context,
            cwd,
        });
    }

    /// Receive an [`AgentEvent`] forwarded from the engine thread.
    pub(super) fn on_agent_event(&mut self, event: AgentEvent) {
        self.agent_panel.state.language = self.window.ui_language();
        let action = self.agent_panel.state.apply_event(event);
        self.run_agent_panel_action(action);
        self.sync_agent_needs_input();
        self.window.request_redraw();
    }

    /// Keep pane header and sidebar card `"Needs input"` status in sync with waiting agent cards,
    /// even when the Agent panel is tucked away in the background.
    pub(super) fn sync_agent_needs_input(&mut self) {
        let waiting = self.agent_panel.state.needs_input();
        if waiting {
            let target = self
                .agent_panel
                .running_cmd
                .as_ref()
                .map(|r| r.pane_id)
                .or_else(|| self.focused_id());
            if self.agent_panel.waiting_status_pane != target {
                if let Some(old) = self.agent_panel.waiting_status_pane.take() {
                    if let Some(pane) = self.ws.pane_mut(old) {
                        pane.meta.clear_status(Some("agent_panel"));
                    }
                }
            }
            if let Some(id) = target {
                if let Some(pane) = self.ws.pane_mut(id) {
                    pane.meta.set_status(
                        "agent_panel",
                        "needs_input",
                        Some("Agent needs approval"),
                        Some("warning"),
                        Some("warn"),
                    );
                }
                self.agent_panel.waiting_status_pane = Some(id);
            }
        } else if let Some(old) = self.agent_panel.waiting_status_pane.take() {
            if let Some(pane) = self.ws.pane_mut(old) {
                pane.meta.clear_status(Some("agent_panel"));
            }
        }
    }
}
