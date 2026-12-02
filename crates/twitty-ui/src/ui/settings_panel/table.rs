//! Every setting the panel shows: sections, ids, the settings table and control kinds.

use super::*;
use twitty_core::en;

/// Sections shown in the settings navigation sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SettingsSection {
    #[default]
    Appearance,
    Behaviour,
    Ai,
    Commands,
    Keys,
    About,
}

impl SettingsSection {
    pub const ALL: [Self; 6] = [
        Self::Appearance,
        Self::Behaviour,
        Self::Ai,
        Self::Commands,
        Self::Keys,
        Self::About,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Appearance => 0,
            Self::Behaviour => 1,
            Self::Ai => 2,
            Self::Commands => 3,
            Self::Keys => 4,
            Self::About => 5,
        }
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index % Self::ALL.len()]
    }

    /// The section's name in English; `label` translates it.
    pub fn label_en(self) -> &'static str {
        match self {
            Self::Appearance => en!("Appearance"),
            Self::Behaviour => en!("Behaviour"),
            Self::Ai => en!("AI"),
            Self::Commands => en!("Commands"),
            Self::Keys => en!("Keys"),
            Self::About => en!("About"),
        }
    }

    pub fn label(self, language: UiLanguage) -> &'static str {
        language.t(self.label_en())
    }
}

/// Every configurable setting exposed in Appearance and Behaviour, plus About's copy action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingId {
    // Appearance
    Theme,
    FontFamily,
    FontSize,
    WindowPadding,
    LineHeightScale,
    UiFontFamily,
    UiLanguage,
    UiAccent,
    BackgroundOpacity,
    CursorStyle,
    CursorBlink,
    SidebarPosition,
    SidebarWidth,
    AgentPanelSide,
    TopBar,
    PaneHeaders,
    BlockCards,
    FontLigatures,
    RtlAlign,
    ReduceMotion,
    ColorBackground,
    ColorForeground,
    ColorCursor,
    ColorSelection,
    ColorAnsi,
    // Behaviour
    DesktopNotifications,
    RestoreSession,
    ShellIntegration,
    RecordHistory,
    ClaudeHooks,
    ControlSocket,
    CmuxCompat,
    AgentCommand,
    ShellProgram,
    ComposerMode,
    ComposerInputMode,
    ProjectRoots,
    ScrollbackLines,
    // AI
    ProjectMemory,
    BuiltInAi,
    AiCommandApproval,
    AiSudoPolicy,
    AiScreenLines,
    AiTimeout,
    // About
    CopyConfigPath,
}

impl SettingId {
    /// Theme color overrides (`config.colors`).
    pub const COLORS: [Self; 5] = [
        Self::ColorBackground,
        Self::ColorForeground,
        Self::ColorCursor,
        Self::ColorSelection,
        Self::ColorAnsi,
    ];

    /// Every setting, in the order the panel lists them.
    pub fn all() -> &'static [Self] {
        &IDS
    }

    /// The settings `section` lists, in order (none for Commands and Keys).
    pub fn in_section(section: SettingsSection) -> &'static [Self] {
        let start = SETTINGS.iter().position(|d| d.section == section);
        let Some(start) = start else {
            return &[];
        };
        let len = SETTINGS[start..]
            .iter()
            .take_while(|d| d.section == section)
            .count();
        &IDS[start..start + len]
    }

    /// Settings stored in `config.json`.
    pub fn config_settings() -> impl Iterator<Item = Self> {
        SETTINGS
            .iter()
            .filter(|d| d.config_key.is_some())
            .map(|d| d.id)
    }

    pub fn section(self) -> SettingsSection {
        self.descriptor().section
    }

    /// JSON key in `config.json` (`None` for actions like CopyConfigPath).
    pub fn config_key(self) -> Option<&'static str> {
        self.descriptor().config_key
    }

    pub fn descriptor(self) -> &'static SettingDescriptor {
        &SETTINGS[self as usize]
    }
}

/// Every setting, in the order the panel lists them (also the `SettingId` order, checked at
/// compile time). A new setting is a `SettingId` variant plus one entry here; a toggle also
/// names its config field here, so nothing else needs to list it.
pub static SETTINGS: [SettingDescriptor; SETTING_COUNT] = TABLE;

const SETTING_COUNT: usize = 45;

const TABLE: [SettingDescriptor; SETTING_COUNT] = [
    SettingDescriptor {
        id: SettingId::Theme,
        section: SettingsSection::Appearance,
        config_key: Some("theme"),
        label: en!("Theme"),
        note: None,
        kind: ControlKind::ListPicker { searchable: false },
    },
    SettingDescriptor {
        id: SettingId::FontFamily,
        section: SettingsSection::Appearance,
        config_key: Some("font_family"),
        label: en!("Terminal font"),
        note: None,
        kind: ControlKind::ListPicker { searchable: true },
    },
    SettingDescriptor {
        id: SettingId::FontSize,
        section: SettingsSection::Appearance,
        config_key: Some("font_size"),
        label: en!("Font size"),
        note: None,
        kind: ControlKind::Slider(SliderSpec {
            min: MIN_FONT_SIZE,
            max: MAX_FONT_SIZE,
            step: 0.5,
            unit: SliderUnit::Points,
        }),
    },
    SettingDescriptor {
        id: SettingId::WindowPadding,
        section: SettingsSection::Appearance,
        config_key: Some("window_padding"),
        label: en!("Terminal padding"),
        note: Some(en!("Space around each terminal grid")),
        kind: ControlKind::Slider(SliderSpec {
            min: 0.0,
            max: 32.0,
            step: 2.0,
            unit: SliderUnit::Pixels,
        }),
    },
    SettingDescriptor {
        id: SettingId::LineHeightScale,
        section: SettingsSection::Appearance,
        config_key: Some("line_height_scale"),
        label: en!("Line spacing"),
        note: Some(en!("Row height multiplier (keeps Arabic marks clear)")),
        kind: ControlKind::Slider(SliderSpec {
            min: 0.85,
            max: 1.40,
            step: 0.05,
            unit: SliderUnit::Percent,
        }),
    },
    SettingDescriptor {
        id: SettingId::UiFontFamily,
        section: SettingsSection::Appearance,
        config_key: Some("ui_font_family"),
        label: en!("UI font"),
        note: None,
        kind: ControlKind::ListPicker { searchable: true },
    },
    SettingDescriptor {
        id: SettingId::UiLanguage,
        section: SettingsSection::Appearance,
        config_key: Some("ui_language"),
        label: en!("Interface language"),
        note: None,
        kind: ControlKind::Segmented(UI_LANGUAGE_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::UiAccent,
        section: SettingsSection::Appearance,
        config_key: Some("ui_accent"),
        label: en!("Accent colour"),
        note: None,
        kind: ControlKind::Swatches,
    },
    SettingDescriptor {
        id: SettingId::BackgroundOpacity,
        section: SettingsSection::Appearance,
        config_key: Some("background_opacity"),
        label: en!("Background opacity"),
        note: None,
        kind: ControlKind::Slider(SliderSpec {
            min: MIN_OPACITY,
            max: 1.0,
            step: 0.05,
            unit: SliderUnit::Percent,
        }),
    },
    SettingDescriptor {
        id: SettingId::CursorStyle,
        section: SettingsSection::Appearance,
        config_key: Some("cursor_style"),
        label: en!("Cursor style"),
        note: None,
        kind: ControlKind::Segmented(CURSOR_STYLE_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::CursorBlink,
        section: SettingsSection::Appearance,
        config_key: Some("cursor_blink"),
        label: en!("Cursor blink"),
        note: None,
        kind: ControlKind::Toggle(Flag {
            get: |c| c.cursor_blink,
            slot: |c| &mut c.cursor_blink,
        }),
    },
    SettingDescriptor {
        id: SettingId::SidebarPosition,
        section: SettingsSection::Appearance,
        config_key: Some("sidebar"),
        label: en!("Sidebar position"),
        note: None,
        kind: ControlKind::Segmented(SIDEBAR_POSITION_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::SidebarWidth,
        section: SettingsSection::Appearance,
        config_key: Some("sidebar_width"),
        label: en!("Sidebar width"),
        note: None,
        kind: ControlKind::Slider(SliderSpec {
            min: 140.0,
            max: 480.0,
            step: 10.0,
            unit: SliderUnit::Pixels,
        }),
    },
    SettingDescriptor {
        id: SettingId::AgentPanelSide,
        section: SettingsSection::Appearance,
        config_key: Some("agent_panel_side"),
        label: en!("Agent panel side"),
        note: Some(en!("Dock edge for the built-in AI panel")),
        kind: ControlKind::Segmented(AGENT_PANEL_SIDE_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::TopBar,
        section: SettingsSection::Appearance,
        config_key: Some("top_bar"),
        label: en!("Top bar"),
        note: None,
        kind: ControlKind::Toggle(Flag {
            get: |c| c.top_bar,
            slot: |c| &mut c.top_bar,
        }),
    },
    SettingDescriptor {
        id: SettingId::PaneHeaders,
        section: SettingsSection::Appearance,
        config_key: Some("pane_headers"),
        label: en!("Pane headers"),
        note: None,
        kind: ControlKind::Toggle(Flag {
            get: |c| c.pane_headers,
            slot: |c| &mut c.pane_headers,
        }),
    },
    SettingDescriptor {
        id: SettingId::BlockCards,
        section: SettingsSection::Appearance,
        config_key: Some("block_cards"),
        label: en!("Block cards"),
        note: None,
        kind: ControlKind::Toggle(Flag {
            get: |c| c.block_cards,
            slot: |c| &mut c.block_cards,
        }),
    },
    SettingDescriptor {
        id: SettingId::FontLigatures,
        section: SettingsSection::Appearance,
        config_key: Some("font_ligatures"),
        label: en!("Font ligatures"),
        note: None,
        kind: ControlKind::Toggle(Flag {
            get: |c| c.font_ligatures,
            slot: |c| &mut c.font_ligatures,
        }),
    },
    SettingDescriptor {
        id: SettingId::RtlAlign,
        section: SettingsSection::Appearance,
        config_key: Some("rtl_align"),
        label: en!("Arabic alignment"),
        note: None,
        kind: ControlKind::Segmented(RTL_ALIGN_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::ReduceMotion,
        section: SettingsSection::Appearance,
        config_key: Some("reduce_motion"),
        label: en!("Reduce motion"),
        note: Some(en!("No animations; the cursor does not blink")),
        kind: ControlKind::Toggle(Flag {
            get: |c| c.reduce_motion,
            slot: |c| &mut c.reduce_motion,
        }),
    },
    SettingDescriptor {
        id: SettingId::ColorBackground,
        section: SettingsSection::Appearance,
        config_key: Some("colors"),
        label: en!("Background color"),
        note: None,
        kind: ControlKind::TextField {
            placeholder: en!("Theme color, e.g. #1e1e2e"),
        },
    },
    SettingDescriptor {
        id: SettingId::ColorForeground,
        section: SettingsSection::Appearance,
        config_key: Some("colors"),
        label: en!("Text color"),
        note: None,
        kind: ControlKind::TextField {
            placeholder: en!("Theme color, e.g. #1e1e2e"),
        },
    },
    SettingDescriptor {
        id: SettingId::ColorCursor,
        section: SettingsSection::Appearance,
        config_key: Some("colors"),
        label: en!("Cursor color"),
        note: None,
        kind: ControlKind::TextField {
            placeholder: en!("Theme color, e.g. #1e1e2e"),
        },
    },
    SettingDescriptor {
        id: SettingId::ColorSelection,
        section: SettingsSection::Appearance,
        config_key: Some("colors"),
        label: en!("Selection color"),
        note: None,
        kind: ControlKind::TextField {
            placeholder: en!("Theme color, e.g. #1e1e2e"),
        },
    },
    SettingDescriptor {
        id: SettingId::ColorAnsi,
        section: SettingsSection::Appearance,
        config_key: Some("colors"),
        label: en!("Terminal colors"),
        note: Some(en!(
            "Up to 16 hex colors (black, red, … bright white), separated by spaces"
        )),
        kind: ControlKind::TextField {
            placeholder: en!("Theme colors"),
        },
    },
    SettingDescriptor {
        id: SettingId::DesktopNotifications,
        section: SettingsSection::Behaviour,
        config_key: Some("desktop_notifications"),
        label: en!("Desktop notifications"),
        note: None,
        kind: ControlKind::Toggle(Flag {
            get: |c| c.desktop_notifications,
            slot: |c| &mut c.desktop_notifications,
        }),
    },
    SettingDescriptor {
        id: SettingId::RestoreSession,
        section: SettingsSection::Behaviour,
        config_key: Some("restore_session"),
        label: en!("Restore session"),
        note: Some(en!("Applies after restart")),
        kind: ControlKind::Toggle(Flag {
            get: |c| c.restore_session,
            slot: |c| &mut c.restore_session,
        }),
    },
    SettingDescriptor {
        id: SettingId::ShellIntegration,
        section: SettingsSection::Behaviour,
        config_key: Some("shell_integration"),
        label: en!("Shell integration"),
        note: Some(en!("Applies to new shells")),
        kind: ControlKind::Toggle(Flag {
            get: |c| c.shell_integration,
            slot: |c| &mut c.shell_integration,
        }),
    },
    SettingDescriptor {
        id: SettingId::RecordHistory,
        section: SettingsSection::Behaviour,
        config_key: Some("record_history"),
        label: en!("Record command history"),
        note: None,
        kind: ControlKind::Toggle(Flag {
            get: |c| c.record_history,
            slot: |c| &mut c.record_history,
        }),
    },
    SettingDescriptor {
        id: SettingId::ClaudeHooks,
        section: SettingsSection::Behaviour,
        config_key: Some("claude_hooks"),
        label: en!("Claude hooks"),
        note: Some(en!("Applies to new shells")),
        kind: ControlKind::Toggle(Flag {
            get: |c| c.claude_hooks,
            slot: |c| &mut c.claude_hooks,
        }),
    },
    SettingDescriptor {
        id: SettingId::ControlSocket,
        section: SettingsSection::Behaviour,
        config_key: Some("control_socket"),
        label: en!("Control socket"),
        note: Some(en!("Applies after restart")),
        kind: ControlKind::Toggle(Flag {
            get: |c| c.control_socket,
            slot: |c| &mut c.control_socket,
        }),
    },
    SettingDescriptor {
        id: SettingId::CmuxCompat,
        section: SettingsSection::Behaviour,
        config_key: Some("cmux_compat"),
        label: en!("External socket compatibility"),
        note: Some(en!("Applies to new shells")),
        kind: ControlKind::Toggle(Flag {
            get: |c| c.cmux_compat,
            slot: |c| &mut c.cmux_compat,
        }),
    },
    SettingDescriptor {
        id: SettingId::AgentCommand,
        section: SettingsSection::Behaviour,
        config_key: Some("agent_command"),
        label: en!("Agent command"),
        note: Some(en!("Leave blank to auto-detect")),
        kind: ControlKind::TextField {
            placeholder: en!("Auto (claude, codex…)"),
        },
    },
    SettingDescriptor {
        id: SettingId::ShellProgram,
        section: SettingsSection::Behaviour,
        config_key: Some("shell_program"),
        label: en!("Default shell"),
        note: Some(en!("Blank uses system $SHELL; applies to new panes")),
        kind: ControlKind::TextField {
            placeholder: "zsh, fish, /bin/bash",
        },
    },
    SettingDescriptor {
        id: SettingId::ComposerMode,
        section: SettingsSection::Behaviour,
        config_key: Some("composer"),
        label: en!("Command composer"),
        note: Some(en!("The editor box under the terminal (Ctrl+Shift+Space)")),
        kind: ControlKind::Segmented(COMPOSER_MODE_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::ComposerInputMode,
        section: SettingsSection::Behaviour,
        config_key: Some("composer_default_input_mode"),
        label: en!("Composer Enter mode"),
        note: Some(en!("Default Enter behavior in the Command composer")),
        kind: ControlKind::Segmented(COMPOSER_INPUT_MODE_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::ProjectRoots,
        section: SettingsSection::Behaviour,
        config_key: Some("project_roots"),
        label: en!("Project folders"),
        note: Some(en!("Scanned for git projects; separate with commas")),
        kind: ControlKind::TextField {
            placeholder: "~/Projects, ~/src",
        },
    },
    SettingDescriptor {
        id: SettingId::ScrollbackLines,
        section: SettingsSection::Behaviour,
        config_key: Some("scrollback_lines"),
        label: en!("Scrollback lines"),
        note: Some(en!("Applies to new shells")),
        kind: ControlKind::Slider(SliderSpec {
            min: twitty_core::terminal::MIN_SCROLLBACK_LINES as f32,
            max: twitty_core::terminal::MAX_SCROLLBACK_LINES as f32,
            step: 1000.0,
            unit: SliderUnit::Lines,
        }),
    },
    SettingDescriptor {
        id: SettingId::ProjectMemory,
        section: SettingsSection::Ai,
        config_key: None,
        label: en!("Project memory"),
        note: Some(en!(
            "Rules files, facts, frequent commands, environment notes, and exclusions"
        )),
        kind: ControlKind::ActionButton,
    },
    SettingDescriptor {
        id: SettingId::BuiltInAi,
        section: SettingsSection::Ai,
        config_key: Some("ai"),
        label: en!("Built-in AI"),
        note: Some(en!("Generate commands (#) and explain failed blocks")),
        kind: ControlKind::Toggle(Flag {
            get: |c| c.ai,
            slot: |c| &mut c.ai,
        }),
    },
    SettingDescriptor {
        id: SettingId::AiCommandApproval,
        section: SettingsSection::Ai,
        config_key: Some("ai_command_approval"),
        label: en!("Agent command approval"),
        note: Some(en!("Ask every time, auto-run read-only, or always allow")),
        kind: ControlKind::Segmented(AI_COMMAND_APPROVAL_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::AiSudoPolicy,
        section: SettingsSection::Ai,
        config_key: Some("ai_sudo_policy"),
        label: en!("Agent sudo commands"),
        note: Some(en!(
            "Deny, ask every time, or allow sudo on local/SSH panes"
        )),
        kind: ControlKind::Segmented(AI_SUDO_POLICY_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::AiScreenLines,
        section: SettingsSection::Ai,
        config_key: Some("ai_include_screen_lines"),
        label: en!("Live terminal context"),
        note: Some(en!("Redacted lines from the active/SSH pane sent to AI")),
        kind: ControlKind::Segmented(AI_SCREEN_LINES_OPTIONS),
    },
    SettingDescriptor {
        id: SettingId::AiTimeout,
        section: SettingsSection::Ai,
        config_key: Some("ai_timeout_secs"),
        label: en!("AI request timeout"),
        note: None,
        kind: ControlKind::Slider(SliderSpec {
            min: 5.0,
            max: 300.0,
            step: 5.0,
            unit: SliderUnit::Seconds,
        }),
    },
    SettingDescriptor {
        id: SettingId::CopyConfigPath,
        section: SettingsSection::About,
        config_key: None,
        label: en!("Config file"),
        note: None,
        kind: ControlKind::ActionButton,
    },
];

// The table is in `SettingId` order (so `descriptor` can index it) and each section's
// settings sit together (so a section is one slice).
const _: () = {
    let mut i = 0;
    while i < SETTING_COUNT {
        assert!(
            TABLE[i].id as usize == i,
            "SETTINGS must follow the SettingId order"
        );
        if i > 0 && TABLE[i].section as u8 != TABLE[i - 1].section as u8 {
            let mut j = 0;
            while j < i {
                assert!(
                    TABLE[j].section as u8 != TABLE[i].section as u8,
                    "a section's settings must sit together"
                );
                j += 1;
            }
        }
        i += 1;
    }
};

/// Setting ids in table order.
static IDS: [SettingId; SETTING_COUNT] = {
    let mut ids = [SettingId::Theme; SETTING_COUNT];
    let mut i = 0;
    while i < SETTING_COUNT {
        ids[i] = TABLE[i].id;
        i += 1;
    }
    ids
};

/// A boolean config field, for toggles.
#[derive(Clone, Copy)]
pub struct Flag {
    pub get: fn(&TwittyConfig) -> bool,
    pub slot: fn(&mut TwittyConfig) -> &mut bool,
}

impl std::fmt::Debug for Flag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Flag")
    }
}

/// Static metadata for one setting control.
#[derive(Clone, Copy, Debug)]
pub struct SettingDescriptor {
    pub id: SettingId,
    pub section: SettingsSection,
    /// JSON key in `config.json`; `None` for actions.
    pub config_key: Option<&'static str>,
    /// English; `label` and `note` translate.
    pub label: &'static str,
    pub note: Option<&'static str>,
    pub kind: ControlKind,
}

impl SettingDescriptor {
    pub fn label(&self, language: UiLanguage) -> &'static str {
        language.t(self.label)
    }

    pub fn note(&self, language: UiLanguage) -> Option<&'static str> {
        self.note.map(|note| language.t(note))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentedOption {
    pub value: &'static str,
    /// English (or a language's own name, shown as is).
    pub label: &'static str,
}

impl SegmentedOption {
    pub fn label(self, language: UiLanguage) -> &'static str {
        language.t(self.label)
    }
}

pub const UI_LANGUAGE_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "auto",
        label: en!("Auto"),
    },
    SegmentedOption {
        value: "en",
        label: "English",
    },
    SegmentedOption {
        value: "ar",
        label: "العربية",
    },
];

pub const COMPOSER_MODE_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "off",
        label: en!("Off"),
    },
    SegmentedOption {
        value: "on-demand",
        label: en!("On demand"),
    },
    SegmentedOption {
        value: "always",
        label: en!("Always"),
    },
];

pub const CURSOR_STYLE_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "block",
        label: en!("Block|cursor"),
    },
    SegmentedOption {
        value: "beam",
        label: en!("Beam"),
    },
    SegmentedOption {
        value: "underline",
        label: en!("Underline"),
    },
];

pub const RTL_ALIGN_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "auto",
        label: en!("Auto"),
    },
    SegmentedOption {
        value: "primary",
        label: en!("Primary only"),
    },
    SegmentedOption {
        value: "left",
        label: en!("Left"),
    },
];

pub const SIDEBAR_POSITION_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "left",
        label: en!("Left"),
    },
    SegmentedOption {
        value: "right",
        label: en!("Right"),
    },
    SegmentedOption {
        value: "hidden",
        label: en!("Hidden"),
    },
];

pub const AGENT_PANEL_SIDE_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "auto",
        label: en!("Auto"),
    },
    SegmentedOption {
        value: "left",
        label: en!("Left"),
    },
    SegmentedOption {
        value: "right",
        label: en!("Right"),
    },
];

pub const COMPOSER_INPUT_MODE_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "shell",
        label: en!("Shell"),
    },
    SegmentedOption {
        value: "ai",
        label: en!("AI command"),
    },
    SegmentedOption {
        value: "agent",
        label: en!("Ask agent"),
    },
];

pub const AI_COMMAND_APPROVAL_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "ask",
        label: en!("Ask"),
    },
    SegmentedOption {
        value: "readonly-auto",
        label: en!("Read-only"),
    },
    SegmentedOption {
        value: "always-allow",
        label: en!("Always allow"),
    },
];

pub const AI_SUDO_POLICY_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "deny",
        label: en!("Deny"),
    },
    SegmentedOption {
        value: "ask",
        label: en!("Ask"),
    },
    SegmentedOption {
        value: "allow",
        label: en!("Allow"),
    },
];

pub const AI_SCREEN_LINES_OPTIONS: &[SegmentedOption] = &[
    SegmentedOption {
        value: "0",
        label: en!("Off"),
    },
    SegmentedOption {
        value: "20",
        label: "20",
    },
    SegmentedOption {
        value: "40",
        label: "40",
    },
    SegmentedOption {
        value: "80",
        label: "80",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentSwatch {
    pub hex: Option<&'static str>,
    /// English; translate with `UiLanguage::t`.
    pub label: &'static str,
}

pub const ACCENT_SWATCHES: &[AccentSwatch] = &[
    AccentSwatch {
        hex: None,
        label: en!("Default"),
    },
    AccentSwatch {
        hex: Some("#7aa2f7"),
        label: en!("Blue"),
    },
    AccentSwatch {
        hex: Some("#bb9af7"),
        label: en!("Purple"),
    },
    AccentSwatch {
        hex: Some("#9ece6a"),
        label: en!("Green"),
    },
    AccentSwatch {
        hex: Some("#e0af68"),
        label: en!("Amber"),
    },
    AccentSwatch {
        hex: Some("#f7768e"),
        label: en!("Rose"),
    },
    AccentSwatch {
        hex: Some("#2ac3de"),
        label: en!("Cyan"),
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderUnit {
    Points,
    Percent,
    Pixels,
    Seconds,
    Lines,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderSpec {
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub unit: SliderUnit,
}

impl SliderSpec {
    pub fn format_value(self, value: f32) -> String {
        match self.unit {
            SliderUnit::Points => {
                if (value - value.round()).abs() < 0.05 {
                    format!("{:.0} pt", value.round())
                } else {
                    format!("{value:.1} pt")
                }
            }
            SliderUnit::Percent => format!("{}%", (value * 100.0).round() as i32),
            SliderUnit::Pixels => format!("{} px", value.round() as i32),
            SliderUnit::Seconds => format!("{} s", value.round() as i32),
            SliderUnit::Lines => format!("{}k", (value / 1000.0).round() as i32),
        }
    }

    pub fn normalize(self, value: f32) -> f32 {
        let clamped = value.clamp(self.min, self.max);
        let steps = ((clamped - self.min) / self.step).round();
        let snapped = (self.min + steps * self.step).clamp(self.min, self.max);
        // Avoid floating point noise like 0.85000002.
        (snapped * 100.0).round() / 100.0
    }

    pub fn ratio(self, value: f32) -> f32 {
        let span = (self.max - self.min).max(f32::EPSILON);
        ((value - self.min) / span).clamp(0.0, 1.0)
    }

    pub fn value_from_ratio(self, ratio: f32) -> f32 {
        self.normalize(self.min + ratio.clamp(0.0, 1.0) * (self.max - self.min))
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ControlKind {
    Toggle(Flag),
    Segmented(&'static [SegmentedOption]),
    Slider(SliderSpec),
    Swatches,
    TextField {
        /// English; translate with `UiLanguage::t`.
        placeholder: &'static str,
    },
    ListPicker {
        searchable: bool,
    },
    ActionButton,
}
