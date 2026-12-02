//! Transport-independent provider request, response and cancellation types.

mod api;
mod cli;
mod http;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use twitty_store::SecretStore;

use super::journal::{sanitized, scrub};
use super::model::{ProviderKind, Usage};
use super::tools::Tool;
use crate::ai::AiCancel;

pub use api::{build_request, parse_stream};
pub use cli::parse_cli;
pub use http::{fetch_models_json, secret_account};

type Interrupt = Box<dyn FnOnce() + Send>;

/// Shared cancellation signal. Providers may attach an interrupt for blocking I/O.
#[derive(Clone, Default)]
pub struct Cancellation {
    flag: AiCancel,
    interrupt: Arc<Mutex<Option<Interrupt>>>,
}

impl Cancellation {
    pub fn is_cancelled(&self) -> bool {
        self.flag.is_cancelled()
    }

    pub fn cancel(&self) {
        self.flag.cancel();
        if let Ok(mut interrupt) = self.interrupt.lock() {
            if let Some(interrupt) = interrupt.take() {
                interrupt();
            }
        }
    }

    pub fn interrupt_with(&self, interrupt: impl FnOnce() + Send + 'static) {
        if let Ok(mut slot) = self.interrupt.lock() {
            if self.is_cancelled() {
                interrupt();
            } else {
                *slot = Some(Box::new(interrupt));
            }
        }
    }
}

// All tool parameters are strings. Reading the map directly rejects duplicate keys before
// serde_json could silently replace the first value with a later one.
struct Arguments(Value);

impl<'de> Deserialize<'de> for Arguments {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StringMap;

        impl<'de> Visitor<'de> for StringMap {
            type Value = Arguments;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object of unique string parameters")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Arguments, M::Error> {
                let mut values = serde_json::Map::new();
                while let Some((key, value)) = map.next_entry::<String, String>()? {
                    if values.insert(key, Value::String(value)).is_some() {
                        return Err(M::Error::custom("duplicate tool parameter"));
                    }
                }
                Ok(Arguments(Value::Object(values)))
            }
        }

        deserializer.deserialize_map(StringMap)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

impl ToolCall {
    pub fn new(name: impl Into<String>, arguments: Value) -> Self {
        Self {
            id: "call_0".into(),
            name: name.into(),
            arguments,
        }
    }

    pub(super) fn decode(&self) -> Option<Tool> {
        serde_json::from_value(json!({"name": self.name, "arguments": self.arguments})).ok()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProviderTurn {
    pub text: String,
    pub calls: Vec<ToolCall>,
    pub usage: Usage,
    /// Gemini model parts, including any opaque thought signature needed on the next request.
    pub native_parts: Vec<Value>,
}

impl ProviderTurn {
    pub(super) fn sanitize(&mut self, credential: Option<&str>) {
        self.text = sanitized(&self.text, credential);
        for call in &mut self.calls {
            call.id = sanitized(&call.id, credential);
            call.name = sanitized(&call.name, credential);
            let before = call.arguments.clone();
            scrub(&mut call.arguments, credential);
            if before != call.arguments
                && matches!(call.name.as_str(), "run_command" | "apply_patch")
            {
                // A redacted action may have a different effect than the action proposed.
                call.arguments = Value::Null;
            }
        }
        for part in &mut self.native_parts {
            scrub(part, credential);
        }
    }

    pub(super) fn valid_calls(&self) -> bool {
        !self.calls.is_empty()
            && self.calls.len() <= 32
            && self.calls.iter().enumerate().all(|(index, call)| {
                !call.id.is_empty()
                    && call.id.len() <= 256
                    && call.decode().is_some()
                    && self.calls[..index].iter().all(|prev| prev.id != call.id)
            })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    User(String),
    Assistant(ProviderTurn),
    ToolResult {
        id: String,
        name: String,
        text: String,
    },
}

#[derive(Clone, Debug)]
pub struct ProviderRequest {
    pub kind: ProviderKind,
    pub model: String,
    pub openai_base_url: Option<String>,
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<Value>,
    pub max_output_tokens: u32,
    pub timeout: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderError {
    Cancelled,
    Timeout,
    Configuration,
    Credential,
    NotFound,
    RateLimited,
    ServerError,
    Unavailable,
    Protocol,
    TooLarge,
}

impl ProviderError {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Cancelled => twitty_core::language::t("Provider request cancelled"),
            Self::Timeout => twitty_core::language::t("Provider request timed out"),
            Self::Configuration => twitty_core::language::t("Invalid provider settings"),
            Self::Credential => twitty_core::language::t("Provider key unavailable"),
            Self::NotFound => twitty_core::language::t("Provider model not found"),
            Self::RateLimited => twitty_core::language::t("Provider rate limit exceeded"),
            Self::ServerError => twitty_core::language::t("Provider server error"),
            Self::Unavailable => twitty_core::language::t("Provider request failed"),
            Self::Protocol => twitty_core::language::t("Invalid or incomplete provider response"),
            Self::TooLarge => twitty_core::language::t("Provider response too large"),
        }
    }
}

/// One synchronous provider call. Text callbacks contain the latest cumulative safe preview.
/// The engine handles all side effects and only acts on completed, validated tool calls.
pub trait Provider: Send + Sync + 'static {
    fn complete(
        &self,
        request: &ProviderRequest,
        cancel: &Cancellation,
        text: &mut dyn FnMut(String),
    ) -> Result<ProviderTurn, ProviderError>;
}

pub(super) struct BuiltInProvider {
    pub secrets: Arc<dyn SecretStore + Send + Sync>,
}

impl Provider for BuiltInProvider {
    fn complete(
        &self,
        request: &ProviderRequest,
        cancel: &Cancellation,
        text: &mut dyn FnMut(String),
    ) -> Result<ProviderTurn, ProviderError> {
        match &request.kind {
            ProviderKind::Cli { program } => cli::complete(program, request, cancel, text),
            _ => http::complete(request, self.secrets.as_ref(), cancel, text),
        }
    }
}

/// Lightweight, zero-token connection check for Settings → AI ("Test connection").
pub fn test_connection(
    config: &crate::engine::EngineConfig,
    secrets: &dyn SecretStore,
) -> Result<String, String> {
    match &config.provider {
        ProviderKind::Cli { program } => {
            let cancel = crate::ai::AiCancel::new();
            let argv = vec![program.clone(), "--version".to_owned()];
            match crate::ai::runner::run_command_blocking(
                &argv,
                std::time::Duration::from_secs(5),
                2048,
                &cancel,
            ) {
                Ok(out) => {
                    let first = out.lines().next().unwrap_or(program).trim();
                    Ok(format!("CLI OK: {first}"))
                }
                Err(err) => Err(err.message_localized()),
            }
        }
        _ => http::test_connection(config, secrets),
    }
}

/// One-shot non-tool text completion through a configured HTTP/API provider (Anthropic, OpenAI,
/// Gemini, Ollama) for Composer AI generation and Block error explanation.
pub fn complete_one_shot(
    config: &crate::engine::EngineConfig,
    secrets: &dyn SecretStore,
    prompt: &str,
    timeout: Duration,
    cancel: &AiCancel,
) -> Result<String, crate::ai::AiError> {
    let info = config.provider_info();
    let request = ProviderRequest {
        kind: info.kind,
        model: info.model,
        openai_base_url: config.openai_base_url.clone(),
        system: String::new(),
        messages: vec![Message::User(prompt.to_owned())],
        tools: Vec::new(),
        max_output_tokens: 1024,
        timeout,
    };
    let cancellation = Cancellation {
        flag: cancel.clone(),
        interrupt: Arc::new(Mutex::new(None)),
    };
    let turn =
        http::complete(&request, secrets, &cancellation, &mut |_| {}).map_err(|err| match err {
            ProviderError::Cancelled => crate::ai::AiError::Cancelled,
            ProviderError::Timeout => crate::ai::AiError::TimedOut(timeout.as_secs().max(1)),
            ProviderError::TooLarge => crate::ai::AiError::OutputTooLarge,
            other => crate::ai::AiError::SpawnFailed(other.message().to_owned()),
        })?;
    if turn.text.trim().is_empty() {
        return Err(crate::ai::AiError::EmptyReply);
    }
    Ok(turn.text)
}
