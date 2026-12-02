//! Keyboard, IME, pointer, wheel, and [`AgentPanelAction`] dispatch for the Agent panel.

use std::time::Instant;

use twitty_ai::engine::model::AgentCommand;
use winit::event::{KeyEvent, MouseButton};
use winit::keyboard::PhysicalKey;
use winit::window::CursorIcon;

use super::super::App;
use super::runner::{bounded_redacted_tail, MAX_COMMAND_OUTPUT_TAIL_BYTES};
use crate::input::route::shortcut_is_idle;
use crate::input::{key_shortcut_with, InputAction};
use crate::ui::agent_panel::{width_from_divider_drag_on_side, AgentPanelAction, AgentPanelHit};

impl App {
    /// Handle a key event while the Agent panel has keyboard focus.
    /// `None` lets Twitty global shortcuts continue; `Some(close)` consumes the key.
    pub(in super::super) fn handle_agent_panel_key(&mut self, event: &KeyEvent) -> Option<bool> {
        if !self.agent_panel_has_keys() {
            return None;
        }
        match key_shortcut_with(event, self.modifiers, &self.keybindings) {
            Some(InputAction::Paste) if self.agent_panel.state.accepts_text_input() => {
                if event.state.is_pressed() {
                    if let Some(text) = self.clipboard.text() {
                        let action = self.agent_panel.state.paste_text(&text);
                        self.run_agent_panel_action(action);
                    }
                }
                return Some(false);
            }
            Some(InputAction::ToggleAgentPanel) => {
                if event.state.is_pressed() {
                    self.close_agent_panel();
                }
                return Some(false);
            }
            Some(InputAction::Bytes(_)) | None => {}
            Some(action) => {
                let blocks = self
                    .focused_id()
                    .and_then(|id| self.ws.pane(id))
                    .is_some_and(|p| p.blocks.navigable(&p.terminal));
                let tabs = self.ws.tabs().len();
                if shortcut_is_idle(Some(&action), self.ws.single_pane(), tabs, blocks) {
                    return Some(false);
                }
                if matches!(
                    action,
                    InputAction::Focus(_)
                        | InputAction::SelectTab(_)
                        | InputAction::NextTab
                        | InputAction::PrevTab
                        | InputAction::NewTab
                        | InputAction::ReopenClosedTab
                        | InputAction::SplitRight
                        | InputAction::SplitDown
                        | InputAction::ClosePane
                        | InputAction::NextAttention
                ) {
                    self.agent_panel.state.set_focused(false);
                }
                return None;
            }
        }
        if !event.state.is_pressed() {
            return Some(false);
        }
        let physical = match event.physical_key {
            PhysicalKey::Code(code) => Some(code),
            _ => None,
        };
        self.agent_panel.state.language = self.window.ui_language();
        let action = self.agent_panel.state.on_key(
            &event.logical_key,
            physical,
            event.text.as_deref(),
            self.modifiers,
        );
        self.run_agent_panel_action(action);
        self.cursor_blink.reset(Instant::now());
        Some(false)
    }

    pub(in super::super) fn agent_panel_ime_preedit(
        &mut self,
        preedit: Option<(String, Option<(usize, usize)>)>,
    ) -> bool {
        if !self.agent_panel_has_keys() {
            return false;
        }
        if self.agent_panel.state.on_ime_preedit(preedit) {
            self.window.request_redraw();
            true
        } else {
            false
        }
    }

    pub(in super::super) fn agent_panel_ime_commit(&mut self, text: &str) -> bool {
        if !self.agent_panel_has_keys() || !self.agent_panel.state.accepts_text_input() {
            return false;
        }
        let action = self.agent_panel.state.on_ime_commit(text);
        self.run_agent_panel_action(action);
        true
    }

    pub(in super::super) fn agent_panel_mouse_move(
        &mut self,
        x: f64,
        y: f64,
    ) -> Option<CursorIcon> {
        if !self.agent_panel.state.is_open() {
            return None;
        }
        if self.agent_panel.dragging_divider {
            if let (Some(tab_content), Some(metrics)) = (
                self.window.agent_panel_tab_content_rect(&self.ws),
                self.window.metrics(),
            ) {
                let dock_left = self
                    .agent_panel
                    .state
                    .side
                    .is_left(self.window.ui_language());
                let width =
                    width_from_divider_drag_on_side(tab_content, x, metrics.scale, dock_left);
                self.agent_panel.state.custom_width = Some(width);
                self.window
                    .set_agent_panel_open(true, Some(width), dock_left);
                self.apply_layout();
            }
            return Some(CursorIcon::ColResize);
        }
        let layout = self.agent_panel_layout()?;
        let hit = layout.hit(x, y);
        if self.agent_panel.state.hover != hit {
            self.agent_panel.state.hover = hit;
            self.window.request_redraw();
        }
        match hit {
            AgentPanelHit::Outside => None,
            AgentPanelHit::Divider => Some(CursorIcon::ColResize),
            AgentPanelHit::Composer => Some(CursorIcon::Text),
            AgentPanelHit::Close
            | AgentPanelHit::NewSession
            | AgentPanelHit::FlipSide
            | AgentPanelHit::Stop
            | AgentPanelHit::SwitchCli
            | AgentPanelHit::JumpToLatest
            | AgentPanelHit::ExampleChip(_)
            | AgentPanelHit::ContextStrip
            | AgentPanelHit::Send
            | AgentPanelHit::InspectorClose
            | AgentPanelHit::InspectorToggle(_)
            | AgentPanelHit::Card {
                button: Some(_), ..
            } => Some(CursorIcon::Pointer),
            _ => Some(CursorIcon::Default),
        }
    }

    pub(in super::super) fn agent_panel_mouse_release(&mut self, button: MouseButton) -> bool {
        if button == MouseButton::Left && self.agent_panel.dragging_divider {
            self.agent_panel.dragging_divider = false;
            self.config.agent_panel_width = self.agent_panel.state.custom_width;
            self.schedule_config_save();
            return true;
        }
        false
    }

    pub(in super::super) fn agent_panel_mouse_press(&mut self, button: MouseButton) -> bool {
        if !self.agent_panel.state.is_open() {
            return false;
        }
        let Some(layout) = self.agent_panel_layout() else {
            return false;
        };
        self.agent_panel.state.sync_scroll(layout.max_scroll);
        let (x, y) = self.pointer.pos;
        let hit = layout.hit(x, y);
        if hit == AgentPanelHit::Outside {
            if self.agent_panel.state.is_focused() {
                self.agent_panel.state.set_focused(false);
                self.window.request_redraw();
            }
            return false;
        }
        if button == MouseButton::Left {
            self.agent_panel.state.language = self.window.ui_language();
            let action = self.agent_panel.state.on_click(hit);
            self.run_agent_panel_action(action);
        } else if !self.agent_panel.state.is_focused() {
            self.agent_panel.state.set_focused(true);
            self.window.request_redraw();
        }
        true
    }

    pub(in super::super) fn agent_panel_wheel(&mut self, lines: f64) -> bool {
        let Some(layout) = self.agent_panel_layout() else {
            return false;
        };
        let (x, y) = self.pointer.pos;
        if !layout.panel.contains(x, y) {
            return false;
        }
        self.agent_panel.state.sync_scroll(layout.max_scroll);
        let lh = self
            .window
            .metrics()
            .map_or(20.0, |m| m.line_height / m.scale.max(1.0));
        if self.agent_panel.state.on_wheel(lines, lh) {
            self.window.request_redraw();
        }
        true
    }

    pub(in super::super) fn run_agent_panel_action(&mut self, action: AgentPanelAction) {
        match action {
            AgentPanelAction::None => return,
            AgentPanelAction::Redraw => {}
            AgentPanelAction::Unfocus => {
                self.agent_panel.state.set_focused(false);
            }
            AgentPanelAction::Close => {
                self.close_agent_panel();
                return;
            }
            AgentPanelAction::StartDividerDrag => {
                self.agent_panel.dragging_divider = true;
                return;
            }
            AgentPanelAction::SendCommand(AgentCommand::Start {
                session,
                request,
                cwd,
                ..
            }) => {
                self.send_agent_start_with_assembled_context(session, request, cwd);
                self.sync_agent_needs_input();
            }
            AgentPanelAction::SendCommand(cmd) => {
                self.send_agent_command(cmd);
                self.sync_agent_needs_input();
            }
            AgentPanelAction::RefreshContext => {
                self.refresh_agent_context();
            }
            AgentPanelAction::CopyText(text) => {
                self.clipboard.set_text(text);
            }
            AgentPanelAction::OpenBlock { pane, block_id } => {
                self.open_agent_command_block(pane, block_id);
            }
            AgentPanelAction::RunInPane {
                session,
                step,
                command,
                cwd,
            } => {
                self.run_agent_command_in_pane(session, step, &command, cwd);
            }
            AgentPanelAction::ReadTerminal {
                session,
                step,
                lines,
            } => {
                let (label, text) = match self.focused_id().and_then(|id| {
                    let pane = self.ws.pane(id)?;
                    let label = self.pane_ssh_label(id).unwrap_or_else(|| {
                        pane.title.clone().unwrap_or_else(|| "Terminal".to_owned())
                    });
                    let raw = pane.terminal.recent_lines(lines.clamp(10, 200));
                    Some((
                        label,
                        bounded_redacted_tail(&raw, MAX_COMMAND_OUTPUT_TAIL_BYTES),
                    ))
                }) {
                    Some(pair) => pair,
                    None => (
                        "Terminal".to_owned(),
                        "[no active terminal pane]".to_owned(),
                    ),
                };
                self.send_agent_command(AgentCommand::TerminalSnapshot {
                    session,
                    step,
                    label,
                    text,
                });
            }
            AgentPanelAction::SendTerminalKeys {
                session,
                step,
                keys,
            } => {
                self.run_agent_send_keys(session, step, &keys);
            }
            AgentPanelAction::RememberFact {
                session: _,
                project_root,
                text,
            } => {
                let root = project_root.or_else(|| {
                    (!self.agent_panel.state.cwd.as_os_str().is_empty())
                        .then(|| self.agent_panel.state.cwd.clone())
                });
                if self.remember_fact(root.as_deref(), &text) {
                    self.refresh_agent_context();
                }
            }
            AgentPanelAction::CycleCliAgent => {
                let anchor = self
                    .agent_panel_layout()
                    .and_then(|l| l.cli_pill)
                    .map(|r| (r.x, r.bottom() + 4.0))
                    .unwrap_or((self.pointer.pos.0 as f32, self.pointer.pos.1 as f32));
                self.open_ai_picker_menu(anchor);
            }
            AgentPanelAction::NewSession => {
                self.agent_panel.state.start_new_session();
                self.refresh_agent_context();
                self.sync_agent_needs_input();
            }
            AgentPanelAction::FlipSide => {
                let lang = self.window.ui_language();
                let next = self.agent_panel.state.side.flipped(lang);
                self.agent_panel.state.side = next;
                self.config.agent_panel_side = next.as_str().to_owned();
                self.window.set_agent_panel_open(
                    true,
                    self.agent_panel.state.custom_width,
                    next.is_left(lang),
                );
                self.apply_layout();
                self.schedule_config_save();
            }
        }
        self.window.request_redraw();
    }
}
