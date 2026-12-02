//! Live terminal and SSH command execution for the Twitty Agent panel:
//! SSH/container detection, live screen snapshots, running approved commands in an attached
//! SSH pane (with POSIX exit-code sentinel completion), idle local pane, or "Agent" split,
//! interactive control-key injection, watchdog timeout, and Ctrl+C cancellation.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use twitty_ai::engine::model::{AgentCommand, SessionId, StepId};
use twitty_core::redact::redact;

use super::super::App;
use crate::blocks::Block;
use crate::composer::encode_submit;
use crate::layout::{PaneId, SplitDir};
use crate::pty::{Pty, SpawnOptions};
use crate::vt::TermMode;

/// Maximum bytes of command output tail sent back to the agent engine (redacted before sending).
pub(super) const MAX_COMMAND_OUTPUT_TAIL_BYTES: usize = 8 * 1024;
/// How long to wait for a newly spawned split/tab to emit `OSC 133 A` before sending the command.
const AGENT_CMD_READY_WAIT: Duration = Duration::from_millis(700);
/// Hard watchdog ceiling so a pane without OSC 133 `CommandEnd` never stalls the agent forever.
const AGENT_CMD_TIMEOUT: Duration = Duration::from_secs(120);
/// Poll interval when watching an SSH/non-OSC-133 pane for sentinel completion.
const AGENT_SSH_POLL_INTERVAL: Duration = Duration::from_millis(180);

/// Tracks a model-proposed command currently running in a visible terminal pane.
pub(super) struct RunningAgentCommand {
    pub(super) session: SessionId,
    pub(super) step: StepId,
    pub(super) pane_id: PaneId,
    pub(super) started_at: Instant,
    pub(super) cancelled: bool,
    pub(super) pending_command: Option<String>,
    pub(super) dispatch_deadline: Option<Instant>,
    pub(super) timeout_at: Instant,
    /// Non-`None` when wrapped with a POSIX exit-code sentinel (e.g. inside an SSH session).
    pub(super) sentinel: Option<String>,
    /// Redacted screen snapshot captured right before dispatching a sentinel-wrapped command.
    pub(super) baseline_tail: String,
    /// Next poll instant for checking sentinel completion.
    pub(super) next_poll: Option<Instant>,
}

impl App {
    /// Return a descriptive `"SSH: <target>"` label when pane `id` is either a Twitty-managed
    /// remote SSH pane or a local PTY whose foreground process is an interactive SSH/container session.
    pub(in super::super) fn pane_ssh_label(&self, id: PaneId) -> Option<String> {
        let pane = self.ws.pane(id)?;
        if let Some(remote) = &pane.remote {
            return Some(format!("SSH: {}", remote.target.destination()));
        }
        let argv = pane.pty.as_ref().and_then(Pty::foreground_argv)?;
        let first = argv.first()?;
        let prog = std::path::Path::new(first)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(first)
            .to_ascii_lowercase();
        if matches!(prog.as_str(), "ssh" | "mosh" | "mosh-client" | "slogin") {
            let dest = argv
                .iter()
                .skip(1)
                .find(|a| !a.starts_with('-') && !a.is_empty())
                .cloned()
                .or_else(|| pane.title.clone())
                .unwrap_or_else(|| prog.clone());
            return Some(format!("SSH: {dest}"));
        }
        if matches!(prog.as_str(), "docker" | "podman" | "kubectl")
            && argv.iter().any(|a| a == "exec")
        {
            let target = pane
                .title
                .clone()
                .unwrap_or_else(|| argv.iter().take(4).cloned().collect::<Vec<_>>().join(" "));
            return Some(format!("SSH: {target}"));
        }
        None
    }

    /// Capture a bounded, redacted live terminal context item for the focused pane (local or SSH).
    pub(in super::super) fn capture_live_terminal_context_item(
        &self,
        max_lines: usize,
    ) -> Option<twitty_ai::engine::model::ContextItem> {
        if max_lines == 0 {
            return None;
        }
        let id = self.focused_id()?;
        let pane = self.ws.pane(id)?;
        let ssh_label = self.pane_ssh_label(id);
        let label = ssh_label.unwrap_or_else(|| {
            pane.title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|t| format!("Terminal: {t}"))
                .unwrap_or_else(|| "Terminal: active pane".to_owned())
        });
        let raw = pane.terminal.recent_lines(max_lines);
        let text = bounded_redacted_tail(&raw, MAX_COMMAND_OUTPUT_TAIL_BYTES);
        let est_tokens = ((text.len() / 4).max(1)) as u32;
        Some(twitty_ai::engine::model::ContextItem {
            kind: twitty_ai::engine::model::ContextKind::Terminal,
            label,
            text,
            est_tokens,
            included: true,
        })
    }

    /// Send approved interactive/control keys (`ctrl+c`, `enter`, `q`, …) into the attached pane.
    pub(super) fn run_agent_send_keys(&mut self, session: SessionId, step: StepId, keys: &str) {
        let Some(pane_id) = self.focused_id() else {
            self.send_agent_command(AgentCommand::CommandFinished {
                session,
                step,
                exit: Some(1),
                duration_ms: 0,
                output: "[no active terminal pane]".to_owned(),
            });
            return;
        };
        let bytes = encode_agent_keys(keys);
        if !bytes.is_empty() {
            self.send_input(pane_id, &bytes);
            self.cursor_blink.reset(Instant::now());
        }
        let screen = self
            .ws
            .pane(pane_id)
            .map(|p| p.terminal.recent_lines(40))
            .unwrap_or_default();
        self.send_agent_command(AgentCommand::CommandFinished {
            session,
            step,
            exit: Some(0),
            duration_ms: 0,
            output: bounded_redacted_tail(&screen, MAX_COMMAND_OUTPUT_TAIL_BYTES),
        });
    }

    /// Run an approved command in the attached SSH pane (wrapped with a POSIX exit-code sentinel),
    /// or in the focused idle local pane, or open a new split titled "Agent" (AGENT.md §1.3).
    pub(super) fn run_agent_command_in_pane(
        &mut self,
        session: SessionId,
        step: StepId,
        command: &str,
        cwd: PathBuf,
    ) {
        let focused_ssh = self.focused_id().filter(|&id| {
            self.pane_ssh_label(id).is_some() && !self.mode_of(id).contains(TermMode::ALT_SCREEN)
        });
        let idle_focused = self
            .focused_id()
            .filter(|&id| self.pane_is_idle_at_prompt(id));
        let (pane_id, newly_spawned, use_sentinel) = match (focused_ssh, idle_focused) {
            (Some(id), _) => (id, false, true),
            (None, Some(id)) => (id, false, false),
            (None, None) => {
                let options = SpawnOptions {
                    cwd: (!cwd.as_os_str().is_empty()).then_some(cwd.clone()),
                    ..SpawnOptions::default()
                };
                let split = self
                    .split_focused_with(SplitDir::Horizontal, options.clone())
                    .or_else(|_| self.split_focused_with(SplitDir::Vertical, options.clone()));
                match split {
                    Ok(new_id) => {
                        if let Some(pane) = self.ws.pane_mut(new_id) {
                            pane.title = Some("Agent".to_owned());
                        }
                        (new_id, true, false)
                    }
                    Err(_) => match self.new_tab_with(options) {
                        Some(new_id) => {
                            if let Some(pane) = self.ws.pane_mut(new_id) {
                                pane.title = Some("Agent".to_owned());
                            }
                            (new_id, true, false)
                        }
                        None => {
                            self.send_agent_command(AgentCommand::CommandFinished {
                                session,
                                step,
                                exit: Some(1),
                                duration_ms: 0,
                                output: "[could not open a pane for agent command]".to_owned(),
                            });
                            return;
                        }
                    },
                }
            }
        };

        let now = Instant::now();
        let (dispatch_cmd, sentinel, baseline_tail) = if use_sentinel {
            let tok = format!("__TWITTY_DONE_{}_{}__", session.0, step.0);
            let wrapped = wrap_ssh_command(command, &tok);
            let baseline = self
                .ws
                .pane(pane_id)
                .map(|p| p.terminal.recent_lines(80))
                .unwrap_or_default();
            (wrapped, Some(tok), baseline)
        } else {
            (command.to_owned(), None, String::new())
        };

        self.agent_panel.running_cmd = Some(RunningAgentCommand {
            session,
            step,
            pane_id,
            started_at: now,
            cancelled: false,
            pending_command: newly_spawned.then(|| dispatch_cmd.clone()),
            dispatch_deadline: newly_spawned.then(|| now + AGENT_CMD_READY_WAIT),
            timeout_at: now + AGENT_CMD_TIMEOUT,
            next_poll: sentinel.as_ref().map(|_| now + AGENT_SSH_POLL_INTERVAL),
            sentinel,
            baseline_tail,
        });

        if !newly_spawned {
            self.dispatch_agent_command_bytes(pane_id, &dispatch_cmd);
        }
    }

    fn dispatch_agent_command_bytes(&mut self, pane_id: PaneId, command: &str) {
        let bracketed = self.mode_of(pane_id).contains(TermMode::BRACKETED_PASTE);
        let bytes = encode_submit(command, bracketed);
        if !bytes.is_empty() {
            self.send_input(pane_id, &bytes);
            self.cursor_blink.reset(Instant::now());
        }
    }

    /// Flush a deferred agent command as soon as a newly spawned shell emits its first prompt.
    pub(in super::super) fn agent_panel_prompt_ready(&mut self, pane_id: PaneId) {
        let pending = self
            .agent_panel
            .running_cmd
            .as_mut()
            .filter(|r| r.pane_id == pane_id && r.pending_command.is_some())
            .and_then(|r| {
                r.dispatch_deadline = None;
                r.started_at = Instant::now();
                r.timeout_at = r.started_at + AGENT_CMD_TIMEOUT;
                r.pending_command.take()
            });
        if let Some(command) = pending {
            self.dispatch_agent_command_bytes(pane_id, &command);
        }
    }

    /// Drive deferred command dispatch, SSH sentinel completion polling, and watchdog timeout.
    pub(in super::super) fn poll_agent_command(&mut self, now: Instant) -> Option<Instant> {
        let pending_due = self
            .agent_panel
            .running_cmd
            .as_ref()
            .and_then(|r| r.dispatch_deadline.map(|d| (r.pane_id, d)));
        if let Some((pane_id, deadline)) = pending_due {
            if now >= deadline {
                let cmd = self.agent_panel.running_cmd.as_mut().and_then(|r| {
                    r.dispatch_deadline = None;
                    r.started_at = now;
                    r.timeout_at = now + AGENT_CMD_TIMEOUT;
                    r.pending_command.take()
                });
                if let Some(command) = cmd {
                    self.dispatch_agent_command_bytes(pane_id, &command);
                }
            } else {
                return Some(deadline);
            }
        }
        // Poll sentinel completion for SSH / non-OSC-133 commands.
        let sentinel_due = self.agent_panel.running_cmd.as_ref().and_then(|r| {
            let tok = r.sentinel.as_deref()?;
            let next = r.next_poll?;
            Some((r.pane_id, tok.to_owned(), r.baseline_tail.clone(), next))
        });
        if let Some((pane_id, tok, baseline, next_poll)) = sentinel_due {
            if now >= next_poll {
                let screen = self
                    .ws
                    .pane(pane_id)
                    .map(|p| p.terminal.recent_lines(200))
                    .unwrap_or_default();
                if let Some((exit_code, raw_output)) =
                    extract_sentinel_output(&screen, &baseline, &tok)
                {
                    if let Some(running) = self.agent_panel.running_cmd.take() {
                        let duration_ms = running.started_at.elapsed().as_millis() as u64;
                        let output =
                            bounded_redacted_tail(&raw_output, MAX_COMMAND_OUTPUT_TAIL_BYTES);
                        self.send_agent_command(AgentCommand::CommandFinished {
                            session: running.session,
                            step: running.step,
                            exit: Some(exit_code),
                            duration_ms,
                            output,
                        });
                    }
                    return None;
                }
                if let Some(r) = self.agent_panel.running_cmd.as_mut() {
                    r.next_poll = Some(now + AGENT_SSH_POLL_INTERVAL);
                }
            }
        }
        let timed_out = self
            .agent_panel
            .running_cmd
            .as_ref()
            .is_some_and(|r| r.pending_command.is_none() && now >= r.timeout_at);
        if timed_out {
            if let Some(running) = self.agent_panel.running_cmd.take() {
                let duration_ms = running.started_at.elapsed().as_millis() as u64;
                let screen = self
                    .ws
                    .pane(running.pane_id)
                    .map(|p| p.terminal.recent_lines(80))
                    .unwrap_or_default();
                let mut output = bounded_redacted_tail(&screen, MAX_COMMAND_OUTPUT_TAIL_BYTES);
                if !output.is_empty() {
                    output.push('\n');
                }
                output.push_str("[agent command timed out waiting for shell completion]");
                self.send_agent_command(AgentCommand::CommandFinished {
                    session: running.session,
                    step: running.step,
                    exit: None,
                    duration_ms,
                    output,
                });
            }
            return None;
        }
        self.agent_panel.running_cmd.as_ref().map(|r| {
            r.next_poll
                .map_or(r.timeout_at, |poll| poll.min(r.timeout_at))
        })
    }

    fn pane_is_idle_at_prompt(&self, id: PaneId) -> bool {
        let Some(pane) = self.ws.pane(id) else {
            return false;
        };
        let alt_screen = pane.mode().contains(TermMode::ALT_SCREEN);
        let running =
            pane.meta.running || pane.pty.as_ref().is_some_and(Pty::has_foreground_program);
        !alt_screen && !running
    }

    /// Called from `on_shell_event` when `MarkKind::CommandEnd` arrives on `pane_id`.
    pub(in super::super) fn agent_panel_command_ended(
        &mut self,
        pane_id: PaneId,
        finished_block: Option<&Block>,
    ) {
        let matches_running = self
            .agent_panel
            .running_cmd
            .as_ref()
            .is_some_and(|r| r.pane_id == pane_id);
        if !matches_running {
            return;
        }
        let Some(running) = self.agent_panel.running_cmd.take() else {
            return;
        };
        let exit = finished_block.and_then(|b| b.exit).or_else(|| {
            if running.cancelled {
                Some(130)
            } else {
                self.ws.pane(pane_id).and_then(|p| p.meta.last_exit)
            }
        });
        let duration_ms = finished_block
            .and_then(Block::duration)
            .unwrap_or_else(|| running.started_at.elapsed())
            .as_millis() as u64;
        let raw_output = finished_block
            .and_then(|block| {
                self.ws
                    .pane(pane_id)
                    .and_then(|p| p.blocks.block_text_by_id(block.id(), &p.terminal))
                    .map(|bt| bt.output)
            })
            .unwrap_or_default();
        let output = bounded_redacted_tail(&raw_output, MAX_COMMAND_OUTPUT_TAIL_BYTES);
        if let Some(block) = finished_block {
            self.agent_panel.state.attach_block_link(
                running.session,
                running.step,
                pane_id,
                block.id(),
            );
        }
        self.send_agent_command(AgentCommand::CommandFinished {
            session: running.session,
            step: running.step,
            exit,
            duration_ms,
            output,
        });
    }

    /// Ctrl+C sent to the pane currently executing an agent command cancels the step (AGENT.md §1.3).
    pub(in super::super) fn agent_panel_on_pane_input(&mut self, pane_id: PaneId, bytes: &[u8]) {
        if bytes != [0x03] {
            return;
        }
        let Some(running) = self.agent_panel.running_cmd.as_mut() else {
            return;
        };
        if running.pane_id == pane_id && !running.cancelled {
            running.cancelled = true;
            let session = running.session;
            let step = running.step;
            let duration_ms = running.started_at.elapsed().as_millis() as u64;
            self.agent_panel.running_cmd = None;
            self.send_agent_command(AgentCommand::CommandFinished {
                session,
                step,
                exit: Some(130),
                duration_ms,
                output: "[cancelled by user via Ctrl+C]".to_owned(),
            });
        }
    }

    /// Notify the agent engine if the pane executing an agent command is closed before
    /// `OSC 133 D` arrives, so the engine never hangs waiting for `CommandFinished`.
    pub(in super::super) fn agent_panel_on_pane_closed(&mut self, pane_id: PaneId) {
        if self.agent_panel.waiting_status_pane == Some(pane_id) {
            self.agent_panel.waiting_status_pane = None;
        }
        let matches_running = self
            .agent_panel
            .running_cmd
            .as_ref()
            .is_some_and(|r| r.pane_id == pane_id);
        if !matches_running {
            return;
        }
        if let Some(running) = self.agent_panel.running_cmd.take() {
            let duration_ms = running.started_at.elapsed().as_millis() as u64;
            self.send_agent_command(AgentCommand::CommandFinished {
                session: running.session,
                step: running.step,
                exit: None,
                duration_ms,
                output: "[pane closed before command finished]".to_owned(),
            });
        }
    }

    pub(super) fn open_agent_command_block(&mut self, pane_id: PaneId, block_id: u64) {
        let _ = self.focus_pane_by_id(pane_id);
        if let Some(pane) = self.ws.pane_mut(pane_id) {
            pane.blocks.refresh(&pane.terminal);
            if let Some(line) = pane.blocks.block_by_id(block_id).map(|b| b.prompt.line) {
                pane.terminal.scroll_to_line(line);
            }
        }
        self.agent_panel.state.set_focused(false);
        self.window.request_redraw();
    }
}

/// Keep the trailing `max_bytes` UTF-8 suffix of `raw` and pass it through `redact()`.
pub(super) fn bounded_redacted_tail(raw: &str, max_bytes: usize) -> String {
    let slice = if raw.len() <= max_bytes {
        raw
    } else {
        let mut start = raw.len() - max_bytes;
        while start < raw.len() && !raw.is_char_boundary(start) {
            start += 1;
        }
        &raw[start..]
    };
    redact(slice).into_owned()
}

/// Wrap an SSH shell command with a POSIX exit-code sentinel so Twitty knows the exact moment
/// and exit status of remote command completion without requiring `OSC 133` on the server.
fn wrap_ssh_command(command: &str, token: &str) -> String {
    format!(
        "{{ {}; }}; __tw_ec=$?; printf '\\n{token}_%d__\\n' \"$__tw_ec\"",
        command.trim_end()
    )
}

/// Detect `{token}_<exit_code>__` in `screen` (ignoring the echoed `printf` format string) and
/// return `(exit_code, cleaned_output)` for lines emitted after `baseline`.
fn extract_sentinel_output(screen: &str, baseline: &str, token: &str) -> Option<(i32, String)> {
    let prefix = format!("{token}_");
    let lines: Vec<&str> = screen.lines().collect();
    let mut marker_idx = None;
    let mut exit_code = 0i32;
    for (idx, line) in lines.iter().enumerate().rev() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            if let Some(digits) = rest.strip_suffix("__") {
                if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(code) = digits.parse::<i32>() {
                        marker_idx = Some(idx);
                        exit_code = code;
                        break;
                    }
                }
            }
        }
    }
    let end_idx = marker_idx?;
    // Find where the wrapped command echo ended (line containing `__tw_ec=$?`), else start after
    // the matching baseline prefix.
    let echo_end = lines[..end_idx]
        .iter()
        .rposition(|l| l.contains("__tw_ec=$?") || l.contains(&prefix))
        .map(|i| i + 1);
    let start_idx = echo_end.unwrap_or_else(|| {
        let base_lines: Vec<&str> = baseline.lines().collect();
        let common = base_lines
            .iter()
            .zip(lines[..end_idx].iter())
            .take_while(|(a, b)| a == b)
            .count();
        common.min(end_idx)
    });
    let output = lines[start_idx..end_idx].join("\n").trim().to_owned();
    Some((exit_code, output))
}

/// Translate human-readable key tokens (`ctrl+c`, `enter`, `esc`, `q`) into PTY bytes.
fn encode_agent_keys(keys: &str) -> Vec<u8> {
    let lower = keys.trim().to_ascii_lowercase();
    match lower.as_str() {
        "ctrl+c" | "c-c" | "^c" => vec![0x03],
        "ctrl+d" | "c-d" | "^d" => vec![0x04],
        "ctrl+z" | "c-z" | "^z" => vec![0x1a],
        "ctrl+l" | "c-l" | "^l" => vec![0x0c],
        "enter" | "return" | "cr" => vec![b'\r'],
        "esc" | "escape" => vec![0x1b],
        "tab" => vec![b'\t'],
        "space" => vec![b' '],
        "up" => b"\x1b[A".to_vec(),
        "down" => b"\x1b[B".to_vec(),
        "right" => b"\x1b[C".to_vec(),
        "left" => b"\x1b[D".to_vec(),
        _ => keys.as_bytes().to_vec(),
    }
}

#[cfg(test)]
mod ssh_wrapper_tests {
    use super::*;

    #[test]
    fn ssh_sentinel_wrapper_extracts_exact_exit_code_and_output() {
        let tok = "__TWITTY_DONE_1_2__";
        let wrapped = wrap_ssh_command("uname -s && false", tok);
        let screen = format!("ubuntu@srv:~$ {wrapped}\nLinux\n\n{tok}_1__\nubuntu@srv:~$ ");
        let (code, output) = extract_sentinel_output(&screen, "ubuntu@srv:~$ ", tok)
            .expect("sentinel marker should be detected");
        assert_eq!(code, 1);
        assert_eq!(output, "Linux");
    }

    #[test]
    fn ssh_sentinel_ignores_echoed_printf_template_before_completion() {
        let tok = "__TWITTY_DONE_3_4__";
        let wrapped = wrap_ssh_command("sleep 10", tok);
        let screen = format!("root@srv:~# {wrapped}\nstill running...");
        assert!(extract_sentinel_output(&screen, "root@srv:~# ", tok).is_none());
    }

    #[test]
    fn encodes_control_keys_for_interactive_terminal() {
        assert_eq!(encode_agent_keys("ctrl+c"), vec![0x03]);
        assert_eq!(encode_agent_keys("Enter"), vec![b'\r']);
        assert_eq!(encode_agent_keys("q"), b"q".to_vec());
    }
}
