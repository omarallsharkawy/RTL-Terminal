//! Keyboard-driven URL, file-path, host:port address, and git commit hash extraction
//! from terminal screen and scrollback text (`terminal.hints` / Quick Select).

use std::collections::HashSet;

use crate::ui::palette::Searchable;

/// Category of an actionable token extracted from terminal output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintKind {
    Url,
    Path,
    Address,
    Commit,
}

impl HintKind {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Url => "URL",
            Self::Path => "Path",
            Self::Address => "Host",
            Self::Commit => "Git",
        }
    }
}

/// One extracted, deduplicated hint ready for keyboard selection in the palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalHint {
    pub kind: HintKind,
    pub value: String,
    /// Short surrounding line preview for disambiguation.
    pub context: String,
}

impl Searchable for TerminalHint {
    fn search_fields(&self) -> Vec<&str> {
        vec![self.value.as_str(), self.kind.tag(), self.context.as_str()]
    }
}

/// Scan `text` from newest line to oldest and return up to `max_hints` unique actionable tokens.
pub fn extract_hints(text: &str, max_hints: usize) -> Vec<TerminalHint> {
    if max_hints == 0 {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw_line in text.lines().rev() {
        let trimmed_line = raw_line.trim();
        if trimmed_line.is_empty() {
            continue;
        }
        let context: String = trimmed_line.chars().take(90).collect();
        for raw_token in trimmed_line.split_whitespace() {
            let token = trim_wrapping_punct(raw_token);
            if token.len() < 3 {
                continue;
            }
            let Some((kind, cleaned)) = classify_token(token) else {
                continue;
            };
            if seen.insert(cleaned.to_owned()) {
                out.push(TerminalHint {
                    kind,
                    value: cleaned.to_owned(),
                    context: context.clone(),
                });
                if out.len() >= max_hints {
                    return out;
                }
            }
        }
    }
    out
}

fn trim_wrapping_punct(s: &str) -> &str {
    let s = s.trim_start_matches(['(', '[', '{', '<', '"', '\'', '`']);
    let mut end = s.len();
    for (idx, ch) in s.char_indices().rev() {
        if matches!(
            ch,
            ')' | ']' | '}' | '>' | '"' | '\'' | '`' | ',' | ';' | '!' | '?' | '.'
        ) {
            // Keep balanced closing parens in URLs like Wikipedia links.
            if ch == ')' && s[..idx].contains('(') {
                break;
            }
            end = idx;
        } else {
            break;
        }
    }
    s[..end].trim_end_matches(':')
}

fn classify_token(token: &str) -> Option<(HintKind, &str)> {
    if is_url(token) {
        return Some((HintKind::Url, token));
    }
    if is_host_port(token) {
        return Some((HintKind::Address, token));
    }
    if is_commit_sha(token) {
        return Some((HintKind::Commit, token));
    }
    if is_file_path(token) {
        return Some((HintKind::Path, token));
    }
    None
}

fn is_url(s: &str) -> bool {
    const SCHEMES: &[&str] = &[
        "https://", "http://", "file://", "ssh://", "ws://", "wss://",
    ];
    SCHEMES.iter().any(|prefix| {
        s.strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
            || (prefix == &"file://" && s.len() > prefix.len() + 1 && s.starts_with(prefix))
    })
}

fn is_host_port(s: &str) -> bool {
    let Some((host, port_str)) = s.rsplit_once(':') else {
        return false;
    };
    if host.is_empty() || port_str.is_empty() || port_str.len() > 5 {
        return false;
    }
    let Ok(port) = port_str.parse::<u16>() else {
        return false;
    };
    if port == 0 {
        return false;
    }
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    // IPv4 check (`a.b.c.d`)
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok())
}

fn is_commit_sha(s: &str) -> bool {
    if !(7..=40).contains(&s.len()) {
        return false;
    }
    let mut has_digit = false;
    let mut has_hex_alpha = false;
    for b in s.bytes() {
        match b {
            b'0'..=b'9' => has_digit = true,
            b'a'..=b'f' => has_hex_alpha = true,
            _ => return false,
        }
    }
    has_digit && has_hex_alpha
}

fn is_file_path(s: &str) -> bool {
    if s.contains("://") || s.len() < 3 {
        return false;
    }
    // Strip optional `:line` or `:line:col` suffix before inspecting path shape.
    let path_part = strip_line_col_suffix(s);
    if path_part.len() < 3 {
        return false;
    }
    // Explicit Unix absolute/relative/home prefix.
    if path_part.starts_with("~/")
        || path_part.starts_with("./")
        || path_part.starts_with("../")
        || (path_part.starts_with('/') && path_part.len() > 2 && path_part[1..].contains('/'))
    {
        return path_part
            .chars()
            .all(|c| !c.is_control() && !matches!(c, '*' | '?' | '"' | '<' | '>' | '|'));
    }
    // Windows drive path (`C:\...`).
    let bytes = path_part.as_bytes();
    if bytes.len() >= 4
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    // Relative project path containing `/` and an extension or `:line` suffix (e.g. `src/main.rs:42`).
    if let Some((dir, file)) = path_part.rsplit_once('/') {
        let has_line_suffix = path_part.len() < s.len();
        if !dir.is_empty()
            && !file.is_empty()
            && !dir.starts_with('-')
            && (has_line_suffix || (file.contains('.') && !file.starts_with('.')))
            && path_part.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '@')
            })
        {
            return true;
        }
    }
    false
}

fn strip_line_col_suffix(s: &str) -> &str {
    let mut cur = s;
    for _ in 0..2 {
        if let Some((head, tail)) = cur.rsplit_once(':') {
            if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
                cur = head;
                continue;
            }
        }
        break;
    }
    cur
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_urls_paths_addresses_and_commits_newest_first() {
        let screen = "\
commit 177a8c1f09b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6
error in src/app/window/mod.rs:42:9
listening on http://127.0.0.1:8080/api and localhost:5173
see (https://github.com/omarallsharkawy/RTL-Terminal).
config at ~/.config/twitty/config.json
plain word deadbeefcafe is excluded? no, wait: 1234567 and abcdefg are excluded!
";
        let hints = extract_hints(screen, 20);
        let vals: Vec<(HintKind, &str)> =
            hints.iter().map(|h| (h.kind, h.value.as_str())).collect();
        assert!(vals.contains(&(HintKind::Path, "~/.config/twitty/config.json")));
        assert!(vals.contains(&(
            HintKind::Url,
            "https://github.com/omarallsharkawy/RTL-Terminal"
        )));
        assert!(vals.contains(&(HintKind::Url, "http://127.0.0.1:8080/api")));
        assert!(vals.contains(&(HintKind::Address, "localhost:5173")));
        assert!(vals.contains(&(HintKind::Path, "src/app/window/mod.rs:42:9")));
        assert!(vals.contains(&(HintKind::Commit, "177a8c1f09b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6")));
        // Plain digits and plain letters without mix are rejected as commits.
        assert!(!vals.iter().any(|(_, v)| *v == "1234567" || *v == "abcdefg"));
        // Newest line appears before older lines.
        let pos_cfg = hints
            .iter()
            .position(|h| h.value == "~/.config/twitty/config.json")
            .unwrap();
        let pos_sha = hints
            .iter()
            .position(|h| h.kind == HintKind::Commit)
            .unwrap();
        assert!(pos_cfg < pos_sha);
    }
}
