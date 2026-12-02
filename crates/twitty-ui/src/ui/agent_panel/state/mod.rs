//! Agent panel interactive state machine, event reducer, and journal session restoration.
//!
//! Submodules:
//! - [`cards`]: context inspector toggling, inline card editing, and approval button activation.
//! - [`input`]: keyboard, IME, pointer, wheel, and prompt history handling.

mod cards;
mod input;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use twitty_ai::engine::model::{
    AgentCommand, AgentEvent, ContextBundle, FinishReason, SessionId, Step, StepId, StepKind,
    StepStatus,
};

use super::layout::{AgentPanelHit, AgentPanelView};
use super::session::{AgentSession, CardEditMode, StepEntry};
use super::{is_approval_kind, MAX_HISTORY};
use crate::composer::editor::TextEditor;
use crate::layout::{PaneId, Rect};
use crate::ui::chrome::UiLanguage;

/// Which region of the agent panel owns keyboard input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentFocus {
    #[default]
    Composer,
    Card,
    Inspector,
}

/// What the panel asks the app to carry out after handling an event or input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentPanelAction {
    None,
    Redraw,
    Close,
    Unfocus,
    SendCommand(AgentCommand),
    CopyText(String),
    OpenBlock {
        pane: PaneId,
        block_id: u64,
    },
    RunInPane {
        session: SessionId,
        step: StepId,
        command: String,
        cwd: PathBuf,
    },
    /// Engine requested a live redacted snapshot of the attached terminal pane.
    ReadTerminal {
        session: SessionId,
        step: StepId,
        lines: usize,
    },
    /// Engine approved sending interactive/control keys to the attached terminal pane.
    SendTerminalKeys {
        session: SessionId,
        step: StepId,
        keys: String,
    },
    RememberFact {
        session: SessionId,
        project_root: Option<PathBuf>,
        text: String,
    },
    /// User toggled a context inspector item; ask the app to re-assemble via `twitty_ai::context::assemble`.
    RefreshContext,
    StartDividerDrag,
    /// User clicked the header CLI pill to switch to the next installed local coding CLI.
    CycleCliAgent,
    /// User clicked the header `+` button to start a fresh conversation thread.
    NewSession,
    /// User clicked the header `⇄` button to dock the Agent panel on the opposite side.
    FlipSide,
}

/// Complete window-free state machine for the Agent panel.
#[derive(Clone, Debug)]
pub struct AgentPanelState {
    pub(super) open: bool,
    pub(super) focused: bool,
    pub focus: AgentFocus,
    /// User-dragged panel width override in logical pixels (clamped 340..=560).
    pub custom_width: Option<f32>,
    /// Project display name shown in the header.
    pub project_name: String,
    /// Working directory sent on `AgentCommand::Start`.
    pub cwd: PathBuf,
    /// Sessions keyed by id so multiple runs remain addressable (`Arc` for O(1) render snapshots).
    pub sessions: HashMap<SessionId, Arc<AgentSession>>,
    pub active_session: Option<SessionId>,
    next_session_id: u64,
    /// Selected step card in the active session.
    pub selected_step: Option<StepId>,
    /// Focused button index on the selected waiting card (`0` = primary).
    pub focused_button: usize,
    /// Active inline editor for Command or Patch edit mode.
    pub edit_mode: Option<CardEditMode>,
    /// Footer multi-line composer editor (reuses `composer::editor::TextEditor`).
    pub composer: TextEditor,
    /// Prompt history for Up/Down recall in the footer composer.
    pub(super) history: Vec<String>,
    pub(super) history_cursor: Option<usize>,
    pub(super) history_draft: String,
    /// Context bundle provided by lane n21's assembler (displayed and toggled here).
    pub context: ContextBundle,
    /// Per-item `included` overrides chosen in the context inspector (`label -> included`),
    /// passed back to `twitty_ai::context::assemble` so unticking items frees token budget.
    pub context_overrides: Vec<(String, bool)>,
    /// Whether the context inspector sheet is open over the panel.
    pub inspector_open: bool,
    pub inspector_selected: usize,
    /// Timeline vertical scroll offset in logical pixels from top.
    pub scroll_y: f32,
    /// Last computed maximum scroll offset in logical pixels.
    pub max_scroll: f32,
    /// Auto-scroll to newest step while true.
    pub pinned_to_bottom: bool,
    /// Last pointer hover target inside the panel.
    pub hover: AgentPanelHit,
    /// Current UI language for formatting and mirroring.
    pub language: UiLanguage,
    /// Installed local coding-agent CLIs on PATH (`codex`, `claude`, `agy`, ...).
    pub available_clis: Vec<String>,
    /// Currently active local CLI name shown in the header switcher pill.
    pub active_cli: Option<String>,
    /// Which side of the terminal area the Agent panel docks to.
    pub side: super::AgentPanelSide,
    /// Show interactive header controls (`+` new chat, `⇄` flip side).
    pub show_panel_controls: bool,
    /// Sequence counter for local UI-only user message cards (high IDs avoid colliding with engine steps).
    local_step_seq: u64,
}

/// Sentinel step ID for the immediate "Thinking…" placeholder card shown until the first real
/// engine event arrives.
const THINKING_STEP_ID: StepId = StepId(u64::MAX);
/// Base ID for local user-message bubbles appended immediately on submit.
const LOCAL_USER_STEP_BASE: u64 = 1_000_000_000;
/// Maximum bytes of restored transcript prepended when continuing a journal session.
const MAX_RESTORED_TRANSCRIPT_BYTES: usize = 4 * 1024;

impl Default for AgentPanelState {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentPanelState {
    pub fn new() -> Self {
        Self {
            open: false,
            focused: false,
            focus: AgentFocus::Composer,
            custom_width: None,
            project_name: String::new(),
            cwd: PathBuf::new(),
            sessions: HashMap::new(),
            active_session: None,
            next_session_id: 1,
            selected_step: None,
            focused_button: 0,
            edit_mode: None,
            composer: TextEditor::new(),
            history: Vec::new(),
            history_cursor: None,
            history_draft: String::new(),
            context: ContextBundle::default(),
            context_overrides: Vec::new(),
            inspector_open: false,
            inspector_selected: 0,
            scroll_y: 0.0,
            max_scroll: 0.0,
            pinned_to_bottom: true,
            hover: AgentPanelHit::Outside,
            language: UiLanguage::English,
            available_clis: Vec::new(),
            active_cli: None,
            side: super::AgentPanelSide::Auto,
            show_panel_controls: false,
            local_step_seq: 0,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_focused(&self) -> bool {
        self.open && self.focused
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused && self.open;
    }

    pub fn open(&mut self) {
        self.open = true;
        self.focused = true;
        if self.needs_input() {
            self.focus = AgentFocus::Card;
        } else if !self.inspector_open {
            self.focus = AgentFocus::Composer;
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.focused = false;
        self.inspector_open = false;
        self.hover = AgentPanelHit::Outside;
    }

    pub fn is_editing_card(&self) -> bool {
        self.edit_mode.is_some()
    }

    /// True when keyboard text / IME input should be routed to an editor in the panel.
    pub fn accepts_text_input(&self) -> bool {
        self.is_focused()
            && (self.edit_mode.is_some()
                || (!self.inspector_open && self.focus == AgentFocus::Composer))
    }

    pub fn active_session(&self) -> Option<&AgentSession> {
        self.active_session
            .and_then(|id| self.sessions.get(&id))
            .map(Arc::as_ref)
    }

    pub fn active_session_mut(&mut self) -> Option<&mut AgentSession> {
        let id = self.active_session?;
        self.sessions.get_mut(&id).map(Arc::make_mut)
    }

    pub fn is_running(&self) -> bool {
        self.active_session().is_some_and(|s| s.running)
    }

    /// True while any card in the active session waits for user approval.
    pub fn needs_input(&self) -> bool {
        self.active_session().is_some_and(AgentSession::needs_input)
    }

    pub fn steps(&self) -> &[StepEntry] {
        self.active_session().map_or(&[], |s| s.steps.as_slice())
    }

    pub fn show_jump_to_latest(&self) -> bool {
        !self.pinned_to_bottom && self.max_scroll > 1.0
    }

    pub fn set_context_bundle(&mut self, bundle: ContextBundle) {
        self.context = bundle;
        if self.inspector_selected >= self.context.items.len() {
            self.inspector_selected = self.context.items.len().saturating_sub(1);
        }
    }

    pub fn set_project_context(&mut self, cwd: PathBuf) {
        if self.cwd != cwd {
            self.context_overrides.clear();
        }
        self.project_name = cwd
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        self.cwd = cwd;
    }

    /// Assemble (or re-assemble) the panel's [`ContextBundle`] via `twitty_ai::context::assemble`,
    /// honoring the user's per-item inspector toggles (`self.context_overrides`).
    pub fn assemble_context(
        &mut self,
        store: Option<&twitty_store::Store>,
        request: &str,
        selected_blocks: &[twitty_ai::context::SelectedBlock],
        memory_exclude: &[String],
        budget_tokens: u32,
    ) -> ContextBundle {
        let cwd = (!self.cwd.as_os_str().is_empty()).then_some(self.cwd.as_path());
        let input = twitty_ai::context::AssembleInput {
            cwd,
            project_root: None,
            request,
            budget_tokens,
            memory_exclude,
            store,
            selected_blocks,
            included_overrides: &self.context_overrides,
        };
        let bundle = twitty_ai::context::assemble(&input);
        self.set_context_bundle(bundle.clone());
        bundle
    }

    /// Associate a terminal command block with a `CommandResult` step so "Open block" works.
    pub fn attach_block_link(
        &mut self,
        session: SessionId,
        step: StepId,
        pane: PaneId,
        block: u64,
    ) {
        if let Some(sess) = self.sessions.get_mut(&session).map(Arc::make_mut) {
            if let Some(entry) = sess.step_mut(step) {
                entry.block_link = Some((pane, block));
                return;
            }
            if let Some(entry) = sess.steps.iter_mut().rev().find(|e| {
                matches!(e.step.kind, StepKind::CommandResult { .. }) && e.block_link.is_none()
            }) {
                entry.block_link = Some((pane, block));
            }
        }
    }

    /// Clear all sessions and return the panel to the empty state (Settings → AI "Clear history").
    pub fn clear_history(&mut self) {
        self.sessions.clear();
        self.active_session = None;
        self.selected_step = None;
        self.focused_button = 0;
        self.edit_mode = None;
        self.scroll_y = 0.0;
        self.max_scroll = 0.0;
        self.pinned_to_bottom = true;
        self.focus = AgentFocus::Composer;
    }

    /// Reconstruct a persisted `.jsonl` journal into the panel as an active session that can be
    /// inspected and seamlessly continued with a follow-up prompt.
    pub fn load_journal_session(&mut self, records: &[serde_json::Value]) -> SessionId {
        let session_id = SessionId(self.next_session_id);
        self.next_session_id += 1;
        let mut sess = AgentSession {
            id: session_id,
            provider: None,
            steps: Vec::new(),
            usage: Default::default(),
            running: false,
            finish_reason: Some(FinishReason::Completed),
            restored_from_journal: true,
        };
        for record in records {
            let kind_str = record
                .get("event")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            self.local_step_seq = self.local_step_seq.wrapping_add(1);
            let step_id = StepId(LOCAL_USER_STEP_BASE + self.local_step_seq);
            match kind_str {
                "user" => {
                    if let Some(text) = record
                        .get("text")
                        .or_else(|| record.get("prompt"))
                        .and_then(serde_json::Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        sess.push_step(StepEntry::new(Step {
                            id: step_id,
                            kind: StepKind::UserMessage {
                                text: text.to_owned(),
                            },
                            status: StepStatus::Done,
                        }));
                    }
                }
                "plan" => {
                    if let Some(text) = record
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        sess.push_step(StepEntry::new(Step {
                            id: step_id,
                            kind: StepKind::Plan {
                                text: text.to_owned(),
                            },
                            status: StepStatus::Done,
                        }));
                    }
                }
                "message" => {
                    if let Some(text) = record
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        sess.push_step(StepEntry::new(Step {
                            id: step_id,
                            kind: StepKind::Message {
                                text: text.to_owned(),
                            },
                            status: StepStatus::Done,
                        }));
                    }
                }
                "run_in_pane" => {
                    if let Some(cmd) = record
                        .get("command")
                        .and_then(serde_json::Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        let cwd = record
                            .get("cwd")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("");
                        sess.push_step(StepEntry::new(Step {
                            id: step_id,
                            kind: StepKind::Command {
                                command: cmd.to_owned(),
                                cwd: PathBuf::from(cwd),
                                reason: String::new(),
                                after_untrusted_data: false,
                            },
                            status: StepStatus::Done,
                        }));
                    }
                }
                "usage" => {
                    let input = record
                        .get("input")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0);
                    let output = record
                        .get("output")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0);
                    let cost = record
                        .get("cost_micros_usd")
                        .and_then(serde_json::Value::as_u64);
                    sess.usage.input_tokens = sess.usage.input_tokens.saturating_add(input);
                    sess.usage.output_tokens = sess.usage.output_tokens.saturating_add(output);
                    if let Some(c) = cost {
                        sess.usage.cost_micros_usd =
                            Some(sess.usage.cost_micros_usd.unwrap_or(0).saturating_add(c));
                    }
                }
                "finished" => {
                    if let Some(reason) = record.get("reason").and_then(serde_json::Value::as_str) {
                        if !reason.is_empty() && reason != "Completed" {
                            sess.finish_reason = Some(FinishReason::Error(reason.to_owned()));
                        }
                    }
                }
                _ => {}
            }
        }
        self.sessions.insert(session_id, Arc::new(sess));
        self.active_session = Some(session_id);
        self.selected_step = None;
        self.focused_button = 0;
        self.edit_mode = None;
        self.inspector_open = false;
        self.pinned_to_bottom = true;
        self.scroll_y = f32::MAX;
        self.focus = AgentFocus::Composer;
        session_id
    }

    /// Apply one [`AgentEvent`] from the engine thread and return any follow-up app action.
    pub fn apply_event(&mut self, event: AgentEvent) -> AgentPanelAction {
        match event {
            AgentEvent::Started { session, provider } => {
                let entry = Arc::make_mut(
                    self.sessions
                        .entry(session)
                        .or_insert_with(|| Arc::new(AgentSession::new(session))),
                );
                entry.provider = Some(provider);
                entry.running = true;
                entry.finish_reason = None;
                self.active_session = Some(session);
                AgentPanelAction::Redraw
            }
            AgentEvent::StepAdded { session, step } => {
                let id = step.id;
                let waiting =
                    step.status == StepStatus::WaitingApproval && is_approval_kind(&step.kind);
                let entry = Arc::make_mut(
                    self.sessions
                        .entry(session)
                        .or_insert_with(|| Arc::new(AgentSession::new(session))),
                );
                entry.steps.retain(|s| s.step.id != THINKING_STEP_ID);
                entry.push_step(StepEntry::new(step));
                self.active_session = Some(session);
                if waiting {
                    self.selected_step = Some(id);
                    self.focused_button = 0;
                    self.edit_mode = None;
                    if !self.inspector_open {
                        self.focus = AgentFocus::Card;
                    }
                } else if self.selected_step.is_none() {
                    self.selected_step = Some(id);
                }
                if self.pinned_to_bottom {
                    self.scroll_y = f32::MAX;
                }
                AgentPanelAction::Redraw
            }
            AgentEvent::StepUpdated { session, step } => {
                let id = step.id;
                let waiting =
                    step.status == StepStatus::WaitingApproval && is_approval_kind(&step.kind);
                let sess = Arc::make_mut(
                    self.sessions
                        .entry(session)
                        .or_insert_with(|| Arc::new(AgentSession::new(session))),
                );
                if let Some(existing) = sess.step_mut(id) {
                    existing.set_step(step);
                } else {
                    sess.push_step(StepEntry::new(step));
                }
                if self.edit_mode.as_ref().is_some_and(|e| e.step_id() == id) && !waiting {
                    self.edit_mode = None;
                }
                if waiting && self.active_session == Some(session) {
                    self.selected_step = Some(id);
                    self.focused_button = 0;
                    if !self.inspector_open {
                        self.focus = AgentFocus::Card;
                    }
                }
                if self.pinned_to_bottom {
                    self.scroll_y = f32::MAX;
                }
                AgentPanelAction::Redraw
            }
            AgentEvent::RunInPane {
                session,
                step,
                command,
                cwd,
            } => AgentPanelAction::RunInPane {
                session,
                step,
                command,
                cwd,
            },
            AgentEvent::ReadTerminal {
                session,
                step,
                lines,
            } => AgentPanelAction::ReadTerminal {
                session,
                step,
                lines,
            },
            AgentEvent::SendTerminalKeys {
                session,
                step,
                keys,
            } => AgentPanelAction::SendTerminalKeys {
                session,
                step,
                keys,
            },
            AgentEvent::RememberFact {
                session,
                project_root,
                text,
            } => AgentPanelAction::RememberFact {
                session,
                project_root,
                text,
            },
            AgentEvent::Usage { session, usage } => {
                let sess = Arc::make_mut(
                    self.sessions
                        .entry(session)
                        .or_insert_with(|| Arc::new(AgentSession::new(session))),
                );
                sess.usage = usage;
                AgentPanelAction::Redraw
            }
            AgentEvent::Finished { session, reason } => {
                if let Some(sess) = self.sessions.get_mut(&session).map(Arc::make_mut) {
                    sess.steps.retain(|s| s.step.id != THINKING_STEP_ID);
                    sess.running = false;
                    sess.finish_reason = Some(reason);
                }
                if self.active_session == Some(session) && !self.needs_input() {
                    self.edit_mode = None;
                    if self.focus == AgentFocus::Card {
                        self.focus = AgentFocus::Composer;
                    }
                }
                AgentPanelAction::Redraw
            }
        }
    }

    /// Start a fresh empty session (header `+` button) while keeping composer focused.
    pub fn start_new_session(&mut self) {
        self.active_session = None;
        self.selected_step = None;
        self.focused_button = 0;
        self.edit_mode = None;
        self.scroll_y = 0.0;
        self.max_scroll = 0.0;
        self.pinned_to_bottom = true;
        self.focus = AgentFocus::Composer;
    }

    /// Submit text from the footer composer or an example chip.
    /// Immediately appends the user's message bubble and a live "Thinking…" placeholder so the
    /// user never stares at an unchanged empty state while the backend starts.
    pub fn submit_prompt(&mut self, text: String) -> AgentPanelAction {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return AgentPanelAction::None;
        }
        let prompt = trimmed.to_owned();
        if self.history.last().map(String::as_str) != Some(prompt.as_str()) {
            self.history.push(prompt.clone());
            if self.history.len() > MAX_HISTORY {
                self.history.remove(0);
            }
        }
        self.history_cursor = None;
        self.history_draft.clear();
        self.composer.clear();
        self.pinned_to_bottom = true;
        self.scroll_y = f32::MAX;

        self.local_step_seq = self.local_step_seq.wrapping_add(1);
        let user_step = StepEntry::new(Step {
            id: StepId(LOCAL_USER_STEP_BASE + self.local_step_seq),
            kind: StepKind::UserMessage {
                text: prompt.clone(),
            },
            status: StepStatus::Done,
        });
        let thinking_step = StepEntry::new(Step {
            id: THINKING_STEP_ID,
            kind: StepKind::Plan {
                text: String::new(),
            },
            status: StepStatus::Running,
        });

        if let Some(session) = self.active_session {
            let was_restored = self
                .sessions
                .get(&session)
                .is_some_and(|s| s.restored_from_journal);
            let prior_summary = was_restored
                .then(|| self.sessions.get(&session).map(|s| summarize_session(s)))
                .flatten()
                .unwrap_or_default();
            if let Some(sess) = self.sessions.get_mut(&session).map(Arc::make_mut) {
                sess.running = true;
                sess.finish_reason = None;
                sess.restored_from_journal = false;
                sess.steps.retain(|s| s.step.id != THINKING_STEP_ID);
                sess.push_step(user_step);
                sess.push_step(thinking_step);
            }
            if was_restored {
                let request = if prior_summary.is_empty() {
                    prompt
                } else {
                    format!(
                        "Continuing a previous conversation:\n{prior_summary}\n\nNew request:\n{prompt}"
                    )
                };
                return AgentPanelAction::SendCommand(AgentCommand::Start {
                    session,
                    request,
                    context: self.context.clone(),
                    cwd: self.cwd.clone(),
                });
            }
            AgentPanelAction::SendCommand(AgentCommand::Reply {
                session,
                text: prompt,
            })
        } else {
            let session = SessionId(self.next_session_id);
            self.next_session_id += 1;
            let mut new_sess = AgentSession::new(session);
            new_sess.push_step(user_step);
            new_sess.push_step(thinking_step);
            self.sessions.insert(session, Arc::new(new_sess));
            self.active_session = Some(session);
            AgentPanelAction::SendCommand(AgentCommand::Start {
                session,
                request: prompt,
                context: self.context.clone(),
                cwd: self.cwd.clone(),
            })
        }
    }

    /// Trigger the Stop button in the header.
    pub fn stop_run(&mut self) -> AgentPanelAction {
        let Some(session) = self.active_session else {
            return AgentPanelAction::None;
        };
        if !self.is_running() {
            return AgentPanelAction::None;
        }
        self.edit_mode = None;
        AgentPanelAction::SendCommand(AgentCommand::Stop { session })
    }

    /// Jump scroll back to the latest step and re-enable auto-scroll.
    pub fn jump_to_latest(&mut self) -> AgentPanelAction {
        self.pinned_to_bottom = true;
        self.scroll_y = self.max_scroll;
        AgentPanelAction::Redraw
    }

    /// Build a snapshot view for rendering without borrowing `App`.
    /// Clones the active [`AgentSession`] via `Arc::clone` in O(1) instead of deep-cloning steps.
    pub fn view(&self, rect: Rect, language: UiLanguage, cursor_blink_on: bool) -> AgentPanelView {
        let session = self
            .active_session
            .and_then(|id| self.sessions.get(&id))
            .cloned();
        AgentPanelView {
            rect,
            language,
            focused: self.focused,
            focus: self.focus,
            cursor_blink_on,
            project_name: self.project_name.clone(),
            session,
            selected_step: self.selected_step,
            focused_button: self.focused_button,
            edit_mode: self.edit_mode.clone(),
            composer: self.composer.clone(),
            context: self.context.clone(),
            inspector_open: self.inspector_open,
            inspector_selected: self.inspector_selected,
            scroll_y: self.scroll_y,
            pinned_to_bottom: self.pinned_to_bottom,
            hover: self.hover,
            available_clis: self.available_clis.clone(),
            active_cli: self.active_cli.clone(),
            dock_left: self.side.is_left(language),
            show_panel_controls: self.show_panel_controls,
        }
    }
}

fn summarize_session(sess: &AgentSession) -> String {
    let mut lines = Vec::new();
    for entry in &sess.steps {
        match &entry.step.kind {
            StepKind::UserMessage { text } => lines.push(format!("User: {}", text.trim())),
            StepKind::Message { text } => lines.push(format!("Assistant: {}", text.trim())),
            StepKind::Command { command, .. } => lines.push(format!("Command ran: `{command}`")),
            _ => {}
        }
    }
    let joined = lines.join("\n");
    if joined.len() <= MAX_RESTORED_TRANSCRIPT_BYTES {
        joined
    } else {
        let mut start = joined.len() - MAX_RESTORED_TRANSCRIPT_BYTES;
        while start < joined.len() && !joined.is_char_boundary(start) {
            start += 1;
        }
        joined[start..].to_owned()
    }
}

#[cfg(test)]
mod journal_restore_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn loads_journal_records_and_continues_via_start_command() {
        let mut state = AgentPanelState::new();
        let records = vec![
            json!({"event": "user", "text": "Check nginx status"}),
            json!({"event": "plan", "text": "Inspect systemd service"}),
            json!({"event": "run_in_pane", "command": "systemctl status nginx", "cwd": ""}),
            json!({"event": "message", "text": "nginx is active (running)"}),
            json!({"event": "finished", "reason": "Completed"}),
        ];
        let id = state.load_journal_session(&records);
        assert_eq!(state.active_session, Some(id));
        assert_eq!(state.steps().len(), 4);
        assert!(state.active_session().unwrap().restored_from_journal);

        let action = state.submit_prompt("Now check disk usage".to_owned());
        match action {
            AgentPanelAction::SendCommand(AgentCommand::Start {
                session, request, ..
            }) => {
                assert_eq!(session, id);
                assert!(request.contains("Check nginx status"));
                assert!(request.contains("Now check disk usage"));
            }
            other => {
                panic!("expected AgentCommand::Start on restored journal follow-up, got {other:?}")
            }
        }
        assert!(!state.active_session().unwrap().restored_from_journal);
    }
}
