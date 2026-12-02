//! Keyboard, IME, wheel, and pointer click handling while the command palette is open.

use std::time::Instant;

use winit::event::{KeyEvent, MouseButton};
use winit::keyboard::{Key, NamedKey};

use super::super::App;
use super::entries::{
    agent_history_entries_for, launch_agent_entries_for, model_picker_entries_for,
    ssh_palette_entries_for,
};
use crate::input::{key_shortcut_with, InputAction};
use crate::render::scene::palette::PaletteHit;
use crate::ui::notifications::jump_target;
use crate::ui::palette::{matches, visible_window_in, PaletteCmd, PaletteMode, RenameCmd};
use crate::workflows::ConfirmCmd;

impl App {
    /// A key while the palette is open; nothing reaches the program. Returns true when the
    /// window should close (the command run closed the last pane).
    pub(in super::super) fn handle_palette_key(&mut self, event: &KeyEvent) -> bool {
        if !event.state.is_pressed() {
            return false;
        }
        // The palette shortcuts switch between its modes, or close it from its own.
        match key_shortcut_with(event, self.modifiers, &self.keybindings) {
            Some(InputAction::CommandPalette) => {
                self.toggle_palette_mode(PaletteMode::Commands);
                return false;
            }
            Some(InputAction::NotificationList) => {
                self.toggle_palette_mode(PaletteMode::Notifications);
                return false;
            }
            Some(InputAction::SearchAll) => {
                self.toggle_palette_mode(PaletteMode::Search);
                return false;
            }
            Some(InputAction::RenameTab) => {
                self.toggle_palette_mode(PaletteMode::RenameTab);
                return false;
            }
            Some(InputAction::OpenProject) => {
                self.toggle_palette_mode(PaletteMode::Projects);
                return false;
            }
            Some(InputAction::ConnectSsh) => {
                self.toggle_palette_mode(PaletteMode::Ssh);
                return false;
            }
            Some(InputAction::QuickHints) => {
                self.toggle_palette_mode(PaletteMode::Hints);
                return false;
            }
            Some(InputAction::Settings) => {
                self.close_palette();
                self.open_settings();
                return false;
            }
            _ => {}
        }
        let modifiers = self.modifiers;
        let Some(open) = self.palette.as_mut() else {
            return false;
        };

        if let Some(pending) = open.pending_trust.as_mut() {
            let cmd_count = open.workflows.project().map_or(0, |p| p.commands.len());
            match pending.confirm.key(&event.logical_key, cmd_count) {
                ConfirmCmd::None => self.sync_palette(),
                ConfirmCmd::Cancel => {
                    open.pending_trust = None;
                    self.sync_palette();
                }
                ConfirmCmd::Trust => self.confirm_pending_trust(),
            }
            return false;
        }

        let (key, text) = (&event.logical_key, event.text.as_deref());
        if open.state.mode == PaletteMode::Search {
            self.search_all_key(key, text, modifiers);
            return false;
        }
        match open.state.mode {
            PaletteMode::Commands => match open.state.key(&open.entries, key, text, modifiers) {
                PaletteCmd::Run(id) => return self.activate_palette_id(id),
                PaletteCmd::Close => self.close_palette(),
                PaletteCmd::None | PaletteCmd::Choose(_) => self.sync_palette(),
            },
            PaletteMode::Notifications => {
                let list = self.notification_history.newest_first();
                match open.state.key_in(&list, key, text, modifiers) {
                    PaletteCmd::Choose(i) => {
                        let target = list
                            .get(i)
                            .and_then(|e| jump_target(e, |id| self.ws.pane(id).is_some()));
                        self.jump_or_stay(target);
                    }
                    PaletteCmd::Close => self.close_palette(),
                    PaletteCmd::None | PaletteCmd::Run(_) => self.sync_palette(),
                }
            }
            PaletteMode::RenameTab => match open.state.rename_key(key, text, modifiers) {
                RenameCmd::Edit => self.sync_palette(),
                RenameCmd::Cancel => self.close_palette(),
                RenameCmd::Save(title) => self.save_tab_title(title),
            },
            PaletteMode::CloseOtherPanes => {
                if matches!(
                    key,
                    Key::Named(
                        NamedKey::ArrowUp
                            | NamedKey::ArrowDown
                            | NamedKey::Enter
                            | NamedKey::Escape
                    )
                ) {
                    match open.state.key_list(2, key, None, modifiers) {
                        PaletteCmd::Choose(0) => self.confirm_close_others(),
                        PaletteCmd::Choose(_) | PaletteCmd::Close => self.close_palette(),
                        _ => self.sync_palette(),
                    }
                }
            }
            PaletteMode::Search => {}
            PaletteMode::Projects => {
                let items = self.projects.items();
                match open.state.key_in(items, key, text, modifiers) {
                    PaletteCmd::Choose(i) => {
                        if let Some(path) = items.get(i).map(|p| p.path.clone()) {
                            self.close_palette();
                            self.open_project(path, modifiers.alt_key());
                        }
                    }
                    PaletteCmd::Close => self.close_palette(),
                    PaletteCmd::None | PaletteCmd::Run(_) => self.sync_palette(),
                }
            }
            PaletteMode::SaveLayout => match open.state.rename_key(key, text, modifiers) {
                RenameCmd::Edit => self.sync_palette(),
                RenameCmd::Cancel => self.close_palette(),
                RenameCmd::Save(Some(name)) => {
                    self.close_palette();
                    self.save_named_layout(&name);
                }
                RenameCmd::Save(None) => self.sync_palette(),
            },
            PaletteMode::OpenLayout => {
                let list = self.layouts.layouts();
                match open.state.key_in(list, key, text, modifiers) {
                    PaletteCmd::Choose(i) => {
                        if let Some(name) = list.get(i).map(|l| l.name.clone()) {
                            self.close_palette();
                            self.open_named_layout(&name);
                        }
                    }
                    PaletteCmd::Close => self.close_palette(),
                    PaletteCmd::None | PaletteCmd::Run(_) => self.sync_palette(),
                }
            }
            PaletteMode::DeleteLayout => {
                let list = self.layouts.layouts();
                match open.state.key_in(list, key, text, modifiers) {
                    PaletteCmd::Choose(i) => {
                        if let Some(name) = list.get(i).map(|l| l.name.clone()) {
                            self.close_palette();
                            self.delete_named_layout(&name);
                        }
                    }
                    PaletteCmd::Close => self.close_palette(),
                    PaletteCmd::None | PaletteCmd::Run(_) => self.sync_palette(),
                }
            }
            PaletteMode::LaunchAgent => {
                let entries = launch_agent_entries_for(&self.agent_panel.state);
                match open.state.key_in(&entries, key, text, modifiers) {
                    PaletteCmd::Choose(i) => {
                        if let Some(program) = entries.get(i).map(|e| e.program.clone()) {
                            self.close_palette();
                            self.launch_agent_cli(&program, modifiers.alt_key());
                        }
                    }
                    PaletteCmd::Close => self.close_palette(),
                    PaletteCmd::None | PaletteCmd::Run(_) => self.sync_palette(),
                }
            }
            PaletteMode::Ssh => {
                let entries = ssh_palette_entries_for(
                    &self.recent_ssh,
                    &self.ssh_hosts,
                    &open.state.query,
                    self.window.ui_language(),
                );
                match open.state.key_in(&entries, key, text, modifiers) {
                    PaletteCmd::Choose(i) => {
                        if let Some(dest) = entries.get(i).map(|e| e.destination.clone()) {
                            self.close_palette();
                            self.connect_ssh_input(&dest, modifiers.alt_key());
                        }
                    }
                    PaletteCmd::Close => self.close_palette(),
                    PaletteCmd::None | PaletteCmd::Run(_) => self.sync_palette(),
                }
            }
            PaletteMode::ModelPicker => {
                let entries = model_picker_entries_for(
                    &self.config,
                    &self.agent_panel.state.available_clis,
                    &self.agent_panel.models_cache,
                    &open.state.query,
                    self.window.ui_language(),
                );
                match open.state.key_in(&entries, key, text, modifiers) {
                    PaletteCmd::Choose(i) => {
                        if let Some(model_id) = entries.get(i).map(|e| e.id.clone()) {
                            self.close_palette();
                            self.select_ai_model(model_id);
                        }
                    }
                    PaletteCmd::Close => self.close_palette(),
                    PaletteCmd::None | PaletteCmd::Run(_) => self.sync_palette(),
                }
            }
            PaletteMode::AgentHistory => {
                let entries = agent_history_entries_for(&open.journals);
                match open.state.key_in(&entries, key, text, modifiers) {
                    PaletteCmd::Choose(i) => {
                        if let Some(path) = entries.get(i).map(|e| e.path.clone()) {
                            self.close_palette();
                            self.restore_agent_journal(path);
                        }
                    }
                    PaletteCmd::Close => self.close_palette(),
                    PaletteCmd::None | PaletteCmd::Run(_) => self.sync_palette(),
                }
            }
            PaletteMode::Hints => {
                let hints = open.hints.clone();
                match open.state.key_in(&hints, key, text, modifiers) {
                    PaletteCmd::Choose(i) => {
                        if let Some(hint) = hints.get(i).cloned() {
                            self.close_palette();
                            self.activate_terminal_hint(hint, modifiers.shift_key());
                        }
                    }
                    PaletteCmd::Close => self.close_palette(),
                    PaletteCmd::None | PaletteCmd::Run(_) => self.sync_palette(),
                }
            }
            PaletteMode::WorkflowParams => match key {
                Key::Named(NamedKey::Escape) => self.close_palette(),
                Key::Named(NamedKey::Tab) => {
                    if let Some(pending) = open.pending_params.as_mut() {
                        if let Some(slot) = pending.values.get_mut(pending.step) {
                            *slot = open.state.query.clone();
                        }
                        let len = pending.params.len().max(1);
                        pending.step = if modifiers.shift_key() {
                            (pending.step + len - 1) % len
                        } else {
                            (pending.step + 1) % len
                        };
                        open.state.query = pending
                            .values
                            .get(pending.step)
                            .cloned()
                            .unwrap_or_default();
                    }
                    self.sync_palette();
                }
                Key::Named(NamedKey::Enter) => {
                    self.advance_workflow_params(modifiers.alt_key());
                }
                _ => {
                    let _ = open.state.key_list(1, key, text, modifiers);
                    self.sync_palette();
                }
            },
        }
        false
    }

    /// Scroll the open palette list with the mouse wheel or trackpad (`lines > 0` up, `< 0` down).
    pub(in super::super) fn on_palette_wheel(&mut self, lines: f64) {
        let Some(open) = self.palette.as_mut() else {
            return;
        };
        let steps = open.scroll_steps.add(lines / 1.5);
        if steps == 0 {
            return;
        }
        let delta = -(steps as isize);
        if let Some(pending) = open.pending_trust.as_mut() {
            let cmd_count = open.workflows.project().map_or(0, |p| p.commands.len());
            if cmd_count > 0 {
                let max = (cmd_count - 1) as isize;
                let next = (pending.confirm.scroll as isize + delta).clamp(0, max) as usize;
                if next != pending.confirm.scroll {
                    pending.confirm.scroll = next;
                    self.sync_palette();
                }
            }
            return;
        }
        let len = match open.state.mode {
            PaletteMode::Commands => matches(&open.entries, &open.state.query).len(),
            PaletteMode::Notifications => {
                let list = self.notification_history.newest_first();
                matches(&list, &open.state.query).len()
            }
            PaletteMode::CloseOtherPanes => 2,
            PaletteMode::Search => open.search.hits().len(),
            PaletteMode::Projects => matches(self.projects.items(), &open.state.query).len(),
            PaletteMode::OpenLayout | PaletteMode::DeleteLayout => {
                matches(self.layouts.layouts(), &open.state.query).len()
            }
            PaletteMode::LaunchAgent => {
                let entries = launch_agent_entries_for(&self.agent_panel.state);
                matches(&entries, &open.state.query).len()
            }
            PaletteMode::Ssh => {
                let entries = ssh_palette_entries_for(
                    &self.recent_ssh,
                    &self.ssh_hosts,
                    &open.state.query,
                    self.window.ui_language(),
                );
                matches(&entries, &open.state.query).len()
            }
            PaletteMode::ModelPicker => {
                let entries = model_picker_entries_for(
                    &self.config,
                    &self.agent_panel.state.available_clis,
                    &self.agent_panel.models_cache,
                    &open.state.query,
                    self.window.ui_language(),
                );
                matches(&entries, &open.state.query).len()
            }
            PaletteMode::AgentHistory => {
                let entries = agent_history_entries_for(&open.journals);
                matches(&entries, &open.state.query).len()
            }
            PaletteMode::Hints => matches(&open.hints, &open.state.query).len(),
            PaletteMode::RenameTab | PaletteMode::SaveLayout | PaletteMode::WorkflowParams => 0,
        };
        if open.state.scroll_by(len, delta) {
            self.sync_palette();
        }
    }

    /// A mouse press while the palette is open. Clicking outside closes the palette and consumes
    /// the click so nothing reaches panes or tabs; left-clicking a row chooses it (in the trust
    /// confirmation, the first row trusts). Returns true when the window should close.
    pub(in super::super) fn on_palette_mouse_press(&mut self, button: MouseButton) -> bool {
        let (x, y) = self.pointer.pos;
        let row = match self.window.palette_hit(x, y) {
            PaletteHit::Outside => {
                self.close_palette();
                return false;
            }
            PaletteHit::Item(row) if button == MouseButton::Left => row,
            PaletteHit::Inside | PaletteHit::Item(_) => return false,
        };
        let Some(open) = self.palette.as_ref() else {
            return false;
        };
        if open.pending_trust.is_some() {
            if row == 0 {
                self.confirm_pending_trust();
            }
            return false;
        }
        let state = &open.state;
        match state.mode {
            PaletteMode::Commands => {
                let results = matches(&open.entries, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                match results.get(shown.start + row) {
                    Some(&i) => {
                        let id = open.entries[i].id.clone();
                        self.activate_palette_id(id)
                    }
                    None => false,
                }
            }
            PaletteMode::Notifications => {
                let list = self.notification_history.newest_first();
                let results = matches(&list, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                if let Some(&i) = results.get(shown.start + row) {
                    let target = jump_target(list[i], |id| self.ws.pane(id).is_some());
                    self.jump_or_stay(target);
                }
                false
            }
            PaletteMode::RenameTab => {
                let title = open.state.tab_title();
                self.save_tab_title(title);
                false
            }
            PaletteMode::CloseOtherPanes => {
                let shown = visible_window_in(2, open.state.selected, self.palette_capacity());
                if shown.start + row == 0 {
                    self.confirm_close_others();
                } else {
                    self.close_palette();
                }
                false
            }
            PaletteMode::Search => {
                let hits = open.search.hits();
                let shown = visible_window_in(hits.len(), state.selected, self.palette_capacity());
                let hit = hits.get(shown.start + row).cloned();
                self.jump_to_hit(hit);
                false
            }
            PaletteMode::Projects => {
                let items = self.projects.items();
                let results = matches(items, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                if let Some(path) = results
                    .get(shown.start + row)
                    .and_then(|&i| items.get(i))
                    .map(|p| p.path.clone())
                {
                    let split = self.modifiers.alt_key();
                    self.close_palette();
                    self.open_project(path, split);
                }
                false
            }
            PaletteMode::SaveLayout => {
                if let Some(name) = open.state.tab_title() {
                    self.close_palette();
                    self.save_named_layout(&name);
                }
                false
            }
            PaletteMode::OpenLayout => {
                let list = self.layouts.layouts();
                let results = matches(list, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                if let Some(name) = results
                    .get(shown.start + row)
                    .and_then(|&i| list.get(i))
                    .map(|l| l.name.clone())
                {
                    self.close_palette();
                    self.open_named_layout(&name);
                }
                false
            }
            PaletteMode::DeleteLayout => {
                let list = self.layouts.layouts();
                let results = matches(list, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                if let Some(name) = results
                    .get(shown.start + row)
                    .and_then(|&i| list.get(i))
                    .map(|l| l.name.clone())
                {
                    self.close_palette();
                    self.delete_named_layout(&name);
                }
                false
            }
            PaletteMode::LaunchAgent => {
                let entries = launch_agent_entries_for(&self.agent_panel.state);
                let results = matches(&entries, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                if let Some(program) = results
                    .get(shown.start + row)
                    .and_then(|&i| entries.get(i))
                    .map(|e| e.program.clone())
                {
                    let new_tab = self.modifiers.alt_key();
                    self.close_palette();
                    self.launch_agent_cli(&program, new_tab);
                }
                false
            }
            PaletteMode::Ssh => {
                let entries = ssh_palette_entries_for(
                    &self.recent_ssh,
                    &self.ssh_hosts,
                    &state.query,
                    self.window.ui_language(),
                );
                let results = matches(&entries, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                if let Some(dest) = results
                    .get(shown.start + row)
                    .and_then(|&i| entries.get(i))
                    .map(|e| e.destination.clone())
                {
                    let split = self.modifiers.alt_key();
                    self.close_palette();
                    self.connect_ssh_input(&dest, split);
                }
                false
            }
            PaletteMode::ModelPicker => {
                let entries = model_picker_entries_for(
                    &self.config,
                    &self.agent_panel.state.available_clis,
                    &self.agent_panel.models_cache,
                    &state.query,
                    self.window.ui_language(),
                );
                let results = matches(&entries, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                if let Some(model_id) = results
                    .get(shown.start + row)
                    .and_then(|&i| entries.get(i))
                    .map(|e| e.id.clone())
                {
                    self.close_palette();
                    self.select_ai_model(model_id);
                }
                false
            }
            PaletteMode::AgentHistory => {
                let entries = agent_history_entries_for(&open.journals);
                let results = matches(&entries, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                if let Some(path) = results
                    .get(shown.start + row)
                    .and_then(|&i| entries.get(i))
                    .map(|e| e.path.clone())
                {
                    self.close_palette();
                    self.restore_agent_journal(path);
                }
                false
            }
            PaletteMode::Hints => {
                let results = matches(&open.hints, &state.query);
                let shown =
                    visible_window_in(results.len(), state.selected, self.palette_capacity());
                if let Some(hint) = results
                    .get(shown.start + row)
                    .and_then(|&i| open.hints.get(i))
                    .cloned()
                {
                    let paste = self.modifiers.shift_key();
                    self.close_palette();
                    self.activate_terminal_hint(hint, paste);
                }
                false
            }
            PaletteMode::WorkflowParams => {
                let to_composer = self.modifiers.alt_key();
                self.advance_workflow_params(to_composer);
                false
            }
        }
    }

    /// Text committed by an input method while the palette is open (Arabic typing).
    pub(in super::super) fn palette_text(&mut self, text: &str) {
        if let Some(open) = self.palette.as_mut() {
            if open.pending_trust.is_some() || open.state.mode == PaletteMode::CloseOtherPanes {
                return;
            }
            open.state.push_text(text);
            if open.state.mode == PaletteMode::Search {
                open.search.query_changed(&open.state.query, Instant::now());
            }
            self.sync_palette();
        }
    }
}
