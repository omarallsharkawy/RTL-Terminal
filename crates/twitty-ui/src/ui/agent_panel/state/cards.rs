//! Context inspector toggling, inline Command/Patch card editing, and approval button activation.

use std::sync::Arc;

use twitty_ai::engine::model::{AgentCommand, Decision, StepId, StepKind, StepStatus};

use super::super::session::{CardButton, CardEditMode, StepEntry};
use super::{AgentFocus, AgentPanelAction, AgentPanelState};
use crate::composer::editor::TextEditor;

impl AgentPanelState {
    /// Toggle the context inspector sheet.
    pub fn toggle_inspector(&mut self) -> AgentPanelAction {
        self.inspector_open = !self.inspector_open;
        if self.inspector_open {
            self.focus = AgentFocus::Inspector;
            self.inspector_selected = self
                .inspector_selected
                .min(self.context.items.len().saturating_sub(1));
        } else {
            self.focus = if self.needs_input() {
                AgentFocus::Card
            } else {
                AgentFocus::Composer
            };
        }
        AgentPanelAction::Redraw
    }

    /// Toggle whether `index` in `context.items` is included in the next request.
    ///
    /// Records the override in `context_overrides` and returns [`AgentPanelAction::RefreshContext`]
    /// so the app re-assembles through `twitty_ai::context::assemble` (freeing budget for lower-
    /// priority memories or longer block tails).
    pub fn toggle_context_item(&mut self, index: usize) -> AgentPanelAction {
        if let Some(item) = self.context.items.get_mut(index) {
            item.included = !item.included;
            let label = item.label.clone();
            let included = item.included;
            if let Some(entry) = self.context_overrides.iter_mut().find(|(l, _)| *l == label) {
                entry.1 = included;
            } else {
                self.context_overrides.push((label, included));
            }
            self.inspector_selected = index;
            AgentPanelAction::RefreshContext
        } else {
            AgentPanelAction::None
        }
    }

    /// Enter inline edit mode for a waiting Command or Patch step.
    pub fn begin_edit(&mut self, step_id: StepId) -> AgentPanelAction {
        let initial = self.active_session().and_then(|sess| {
            let entry = sess.step(step_id)?;
            if entry.step.status != StepStatus::WaitingApproval {
                return None;
            }
            match &entry.step.kind {
                StepKind::Command { command, .. } => Some((false, command.clone())),
                StepKind::Patch { diff, .. } => Some((true, diff.clone())),
                _ => None,
            }
        });
        let Some((is_patch, initial_text)) = initial else {
            return AgentPanelAction::None;
        };
        self.selected_step = Some(step_id);
        self.focus = AgentFocus::Card;
        self.edit_mode = Some(if is_patch {
            CardEditMode::Patch {
                step: step_id,
                editor: TextEditor::with_text(&initial_text),
            }
        } else {
            CardEditMode::Command {
                step: step_id,
                editor: TextEditor::with_text(&initial_text),
            }
        });
        AgentPanelAction::Redraw
    }

    /// Submit the active inline card edit as `Decision::ApproveEdited`.
    pub fn submit_edit(&mut self) -> AgentPanelAction {
        let Some(session) = self.active_session else {
            return AgentPanelAction::None;
        };
        let Some(edit) = self.edit_mode.take() else {
            return AgentPanelAction::None;
        };
        let step = edit.step_id();
        let text = edit.editor().text().to_owned();
        if text.trim().is_empty() {
            // Re-open edit mode rather than sending an empty edited command/patch.
            self.edit_mode = Some(edit);
            return AgentPanelAction::Redraw;
        }
        if let Some(sess) = self.sessions.get_mut(&session).map(Arc::make_mut) {
            if let Some(entry) = sess.step_mut(step) {
                entry.user_edited = true;
                match &mut entry.step.kind {
                    StepKind::Command { command, .. } => *command = text.clone(),
                    StepKind::Patch { diff, .. } => *diff = text.clone(),
                    _ => {}
                }
            }
        }
        AgentPanelAction::SendCommand(AgentCommand::Decide {
            session,
            step,
            decision: Decision::ApproveEdited(text),
        })
    }

    /// Cancel inline edit mode without deciding.
    pub fn cancel_edit(&mut self) -> AgentPanelAction {
        if self.edit_mode.take().is_some() {
            self.focused_button = 0;
            AgentPanelAction::Redraw
        } else {
            AgentPanelAction::None
        }
    }

    /// Send an approval or denial decision for `step_id`.
    pub fn decide(&mut self, step_id: StepId, decision: Decision) -> AgentPanelAction {
        let Some(session) = self.active_session else {
            return AgentPanelAction::None;
        };
        let is_waiting = self
            .active_session()
            .and_then(|s| s.step(step_id))
            .is_some_and(StepEntry::is_waiting);
        if !is_waiting {
            return AgentPanelAction::None;
        }
        if self
            .edit_mode
            .as_ref()
            .is_some_and(|e| e.step_id() == step_id)
        {
            self.edit_mode = None;
        }
        self.focused_button = 0;
        AgentPanelAction::SendCommand(AgentCommand::Decide {
            session,
            step: step_id,
            decision,
        })
    }

    /// Execute a specific button on `step_id`.
    pub fn activate_card_button(
        &mut self,
        step_id: StepId,
        button: CardButton,
    ) -> AgentPanelAction {
        self.selected_step = Some(step_id);
        match button {
            CardButton::Primary => self.decide(step_id, Decision::Approve),
            CardButton::Edit => self.begin_edit(step_id),
            CardButton::Deny => self.decide(step_id, Decision::Deny),
            CardButton::ApplyEdit => self.submit_edit(),
            CardButton::CancelEdit => self.cancel_edit(),
            CardButton::Expand => {
                if let Some(sess) = self.active_session_mut() {
                    if let Some(entry) = sess.step_mut(step_id) {
                        entry.expanded = !entry.expanded;
                        return AgentPanelAction::Redraw;
                    }
                }
                AgentPanelAction::None
            }
            CardButton::OpenBlock => {
                if let Some((pane, block_id)) = self
                    .active_session()
                    .and_then(|s| s.step(step_id))
                    .and_then(|e| e.block_link)
                {
                    AgentPanelAction::OpenBlock { pane, block_id }
                } else {
                    AgentPanelAction::None
                }
            }
            CardButton::Undo => {
                let Some(session) = self.active_session else {
                    return AgentPanelAction::None;
                };
                let available = self
                    .active_session()
                    .and_then(|s| s.step(step_id))
                    .is_some_and(|e| {
                        matches!(
                            e.step.kind,
                            StepKind::PatchApplied {
                                undo_available: true,
                                ..
                            }
                        )
                    });
                if available {
                    AgentPanelAction::SendCommand(AgentCommand::Undo {
                        session,
                        step: step_id,
                    })
                } else {
                    AgentPanelAction::None
                }
            }
            CardButton::Copy => {
                let text = self
                    .active_session()
                    .and_then(|s| s.step(step_id))
                    .and_then(|e| match &e.step.kind {
                        StepKind::Message { text } => Some(text.clone()),
                        StepKind::Command { command, .. } => Some(command.clone()),
                        _ => None,
                    });
                match text {
                    Some(text) => AgentPanelAction::CopyText(text),
                    None => AgentPanelAction::None,
                }
            }
        }
    }
}
