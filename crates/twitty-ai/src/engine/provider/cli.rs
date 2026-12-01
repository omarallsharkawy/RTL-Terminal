//! The isolated read-only CLI runner and its single-object response protocol.

use serde::Deserialize;

use super::{
    Arguments, Cancellation, Message, ProviderError, ProviderRequest, ProviderTurn, ToolCall,
};
use crate::ai::{non_interactive_argv, AiError, MAX_AI_OUTPUT_BYTES, NON_INTERACTIVE_AGENTS};
use crate::engine::model::Usage;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Response {
    Message {
        text: String,
    },
    Tool {
        plan: String,
        name: String,
        arguments: Arguments,
    },
}

pub fn parse_cli(output: &str) -> ProviderTurn {
    // A parse failure is ordinary display text. No repair, Markdown extraction, or execution.
    let mut turn = match serde_json::from_str(output.trim()) {
        Ok(Response::Message { text }) => ProviderTurn {
            text,
            ..ProviderTurn::default()
        },
        Ok(Response::Tool {
            plan,
            name,
            arguments,
        }) => {
            let call = ToolCall::new(name, arguments.0);
            if call.decode().is_some() {
                ProviderTurn {
                    text: plan,
                    calls: vec![call],
                    ..ProviderTurn::default()
                }
            } else {
                ProviderTurn {
                    text: output.into(),
                    ..ProviderTurn::default()
                }
            }
        }
        Err(_) => ProviderTurn {
            text: output.into(),
            ..ProviderTurn::default()
        },
    };
    turn.sanitize(None);
    turn
}

pub(super) fn prompt(request: &ProviderRequest) -> String {
    let mut prompt = request.system.clone();
    prompt.push_str("\nReturn exactly one JSON object, with no Markdown or surrounding text. ");
    prompt.push_str(r#"For a final answer use {"type":"message","text":"…"}. To propose one tool use {"type":"tool","plan":"…","name":"…","arguments":{…}}."#);
    prompt.push_str("\nTool schemas\n");
    prompt.push_str(&serde_json::to_string(&request.tools).unwrap_or_default());
    for message in &request.messages {
        use std::fmt::Write;
        match message {
            Message::User(text) => {
                let _ = write!(prompt, "\n\nUser message\n{text}");
            }
            Message::Assistant(turn) => {
                let _ = write!(
                    prompt,
                    "\n\n{}",
                    crate::engine::fenced("Previous model response", &turn.text)
                );
                for call in &turn.calls {
                    let request = serde_json::json!({"name":call.name,"arguments":call.arguments});
                    let _ = write!(
                        prompt,
                        "\n{}",
                        crate::engine::fenced("Previous tool proposal", &request.to_string())
                    );
                }
            }
            Message::ToolResult { name, text, .. } => {
                let _ = write!(
                    prompt,
                    "\n\n{}\n{text}",
                    crate::engine::fenced("Tool name", name)
                );
            }
        }
    }
    super::sanitized(&prompt, None)
}

struct TempOutputFile(std::path::PathBuf);

impl TempOutputFile {
    fn create() -> Option<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "twitty-codex-out-{}-{nanos}-{}.txt",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        opts.open(&path).ok()?;
        Some(Self(path))
    }

    fn read_bounded(&self, limit: usize) -> Option<String> {
        use std::io::Read;
        let file = std::fs::File::open(&self.0).ok()?;
        let mut buf = Vec::new();
        file.take(limit as u64).read_to_end(&mut buf).ok()?;
        let text = String::from_utf8_lossy(&buf).into_owned();
        (!text.trim().is_empty()).then_some(text)
    }
}

impl Drop for TempOutputFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Extract a human-readable preview from incremental CLI stdout (unwrapping partial JSON
/// envelopes like `{"type":"message","text":"..."}` when present so streaming looks natural).
fn live_preview(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(Response::Message { text }) = serde_json::from_str(trimmed) {
        return text;
    }
    if let Ok(Response::Tool { plan, name, .. }) = serde_json::from_str(trimmed) {
        return if plan.trim().is_empty() {
            format!("Preparing tool: {name}…")
        } else {
            plan
        };
    }
    // Partial JSON stream heuristic: extract decoded text after `"text":"` or `"plan":"`.
    for marker in [r#""text":""#, r#""text": ""#, r#""plan":""#, r#""plan": ""#] {
        if let Some(idx) = trimmed.find(marker) {
            let rest = &trimmed[idx + marker.len()..];
            let mut out = String::new();
            let mut escape = false;
            for ch in rest.chars() {
                if escape {
                    match ch {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => {}
                        other => out.push(other),
                    }
                    escape = false;
                } else if ch == '\\' {
                    escape = true;
                } else if ch == '"' {
                    break;
                } else {
                    out.push(ch);
                }
            }
            if !out.trim().is_empty() {
                return out;
            }
        }
    }
    if trimmed.starts_with('{') {
        return String::new();
    }
    trimmed.to_owned()
}

pub(super) fn complete(
    program: &str,
    request: &ProviderRequest,
    cancel: &Cancellation,
    preview: &mut dyn FnMut(String),
) -> Result<ProviderTurn, ProviderError> {
    let stem = std::path::Path::new(program)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    if !NON_INTERACTIVE_AGENTS
        .iter()
        .any(|spec| stem.as_deref() == Some(spec.program))
    {
        return Err(ProviderError::Configuration);
    }
    let mut argv = vec![program.to_owned()];
    let mut codex_out: Option<TempOutputFile> = None;
    let confinement: &[&str] = match stem.as_deref() {
        Some("claude") => &[
            "--tools",
            "",
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
            "--no-session-persistence",
        ],
        Some("codex") => &[
            "--ignore-user-config",
            "--ignore-rules",
            "--ephemeral",
            "--color",
            "never",
            "-c",
            "web_search=\"disabled\"",
            "-c",
            "features.shell_tool=false",
            "-c",
            "features.shell_snapshot=false",
        ],
        Some("agy") => &["--output-format", "text"],
        _ => &[],
    };
    argv.extend(confinement.iter().map(|flag| (*flag).to_owned()));
    if stem.as_deref() == Some("codex") {
        if let Some(tmp) = TempOutputFile::create() {
            argv.push("-o".to_owned());
            argv.push(tmp.0.to_string_lossy().into_owned());
            codex_out = Some(tmp);
        }
    }
    if !request.model.is_empty() {
        argv.push(format!("--model={}", request.model));
    }
    let prompt = prompt(request);
    // Linux limits each single argv string to MAX_ARG_STRLEN (128 KiB). Keep small prompts on
    // argv for maximum compatibility, and pipe larger multi-turn prompts via stdin to avoid E2BIG.
    const CLI_ARGV_PROMPT_LIMIT: usize = 64 * 1024;
    let output_limit = MAX_AI_OUTPUT_BYTES.min(request.max_output_tokens as usize * 4);
    let mut emit_preview = |raw: &str| {
        let text = live_preview(raw);
        if !text.is_empty() {
            preview(text);
        }
    };
    let stdout = if prompt.len() > CLI_ARGV_PROMPT_LIMIT {
        let placeholder = match stem.as_deref() {
            Some("codex") => "-",
            _ => "",
        };
        let argv = non_interactive_argv(&argv, placeholder);
        crate::ai::runner::run_agent_command_streaming(
            &argv,
            Some(prompt.as_bytes()),
            request.timeout,
            output_limit,
            &cancel.flag,
            &mut emit_preview,
        )
    } else {
        let argv = non_interactive_argv(&argv, &prompt);
        crate::ai::runner::run_agent_command_streaming(
            &argv,
            None,
            request.timeout,
            output_limit,
            &cancel.flag,
            &mut emit_preview,
        )
    }
    .map_err(|error| match error {
        AiError::Cancelled => ProviderError::Cancelled,
        AiError::TimedOut(_) => ProviderError::Timeout,
        AiError::OutputTooLarge => ProviderError::TooLarge,
        _ => ProviderError::Unavailable,
    })?;
    let output = codex_out
        .as_ref()
        .and_then(|tmp| tmp.read_bounded(output_limit))
        .unwrap_or(stdout);
    let mut turn = parse_cli(&output);
    turn.usage = Usage {
        input_tokens: (prompt.len() as u64).div_ceil(4),
        output_tokens: (output.len() as u64).div_ceil(4),
        cost_micros_usd: None,
    };
    Ok(turn)
}
