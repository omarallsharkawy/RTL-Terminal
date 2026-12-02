//! The shared tool schema and strict arguments used by every provider.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};

use super::files::{read_text, text_files, Directory};
use super::model::{ContextItem, ContextKind, ReadTool};
use super::policy::{self, Approval};

#[derive(Clone, Deserialize)]
#[serde(
    tag = "name",
    content = "arguments",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub(super) enum Tool {
    ReadFile {
        path: PathBuf,
        #[serde(default)]
        start_line: Option<String>,
        #[serde(default)]
        end_line: Option<String>,
    },
    ListDir {
        path: PathBuf,
    },
    Search {
        path: PathBuf,
        query: String,
        #[serde(default)]
        glob: Option<String>,
        #[serde(default)]
        case_insensitive: Option<String>,
        #[serde(default)]
        regex: Option<String>,
    },
    ReadBlock {
        label: String,
    },
    ReadTerminal {
        #[serde(default)]
        lines: Option<String>,
    },
    RunCommand {
        command: String,
        reason: String,
    },
    SendTerminalKeys {
        keys: String,
        reason: String,
    },
    EditFile {
        path: PathBuf,
        target: String,
        replacement: String,
        reason: String,
    },
    ApplyPatch {
        diff: String,
        reason: String,
    },
    RememberFact {
        text: String,
    },
}

impl Tool {
    pub fn read_kind(&self) -> Option<(ReadTool, String, Option<&Path>)> {
        match self {
            Self::ReadFile { path, .. } => Some((
                ReadTool::ReadFile,
                path.to_string_lossy().into_owned(),
                Some(path),
            )),
            Self::ListDir { path } => Some((
                ReadTool::ListDir,
                path.to_string_lossy().into_owned(),
                Some(path),
            )),
            Self::Search { path, .. } => Some((
                ReadTool::Search,
                path.to_string_lossy().into_owned(),
                Some(path),
            )),
            Self::ReadBlock { label } => Some((ReadTool::ReadBlock, label.clone(), None)),
            _ => None,
        }
    }
}

pub(super) fn schema() -> Vec<Value> {
    [
        (
            "read_file",
            "Read bounded UTF-8 project text (optionally sliced by 1-based start_line/end_line)",
            &["path"][..],
            &["start_line", "end_line"][..],
        ),
        (
            "list_dir",
            "List bounded project directory entries",
            &["path"][..],
            &[][..],
        ),
        (
            "search",
            "Search UTF-8 project files for a literal string or regex (optional glob like *.rs, case_insensitive=true, regex=true)",
            &["path", "query"][..],
            &["glob", "case_insensitive", "regex"][..],
        ),
        (
            "read_block",
            "Read an included terminal block by its exact context label",
            &["label"][..],
            &[][..],
        ),
        (
            "read_terminal",
            "Read the live screen and recent scrollback of the attached terminal pane (works for local shells and SSH sessions)",
            &[][..],
            &["lines"][..],
        ),
        (
            "run_command",
            "Propose a shell command to run in the attached visible terminal pane (local shell or active SSH session)",
            &["command", "reason"][..],
            &[][..],
        ),
        (
            "send_terminal_keys",
            "Send control or interactive keys (such as ctrl+c, enter, q) to the attached terminal pane",
            &["keys", "reason"][..],
            &[][..],
        ),
        (
            "edit_file",
            "Propose a targeted text edit by replacing one exact target snippet in a project file (or creating a new file when target is empty)",
            &["path", "target", "replacement", "reason"][..],
            &[][..],
        ),
        (
            "apply_patch",
            "Propose a unified text diff with paths relative to the project root",
            &["diff", "reason"][..],
            &[][..],
        ),
        (
            "remember_fact",
            "Suggest a fact for project memory",
            &["text"][..],
            &[][..],
        ),
    ]
    .into_iter()
    .map(|(name, description, required, optional)| {
        let mut properties = serde_json::Map::new();
        for field in required.iter().chain(optional.iter()) {
            properties.insert((*field).to_string(), json!({"type": "string"}));
        }
        json!({
            "name": name,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false
            }
        })
    })
    .collect()
}

pub(super) const MAX_READ_BYTES: usize = 64 * 1024;
const MAX_SLICED_FILE_BYTES: usize = 512 * 1024;
const MAX_SEARCH_ENTRIES: usize = 512;
const MAX_MATCHES: usize = 80;

pub(super) fn read(
    tool: &Tool,
    root: &Path,
    resolved: Option<&Path>,
    context: &[ContextItem],
) -> Option<String> {
    match tool {
        Tool::ReadFile {
            start_line,
            end_line,
            ..
        } => {
            if start_line.is_none() && end_line.is_none() {
                read_text(resolved?, MAX_READ_BYTES).ok()
            } else {
                read_line_slice(resolved?, start_line.as_deref(), end_line.as_deref())
            }
        }
        Tool::ListDir { .. } => {
            let path = resolved?;
            let mut names = Directory::open(path)
                .ok()?
                .entries(MAX_SEARCH_ENTRIES)
                .ok()?;
            names.sort_unstable();
            Some(
                names
                    .into_iter()
                    .filter_map(|name| {
                        let child = path.join(&name);
                        match policy::path_policy(root, &child, false) {
                            // An approved directory listing may show names in that directory. Protected
                            // paths stay hidden, and a listing never exposes file contents.
                            Ok((canonical, _)) if canonical.starts_with(path) => {
                                name.into_string().ok()
                            }
                            _ => None,
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        }
        Tool::Search {
            query,
            glob,
            case_insensitive,
            regex,
            ..
        } => search(
            resolved?,
            root,
            query,
            glob.as_deref(),
            is_truthy(case_insensitive.as_deref()),
            is_truthy(regex.as_deref()),
        ),
        Tool::ReadBlock { label } => context
            .iter()
            .find(|item| item.included && item.kind == ContextKind::Block && item.label == *label)
            .map(|item| item.text.clone()),
        _ => None,
    }
}

fn read_line_slice(
    path: &Path,
    start_line: Option<&str>,
    end_line: Option<&str>,
) -> Option<String> {
    use std::fmt::Write;

    let start = match start_line {
        Some(s) => s.trim().parse::<usize>().ok()?.max(1),
        None => 1,
    };
    let end = match end_line {
        Some(s) => s.trim().parse::<usize>().ok()?.max(start),
        None => usize::MAX,
    };
    let text = read_text(path, MAX_SLICED_FILE_BYTES).ok()?;
    let mut out = String::new();
    for (idx, line) in text.lines().enumerate() {
        let lineno = idx + 1;
        if lineno < start {
            continue;
        }
        if lineno > end {
            break;
        }
        let next_len = out.len() + line.len() + 16;
        if next_len > MAX_READ_BYTES {
            break;
        }
        let _ = writeln!(out, "{lineno}: {line}");
    }
    Some(out)
}

fn matches_glob(file: &Path, glob: &str) -> bool {
    let g = glob.trim();
    if g.is_empty() || g == "*" {
        return true;
    }
    let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if let Some(suffix) = g.strip_prefix('*') {
        name.ends_with(suffix)
    } else if let Some(prefix) = g.strip_suffix('*') {
        name.starts_with(prefix)
    } else {
        name == g
    }
}

fn is_truthy(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
}

fn search(
    path: &Path,
    root: &Path,
    query: &str,
    glob: Option<&str>,
    case_insensitive: bool,
    use_regex: bool,
) -> Option<String> {
    use std::fmt::Write;

    if query.is_empty() || query.len() > 1024 || query.contains(['\r', '\n']) {
        return None;
    }
    let compiled_regex = if use_regex {
        match regex::RegexBuilder::new(query)
            .case_insensitive(case_insensitive)
            .size_limit(256 * 1024)
            .dfa_size_limit(256 * 1024)
            .build()
        {
            Ok(re) => Some(re),
            Err(err) => return Some(format!("invalid regex pattern: {err}")),
        }
    } else {
        None
    };
    let needle_lower = (!use_regex && case_insensitive).then(|| query.to_lowercase());
    // A prompted directory outside the project authorizes only that subtree, not other
    // sensitive files. An explicitly approved single file may be searched directly.
    let search_root = if path.starts_with(root) { root } else { path };
    let mut output = String::new();
    let mut hits = 0;
    text_files(path, search_root, MAX_SEARCH_ENTRIES, |file| {
        if let Some(pattern) = glob {
            if !matches_glob(file, pattern) {
                return true;
            }
        }
        if file == path || matches!(policy::read_path(search_root, file), Approval::Allow) {
            if let Ok(text) = read_text(file, MAX_READ_BYTES) {
                for (index, line) in text.lines().enumerate().filter(|(_, line)| {
                    if let Some(ref re) = compiled_regex {
                        re.is_match(line)
                    } else if let Some(ref lower) = needle_lower {
                        line.to_lowercase().contains(lower)
                    } else {
                        line.contains(query)
                    }
                }) {
                    let label = file.strip_prefix(root).unwrap_or(file).display();
                    let preview = super::bounded(line, 512);
                    if output.len() + preview.len() + file.as_os_str().len() + 32 > MAX_READ_BYTES {
                        return false;
                    }
                    let _ = writeln!(output, "{label}:{}: {preview}", index + 1);
                    hits += 1;
                    if hits >= MAX_MATCHES {
                        return false;
                    }
                }
            }
        }
        true
    })
    .ok()?;
    Some(output)
}

/// Failure modes when converting an [`Tool::EditFile`] call into a strict unified diff.
#[derive(Debug)]
pub(super) enum EditPatchError {
    Policy(super::model::DenyReason),
    Message(String),
}

/// Convert a targeted `edit_file` (`path`, exact `target`, `replacement`) into a strict unified
/// diff suitable for [`super::patch::Patch::validate`], reusing all patch confinement, preview,
/// transactional commit, and undo guarantees.
pub(super) fn synthesize_edit_patch(
    root: &Path,
    path: &Path,
    target: &str,
    replacement: &str,
) -> Result<String, EditPatchError> {
    let raw = path.to_string_lossy();
    let rel_str = raw.trim().strip_prefix("./").unwrap_or(raw.trim());
    if rel_str.is_empty()
        || rel_str.starts_with('/')
        || rel_str.contains(['\\', '"', ':', '\0'])
        || rel_str
            .chars()
            .any(|c| c.is_control() || twitty_core::terminal::is_bidi_control(c))
        || rel_str.split('/').any(|c| matches!(c, "" | "." | ".."))
    {
        return Err(EditPatchError::Message(
            "edit_file requires a clean relative path inside the project".to_owned(),
        ));
    }
    let rel_path = Path::new(rel_str);
    let (resolved, _) =
        policy::path_policy(root, rel_path, true).map_err(EditPatchError::Policy)?;
    if resolved != root.join(rel_path) {
        return Err(EditPatchError::Message(
            "edit_file path must resolve directly inside the project root".to_owned(),
        ));
    }

    if !resolved.exists() {
        if !target.is_empty() {
            return Err(EditPatchError::Message(format!(
                "file '{rel_str}' does not exist; pass empty target to create a new file"
            )));
        }
        if replacement.contains('\0') || replacement.len() > MAX_SLICED_FILE_BYTES {
            return Err(EditPatchError::Message(
                "replacement content is invalid or exceeds size limit".to_owned(),
            ));
        }
        return Ok(build_new_file_diff(rel_str, replacement));
    }

    if target.is_empty() {
        return Err(EditPatchError::Message(
            "target must be non-empty when editing an existing file".to_owned(),
        ));
    }
    if replacement.contains('\0') {
        return Err(EditPatchError::Message(
            "replacement cannot contain null bytes".to_owned(),
        ));
    }
    let original = read_text(&resolved, MAX_SLICED_FILE_BYTES).map_err(|_| {
        EditPatchError::Message(format!("could not read UTF-8 text of '{rel_str}'"))
    })?;
    let mut matches = original.match_indices(target);
    let Some((pos, _)) = matches.next() else {
        return Err(EditPatchError::Message(format!(
            "target text was not found in '{rel_str}'; call read_file to inspect exact lines"
        )));
    };
    let extra = matches.count();
    if extra > 0 {
        return Err(EditPatchError::Message(format!(
            "target text matched {} times in '{rel_str}'; include more surrounding context lines to make it unique",
            extra + 1
        )));
    }
    let mut updated = String::with_capacity(original.len() + replacement.len());
    updated.push_str(&original[..pos]);
    updated.push_str(replacement);
    updated.push_str(&original[pos + target.len()..]);
    if updated == original {
        return Err(EditPatchError::Message(
            "replacement is identical to target; no changes to apply".to_owned(),
        ));
    }
    Ok(build_unified_diff(rel_str, &original, &updated))
}

fn push_diff_line(out: &mut String, prefix: char, line: &str) {
    out.push(prefix);
    out.push_str(line);
    if !line.ends_with('\n') {
        out.push_str("\n\\ No newline at end of file\n");
    }
}

fn build_new_file_diff(rel_str: &str, content: &str) -> String {
    use std::fmt::Write;
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    let mut out = String::new();
    let _ = writeln!(out, "--- /dev/null");
    let _ = writeln!(out, "+++ b/{rel_str}");
    if lines.is_empty() {
        let _ = writeln!(out, "@@ -0,0 +0,0 @@");
    } else {
        let _ = writeln!(out, "@@ -0,0 +1,{} @@", lines.len());
        for line in lines {
            push_diff_line(&mut out, '+', line);
        }
    }
    out
}

fn build_unified_diff(rel_str: &str, original: &str, updated: &str) -> String {
    use std::fmt::Write;
    let old_lines: Vec<&str> = original.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = updated.split_inclusive('\n').collect();

    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }

    let mut old_end = old_lines.len();
    let mut new_end = new_lines.len();
    while old_end > prefix && new_end > prefix && old_lines[old_end - 1] == new_lines[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }

    let ctx_before = prefix.min(3);
    let hunk_old_start = prefix - ctx_before;
    let hunk_new_start = prefix - ctx_before;
    let ctx_after = (old_lines.len() - old_end).min(3);
    let hunk_old_end = old_end + ctx_after;
    let hunk_new_end = new_end + ctx_after;

    let old_count = hunk_old_end - hunk_old_start;
    let new_count = hunk_new_end - hunk_new_start;
    let old_header_start = if old_count == 0 {
        hunk_old_start
    } else {
        hunk_old_start + 1
    };
    let new_header_start = if new_count == 0 {
        hunk_new_start
    } else {
        hunk_new_start + 1
    };

    let mut out = String::new();
    let _ = writeln!(out, "--- a/{rel_str}");
    let _ = writeln!(out, "+++ b/{rel_str}");
    let _ = writeln!(
        out,
        "@@ -{old_header_start},{old_count} +{new_header_start},{new_count} @@"
    );
    for line in &old_lines[hunk_old_start..prefix] {
        push_diff_line(&mut out, ' ', line);
    }
    for line in &old_lines[prefix..old_end] {
        push_diff_line(&mut out, '-', line);
    }
    for line in &new_lines[prefix..new_end] {
        push_diff_line(&mut out, '+', line);
    }
    for line in &old_lines[old_end..hunk_old_end] {
        push_diff_line(&mut out, ' ', line);
    }
    out
}

#[cfg(test)]
mod edit_and_search_tests {
    use super::*;
    use crate::engine::patch::Patch;

    #[test]
    fn synthesize_edit_patch_applies_and_undoes_cleanly() {
        let dir = std::env::temp_dir().join(format!("twitty-edit-tool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("demo.rs");
        std::fs::write(
            &file,
            "fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}\n",
        )
        .unwrap();

        let diff = synthesize_edit_patch(&dir, Path::new("demo.rs"), "let x = 1;", "let x = 42;")
            .expect("should synthesize diff");
        let patch =
            Patch::validate(&dir, &diff).expect("synthesized diff must pass Patch::validate");
        patch.apply().expect("patch apply");
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("let x = 42;"));
        patch.undo().expect("patch undo");
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("let x = 1;"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn synthesize_edit_patch_creates_new_file_and_rejects_ambiguous_target() {
        let dir = std::env::temp_dir().join(format!("twitty-edit-tool-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let diff = synthesize_edit_patch(&dir, Path::new("fresh.txt"), "", "hello\nworld")
            .expect("new file diff");
        let patch = Patch::validate(&dir, &diff).expect("new file diff validates");
        patch.apply().expect("create file");
        assert_eq!(
            std::fs::read_to_string(dir.join("fresh.txt")).unwrap(),
            "hello\nworld"
        );

        std::fs::write(dir.join("dup.txt"), "foo\nbar\nfoo\n").unwrap();
        let err = synthesize_edit_patch(&dir, Path::new("dup.txt"), "foo", "baz");
        assert!(matches!(err, Err(EditPatchError::Message(m)) if m.contains("matched 2 times")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_supports_regex_mode_and_reports_invalid_regex() {
        let dir = std::env::temp_dir().join(format!("twitty-regex-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sample.rs"), "fn alpha_123() {}\nfn beta() {}\n").unwrap();

        let hits = search(&dir, &dir, r"alpha_\d+", Some("*.rs"), false, true).unwrap();
        assert!(hits.contains("sample.rs:1: fn alpha_123() {}"));
        assert!(!hits.contains("beta"));

        let bad = search(&dir, &dir, "[unclosed", None, false, true).unwrap();
        assert!(bad.contains("invalid regex pattern"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
