//! Live AI model discovery for local coding-agent CLIs and HTTP/API providers, with a bounded
//! disk cache so picker menus open instantaneously and refresh in the background.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use twitty_store::SecretStore;

use super::config::EngineConfig;
use super::model::ProviderKind;
use super::provider::fetch_models_json;
use crate::ai::runner::run_command_blocking;
use crate::ai::AiCancel;

/// Maximum stdout/response bytes accepted when querying a provider's model catalog (1 MiB).
pub const MAX_CATALOG_BYTES: usize = 1024 * 1024;
/// Default cache freshness window before triggering a background refresh (15 minutes).
pub const CATALOG_TTL_SECS: u64 = 15 * 60;
/// Timeout for CLI model listing commands (`agy models`, `opencode models`).
const CLI_MODELS_TIMEOUT: Duration = Duration::from_secs(8);

/// One model exposed by a CLI agent or HTTP API provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredModel {
    /// Exact model ID passed to `--model=<id>` or the API request body. Empty = CLI default.
    pub id: String,
    /// Human-readable label shown in pickers.
    pub label: String,
    /// Optional provider/family group tag (e.g. `Gemini`, `Claude`, `opencode`, `Local`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// Where a [`ModelCatalogResult`] came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiscoverySource {
    LiveCli(String),
    LiveHttp(String),
    ConfigFile,
    Fallback,
}

/// Result of discovering available models for one provider key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCatalogResult {
    /// Canonical cache key (e.g. `cli:agy`, `cli:opencode`, `anthropic`, `openai`, `ollama:http://...`).
    pub provider_key: String,
    pub models: Vec<DiscoveredModel>,
    pub source: DiscoverySource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Unix timestamp in seconds when this entry was fetched.
    #[serde(default)]
    pub fetched_at: u64,
}

impl ModelCatalogResult {
    pub fn is_fresh(&self, now_unix: u64) -> bool {
        self.error.is_none()
            && !self.models.is_empty()
            && now_unix.saturating_sub(self.fetched_at) < CATALOG_TTL_SECS
    }
}

/// On-disk JSON cache of discovered models keyed by `provider_key`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ModelCatalogCache {
    #[serde(default)]
    pub entries: HashMap<String, ModelCatalogResult>,
}

impl ModelCatalogCache {
    pub fn load_default() -> Self {
        let Some(path) = cache_file_path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        if bytes.len() > MAX_CATALOG_BYTES * 2 {
            return Self::default();
        }
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save_default(&self) {
        if let Some(path) = cache_file_path() {
            let _ = self.save_to(&path);
        }
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn get(&self, provider_key: &str) -> Option<&ModelCatalogResult> {
        self.entries.get(provider_key)
    }

    pub fn upsert(&mut self, result: ModelCatalogResult) {
        self.entries.insert(result.provider_key.clone(), result);
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn cache_file_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(
                PathBuf::from(trimmed)
                    .join("twitty")
                    .join("models_cache.json"),
            );
        }
    }
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let trimmed = local.trim();
        if !trimmed.is_empty() {
            return Some(
                PathBuf::from(trimmed)
                    .join("twitty")
                    .join("models_cache.json"),
            );
        }
    }
    home_dir().map(|h| h.join(".cache").join("twitty").join("models_cache.json"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Stable cache key identifying one provider + endpoint combination.
pub fn provider_key_for(config: &EngineConfig) -> String {
    match &config.provider {
        ProviderKind::Cli { program } => {
            let stem = Path::new(program)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(program)
                .to_ascii_lowercase();
            format!("cli:{stem}")
        }
        ProviderKind::Anthropic => "anthropic".to_owned(),
        ProviderKind::OpenAi => match config
            .openai_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(base) => format!("openai:{}", base.trim_end_matches('/')),
            None => "openai".to_owned(),
        },
        ProviderKind::Gemini => "gemini".to_owned(),
        ProviderKind::Ollama { base_url } => {
            let base = if base_url.trim().is_empty() {
                super::config::DEFAULT_OLLAMA_URL
            } else {
                base_url.trim().trim_end_matches('/')
            };
            format!("ollama:{base}")
        }
    }
}

/// Discover live models for `config` synchronously (run on a worker thread).
pub fn discover_models(config: &EngineConfig, secrets: &dyn SecretStore) -> ModelCatalogResult {
    let provider_key = provider_key_for(config);
    let fetched_at = now_unix_secs();
    match &config.provider {
        ProviderKind::Cli { program } => discover_cli_models(program, provider_key, fetched_at),
        ProviderKind::Anthropic
        | ProviderKind::OpenAi
        | ProviderKind::Gemini
        | ProviderKind::Ollama { .. } => {
            discover_http_models(config, secrets, provider_key, fetched_at)
        }
    }
}

fn discover_cli_models(program: &str, provider_key: String, fetched_at: u64) -> ModelCatalogResult {
    let stem = Path::new(program)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(program)
        .to_ascii_lowercase();

    let cli_default = DiscoveredModel {
        id: String::new(),
        label: "CLI default".to_owned(),
        group: Some("Default".to_owned()),
    };

    match stem.as_str() {
        "agy" => {
            let cancel = AiCancel::new();
            let argv = vec![program.to_owned(), "models".to_owned()];
            match run_command_blocking(&argv, CLI_MODELS_TIMEOUT, MAX_CATALOG_BYTES, &cancel) {
                Ok(out) => {
                    let mut models = vec![cli_default];
                    models.extend(parse_agy_models(&out));
                    ModelCatalogResult {
                        provider_key,
                        models,
                        source: DiscoverySource::LiveCli("agy".to_owned()),
                        error: None,
                        fetched_at,
                    }
                }
                Err(err) => ModelCatalogResult {
                    provider_key,
                    models: vec![cli_default],
                    source: DiscoverySource::Fallback,
                    error: Some(err.message_localized()),
                    fetched_at,
                },
            }
        }
        "opencode" => {
            let cancel = AiCancel::new();
            let argv = vec![program.to_owned(), "models".to_owned()];
            match run_command_blocking(&argv, CLI_MODELS_TIMEOUT, MAX_CATALOG_BYTES, &cancel) {
                Ok(out) => {
                    let mut models = vec![cli_default];
                    models.extend(parse_opencode_models(&out));
                    ModelCatalogResult {
                        provider_key,
                        models,
                        source: DiscoverySource::LiveCli("opencode".to_owned()),
                        error: None,
                        fetched_at,
                    }
                }
                Err(err) => ModelCatalogResult {
                    provider_key,
                    models: vec![cli_default],
                    source: DiscoverySource::Fallback,
                    error: Some(err.message_localized()),
                    fetched_at,
                },
            }
        }
        "claude" => {
            let mut models = vec![cli_default];
            if let Some(configured) = read_claude_configured_model() {
                models.push(DiscoveredModel {
                    id: configured.clone(),
                    label: format!("{configured} (configured)"),
                    group: Some("Configured".to_owned()),
                });
            }
            for (alias, label) in [
                ("sonnet", "Claude Sonnet (latest alias)"),
                ("opus", "Claude Opus (latest alias)"),
                ("haiku", "Claude Haiku (latest alias)"),
            ] {
                if !models.iter().any(|m| m.id.eq_ignore_ascii_case(alias)) {
                    models.push(DiscoveredModel {
                        id: alias.to_owned(),
                        label: label.to_owned(),
                        group: Some("Alias".to_owned()),
                    });
                }
            }
            ModelCatalogResult {
                provider_key,
                models,
                source: DiscoverySource::ConfigFile,
                error: None,
                fetched_at,
            }
        }
        "codex" => {
            let mut models = vec![cli_default];
            for id in read_codex_configured_models() {
                if !models.iter().any(|m| m.id.eq_ignore_ascii_case(&id)) {
                    models.push(DiscoveredModel {
                        label: id.clone(),
                        id,
                        group: Some("Configured".to_owned()),
                    });
                }
            }
            ModelCatalogResult {
                provider_key,
                models,
                source: DiscoverySource::ConfigFile,
                error: None,
                fetched_at,
            }
        }
        "gemini" => {
            let mut models = vec![cli_default];
            if let Some(configured) = read_gemini_cli_configured_model() {
                models.push(DiscoveredModel {
                    label: format!("{configured} (configured)"),
                    id: configured,
                    group: Some("Configured".to_owned()),
                });
            }
            ModelCatalogResult {
                provider_key,
                models,
                source: DiscoverySource::ConfigFile,
                error: None,
                fetched_at,
            }
        }
        _ => ModelCatalogResult {
            provider_key,
            models: vec![cli_default],
            source: DiscoverySource::Fallback,
            error: None,
            fetched_at,
        },
    }
}

fn discover_http_models(
    config: &EngineConfig,
    secrets: &dyn SecretStore,
    provider_key: String,
    fetched_at: u64,
) -> ModelCatalogResult {
    let source_label = match &config.provider {
        ProviderKind::Anthropic => "Anthropic",
        ProviderKind::OpenAi => "OpenAI",
        ProviderKind::Gemini => "Gemini",
        ProviderKind::Ollama { .. } => "Ollama",
        ProviderKind::Cli { .. } => "CLI",
    };
    match fetch_models_json(config, secrets) {
        Ok(body) => {
            let models = match &config.provider {
                ProviderKind::Ollama { .. } => parse_ollama_tags(&body),
                ProviderKind::OpenAi => parse_openai_models(&body),
                ProviderKind::Anthropic => parse_anthropic_models(&body),
                ProviderKind::Gemini => parse_gemini_models(&body),
                ProviderKind::Cli { .. } => Vec::new(),
            };
            ModelCatalogResult {
                provider_key,
                models,
                source: DiscoverySource::LiveHttp(source_label.to_owned()),
                error: None,
                fetched_at,
            }
        }
        Err(err) => ModelCatalogResult {
            provider_key,
            models: Vec::new(),
            source: DiscoverySource::Fallback,
            error: Some(err),
            fetched_at,
        },
    }
}

/// Strip simple CSI ANSI escapes (colors/cursor styling) from CLI model output.
fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

/// Parse output of `agy models` (lines of `<id>\t<Display Name>`).
pub fn parse_agy_models(output: &str) -> Vec<DiscoveredModel> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in output.lines() {
        let cleaned = strip_ansi(raw);
        let line = cleaned.trim();
        if line.is_empty()
            || line.starts_with("Fetching")
            || line.starts_with("Loading")
            || line.starts_with("Usage")
        {
            continue;
        }
        let (id, label) = if let Some((id, label)) = line.split_once('\t') {
            (id.trim(), label.trim())
        } else {
            let mut parts = line.splitn(2, "  ");
            let id = parts.next().unwrap_or("").trim();
            let label = parts.next().unwrap_or(id).trim();
            (id, if label.is_empty() { id } else { label })
        };
        if id.is_empty() || id.contains(' ') || !seen.insert(id.to_owned()) {
            continue;
        }
        let lower = id.to_ascii_lowercase();
        let group = if lower.contains("orchestrator") {
            Some("Orchestrator".to_owned())
        } else if lower.starts_with("gemini") {
            Some("Gemini".to_owned())
        } else if lower.starts_with("claude") {
            Some("Claude".to_owned())
        } else if lower.starts_with("gpt") || lower.starts_with("o3") || lower.starts_with("o4") {
            Some("OpenAI".to_owned())
        } else {
            None
        };
        out.push(DiscoveredModel {
            id: id.to_owned(),
            label: label.to_owned(),
            group,
        });
    }
    out
}

/// Parse output of `opencode models` (one `<provider>/<model>` ID per line).
pub fn parse_opencode_models(output: &str) -> Vec<DiscoveredModel> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in output.lines() {
        let cleaned = strip_ansi(raw);
        let line = cleaned.trim();
        if line.is_empty() || line.contains(' ') {
            continue;
        }
        if !line.contains('/')
            && !line
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.:/".contains(c))
        {
            continue;
        }
        if !seen.insert(line.to_owned()) {
            continue;
        }
        let (group, short) = match line.split_once('/') {
            Some((provider, model)) => (Some(provider.to_owned()), model),
            None => (None, line),
        };
        out.push(DiscoveredModel {
            id: line.to_owned(),
            label: short.to_owned(),
            group,
        });
    }
    out
}

/// Parse Ollama `GET /api/tags` JSON body.
pub fn parse_ollama_tags(body: &str) -> Vec<DiscoveredModel> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(models) = val.get("models").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in models {
        let Some(name) = entry.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || !seen.insert(name.to_owned()) {
            continue;
        }
        let detail = entry
            .get("details")
            .and_then(|d| d.get("parameter_size"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let label = match detail {
            Some(sz) => format!("{name} ({sz})"),
            None => name.to_owned(),
        };
        out.push(DiscoveredModel {
            id: name.to_owned(),
            label,
            group: Some("Ollama".to_owned()),
        });
    }
    out
}

/// Parse OpenAI / OpenAI-compatible `GET /models` JSON body.
pub fn parse_openai_models(body: &str) -> Vec<DiscoveredModel> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(data) = val.get("data").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut items: Vec<(i64, DiscoveredModel)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in data {
        let Some(id) = entry.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() || is_non_chat_openai_model(id) || !seen.insert(id.to_owned()) {
            continue;
        }
        let created = entry.get("created").and_then(|v| v.as_i64()).unwrap_or(0);
        let name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        let group = id.split_once('/').map(|(p, _)| p.to_owned()).or_else(|| {
            entry
                .get("owned_by")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        });
        items.push((
            created,
            DiscoveredModel {
                id: id.to_owned(),
                label: name.to_owned(),
                group,
            },
        ));
    }
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    items.into_iter().map(|(_, m)| m).collect()
}

fn is_non_chat_openai_model(id: &str) -> bool {
    let l = id.to_ascii_lowercase();
    [
        "embedding",
        "whisper",
        "tts-",
        "dall-e",
        "moderation",
        "transcribe",
        "realtime",
        "audio",
        "babbage",
        "davinci",
        "sora",
        "gpt-image",
        "omni-moderation",
    ]
    .iter()
    .any(|needle| l.contains(needle))
}

/// Parse Anthropic `GET /v1/models` JSON body.
pub fn parse_anthropic_models(body: &str) -> Vec<DiscoveredModel> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(data) = val.get("data").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in data {
        let Some(id) = entry.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() || !seen.insert(id.to_owned()) {
            continue;
        }
        let label = entry
            .get("display_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        out.push(DiscoveredModel {
            id: id.to_owned(),
            label: label.to_owned(),
            group: Some("Anthropic".to_owned()),
        });
    }
    out
}

/// Parse Google Gemini `GET /v1beta/models` JSON body.
pub fn parse_gemini_models(body: &str) -> Vec<DiscoveredModel> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(models) = val.get("models").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in models {
        let supports_generate = entry
            .get("supportedGenerationMethods")
            .and_then(|v| v.as_array())
            .is_none_or(|methods| {
                methods
                    .iter()
                    .any(|m| m.as_str() == Some("generateContent"))
            });
        if !supports_generate {
            continue;
        }
        let Some(raw_name) = entry.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let id = raw_name
            .trim()
            .strip_prefix("models/")
            .unwrap_or(raw_name.trim());
        if id.is_empty()
            || id.contains("embedding")
            || id.contains("aqa")
            || !seen.insert(id.to_owned())
        {
            continue;
        }
        let label = entry
            .get("displayName")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        out.push(DiscoveredModel {
            id: id.to_owned(),
            label: label.to_owned(),
            group: Some("Gemini".to_owned()),
        });
    }
    out
}

fn read_claude_configured_model() -> Option<String> {
    let path = home_dir()?.join(".claude").join("settings.json");
    let raw = fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    val.get("model")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn read_gemini_cli_configured_model() -> Option<String> {
    let path = home_dir()?.join(".gemini").join("settings.json");
    let raw = fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    val.get("model")
        .and_then(|v| {
            v.as_str()
                .or_else(|| v.get("name").and_then(|n| n.as_str()))
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn read_codex_configured_models() -> Vec<String> {
    let Some(path) = home_dir().map(|h| h.join(".codex").join("config.toml")) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("model") {
            let rest = rest.trim_start();
            if let Some(val) = rest.strip_prefix('=') {
                let val = val
                    .split('#')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'')
                    .trim();
                if !val.is_empty() && !out.iter().any(|existing| existing == val) {
                    out.push(val.to_owned());
                }
            }
        }
    }
    out
}
