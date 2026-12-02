//! Background CLI agent detection, live AI model discovery, badge formatting,
//! and provider/CLI/model selection hooks for `App`.

use std::thread;

use super::super::event::AppEvent;
use super::super::App;

impl App {
    /// Probe installed local coding-agent CLIs on `$PATH` off the UI thread.
    pub(in super::super) fn spawn_cli_agents_probe(&self) {
        let proxy = self.proxy.clone();
        if let Err(err) = thread::Builder::new()
            .name("twitty-cli-probe".into())
            .spawn(move || {
                let clis = crate::ui::settings_ai::detect_cli_agents_on_path();
                let _ = proxy.send_event(AppEvent::AgentClisProbed(clis));
            })
        {
            tracing::warn!("twitty cli probe thread failed to start: {err}");
        }
    }

    /// Receive detected local coding-agent CLIs from the background probe.
    pub(in super::super) fn on_agent_clis_probed(&mut self, clis: Vec<String>) {
        self.agent_panel.state.available_clis = clis;
        self.sync_agent_panel_active_cli();
        self.spawn_ai_models_discovery(false);
        self.window.request_redraw();
        if self.launch_agent_palette_open() {
            self.sync_palette();
        }
    }

    /// Canonical cache key (`cli:agy`, `cli:opencode`, `openai`, `anthropic`, `gemini`, `ollama:...`)
    /// for the currently active AI provider.
    pub(in super::super) fn active_provider_cache_key(&self) -> String {
        let cfg = crate::ui::settings_ai::engine_config(
            &self.config,
            &self.agent_panel.state.available_clis,
            |_| true,
        );
        twitty_ai::engine::provider_key_for(&cfg)
    }

    /// Cached model catalog entry for the currently selected provider/CLI, if any.
    pub(in super::super) fn current_provider_models(
        &self,
    ) -> Option<&twitty_ai::engine::ModelCatalogResult> {
        let key = self.active_provider_cache_key();
        self.agent_panel.models_cache.get(&key)
    }

    /// True while a background live model fetch is running for the active provider.
    pub(in super::super) fn is_fetching_active_models(&self) -> bool {
        let key = self.active_provider_cache_key();
        self.agent_panel.models_fetching.contains(&key)
    }

    /// Spawn a background worker to fetch real models for the active provider/CLI.
    /// Skips if a fresh cached catalog already exists unless `force` is true.
    pub(in super::super) fn spawn_ai_models_discovery(&mut self, force: bool) {
        let cfg = crate::ui::settings_ai::engine_config(
            &self.config,
            &self.agent_panel.state.available_clis,
            |_| true,
        );
        let key = twitty_ai::engine::provider_key_for(&cfg);
        if self.agent_panel.models_fetching.contains(&key) {
            return;
        }
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if !force
            && self
                .agent_panel
                .models_cache
                .get(&key)
                .is_some_and(|e| e.is_fresh(now_unix))
        {
            return;
        }
        self.agent_panel.models_fetching.insert(key);
        let proxy = self.proxy.clone();
        if let Err(err) = thread::Builder::new()
            .name("twitty-ai-models".into())
            .spawn(move || {
                let secrets = twitty_store::SystemSecretStore::new();
                let result = twitty_ai::engine::discover_models(&cfg, &secrets);
                let _ = proxy.send_event(AppEvent::AiModelsDiscovered(Box::new(result)));
            })
        {
            tracing::warn!("twitty ai models probe thread failed to start: {err}");
        }
    }

    /// Receive discovered models from the background worker, update disk cache, and refresh UI.
    pub(in super::super) fn on_ai_models_discovered(
        &mut self,
        result: twitty_ai::engine::ModelCatalogResult,
    ) {
        self.agent_panel
            .models_fetching
            .remove(&result.provider_key);
        let count = result.models.len();
        let err = result.error.clone();
        self.agent_panel.models_cache.upsert(result);
        let cache_snapshot = self.agent_panel.models_cache.clone();
        let _ = thread::Builder::new()
            .name("twitty-models-cache-save".into())
            .spawn(move || {
                cache_snapshot.save_default();
            });
        if self.model_picker_palette_open() {
            self.sync_palette();
        }
        if let Some(err) = err {
            tracing::debug!("AI model discovery notice: {err}");
        } else if count > 0 && self.model_picker_palette_open() {
            self.window.request_redraw();
        }
        self.window.request_redraw();
    }

    /// Active model override for the currently selected provider (`None` if using default).
    pub(in super::super) fn active_ai_model_override(&self) -> Option<&str> {
        crate::ui::settings_ai::active_model_override_for(
            &self.config,
            &self.agent_panel.state.available_clis,
        )
        .map(str::trim)
        .filter(|s| !s.is_empty())
    }

    /// Concise badge showing the active agent/provider and model (e.g. `opencode`, `OpenAI · gpt-4.1-mini`).
    pub(in super::super) fn active_ai_badge_label(&self) -> String {
        let provider = self
            .config
            .ai_default_provider
            .as_deref()
            .unwrap_or("cli")
            .trim()
            .to_ascii_lowercase();
        let short = |m: &str| -> String { m.rsplit('/').next().unwrap_or(m).to_owned() };
        match provider.as_str() {
            "anthropic" => {
                let m = self
                    .config
                    .ai_anthropic_model
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("claude-sonnet-4-6");
                format!("Claude · {}", short(m))
            }
            "openai" => {
                let m = self
                    .config
                    .ai_openai_model
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("gpt-4.1-mini");
                format!("OpenAI · {}", short(m))
            }
            "gemini" => {
                let m = self
                    .config
                    .ai_gemini_model
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("gemini-2.5-flash");
                format!("Gemini · {}", short(m))
            }
            "ollama" => {
                let m = self
                    .config
                    .ai_ollama_model
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("qwen2.5");
                format!("Ollama · {}", short(m))
            }
            _ => {
                let cli = self
                    .config
                    .ai_agent
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        self.config
                            .agent_command
                            .as_deref()
                            .and_then(|s| s.split_whitespace().next())
                            .and_then(|cmd| std::path::Path::new(cmd).file_name())
                            .and_then(|n| n.to_str())
                            .filter(|s| !s.is_empty())
                    })
                    .or_else(|| {
                        self.agent_panel
                            .state
                            .available_clis
                            .first()
                            .map(String::as_str)
                    })
                    .unwrap_or("codex");
                match crate::ui::settings_ai::active_model_override_for(
                    &self.config,
                    &self.agent_panel.state.available_clis,
                )
                .map(str::trim)
                .filter(|s| !s.is_empty())
                {
                    Some(m) => format!("{cli} · {}", short(m)),
                    None => cli.to_owned(),
                }
            }
        }
    }

    /// Keep the Agent panel header's active CLI/provider pill synced with `config` and detected CLIs.
    pub(in super::super) fn sync_agent_panel_active_cli(&mut self) {
        self.agent_panel.state.active_cli = Some(self.active_ai_badge_label());
    }

    /// Directly select a local CLI agent (`codex`, `claude`, `opencode`, `gemini`, `agy`).
    pub(in super::super) fn select_cli_agent(&mut self, name: String) {
        self.config.ai_agent = Some(name.clone());
        self.config.agent_command = Some(name.clone());
        self.config.ai_default_provider = Some("cli".to_owned());
        self.sync_agent_panel_active_cli();
        if let Some(settings) = self.settings.as_mut() {
            settings.ai.sync_from_config(&self.config);
            self.sync_settings();
        }
        self.schedule_config_save();
        self.restart_agent_engine_when_idle();
        self.spawn_ai_models_discovery(false);
        let msg = twitty_core::language::fill(
            self.window.ui_language().t("Active CLI agent: {}"),
            &[&name],
        );
        self.toast(crate::ui::toast::ToastKind::Info, &msg);
    }

    /// Directly select an HTTP/local API provider (`anthropic`, `openai`, `gemini`, `ollama`).
    pub(in super::super) fn select_ai_provider(&mut self, provider: String) {
        self.config.ai_default_provider = Some(provider);
        self.sync_agent_panel_active_cli();
        if let Some(settings) = self.settings.as_mut() {
            settings.ai.sync_from_config(&self.config);
            self.sync_settings();
        }
        self.schedule_config_save();
        self.restart_agent_engine_when_idle();
        self.spawn_ai_models_discovery(false);
        let label = self.active_ai_badge_label();
        self.toast(crate::ui::toast::ToastKind::Info, &label);
    }

    /// Directly set the active provider's model (empty string clears back to default).
    pub(in super::super) fn select_ai_model(&mut self, model: String) {
        let value = (!model.trim().is_empty()).then(|| model.trim().to_owned());
        match self
            .config
            .ai_default_provider
            .as_deref()
            .unwrap_or("cli")
            .trim()
        {
            "anthropic" => self.config.ai_anthropic_model = value,
            "openai" => self.config.ai_openai_model = value,
            "gemini" => self.config.ai_gemini_model = value,
            "ollama" => self.config.ai_ollama_model = value,
            _ => {
                let cli = crate::ui::settings_ai::active_cli_key(
                    &self.config,
                    &self.agent_panel.state.available_clis,
                );
                if let Some(m) = value.clone() {
                    self.config.ai_cli_models.insert(cli, m);
                } else {
                    self.config.ai_cli_models.remove(&cli);
                }
                self.config.ai_cli_model = value;
            }
        }
        self.sync_agent_panel_active_cli();
        if let Some(settings) = self.settings.as_mut() {
            settings.ai.sync_from_config(&self.config);
            self.sync_settings();
        }
        self.schedule_config_save();
        self.restart_agent_engine_when_idle();
        let label = self.active_ai_badge_label();
        self.toast(crate::ui::toast::ToastKind::Info, &label);
    }
}
