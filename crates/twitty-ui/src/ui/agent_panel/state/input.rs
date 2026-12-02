//! Keyboard, IME, pointer, wheel, and prompt-history input handling for the Agent panel.

use twitty_ai::engine::model::{Decision, StepId, StepKind};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey};

use super::super::layout::AgentPanelHit;
use super::super::session::{CardButton, CardEditMode};
use super::super::EXAMPLE_CHIPS;
use super::{AgentFocus, AgentPanelAction, AgentPanelState};
use crate::composer::editor::TextEditor;

impl AgentPanelState {
    /// Handle one key press while the agent panel has focus.
    pub fn on_key(
        &mut self,
        logical_key: &Key,
        physical: Option<KeyCode>,
        text: Option<&str>,
        modifiers: ModifiersState,
    ) -> AgentPanelAction {
        if self.inspector_open {
            return self.on_inspector_key(logical_key);
        }
        if self.edit_mode.is_some() {
            return self.on_card_edit_key(logical_key, text, modifiers);
        }
        if self.focus == AgentFocus::Card {
            return self.on_card_key(logical_key, physical, modifiers);
        }
        self.on_composer_key(logical_key, text, modifiers)
    }

    /// Commit IME text (e.g. Arabic) into the active editor.
    pub fn on_ime_commit(&mut self, text: &str) -> AgentPanelAction {
        if text.is_empty() {
            return AgentPanelAction::None;
        }
        if let Some(edit) = &mut self.edit_mode {
            edit.editor_mut().set_preedit(None);
            edit.editor_mut().insert_text(text);
            return AgentPanelAction::Redraw;
        }
        if !self.inspector_open && self.focus == AgentFocus::Composer {
            self.composer.set_preedit(None);
            self.composer.insert_text(text);
            return AgentPanelAction::Redraw;
        }
        AgentPanelAction::None
    }

    /// Update inline IME preedit in the active editor.
    pub fn on_ime_preedit(&mut self, preedit: Option<(String, Option<(usize, usize)>)>) -> bool {
        if let Some(edit) = &mut self.edit_mode {
            edit.editor_mut().set_preedit(preedit);
            return true;
        }
        if self.is_focused() && !self.inspector_open && self.focus == AgentFocus::Composer {
            self.composer.set_preedit(preedit);
            return true;
        }
        false
    }

    /// Paste clipboard text into whichever editor is active.
    pub fn paste_text(&mut self, text: &str) -> AgentPanelAction {
        if text.is_empty() {
            return AgentPanelAction::None;
        }
        if let Some(edit) = &mut self.edit_mode {
            edit.editor_mut().insert_text(text);
            return AgentPanelAction::Redraw;
        }
        if !self.inspector_open {
            self.focus = AgentFocus::Composer;
            self.composer.insert_text(text);
            return AgentPanelAction::Redraw;
        }
        AgentPanelAction::None
    }

    fn on_inspector_key(&mut self, logical_key: &Key) -> AgentPanelAction {
        match logical_key {
            Key::Named(NamedKey::Escape) => self.toggle_inspector(),
            Key::Named(NamedKey::ArrowUp) => {
                if self.inspector_selected > 0 {
                    self.inspector_selected -= 1;
                    AgentPanelAction::Redraw
                } else {
                    AgentPanelAction::None
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if self.inspector_selected + 1 < self.context.items.len() {
                    self.inspector_selected += 1;
                    AgentPanelAction::Redraw
                } else {
                    AgentPanelAction::None
                }
            }
            Key::Named(NamedKey::Space | NamedKey::Enter) => {
                self.toggle_context_item(self.inspector_selected)
            }
            _ => AgentPanelAction::None,
        }
    }

    fn on_card_edit_key(
        &mut self,
        logical_key: &Key,
        text: Option<&str>,
        modifiers: ModifiersState,
    ) -> AgentPanelAction {
        let is_patch = self.edit_mode.as_ref().is_some_and(CardEditMode::is_patch);
        match logical_key {
            Key::Named(NamedKey::Escape) => return self.cancel_edit(),
            Key::Named(NamedKey::Enter) => {
                if is_patch {
                    if modifiers.control_key() {
                        return self.submit_edit();
                    }
                    if let Some(edit) = &mut self.edit_mode {
                        edit.editor_mut().insert_newline();
                        return AgentPanelAction::Redraw;
                    }
                } else if modifiers.shift_key() {
                    if let Some(edit) = &mut self.edit_mode {
                        edit.editor_mut().insert_newline();
                        return AgentPanelAction::Redraw;
                    }
                } else {
                    return self.submit_edit();
                }
            }
            _ => {}
        }
        if let Some(edit) = &mut self.edit_mode {
            if apply_editor_key(edit.editor_mut(), logical_key, text, modifiers) {
                return AgentPanelAction::Redraw;
            }
        }
        AgentPanelAction::None
    }

    fn on_card_key(
        &mut self,
        logical_key: &Key,
        physical: Option<KeyCode>,
        modifiers: ModifiersState,
    ) -> AgentPanelAction {
        let active_step = self.selected_or_waiting_step_id();
        let waiting_entry = active_step.and_then(|id| {
            self.active_session()
                .and_then(|s| s.step(id))
                .filter(|e| e.is_waiting())
                .cloned()
        });

        if let Some(entry) = waiting_entry {
            let step_id = entry.step.id;
            let buttons = entry.waiting_buttons();
            match logical_key {
                Key::Named(NamedKey::Enter) if modifiers.is_empty() => {
                    let btn = buttons
                        .get(self.focused_button)
                        .copied()
                        .unwrap_or(CardButton::Primary);
                    return self.activate_card_button(step_id, btn);
                }
                Key::Named(NamedKey::Space) if modifiers.is_empty() => {
                    if let Some(&btn) = buttons.get(self.focused_button) {
                        return self.activate_card_button(step_id, btn);
                    }
                }
                Key::Named(NamedKey::Tab) => {
                    if !buttons.is_empty() {
                        if modifiers.shift_key() {
                            self.focused_button =
                                (self.focused_button + buttons.len() - 1) % buttons.len();
                        } else {
                            self.focused_button = (self.focused_button + 1) % buttons.len();
                        }
                        return AgentPanelAction::Redraw;
                    }
                }
                Key::Named(NamedKey::Escape) => {
                    if matches!(entry.step.kind, StepKind::LimitReached { .. }) {
                        return self.decide(step_id, Decision::Deny);
                    }
                    self.focus = AgentFocus::Composer;
                    return AgentPanelAction::Unfocus;
                }
                _ => {}
            }
            if modifiers.is_empty() || modifiers == ModifiersState::SHIFT {
                let letter = key_ascii_letter(logical_key, physical);
                match letter {
                    Some('e')
                        if matches!(
                            entry.step.kind,
                            StepKind::Command { .. } | StepKind::Patch { .. }
                        ) =>
                    {
                        return self.begin_edit(step_id);
                    }
                    Some('d') => {
                        return self.decide(step_id, Decision::Deny);
                    }
                    _ => {}
                }
            }
        }

        // General timeline navigation while focused on cards.
        match logical_key {
            Key::Named(NamedKey::ArrowUp) => self.move_selection(-1),
            Key::Named(NamedKey::ArrowDown) => self.move_selection(1),
            Key::Named(NamedKey::End) => self.jump_to_latest(),
            Key::Named(NamedKey::Tab) => {
                self.focus = AgentFocus::Composer;
                AgentPanelAction::Redraw
            }
            Key::Named(NamedKey::Escape) => {
                self.focus = AgentFocus::Composer;
                AgentPanelAction::Unfocus
            }
            Key::Named(NamedKey::Space | NamedKey::Enter) => {
                if let Some(step_id) = active_step {
                    if let Some(btn) = self
                        .active_session()
                        .and_then(|s| s.step(step_id))
                        .and_then(|e| e.buttons(false).first().copied())
                    {
                        return self.activate_card_button(step_id, btn);
                    }
                }
                AgentPanelAction::None
            }
            _ => AgentPanelAction::None,
        }
    }

    fn on_composer_key(
        &mut self,
        logical_key: &Key,
        text: Option<&str>,
        modifiers: ModifiersState,
    ) -> AgentPanelAction {
        match logical_key {
            Key::Named(NamedKey::Escape) => {
                if !self.composer.is_empty() {
                    self.composer.clear();
                    return AgentPanelAction::Redraw;
                }
                if self.needs_input() {
                    self.focus = AgentFocus::Card;
                    return AgentPanelAction::Redraw;
                }
                return AgentPanelAction::Unfocus;
            }
            Key::Named(NamedKey::Tab) if modifiers.is_empty() && self.composer.is_empty() => {
                if !self.steps().is_empty() {
                    self.focus = AgentFocus::Card;
                    if self.selected_step.is_none() {
                        self.selected_step = self.steps().last().map(|s| s.step.id);
                    }
                    return AgentPanelAction::Redraw;
                }
            }
            Key::Named(NamedKey::Enter) => {
                if modifiers.shift_key() {
                    self.composer.insert_newline();
                    return AgentPanelAction::Redraw;
                }
                let prompt = self.composer.text().to_owned();
                return self.submit_prompt(prompt);
            }
            Key::Named(NamedKey::ArrowUp)
                if modifiers.is_empty() && self.composer.is_on_first_line() =>
            {
                if self.history_prev() {
                    return AgentPanelAction::Redraw;
                }
                if self.composer.is_empty() && !self.steps().is_empty() {
                    self.focus = AgentFocus::Card;
                    self.selected_step = self.steps().last().map(|s| s.step.id);
                    return AgentPanelAction::Redraw;
                }
            }
            Key::Named(NamedKey::ArrowDown)
                if modifiers.is_empty()
                    && self.composer.is_on_last_line()
                    && self.history_cursor.is_some()
                    && self.history_next() =>
            {
                return AgentPanelAction::Redraw;
            }
            _ => {}
        }
        if apply_editor_key(&mut self.composer, logical_key, text, modifiers) {
            self.history_cursor = None;
            return AgentPanelAction::Redraw;
        }
        AgentPanelAction::None
    }

    fn selected_or_waiting_step_id(&self) -> Option<StepId> {
        let sess = self.active_session()?;
        if let Some(id) = self.selected_step {
            if sess.step(id).is_some() {
                return Some(id);
            }
        }
        sess.waiting_step()
            .or_else(|| sess.steps.last())
            .map(|e| e.step.id)
    }

    fn move_selection(&mut self, delta: isize) -> AgentPanelAction {
        let Some(sess) = self.active_session() else {
            return AgentPanelAction::None;
        };
        if sess.steps.is_empty() {
            return AgentPanelAction::None;
        }
        let cur = self
            .selected_step
            .and_then(|id| sess.steps.iter().position(|e| e.step.id == id))
            .unwrap_or(sess.steps.len().saturating_sub(1));
        let next = (cur as isize + delta).clamp(0, (sess.steps.len() - 1) as isize) as usize;
        self.selected_step = Some(sess.steps[next].step.id);
        self.focused_button = 0;
        AgentPanelAction::Redraw
    }

    fn history_prev(&mut self) -> bool {
        if self.history.is_empty() {
            return false;
        }
        let next_idx = match self.history_cursor {
            None => {
                self.history_draft = self.composer.text().to_owned();
                self.history.len() - 1
            }
            Some(0) => return false,
            Some(i) => i - 1,
        };
        self.history_cursor = Some(next_idx);
        self.composer.set_text(self.history[next_idx].clone());
        true
    }

    fn history_next(&mut self) -> bool {
        let Some(cur) = self.history_cursor else {
            return false;
        };
        if cur + 1 < self.history.len() {
            let next_idx = cur + 1;
            self.history_cursor = Some(next_idx);
            self.composer.set_text(self.history[next_idx].clone());
        } else {
            self.history_cursor = None;
            let draft = std::mem::take(&mut self.history_draft);
            self.composer.set_text(draft);
        }
        true
    }

    /// Scroll the body timeline by `lines` wheel notches (positive = scroll up toward older steps,
    /// matching Twitty's `wheel_lines` convention).
    pub fn on_wheel(&mut self, lines: f64, line_height_logical: f32) -> bool {
        if self.inspector_open || self.max_scroll <= 0.0 {
            return false;
        }
        let step = (lines as f32) * line_height_logical.max(16.0) * 1.5;
        let old = self.scroll_y.clamp(0.0, self.max_scroll);
        let next = (old - step).clamp(0.0, self.max_scroll);
        self.scroll_y = next;
        self.pinned_to_bottom = (self.max_scroll - next) <= 2.0;
        (next - old).abs() > 0.25
    }

    /// Update scroll limits from the latest computed layout.
    pub fn sync_scroll(&mut self, max_scroll: f32) {
        self.max_scroll = max_scroll.max(0.0);
        if self.pinned_to_bottom {
            self.scroll_y = self.max_scroll;
        } else {
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll);
        }
    }

    /// Handle a left click on `hit`.
    pub fn on_click(&mut self, hit: AgentPanelHit) -> AgentPanelAction {
        match hit {
            AgentPanelHit::Outside => {
                if self.focused {
                    self.focused = false;
                    return AgentPanelAction::Unfocus;
                }
                AgentPanelAction::None
            }
            AgentPanelHit::Divider => {
                self.focused = true;
                AgentPanelAction::StartDividerDrag
            }
            AgentPanelHit::Close => AgentPanelAction::Close,
            AgentPanelHit::NewSession => AgentPanelAction::NewSession,
            AgentPanelHit::FlipSide => AgentPanelAction::FlipSide,
            AgentPanelHit::Stop => self.stop_run(),
            AgentPanelHit::SwitchCli => AgentPanelAction::CycleCliAgent,
            AgentPanelHit::JumpToLatest => self.jump_to_latest(),
            AgentPanelHit::ContextStrip => {
                self.focused = true;
                self.toggle_inspector()
            }
            AgentPanelHit::InspectorClose | AgentPanelHit::InspectorBackdrop => {
                if self.inspector_open {
                    self.toggle_inspector()
                } else {
                    AgentPanelAction::None
                }
            }
            AgentPanelHit::InspectorToggle(idx) => {
                self.focused = true;
                self.toggle_context_item(idx)
            }
            AgentPanelHit::ExampleChip(idx) => {
                self.focused = true;
                if let Some(chip) = EXAMPLE_CHIPS.get(idx) {
                    let prompt = chip.label(self.language).to_owned();
                    self.submit_prompt(prompt)
                } else {
                    AgentPanelAction::None
                }
            }
            AgentPanelHit::Composer => {
                self.focused = true;
                self.inspector_open = false;
                self.focus = AgentFocus::Composer;
                AgentPanelAction::Redraw
            }
            AgentPanelHit::Send => {
                self.focused = true;
                let prompt = self.composer.text().to_owned();
                self.submit_prompt(prompt)
            }
            AgentPanelHit::Card { step, button } => {
                self.focused = true;
                self.inspector_open = false;
                self.focus = AgentFocus::Card;
                self.selected_step = Some(step);
                self.focused_button = 0;
                match button {
                    Some(btn) => self.activate_card_button(step, btn),
                    None => AgentPanelAction::Redraw,
                }
            }
            AgentPanelHit::Inside => {
                self.focused = true;
                AgentPanelAction::Redraw
            }
        }
    }
}

fn key_ascii_letter(logical_key: &Key, physical: Option<KeyCode>) -> Option<char> {
    if let Key::Character(ch) = logical_key {
        let mut chars = ch.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_alphabetic() {
                return Some(c.to_ascii_lowercase());
            }
        }
    }
    match physical {
        Some(KeyCode::KeyE) => Some('e'),
        Some(KeyCode::KeyD) => Some('d'),
        _ => None,
    }
}

/// Apply standard editing keys to a [`TextEditor`] (shared by footer composer & card editors).
fn apply_editor_key(
    editor: &mut TextEditor,
    logical_key: &Key,
    text: Option<&str>,
    modifiers: ModifiersState,
) -> bool {
    let ctrl = modifiers.control_key();
    let shift = modifiers.shift_key();
    let alt = modifiers.alt_key();
    match logical_key {
        Key::Named(NamedKey::Backspace) => {
            if ctrl || alt {
                editor.delete_word_backward();
            } else {
                editor.backspace();
            }
            true
        }
        Key::Named(NamedKey::Delete) => {
            if ctrl || alt {
                editor.delete_word_forward();
            } else {
                editor.delete_forward();
            }
            true
        }
        Key::Named(NamedKey::ArrowLeft) => {
            if ctrl || alt {
                editor.move_word_visual_left(shift);
            } else {
                editor.move_visual_left(shift);
            }
            true
        }
        Key::Named(NamedKey::ArrowRight) => {
            if ctrl || alt {
                editor.move_word_visual_right(shift);
            } else {
                editor.move_visual_right(shift);
            }
            true
        }
        Key::Named(NamedKey::ArrowUp) => {
            editor.move_up(shift);
            true
        }
        Key::Named(NamedKey::ArrowDown) => {
            editor.move_down(shift);
            true
        }
        Key::Named(NamedKey::Home) => {
            editor.move_home(ctrl, shift);
            true
        }
        Key::Named(NamedKey::End) => {
            editor.move_end(ctrl, shift);
            true
        }
        Key::Character(ch) if ctrl && !alt => match ch.to_ascii_lowercase().as_str() {
            "a" => {
                editor.select_all();
                true
            }
            "z" if shift => {
                editor.redo();
                true
            }
            "z" => {
                editor.undo();
                true
            }
            "y" => {
                editor.redo();
                true
            }
            _ => false,
        },
        Key::Named(NamedKey::Space) if !ctrl && !alt => {
            editor.insert_text(" ");
            true
        }
        _ => {
            if ctrl || alt {
                return false;
            }
            let payload = text.or(match logical_key {
                Key::Character(s) => Some(s.as_str()),
                _ => None,
            });
            if let Some(s) = payload {
                if !s.is_empty() && !s.chars().all(char::is_control) {
                    editor.insert_text(s);
                    return true;
                }
            }
            false
        }
    }
}
