//! Right-click menus on panes, command blocks, tabs and the window chrome: what each lists and
//! running the chosen row. Geometry and the menu model live in `ui::context_menu`.

use crate::vt::TermMode;
use winit::event::{ElementState, KeyEvent, MouseButton};
use winit::keyboard::{Key, NamedKey};

use super::App;
use crate::blocks::cards::BlockButton;
use crate::blocks::BlockStatus;
use crate::layout::PaneId;
use crate::ui::chrome::{t, UiLanguage};
use crate::ui::context_menu::{
    BlockAction, ContextMenu, MenuAction, MenuButton, MenuEffect, MenuEntry, MenuKey,
};
use crate::ui::hit::Hit;

/// An open menu and the pane it was opened on.
#[derive(Clone, Debug)]
pub(super) struct ContextMenuHost {
    pub menu: ContextMenu,
    pub pane: Option<PaneId>,
}

impl App {
    pub(super) fn context_menu_open(&self) -> bool {
        self.context_menu.is_some()
    }

    pub(super) fn close_context_menu(&mut self) {
        if self.context_menu.take().is_some() {
            self.window.request_redraw();
        }
    }

    /// A row for built-in command `name`, titled and with its shortcut as the palette shows it.
    fn command_entry(&self, name: &'static str) -> MenuEntry {
        let title = crate::commands::all()
            .into_iter()
            .find(|c| c.name == name)
            .map_or(name, |c| match self.window.ui_language() {
                UiLanguage::English => c.title_en,
                UiLanguage::Arabic => c.title_ar,
            });
        MenuEntry::item(title, MenuAction::Command(name))
            .with_shortcut(self.keybindings.display_shortcut(name))
    }

    /// Open the menu for what is under the pointer. Returns false when there is nothing to show
    /// (the press then goes on as usual).
    pub(super) fn open_context_menu(&mut self, hit: &Hit) -> bool {
        let (x, y) = self.pointer.pos;
        let (entries, pane) = match *hit {
            Hit::Pane(id) => (self.pane_menu(id, x, y), Some(id)),
            Hit::Tab(index) => (self.tab_menu(index), None),
            Hit::TabBar | Hit::ChromeBackground | Hit::Nothing => (
                vec![
                    self.command_entry("tab.new"),
                    self.command_entry("palette.open"),
                    MenuEntry::Separator,
                    self.command_entry("settings.open"),
                ],
                None,
            ),
            Hit::Divider(_) | Hit::Chrome(_) => return false,
        };
        let Some(menu) = ContextMenu::new(entries, (x as f32, y as f32)) else {
            return false;
        };
        if let Some(id) = pane {
            self.focus_pane(id);
        }
        self.context_menu = Some(ContextMenuHost { menu, pane });
        self.window.set_block_hover(None);
        self.window.request_redraw();
        true
    }

    /// Open a direct interactive picker menu for choosing any CLI agent (`codex`, `claude`,
    /// `opencode`, `gemini`, `agy`), direct API provider (`Anthropic`, `OpenAI`, `Gemini`,
    /// `Ollama`), or model preset at `anchor` (physical pixels).
    pub(super) fn open_ai_picker_menu(&mut self, anchor: (f32, f32)) {
        if self.agent_panel.state.available_clis.is_empty() {
            self.spawn_cli_agents_probe();
        }
        self.spawn_ai_models_discovery(false);
        let provider = self
            .config
            .ai_default_provider
            .as_deref()
            .unwrap_or("cli")
            .trim()
            .to_ascii_lowercase();
        let active_cli = crate::ui::settings_ai::active_cli_key(
            &self.config,
            &self.agent_panel.state.available_clis,
        );

        let mut entries = Vec::new();
        let detected = &self.agent_panel.state.available_clis;
        if detected.is_empty() {
            for known in ["codex", "claude", "opencode", "gemini", "agy"] {
                let is_active = provider == "cli" && active_cli.eq_ignore_ascii_case(known);
                let label = if is_active {
                    format!("● {known}")
                } else {
                    format!("  {known}")
                };
                entries.push(
                    MenuEntry::item(&label, MenuAction::SelectCliAgent(known.to_owned()))
                        .with_shortcut(Some("CLI".into())),
                );
            }
        } else {
            for name in detected {
                let is_active = provider == "cli" && active_cli.eq_ignore_ascii_case(name);
                let label = if is_active {
                    format!("● {name}")
                } else {
                    format!("  {name}")
                };
                entries.push(
                    MenuEntry::item(&label, MenuAction::SelectCliAgent(name.clone()))
                        .with_shortcut(Some("CLI".into())),
                );
            }
        }

        entries.push(MenuEntry::Separator);
        for (id, display) in [
            ("anthropic", "Claude"),
            ("openai", "OpenAI"),
            ("gemini", "Gemini"),
            ("ollama", "Ollama"),
        ] {
            let is_active = provider == id;
            let label = if is_active {
                format!("● {display}")
            } else {
                format!("  {display}")
            };
            let tag = if id == "ollama" { "Local" } else { "API" };
            entries.push(
                MenuEntry::item(&label, MenuAction::SelectAiProvider(id.to_owned()))
                    .with_shortcut(Some(tag.into())),
            );
        }

        entries.push(MenuEntry::Separator);
        let current_model = self.active_ai_model_override().unwrap_or("");
        let discovered: Vec<twitty_ai::engine::DiscoveredModel> = self
            .current_provider_models()
            .map(|c| c.models.clone())
            .unwrap_or_default();

        const MAX_INLINE_MODELS: usize = 7;
        if discovered.is_empty() {
            if provider == "cli" || provider.is_empty() {
                let is_active = current_model.is_empty();
                let label = if is_active {
                    "● CLI default"
                } else {
                    "  CLI default"
                };
                entries.push(MenuEntry::item(
                    label,
                    MenuAction::SelectAiModel(String::new()),
                ));
            }
            if !current_model.is_empty() {
                let label = format!("● {current_model}");
                entries.push(MenuEntry::item(
                    &label,
                    MenuAction::SelectAiModel(current_model.to_owned()),
                ));
            }
            let status_label = if self.is_fetching_active_models() {
                t("Loading live models…").to_owned()
            } else {
                t("Search / choose model…").to_owned()
            };
            entries.push(MenuEntry::item(&status_label, MenuAction::OpenModelPicker));
        } else {
            // Keep the active model visible in the inline menu even if it sits further down.
            let mut shown: Vec<&twitty_ai::engine::DiscoveredModel> = Vec::new();
            if !current_model.is_empty() {
                if let Some(m) = discovered
                    .iter()
                    .find(|m| m.id.eq_ignore_ascii_case(current_model))
                {
                    shown.push(m);
                }
            }
            for m in &discovered {
                if shown.len() >= MAX_INLINE_MODELS {
                    break;
                }
                if !shown.iter().any(|existing| existing.id == m.id) {
                    shown.push(m);
                }
            }
            for m in &shown {
                let is_active = if m.id.is_empty() {
                    current_model.is_empty()
                } else {
                    current_model.eq_ignore_ascii_case(&m.id)
                };
                let label = if is_active {
                    format!("● {}", m.label)
                } else {
                    format!("  {}", m.label)
                };
                entries.push(
                    MenuEntry::item(&label, MenuAction::SelectAiModel(m.id.clone()))
                        .with_shortcut(m.group.clone()),
                );
            }
            if discovered.len() > shown.len() {
                let total = discovered.len().to_string();
                let more = twitty_core::language::fill(
                    self.window.ui_language().t("Browse all {} models…"),
                    &[&total],
                );
                entries.push(MenuEntry::item(&more, MenuAction::OpenModelPicker));
            } else {
                entries.push(MenuEntry::item(
                    t("Search / custom model…"),
                    MenuAction::OpenModelPicker,
                ));
            }
        }

        entries.push(MenuEntry::item(
            t("Refresh models"),
            MenuAction::RefreshAiModels,
        ));
        entries.push(MenuEntry::item(
            t("Agent session history…"),
            MenuAction::OpenAgentHistory,
        ));
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item(
            t("AI settings…"),
            MenuAction::OpenAiSettings,
        ));

        let Some(menu) = ContextMenu::new(entries, anchor) else {
            return;
        };
        self.context_menu = Some(ContextMenuHost { menu, pane: None });
        self.window.set_block_hover(None);
        self.window.request_redraw();
    }

    /// Open a 3-mode selector menu for Composer Enter behavior (`Shell` / `AI command` / `Ask agent`).
    pub(super) fn open_composer_mode_menu(&mut self, anchor: (f32, f32)) {
        let cur = self.composer_input_mode_id();
        let items = [
            ("shell", t("Shell"), "Enter"),
            ("ai", t("AI command"), "# / Ctrl+Enter"),
            ("agent", t("Ask agent"), "Ctrl+Shift+Enter"),
        ];
        let entries: Vec<MenuEntry> = items
            .into_iter()
            .map(|(id, title, hint)| {
                let label = if cur == id {
                    format!("● {title}")
                } else {
                    format!("  {title}")
                };
                MenuEntry::item(&label, MenuAction::SetComposerIntent(id.to_owned()))
                    .with_shortcut(Some(hint.into()))
            })
            .collect();
        let Some(menu) = ContextMenu::new(entries, anchor) else {
            return;
        };
        self.context_menu = Some(ContextMenuHost { menu, pane: None });
        self.window.set_block_hover(None);
        self.window.request_redraw();
    }

    fn pane_menu(&self, id: PaneId, x: f64, y: f64) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        let has_selection = self.ws.pane(id).is_some_and(|p| p.terminal.has_selection());
        if has_selection {
            entries.push(
                MenuEntry::item(t("Copy"), MenuAction::CopySelection)
                    .with_shortcut(self.keybindings.display_shortcut("edit.copy")),
            );
        }
        entries.push(self.command_entry("edit.paste"));
        entries.push(MenuEntry::Separator);
        if let Some((block, _)) = self.block_card_hit(id, x, y) {
            let block_ref = self.ws.pane(id).and_then(|p| p.blocks.block_by_id(block));
            let failed = block_ref.is_some_and(|b| matches!(b.status(), BlockStatus::Failed(_)));
            let bookmarked = block_ref.is_some_and(|b| b.bookmarked);
            let has_command = block_ref
                .and_then(|b| b.command.as_deref())
                .is_some_and(|c| !c.trim().is_empty());
            if has_command {
                entries.push(MenuEntry::item(
                    t("Copy command"),
                    MenuAction::Block(BlockAction::CopyCommand, block),
                ));
            }
            entries.push(MenuEntry::item(
                t("Copy output"),
                MenuAction::Block(BlockAction::CopyOutput, block),
            ));
            entries.push(MenuEntry::item(
                t("Copy as Markdown"),
                MenuAction::Block(BlockAction::CopyMarkdown, block),
            ));
            if has_command {
                entries.push(MenuEntry::item(
                    t("Run again"),
                    MenuAction::Block(BlockAction::Rerun, block),
                ));
                entries.push(MenuEntry::item(
                    t("Save as workflow…"),
                    MenuAction::Block(BlockAction::SaveAsWorkflow, block),
                ));
            }
            entries.push(MenuEntry::item(
                if bookmarked {
                    t("Remove bookmark")
                } else {
                    t("Bookmark block")
                },
                MenuAction::Block(BlockAction::ToggleBookmark, block),
            ));
            if failed && self.config.ai {
                entries.push(MenuEntry::item(
                    t("Explain error"),
                    MenuAction::Block(BlockAction::ExplainError, block),
                ));
            }
            entries.push(MenuEntry::item(
                t("Send to Agent panel"),
                MenuAction::Block(BlockAction::SendToAgentPanel, block),
            ));
            entries.push(MenuEntry::item(
                t("Ask an agent about this"),
                MenuAction::Block(BlockAction::AskAgent, block),
            ));
            entries.push(MenuEntry::Separator);
        }
        if let Some(dest) = self
            .ws
            .pane(id)
            .and_then(|p| p.remote.as_ref())
            .map(|r| r.target.destination().to_owned())
        {
            entries.push(self.command_entry("ssh.reconnect"));
            entries.push(MenuEntry::item(
                t("Split on same SSH host"),
                MenuAction::SplitSshSameHost(id),
            ));
            entries.push(MenuEntry::item(
                t("Copy SSH destination"),
                MenuAction::CopySshDestination(dest),
            ));
            entries.push(MenuEntry::Separator);
        }
        entries.push(self.command_entry("split.right"));
        entries.push(self.command_entry("split.down"));
        if !self.ws.single_pane() {
            entries.push(self.command_entry("pane.zoom"));
        }
        entries.push(MenuEntry::Separator);
        entries.push(self.command_entry("search.open"));
        entries.push(self.command_entry("composer.open"));
        entries.push(MenuEntry::Separator);
        entries.push(self.command_entry("pane.close").danger());
        entries
    }

    fn tab_menu(&self, index: usize) -> Vec<MenuEntry> {
        let mut entries = vec![
            self.command_entry("tab.new"),
            MenuEntry::item(t("Rename tab…"), MenuAction::RenameTab(index))
                .with_shortcut(self.keybindings.display_shortcut("tab.rename")),
            MenuEntry::item(t("Cycle tab color"), MenuAction::CycleTabColor(index)),
        ];
        if let Some(tab) = self.ws.tabs().get(index) {
            if tab.color.is_some() {
                entries.push(MenuEntry::item(
                    t("Clear tab color"),
                    MenuAction::ClearTabColor(index),
                ));
            }
            let ssh_dest = std::iter::once(tab.focused)
                .chain(tab.root.leaves())
                .find_map(|pid| {
                    self.ws
                        .pane(pid)?
                        .remote
                        .as_ref()
                        .map(|r| r.target.destination().to_owned())
                });
            if let Some(dest) = ssh_dest {
                entries.push(MenuEntry::Separator);
                entries.push(MenuEntry::item(
                    t("Reconnect SSH"),
                    MenuAction::ReconnectSshTab(index),
                ));
                entries.push(MenuEntry::item(
                    t("Copy SSH destination"),
                    MenuAction::CopySshDestination(dest),
                ));
            }
        }
        entries.push(MenuEntry::Separator);
        if self.ws.tabs().len() > 1 {
            entries.push(MenuEntry::item(
                t("Close other tabs"),
                MenuAction::CloseOtherTabs(index),
            ));
        }
        entries.push(MenuEntry::item(t("Close tab"), MenuAction::CloseTab(index)).danger());
        entries
    }

    /// The item under the pointer in the open menu.
    fn menu_row_under_pointer(&self) -> Option<usize> {
        let (x, y) = self.pointer.pos;
        let host = self.context_menu.as_ref()?;
        self.window
            .context_menu_layout(&host.menu)?
            .hit(&host.menu, x, y)
    }

    /// Carry out what the menu asked for. Returns true when the window should close.
    fn apply_menu_effect(&mut self, effect: MenuEffect) -> bool {
        match effect {
            MenuEffect::None => false,
            MenuEffect::Redraw => {
                self.window.request_redraw();
                false
            }
            MenuEffect::Close => {
                self.close_context_menu();
                false
            }
            MenuEffect::Run(action) => {
                let pane = self.context_menu.as_ref().and_then(|h| h.pane);
                self.close_context_menu();
                self.run_menu_action(pane, action)
            }
        }
    }

    /// Pointer moved while a menu is open: highlight the row under it.
    pub(super) fn context_menu_motion(&mut self) {
        let row = self.menu_row_under_pointer();
        if let Some(effect) = self.context_menu.as_mut().map(|h| h.menu.hover(row)) {
            self.apply_menu_effect(effect);
        }
        self.window
            .set_cursor_icon(winit::window::CursorIcon::Default);
    }

    /// A mouse button while a menu is open. The menu takes every press: a row runs, anywhere
    /// else closes the menu. Returns true when the window should close.
    pub(super) fn context_menu_mouse(&mut self, button: MouseButton, pressed: bool) -> bool {
        if !pressed {
            return false;
        }
        let row = self.menu_row_under_pointer();
        let button = match button {
            MouseButton::Left => MenuButton::Primary,
            MouseButton::Right => MenuButton::Secondary,
            _ => MenuButton::Other,
        };
        let Some(effect) = self
            .context_menu
            .as_ref()
            .map(|h| h.menu.press(row, button))
        else {
            return false;
        };
        self.apply_menu_effect(effect)
    }

    /// Keys while a menu is open. Returns `Some(close_window)` when the menu took the key.
    pub(super) fn context_menu_key(&mut self, event: &KeyEvent) -> Option<bool> {
        let host = self.context_menu.as_mut()?;
        if event.state != ElementState::Pressed {
            return Some(false);
        }
        let key = match &event.logical_key {
            Key::Named(NamedKey::Escape) => MenuKey::Escape,
            Key::Named(NamedKey::ArrowDown | NamedKey::Tab) => MenuKey::Next,
            Key::Named(NamedKey::ArrowUp) => MenuKey::Previous,
            Key::Named(NamedKey::Enter | NamedKey::Space) => MenuKey::Activate,
            _ => MenuKey::Other,
        };
        let effect = host.menu.key(key);
        Some(self.apply_menu_effect(effect))
    }

    /// Run a menu row's action for the menu opened on `pane`.
    fn run_menu_action(&mut self, pane: Option<PaneId>, action: MenuAction) -> bool {
        if let Some(id) = pane {
            if self.ws.pane(id).is_some() {
                self.focus_pane(id);
            }
        }
        match action {
            MenuAction::Command(name) => return self.run_command(name),
            MenuAction::CopySelection => {
                if pane.is_some_and(|id| self.copy_selection(id)) {
                    self.toast(crate::ui::toast::ToastKind::Success, t("Copied"));
                }
            }
            MenuAction::Block(action, block) => {
                let Some(id) = pane else {
                    return false;
                };
                match action {
                    BlockAction::CopyCommand => {
                        self.run_block_button(id, block, BlockButton::CopyCommand)
                    }
                    BlockAction::CopyOutput => {
                        self.run_block_button(id, block, BlockButton::CopyOutput)
                    }
                    BlockAction::Rerun => self.run_block_button(id, block, BlockButton::Rerun),
                    BlockAction::ExplainError => {
                        self.run_block_button(id, block, BlockButton::ExplainError)
                    }
                    BlockAction::AskAgent => {
                        self.run_block_button(id, block, BlockButton::AskAgent)
                    }
                    BlockAction::CopyMarkdown => {
                        let md = self
                            .ws
                            .pane(id)
                            .and_then(|p| p.blocks.block_text_by_id(block, &p.terminal))
                            .map(|b| crate::blocks::format_block_markdown(&b))
                            .filter(|s| !s.is_empty());
                        if let Some(md) = md {
                            self.clipboard.set_text(md);
                            self.toast(crate::ui::toast::ToastKind::Success, t("Copied"));
                        }
                    }
                    BlockAction::ToggleBookmark => {
                        let bookmarked = self
                            .ws
                            .pane_mut(id)
                            .and_then(|p| p.blocks.toggle_bookmark(block));
                        if let Some(is_bookmarked) = bookmarked {
                            let label = if is_bookmarked {
                                t("Block bookmarked")
                            } else {
                                t("Bookmark removed")
                            };
                            self.toast(crate::ui::toast::ToastKind::Info, label);
                        }
                    }
                    BlockAction::SaveAsWorkflow => {
                        let cmd = self
                            .ws
                            .pane(id)
                            .and_then(|p| p.blocks.block_by_id(block))
                            .and_then(|b| b.command.clone());
                        if let Some(cmd) = cmd {
                            self.open_settings_save_workflow(cmd);
                        }
                    }
                    BlockAction::SendToAgentPanel => {
                        let draft = self
                            .ws
                            .pane(id)
                            .and_then(|p| p.blocks.block_text_by_id(block, &p.terminal))
                            .map(|b| crate::blocks::format_block_markdown(&b))
                            .filter(|s| !s.is_empty());
                        if let Some(draft) = draft {
                            self.open_agent_panel_with_draft(draft);
                        }
                    }
                }
            }
            MenuAction::RenameTab(index) => {
                self.set_active_tab(index);
                return self.run_command("tab.rename");
            }
            MenuAction::CloseTab(index) => return self.close_tab(index),
            MenuAction::CloseOtherTabs(index) => {
                let keep = self.ws.tabs().get(index).map(|t| t.id);
                for i in (0..self.ws.tabs().len()).rev() {
                    if self.ws.tabs().get(i).map(|t| t.id) != keep && self.close_tab(i) {
                        return true;
                    }
                }
            }
            MenuAction::ReconnectSshTab(index) => {
                self.reconnect_ssh_tab(index);
            }
            MenuAction::SplitSshSameHost(id) => {
                self.split_ssh_same_host(id);
            }
            MenuAction::CopySshDestination(dest) => {
                self.clipboard.set_text(dest);
                self.toast(crate::ui::toast::ToastKind::Success, t("Copied"));
            }
            MenuAction::CycleTabColor(index) => {
                let next = self
                    .ws
                    .tabs()
                    .get(index)
                    .map(|tab| twitty_core::color::WorkspaceColor::cycle(tab.color))
                    .unwrap_or(None);
                if self.ws.set_tab_color(index, next) {
                    self.mark_session_dirty();
                }
            }
            MenuAction::ClearTabColor(index) => {
                if self.ws.set_tab_color(index, None) {
                    self.mark_session_dirty();
                }
            }
            MenuAction::SelectCliAgent(name) => {
                self.select_cli_agent(name);
            }
            MenuAction::SelectAiProvider(provider) => {
                self.select_ai_provider(provider);
            }
            MenuAction::SelectAiModel(model) => {
                self.select_ai_model(model);
            }
            MenuAction::OpenModelPicker => {
                self.open_palette(crate::ui::palette::PaletteMode::ModelPicker);
            }
            MenuAction::RefreshAiModels => {
                self.spawn_ai_models_discovery(true);
                self.toast(
                    crate::ui::toast::ToastKind::Info,
                    t("Refreshing AI models…"),
                );
            }
            MenuAction::OpenAiSettings => {
                self.open_settings_ai();
            }
            MenuAction::OpenAgentHistory => {
                self.open_palette(crate::ui::palette::PaletteMode::AgentHistory);
            }
            MenuAction::SetComposerIntent(mode) => {
                self.set_composer_input_mode(&mode);
            }
        }
        self.window.request_redraw();
        false
    }

    /// Whether a right press in pane `id` belongs to the program (mouse reporting without Shift).
    pub(super) fn right_click_goes_to_program(&self, id: PaneId) -> bool {
        self.mode_of(id).intersects(TermMode::MOUSE_MODE) && !self.modifiers.shift_key()
    }
}
