use crate::color::{parse_hex, Palette, Rgba};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Maximum `config.json` size read from disk (2 MiB).
pub const MAX_CONFIG_BYTES: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct TwittyConfig {
    pub font_size: f32,
    /// Logical terminal padding around each pane grid (`0.0..=32.0`, default `8.0`).
    #[serde(default = "default_window_padding")]
    pub window_padding: f32,
    /// Line-height multiplier applied on top of Twitty's Arabic-safe row spacing (`0.85..=1.40`, default `1.0`).
    #[serde(default = "default_line_height_scale")]
    pub line_height_scale: f32,
    /// Window background opacity, 0.2 (very see-through) to 1.0 (solid).
    pub background_opacity: f32,
    /// "block", "beam"/"bar" or "underline": the cursor shape when the app does not ask for one.
    pub cursor_style: String,
    /// Built-in color theme, e.g. "tokyo-night" or "dracula". See `color::theme_names`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Per-field color overrides, applied on top of `theme`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colors: Option<ThemeColors>,
    /// Font family for the terminal grid, e.g. "JetBrains Mono". Unset or not installed: monospace.
    pub font_family: Option<String>,
    /// Proportional chrome font. Unset uses the bundled Latin and Arabic UI fonts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_font_family: Option<String>,
    /// Interface language: "auto" (follow system locale), "en" (English), or "ar" (Arabic).
    #[serde(deserialize_with = "deserialize_ui_language")]
    pub ui_language: String,
    /// Chrome accent as `#rgb` or `#rrggbb`. Unset uses the theme cursor color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_accent: Option<String>,
    pub top_bar: bool,
    pub pane_headers: bool,
    /// Skip chrome animations and show a steady working indicator.
    pub reduce_motion: bool,
    /// Render OSC 133 command blocks on the main screen as rounded cards with a hover toolbar.
    pub block_cards: bool,
    /// Enable OpenType programming font ligatures (`->`, `!=`, `===`) in terminal grid text.
    #[serde(default, deserialize_with = "deserialize_bool_default_false")]
    pub font_ligatures: bool,
    /// Alignment for Arabic-first terminal paragraphs: `"auto"` (right-aligned) or `"left"`.
    #[serde(
        default = "default_rtl_align",
        deserialize_with = "deserialize_rtl_align"
    )]
    pub rtl_align: String,
    /// Lines of scrollback history retained per terminal pane (`1_000..=100_000`, default `10_000`).
    #[serde(
        default = "default_scrollback_lines",
        deserialize_with = "deserialize_scrollback_lines"
    )]
    pub scrollback_lines: usize,
    /// Blink the cursor, unless the running program asks for a steady one (DECSCUSR).
    pub cursor_blink: bool,
    /// Where the workspace sidebar sits: "right", "left" or "hidden".
    #[serde(deserialize_with = "deserialize_sidebar")]
    pub sidebar: String,
    /// Sidebar width in logical pixels.
    pub sidebar_width: f32,
    /// Saved docked Agent panel width in logical pixels (`None` = default fraction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_panel_width: Option<f32>,
    /// Saved docked Git review panel width in logical pixels (`None` = default 45% fraction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_panel_width: Option<f32>,
    /// Where the docked Agent panel sits: `"auto"` (follows UI language), `"left"`, or `"right"`.
    #[serde(default = "default_agent_panel_side")]
    pub agent_panel_side: String,
    /// Show a desktop notification when a program in an unfocused pane asks for attention
    /// (OSC 9/99/777).
    pub desktop_notifications: bool,
    /// Listen on a local socket so `twitty ctl` and agents can drive this window.
    pub control_socket: bool,
    /// Expose cmux-compatible environment variables (`CMUX_SOCKET_PATH`, `CMUX_WORKSPACE_ID`,
    /// `CMUX_SURFACE_ID`) when the control socket is enabled. Defaults to true.
    pub cmux_compat: bool,
    /// Prepend Twitty's `claude` wrapper to `PATH` inside Twitty shells so Claude Code reports
    /// working / needs-input / done status and notifications over the control socket. Defaults
    /// to true.
    pub claude_hooks: bool,
    /// Command composer mode: "off", "on-demand" (default) or "always".
    #[serde(deserialize_with = "deserialize_composer")]
    pub composer: String,
    /// Load Twitty's shell integration (OSC 133 prompt marks, OSC 7 cwd) into bash, zsh and fish.
    pub shell_integration: bool,
    /// Record finished shell commands in Twitty's local history database (commands starting with a
    /// space are never recorded). Defaults to true.
    pub record_history: bool,
    /// Restore the tabs and splits from the last window closed normally. Defaults to true.
    pub restore_session: bool,
    /// Optional custom default shell executable (e.g. `zsh`, `fish`, `/bin/bash`). Unset uses `$SHELL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_program: Option<String>,
    /// Command run by "Ask an agent", e.g. "claude" or "codex". Unset: the first one installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_command: Option<String>,
    /// Master switch for built-in AI features (composer command generation, failed-block explain/fix).
    pub ai: bool,
    /// Coding agent CLI override for built-in AI (e.g. "claude", "codex", "gemini", "opencode").
    /// Unset: falls back to `agent_command`, then auto-detects on `PATH`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai_agent: Option<String>,
    /// Timeout in seconds for non-interactive built-in AI requests (default 60, clamped 5..=300).
    pub ai_timeout_secs: u64,
    /// Default agent provider (`"cli"`, `"anthropic"`, `"openai"`, `"gemini"`, `"ollama"`, or unset for auto).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_default_provider: Option<String>,
    /// Optional model override passed to the active CLI agent (`--model=...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_cli_model: Option<String>,
    /// Per-CLI remembered model overrides (keyed by lowercase CLI name like `"agy"`, `"opencode"`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub ai_cli_models: std::collections::BTreeMap<String, String>,
    /// Optional model override for Anthropic Messages API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_anthropic_model: Option<String>,
    /// Optional model override for OpenAI / OpenAI-compatible Chat Completions API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_openai_model: Option<String>,
    /// Optional custom base URL for OpenAI-compatible endpoints (OpenRouter, DeepSeek, Groq, vLLM…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_openai_base_url: Option<String>,
    /// Optional model override for Google Gemini API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_gemini_model: Option<String>,
    /// Optional model override for local Ollama.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_ollama_model: Option<String>,
    /// Local Ollama server URL (default `http://127.0.0.1:11434`).
    #[serde(default = "default_ollama_url")]
    pub ai_ollama_url: String,
    /// Optional monthly USD cost cap for agent runs (`None` = off by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_monthly_cost_cap_usd: Option<f64>,
    /// Optional per-project exact argv-prefix allow-lists (off/empty by default).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub ai_project_allow_list: std::collections::BTreeMap<String, Vec<String>>,
    /// Agent shell command approval mode: `"ask"` (default), `"readonly-auto"`, or `"always-allow"`.
    #[serde(default = "default_ai_command_approval")]
    pub ai_command_approval: String,
    /// Privileged (`sudo`) command policy: `"deny"` (default), `"ask"`, or `"allow"`.
    #[serde(default = "default_ai_sudo_policy")]
    pub ai_sudo_policy: String,
    /// Lines of live terminal screen attached to AI context (0 = off, default 40).
    #[serde(default = "default_ai_include_screen_lines")]
    pub ai_include_screen_lines: usize,
    /// Default Composer Enter behavior: `"shell"` (default), `"ai"`, or `"agent"`.
    #[serde(default = "default_composer_input_mode")]
    pub composer_default_input_mode: String,
    /// Globs or paths excluded from project memory recording and AI context assembly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memory_exclude: Vec<String>,
    /// Directories scanned (1-2 levels deep) for git repositories in the project switcher.
    #[serde(default = "crate::projects::scan::default_project_roots")]
    pub project_roots: Vec<String>,
    /// Custom commands ("workflows") listed in the command palette (always trusted).
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::workflows::deserialize_config_commands"
    )]
    pub commands: Vec<crate::workflows::WorkflowSpec>,
    /// Custom keyboard shortcut overrides mapping command ids to one or more key chords (or null/"" to unbind).
    #[serde(
        default,
        skip_serializing_if = "crate::input::keybindings::KeybindingsConfig::is_empty",
        deserialize_with = "crate::input::keybindings::deserialize_keybindings"
    )]
    pub keybindings: crate::input::keybindings::KeybindingsConfig,
    /// Keys this version does not know about are kept so saving never drops them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
    /// The file exists but could not be parsed: never overwrite it with defaults.
    #[serde(skip)]
    keep_file: bool,
}

impl Default for TwittyConfig {
    fn default() -> Self {
        Self {
            font_size: 14.5,
            window_padding: default_window_padding(),
            line_height_scale: default_line_height_scale(),
            background_opacity: 0.78,
            cursor_style: "block".into(),
            theme: None,
            colors: None,
            font_family: None,
            ui_font_family: None,
            ui_language: crate::ui::chrome::UiLanguagePref::Auto.as_str().into(),
            ui_accent: None,
            top_bar: true,
            pane_headers: true,
            reduce_motion: false,
            block_cards: true,
            font_ligatures: false,
            rtl_align: default_rtl_align(),
            scrollback_lines: default_scrollback_lines(),
            cursor_blink: true,
            sidebar: "right".into(),
            sidebar_width: crate::layout::DEFAULT_SIDEBAR_WIDTH,
            agent_panel_width: None,
            review_panel_width: None,
            agent_panel_side: default_agent_panel_side(),
            desktop_notifications: true,
            control_socket: true,
            cmux_compat: true,
            claude_hooks: true,
            composer: crate::composer::ComposerMode::Always.as_str().into(),
            shell_integration: true,
            record_history: true,
            restore_session: true,
            shell_program: None,
            agent_command: None,
            ai: true,
            ai_agent: None,
            ai_timeout_secs: 60,
            ai_default_provider: None,
            ai_cli_model: None,
            ai_cli_models: std::collections::BTreeMap::new(),
            ai_anthropic_model: None,
            ai_openai_model: None,
            ai_openai_base_url: None,
            ai_gemini_model: None,
            ai_ollama_model: None,
            ai_ollama_url: default_ollama_url(),
            ai_monthly_cost_cap_usd: None,
            ai_project_allow_list: std::collections::BTreeMap::new(),
            ai_command_approval: default_ai_command_approval(),
            ai_sudo_policy: default_ai_sudo_policy(),
            ai_include_screen_lines: default_ai_include_screen_lines(),
            composer_default_input_mode: default_composer_input_mode(),
            memory_exclude: Vec::new(),
            project_roots: crate::projects::scan::default_project_roots(),
            commands: Vec::new(),
            keybindings: crate::input::keybindings::KeybindingsConfig::default(),
            extra: serde_json::Map::new(),
            keep_file: false,
        }
    }
}

fn default_window_padding() -> f32 {
    8.0
}

fn default_line_height_scale() -> f32 {
    1.0
}

fn default_agent_panel_side() -> String {
    "auto".into()
}

fn default_ai_command_approval() -> String {
    "ask".into()
}

fn default_ai_sudo_policy() -> String {
    "deny".into()
}

fn default_ai_include_screen_lines() -> usize {
    40
}

fn default_composer_input_mode() -> String {
    "shell".into()
}

/// Color overrides. Every field is optional; values are `#rgb` or `#rrggbb`.
/// `ansi` may list fewer than 16 colors, which overrides only those indices.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ThemeColors {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ansi: Option<Vec<String>>,
}

fn default_ollama_url() -> String {
    crate::ui::settings_ai::DEFAULT_OLLAMA_URL.to_owned()
}

pub use twitty_core::warnings::take_warnings;
pub use twitty_core::warnings::warn;

fn deserialize_sidebar<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    if let serde_json::Value::String(value) = value {
        return Ok(value);
    }
    warn("twitty: invalid sidebar value, using right".into());
    Ok(crate::layout::SidebarPosition::Right.as_str().to_owned())
}

fn deserialize_composer<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    if let serde_json::Value::String(value) = value {
        return Ok(value);
    }
    warn("twitty: invalid composer value, using always".into());
    Ok(crate::composer::ComposerMode::Always.as_str().to_owned())
}

fn deserialize_ui_language<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    if let serde_json::Value::String(value) = value {
        return Ok(value);
    }
    warn("twitty: invalid ui_language value, using auto".into());
    Ok(crate::ui::chrome::UiLanguagePref::Auto.as_str().to_owned())
}

/// Parses a color value from the config, warning on stderr and returning `None` if invalid.
fn parse_config_color(value: &str, key: &str) -> Option<Rgba> {
    let color = parse_hex(value);
    if color.is_none() {
        warn(format!(
            "twitty: ignoring invalid color {value:?} for {key}"
        ));
    }
    color
}

impl TwittyConfig {
    /// Parsed command composer policy (`off`, `on-demand`, `always`).
    pub fn composer_mode(&self) -> crate::composer::ComposerMode {
        self.composer.parse().unwrap_or_default()
    }

    /// Parsed interface language preference (`auto`, `en`, `ar`).
    pub fn ui_language_pref(&self) -> crate::ui::chrome::UiLanguagePref {
        self.ui_language.parse().unwrap_or_default()
    }

    /// Effective interface language, falling back to `env_fallback` when set to `"auto"`.
    pub fn resolve_ui_language(
        &self,
        env_fallback: crate::ui::chrome::UiLanguage,
    ) -> crate::ui::chrome::UiLanguage {
        self.ui_language_pref().resolve_with(env_fallback)
    }

    /// Effective interface language using the current process locale environment for `"auto"`.
    pub fn effective_ui_language(&self) -> crate::ui::chrome::UiLanguage {
        self.ui_language_pref().resolve()
    }

    pub fn ui_accent_color(&self) -> Option<Rgba> {
        self.ui_accent
            .as_deref()
            .and_then(|value| parse_config_color(value, "ui_accent"))
    }

    /// The palette for the configured `theme` (built-in or `~/.config/twitty/themes/<name>.json`),
    /// with any `colors` overrides applied.
    pub fn palette(&self) -> Palette {
        let mut palette = match self.theme.as_deref() {
            None => Palette::default(),
            Some(name) => Palette::named(name)
                .or_else(|| {
                    Self::themes_dir().and_then(|dir| load_external_theme_from_dir(&dir, name))
                })
                .unwrap_or_else(|| {
                    warn(format!("twitty: unknown theme {name:?}, using twitty-dark"));
                    Palette::default()
                }),
        };
        let Some(colors) = &self.colors else {
            return palette;
        };
        let fields = [
            (&colors.background, &mut palette.background, "background"),
            (&colors.foreground, &mut palette.foreground, "foreground"),
            (&colors.cursor, &mut palette.cursor, "cursor"),
            (&colors.selection, &mut palette.selection, "selection"),
        ];
        for (value, slot, key) in fields {
            if let Some(color) = value.as_deref().and_then(|v| parse_config_color(v, key)) {
                *slot = color;
            }
        }
        if let Some(ansi) = &colors.ansi {
            if ansi.len() > 16 {
                warn("twitty: ignoring colors.ansi entries after the first 16".into());
            }
            for (i, value) in ansi.iter().take(16).enumerate() {
                let key = format!("colors.ansi[{i}]");
                if let Some(color) = parse_config_color(value, &key) {
                    palette.ansi[i] = color;
                }
            }
        }
        palette
    }

    /// `%APPDATA%\twitty\config.json` on Windows, `$XDG_CONFIG_HOME/twitty/config.json`
    /// (default `~/.config`) elsewhere. Relative environment paths are ignored.
    pub fn config_path() -> Option<PathBuf> {
        let absolute_dir = |key: &str| {
            std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let mut path = if cfg!(windows) {
            absolute_dir("APPDATA")?
        } else if let Some(xdg) = absolute_dir("XDG_CONFIG_HOME") {
            xdg
        } else {
            absolute_dir("HOME")?.join(".config")
        };
        path.push("twitty");
        path.push("config.json");
        Some(path)
    }

    /// Directory holding optional user-supplied external theme JSON files (`themes/` beside `config.json`).
    pub fn themes_dir() -> Option<PathBuf> {
        Some(Self::config_path()?.parent()?.join("themes"))
    }

    pub fn load() -> Self {
        Self::config_path().map_or_else(Self::default, |path| Self::load_from(&path))
    }

    /// Read `path`; a missing file gives the defaults. A file that fails to parse, is not a
    /// regular file, or exceeds [`MAX_CONFIG_BYTES`] also gives the defaults, with a warning,
    /// and is left untouched by later saves.
    pub fn load_from(path: &Path) -> Self {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Avoid blocking startup if a FIFO is placed at the config path; symlinks are
            // still followed so dotfiles links work.
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = match options.open(path) {
            Ok(f) => f,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                warn(format!(
                    "twitty: could not open {} ({err}); it will not be overwritten",
                    path.display()
                ));
                return Self {
                    keep_file: true,
                    ..Self::default()
                };
            }
        };
        let Ok(meta) = file.metadata() else {
            return Self {
                keep_file: true,
                ..Self::default()
            };
        };
        if !meta.file_type().is_file() {
            warn(format!(
                "twitty: ignoring {} (not a regular file); it will not be overwritten",
                path.display()
            ));
            return Self {
                keep_file: true,
                ..Self::default()
            };
        }
        let mut bytes = Vec::new();
        if let Err(err) = file
            .take(MAX_CONFIG_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
        {
            warn(format!(
                "twitty: could not read {} ({err}); it will not be overwritten",
                path.display()
            ));
            return Self {
                keep_file: true,
                ..Self::default()
            };
        }
        if bytes.len() > MAX_CONFIG_BYTES {
            warn(format!(
                "twitty: ignoring {} (exceeds {MAX_CONFIG_BYTES} bytes); it will not be overwritten",
                path.display()
            ));
            return Self {
                keep_file: true,
                ..Self::default()
            };
        }
        let content = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(err) => {
                warn(format!(
                    "twitty: ignoring {} (not valid UTF-8: {err}); it will not be overwritten",
                    path.display()
                ));
                return Self {
                    keep_file: true,
                    ..Self::default()
                };
            }
        };
        let mut config = match serde_json::from_str::<Self>(&content) {
            Ok(config) => config,
            Err(err) => {
                warn(format!(
                    "twitty: ignoring {} ({err}); it will not be overwritten",
                    path.display()
                ));
                Self {
                    keep_file: true,
                    ..Self::default()
                }
            }
        };
        config.sanitize();
        config
    }

    /// Bring hand-edited values into the ranges the UI allows.
    fn sanitize(&mut self) {
        let defaults = Self::default();
        self.font_size = if self.font_size.is_finite() {
            self.font_size.clamp(8.0, 48.0)
        } else {
            defaults.font_size
        };
        self.background_opacity = if self.background_opacity.is_finite() {
            self.background_opacity.clamp(0.2, 1.0)
        } else {
            defaults.background_opacity
        };
        let rtl_norm = self.rtl_align.trim().to_ascii_lowercase();
        self.rtl_align = match rtl_norm.as_str() {
            "auto" | "primary" | "left" => rtl_norm,
            _ => default_rtl_align(),
        };
        self.scrollback_lines = self.scrollback_lines.clamp(
            twitty_core::terminal::MIN_SCROLLBACK_LINES,
            twitty_core::terminal::MAX_SCROLLBACK_LINES,
        );
        self.sidebar_width = crate::layout::clamp_sidebar_width(self.sidebar_width);
        self.agent_panel_width = self.agent_panel_width.filter(|w| w.is_finite()).map(|w| {
            w.clamp(
                crate::ui::agent_panel::MIN_PANEL_PX,
                crate::ui::agent_panel::MAX_PANEL_PX,
            )
        });
        self.review_panel_width = self.review_panel_width.filter(|w| w.is_finite()).map(|w| {
            w.clamp(
                crate::review::layout::MIN_PANEL_PX,
                crate::review::layout::MAX_PANEL_PX,
            )
        });
        let side_norm = self.agent_panel_side.trim().to_ascii_lowercase();
        self.agent_panel_side = match side_norm.as_str() {
            "left" | "right" | "auto" => side_norm,
            _ => default_agent_panel_side(),
        };
        if self
            .sidebar
            .parse::<crate::layout::SidebarPosition>()
            .is_err()
        {
            warn(format!(
                "twitty: invalid sidebar {:?}, using right",
                self.sidebar
            ));
            self.sidebar = defaults.sidebar;
        }
        if self
            .composer
            .parse::<crate::composer::ComposerMode>()
            .is_err()
        {
            warn(format!(
                "twitty: invalid composer {:?}, using always",
                self.composer
            ));
            self.composer = defaults.composer;
        }
        match self
            .ui_language
            .parse::<crate::ui::chrome::UiLanguagePref>()
        {
            Ok(pref) => self.ui_language = pref.as_str().to_owned(),
            Err(()) => {
                warn(format!(
                    "twitty: invalid ui_language {:?}, using auto",
                    self.ui_language
                ));
                self.ui_language = defaults.ui_language;
            }
        }
        self.ai_timeout_secs = if self.ai_timeout_secs == 0 {
            defaults.ai_timeout_secs
        } else {
            self.ai_timeout_secs.clamp(5, 300)
        };
        if self.ai_ollama_url.trim().is_empty() {
            self.ai_ollama_url = default_ollama_url();
        }
        for opt in [
            &mut self.ai_cli_model,
            &mut self.ai_anthropic_model,
            &mut self.ai_openai_model,
            &mut self.ai_openai_base_url,
            &mut self.ai_gemini_model,
            &mut self.ai_ollama_model,
        ] {
            if let Some(val) = opt.as_mut() {
                let trimmed = val.trim().to_owned();
                if trimmed.is_empty() {
                    *opt = None;
                } else {
                    *val = trimmed;
                }
            }
        }
        if let Some(cap) = self.ai_monthly_cost_cap_usd {
            if !cap.is_finite() || cap <= 0.0 {
                self.ai_monthly_cost_cap_usd = None;
            }
        }
        self.memory_exclude = self
            .memory_exclude
            .iter()
            .map(|p| crate::shell_integration::clean_text(p.trim(), 512))
            .filter(|p| !p.is_empty())
            .take(256)
            .collect();
        if !self.keybindings.is_empty() {
            let resolved = crate::input::keybindings::KeyBindings::resolve(&self.keybindings);
            for w in resolved.warnings {
                warn(w);
            }
        }
    }

    pub fn save(&self) {
        if let Some(path) = Self::config_path() {
            if let Err(err) = self.save_to(&path) {
                warn(format!("twitty: could not save {}: {err}", path.display()));
            }
        }
    }

    /// Write the config to `path` through a unique temporary file, so a crash, concurrent
    /// window close, or full disk never leaves a truncated config behind. Does nothing when
    /// the existing file failed to parse. A symlinked config (dotfiles) is written through
    /// the link, which stays a link.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if self.keep_file {
            return Ok(());
        }
        let resolved = fs::canonicalize(path).ok();
        let path = resolved.as_deref().unwrap_or(path);
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let (tmp, mut file) = create_temp_config(parent)?;
        let result = (|| -> io::Result<()> {
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}

fn create_temp_config(dir: &Path) -> io::Result<(PathBuf, fs::File)> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    for _ in 0..64 {
        let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".config-{pid}-{seq}.json.tmp"));
        match options.open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::other("could not create temporary config file"))
}

/// Maximum size in bytes accepted for a single external theme JSON file (32 KiB).
const MAX_THEME_BYTES: usize = 32 * 1024;
/// Maximum number of external theme files scanned from `themes/`.
const MAX_EXTERNAL_THEMES: usize = 64;

/// Optional external JSON theme file placed in `~/.config/twitty/themes/<name>.json`.
#[derive(Debug, Default, Deserialize)]
struct ExternalThemeFile {
    /// Optional built-in base theme to inherit unset slots from (defaults to `twitty-dark`).
    base: Option<String>,
    background: Option<String>,
    foreground: Option<String>,
    cursor: Option<String>,
    selection: Option<String>,
    ansi: Option<Vec<String>>,
}

/// True when `name` is a single safe theme identifier (ASCII alphanumerics, `-`, `_`, `.`; no path separators or `..`).
pub fn is_valid_theme_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Load a user-supplied JSON theme named `name` from `dir/<name>.json`.
pub fn load_external_theme_from_dir(dir: &Path, name: &str) -> Option<Palette> {
    if !is_valid_theme_name(name) {
        return None;
    }
    let path = dir.join(format!("{name}.json"));
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(&path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_THEME_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_THEME_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_THEME_BYTES {
        return None;
    }
    let parsed: ExternalThemeFile = serde_json::from_slice(&bytes).ok()?;
    let mut palette = parsed
        .base
        .as_deref()
        .and_then(Palette::named)
        .unwrap_or_default();
    let fields = [
        (&parsed.background, &mut palette.background, "background"),
        (&parsed.foreground, &mut palette.foreground, "foreground"),
        (&parsed.cursor, &mut palette.cursor, "cursor"),
        (&parsed.selection, &mut palette.selection, "selection"),
    ];
    for (value, slot, key) in fields {
        if let Some(color) = value.as_deref().and_then(|v| parse_config_color(v, key)) {
            *slot = color;
        }
    }
    if let Some(ansi) = &parsed.ansi {
        for (i, value) in ansi.iter().take(16).enumerate() {
            let key = format!("theme.ansi[{i}]");
            if let Some(color) = parse_config_color(value, &key) {
                palette.ansi[i] = color;
            }
        }
    }
    Some(palette)
}

/// List valid external theme names (`*.json` stems) inside `dir`, sorted and deduplicated against
/// built-in theme names.
pub fn external_theme_names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        if names.len() >= MAX_EXTERNAL_THEMES {
            break;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_valid_theme_name(stem) || Palette::named(stem).is_some() {
            continue;
        }
        if load_external_theme_from_dir(dir, stem).is_some() {
            names.push(stem.to_owned());
        }
    }
    names.sort();
    names.dedup();
    names
}

/// List valid external theme names found in [`TwittyConfig::themes_dir`].
pub fn available_external_theme_names() -> Vec<String> {
    TwittyConfig::themes_dir()
        .map(|dir| external_theme_names_in(&dir))
        .unwrap_or_default()
}

fn default_scrollback_lines() -> usize {
    twitty_core::terminal::SCROLLBACK_LINES
}

fn deserialize_scrollback_lines<'de, D>(deserializer: D) -> Result<usize, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<usize>::deserialize(deserializer)?.unwrap_or_else(default_scrollback_lines))
}

fn default_rtl_align() -> String {
    "auto".into()
}

fn deserialize_rtl_align<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_else(default_rtl_align))
}

fn deserialize_bool_default_false<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(false))
}
