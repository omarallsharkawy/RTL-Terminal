//! Private per-process session journals. Every value is scrubbed before serialization.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use twitty_core::redact::redact;

use super::model::SessionId;

pub(super) fn default_dir() -> PathBuf {
    crate::ai::consent::AiConsentStore::default_path()
        .and_then(|path| path.parent().map(|parent| parent.join("agent")))
        .unwrap_or_default()
}

pub(super) struct Journal {
    path: PathBuf,
    file: Option<File>,
}

impl Journal {
    pub fn open(dir: &Path, session: SessionId) -> io::Result<Self> {
        if !dir.is_absolute() || dir.parent().is_none() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir)?;
        if dir.symlink_metadata()?.file_type().is_symlink() {
            return Err(io::ErrorKind::InvalidInput.into());
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }

        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let name = format!("{now}-{}-{seq}-{}.jsonl", std::process::id(), session.0);
        let path = dir.join(name);
        let file = options.open(&path)?;
        Ok(Self {
            path,
            file: Some(file),
        })
    }

    /// Release the underlying file descriptor while keeping the journal path so a later `Reply`
    /// or `Undo` can re-open it on demand.
    pub fn close(&mut self) {
        self.file = None;
    }

    fn ensure_open(&mut self) -> io::Result<&mut File> {
        if self.file.is_none() {
            let mut options = OpenOptions::new();
            options.append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
            }
            self.file = Some(options.open(&self.path)?);
        }
        Ok(self.file.as_mut().expect("journal file just opened"))
    }

    pub fn append(&mut self, mut record: Value) -> io::Result<()> {
        scrub(&mut record, None);
        let mut line = serde_json::to_vec(&record)?;
        line.push(b'\n');
        let file = self.ensure_open()?;
        file.write_all(&line)?;
        file.sync_data()
    }
}

/// Metadata preview of one persisted agent session journal (`.jsonl`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalSummary {
    pub path: PathBuf,
    pub modified_secs: u64,
    pub first_prompt: String,
    pub record_count: usize,
}

const MAX_JOURNAL_READ_BYTES: usize = 512 * 1024;

/// List up to `limit` most recently modified agent session journals in `dir` (skipping symlinks).
pub fn list_recent_journals(dir: &Path, limit: usize) -> Vec<JournalSummary> {
    if limit == 0 || !dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(u64, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                return None;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            Some((modified, path))
        })
        .collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    files.truncate(limit);
    files
        .into_iter()
        .filter_map(|(modified_secs, path)| {
            let records = load_journal_records(&path).ok()?;
            if records.is_empty() {
                return None;
            }
            let first_prompt = records
                .iter()
                .find_map(|v| {
                    v.get("prompt")
                        .or_else(|| v.get("text"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.chars().take(120).collect::<String>())
                })
                .unwrap_or_default();
            Some(JournalSummary {
                path,
                modified_secs,
                first_prompt,
                record_count: records.len(),
            })
        })
        .collect()
}

/// Load parsed JSON records from a persisted agent journal file (capped at 512 KiB, no symlinks).
pub fn load_journal_records(path: &Path) -> io::Result<Vec<Value>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut file = File::open(path)?;
    let mut buf = Vec::new();
    io::Read::by_ref(&mut file)
        .take(MAX_JOURNAL_READ_BYTES as u64)
        .read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf);
    Ok(text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect())
}

/// Apply redaction to structured values before the serializer escapes newlines and quotes.
/// Field names in model-supplied arguments also participate in redaction.
pub(super) fn scrub(value: &mut Value, credential: Option<&str>) {
    match value {
        Value::String(text) => *text = sanitized(text, credential),
        Value::Array(values) => {
            for value in values {
                scrub(value, credential);
            }
        }
        Value::Object(fields) => {
            for (key, mut value) in std::mem::take(fields) {
                // A structured environment value loses its assignment syntax when serialized.
                // Run the shared redactor over that assignment before processing the standalone string.
                if let Some(text) = value.as_str() {
                    let assignment = format!("{key}={text}");
                    if redact(&assignment) != assignment {
                        value = Value::String("[REDACTED]".into());
                    }
                }
                scrub(&mut value, credential);
                fields.insert(sanitized(&key, credential), value);
            }
        }
        _ => {}
    }
}

pub(super) fn sanitized(text: &str, credential: Option<&str>) -> String {
    let text = credential
        .filter(|key| !key.is_empty() && text.contains(key))
        .map_or(std::borrow::Cow::Borrowed(text), |key| {
            text.replace(key, "[REDACTED]").into()
        });
    redact(&text).into_owned()
}
