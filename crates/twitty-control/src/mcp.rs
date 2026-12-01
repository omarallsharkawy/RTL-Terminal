//! Standard local Model Context Protocol (MCP 2024-11-05) server over stdio (`twitty mcp`).
//!
//! Bridges any MCP-capable coding agent (`codex`, `claude`, `opencode`, `agy`, `gemini`, …) to
//! the running Twitty window over Twitty's local Unix control socket (`TWITTY_SOCKET`), exposing
//! bounded, redacted terminal pane, command block, and project memory tools with zero external
//! network traffic or provider-API spoofing.

#[cfg(unix)]
use std::io::{self, BufRead, Write};

use serde_json::{json, Map, Value};

#[cfg(unix)]
use crate::protocol::MAX_LINE_BYTES;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Tool catalog returned by `tools/list`.
pub fn tool_definitions() -> Value {
    json!([
        {
            "name": "twitty_list_panes",
            "description": "List open tabs and terminal panes in the active Twitty window (ids, titles, cwds, focus, running status).",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_read_pane",
            "description": "Read recent visible/scrollback text lines from a Twitty terminal pane.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane": { "type": "integer", "description": "Optional pane id (defaults to focused pane or TWITTY_PANE_ID)." },
                    "lines": { "type": "integer", "description": "Number of trailing lines to read (default 50, max 2000)." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_send_text",
            "description": "Type text into a Twitty terminal pane's PTY.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane": { "type": "integer", "description": "Optional pane id (defaults to focused pane)." },
                    "text": { "type": "string", "description": "Text to send to the pane (include \\n to press Enter)." }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_split_pane",
            "description": "Open a new split pane beside or below an existing pane, optionally running a command.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane": { "type": "integer", "description": "Optional pane id to split (defaults to focused pane)." },
                    "direction": { "type": "string", "enum": ["right", "down"], "description": "Split direction." },
                    "cwd": { "type": "string", "description": "Optional working directory." },
                    "command": { "type": "array", "items": { "type": "string" }, "description": "Optional argv vector to execute." }
                },
                "required": ["direction"],
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_list_blocks",
            "description": "List recent shell command blocks (command, exit code, duration, bookmark status) in a Twitty pane.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane": { "type": "integer", "description": "Optional pane id (defaults to focused pane)." },
                    "limit": { "type": "integer", "description": "Maximum number of recent blocks to return (default 10, max 50)." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_read_block",
            "description": "Read a command block's command, exit code, and redacted output by block_id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane": { "type": "integer", "description": "Optional pane id (defaults to focused pane)." },
                    "block_id": { "type": "integer", "description": "Block id from twitty_list_blocks." }
                },
                "required": ["block_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_search_memory",
            "description": "Search Twitty's approved SQLite FTS5 Project Memory for saved facts and project notes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search keywords." },
                    "cwd": { "type": "string", "description": "Optional project directory (defaults to focused pane cwd)." },
                    "limit": { "type": "integer", "description": "Maximum number of entries (default 8, max 20)." }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_remember_fact",
            "description": "Save a concise project fact into Twitty's local Project Memory store (redacted automatically).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Fact text to remember." },
                    "project_root": { "type": "string", "description": "Optional project directory (defaults to focused pane cwd)." }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_notify",
            "description": "Send a notification badge/toast inside Twitty for a pane.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane": { "type": "integer", "description": "Optional pane id (defaults to focused pane)." },
                    "title": { "type": "string", "description": "Optional notification title." },
                    "body": { "type": "string", "description": "Notification message body." }
                },
                "required": ["body"],
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_focus_pane",
            "description": "Focus a specific Twitty terminal pane by id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane": { "type": "integer", "description": "Pane id to focus." }
                },
                "required": ["pane"],
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_close_pane",
            "description": "Close a specific Twitty terminal pane by id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane": { "type": "integer", "description": "Pane id to close." }
                },
                "required": ["pane"],
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_new_tab",
            "description": "Open a new tab in Twitty, optionally with a working directory or command.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cwd": { "type": "string", "description": "Optional working directory." },
                    "command": { "type": "array", "items": { "type": "string" }, "description": "Optional argv vector to execute." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_send_key",
            "description": "Send a named key (e.g. enter, escape, ctrl+c, up, down) to a Twitty pane.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane": { "type": "integer", "description": "Optional pane id (defaults to focused pane)." },
                    "key": { "type": "string", "description": "Key name such as enter, escape, ctrl+c, tab." }
                },
                "required": ["key"],
                "additionalProperties": false
            }
        },
        {
            "name": "twitty_set_status",
            "description": "Set a keyed status pill on a Twitty workspace sidebar card.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": { "type": "string", "description": "Status key (e.g. build, agent, tests)." },
                    "value": { "type": "string", "description": "Status value/state (e.g. working, done, error)." },
                    "label": { "type": "string", "description": "Optional short display label." },
                    "color": { "type": "string", "description": "Optional color hint (warn, error, ok)." }
                },
                "required": ["key", "value"],
                "additionalProperties": false
            }
        }
    ])
}

fn rpc_for_tool(name: &str, args: &Value) -> Result<(&'static str, Value), String> {
    let mut map = args.as_object().cloned().unwrap_or_default();
    if let Ok(env_pane) =
        std::env::var("TWITTY_PANE_ID").or_else(|_| std::env::var("CMUX_SURFACE_ID"))
    {
        if !map.contains_key("pane") {
            if let Ok(id) = env_pane.trim().parse::<u64>() {
                if matches!(
                    name,
                    "twitty_read_pane"
                        | "twitty_send_text"
                        | "twitty_send_key"
                        | "twitty_split_pane"
                        | "twitty_list_blocks"
                        | "twitty_read_block"
                        | "twitty_notify"
                ) {
                    map.insert("pane".into(), json!(id));
                }
            }
        }
    }
    let method = match name {
        "twitty_list_panes" => "pane.list",
        "twitty_read_pane" => "pane.read",
        "twitty_send_text" => "pane.send-text",
        "twitty_send_key" => "surface.send_key",
        "twitty_split_pane" => "pane.split",
        "twitty_focus_pane" => "pane.focus",
        "twitty_close_pane" => "pane.close",
        "twitty_new_tab" => "tab.new",
        "twitty_list_blocks" => "block.list",
        "twitty_read_block" => "block.read",
        "twitty_search_memory" => "memory.search",
        "twitty_remember_fact" => "memory.remember",
        "twitty_notify" => "notify",
        "twitty_set_status" => "workspace.set_status",
        other => return Err(format!("unknown MCP tool: {other}")),
    };
    Ok((method, Value::Object(map)))
}

/// Handle a single parsed JSON-RPC 2.0 MCP message, returning `Some(response)` for requests and
/// `None` for notifications.
pub fn handle_mcp_message(
    msg: &Value,
    call_rpc: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg
        .get("params")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));

    // Notifications (no id) require no response per JSON-RPC 2.0.
    let id = id?;

    let ok = |result: Value| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        })
    };
    let err = |code: i64, message: String| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message },
        })
    };

    Some(match method {
        "initialize" => ok(json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {
                "tools": {}
            },
            "serverInfo": {
                "name": "twitty",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            match rpc_for_tool(name, &args).and_then(|(rpc, p)| call_rpc(rpc, p)) {
                Ok(result) => {
                    let text = serde_json::to_string_pretty(&result)
                        .unwrap_or_else(|_| result.to_string());
                    ok(json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": false
                    }))
                }
                Err(message) => ok(json!({
                    "content": [{ "type": "text", "text": message }],
                    "isError": true
                })),
            }
        }
        other => err(-32601, format!("method not found: {other}")),
    })
}

/// Run the local MCP JSON-RPC 2.0 server on stdin/stdout until EOF.
#[cfg(unix)]
pub fn run_mcp_stdio() -> i32 {
    use crate::client::Client;

    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(n) if n > MAX_LINE_BYTES => {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32600, "message": "request exceeds maximum size" }
                });
                let _ = writeln!(out, "{resp}");
                let _ = out.flush();
                continue;
            }
            Ok(_) => {}
            Err(_) => break,
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                });
                let _ = writeln!(out, "{resp}");
                let _ = out.flush();
                continue;
            }
        };
        let mut call_rpc = |method: &str, params: Value| -> Result<Value, String> {
            let mut client = Client::connect_default().map_err(|e| e.to_string())?;
            let resp = client.call(method, params).map_err(|e| e.to_string())?;
            if resp.ok {
                Ok(resp.result.unwrap_or(Value::Null))
            } else {
                Err(resp.error.unwrap_or_else(|| "twitty RPC error".to_owned()))
            }
        };
        if let Some(resp) = handle_mcp_message(&msg, &mut call_rpc) {
            if writeln!(out, "{resp}").is_err() || out.flush().is_err() {
                break;
            }
        }
    }
    0
}

#[cfg(not(unix))]
pub fn run_mcp_stdio() -> i32 {
    eprintln!("twitty: MCP control server is unsupported on this platform");
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_and_list_tools() {
        let mut noop = |_: &str, _: Value| Ok(json!({}));
        let init = handle_mcp_message(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            &mut noop,
        )
        .expect("init response");
        assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
        assert_eq!(init["result"]["serverInfo"]["name"], "twitty");

        let notif = handle_mcp_message(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            &mut noop,
        );
        assert!(notif.is_none());

        let tools = handle_mcp_message(
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            &mut noop,
        )
        .expect("tools response");
        let list = tools["result"]["tools"].as_array().expect("tools array");
        assert!(list.iter().any(|t| t["name"] == "twitty_list_blocks"));
        assert!(list.iter().any(|t| t["name"] == "twitty_search_memory"));
    }

    #[test]
    fn tool_call_dispatches_to_rpc_and_reports_unknown_tool() {
        let mut seen = String::new();
        let ok = {
            let mut mock = |method: &str, params: Value| {
                seen = method.to_owned();
                Ok(json!({ "method": method, "params": params }))
            };
            handle_mcp_message(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": { "name": "twitty_list_blocks", "arguments": { "limit": 5 } }
                }),
                &mut mock,
            )
            .expect("tool call response")
        };
        assert_eq!(seen, "block.list");
        assert_eq!(ok["result"]["isError"], false);

        let mut noop = |_: &str, _: Value| Ok(json!({}));
        let bad = handle_mcp_message(
            &json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "twitty_nonexistent", "arguments": {} }
            }),
            &mut noop,
        )
        .expect("error response");
        assert_eq!(bad["result"]["isError"], true);
    }
}
