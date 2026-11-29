//! Four-layer crash-safe workspace persistence:
//!
//! 1. **Self-healing atomic writes with `.bak` fallback & `.corrupt` quarantine**
//! 2. **Lightweight `session.json` skeleton** (Schema v2, backward-compatible with v1)
//! 3. **Independent streaming UTF-8 drafts (`drafts/<id>.draft`)** — zero JSON escaping, O(1) `Rope` handoff
//! 4. **Bounded LRU per-file state store (`file_state.json`, max 1,000 files)** — remembers cursor,
//!    bookmarks, folds, encoding, and syntax across sessions.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ropey::Rope;
use serde::{Deserialize, Serialize};
use textcraft_buffer::{LineEnding, Selection, TextBuffer};
use textcraft_encoding::{DEFAULT_MAX_FILE_BYTES, STREAM_CHUNK_BYTES, TextEncoding, stream_decode_file};
use thiserror::Error;

/// Current on-disk session snapshot schema version (v2 adds external streaming `.draft` files,
/// bookmarks, folded lines, and search/replace history while remaining backward-compatible with v1).
pub const SESSION_SCHEMA_VERSION: u32 = 2;
/// Maximum session JSON size (32 MiB) accepted when restoring from disk.
const MAX_SESSION_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum file-state LRU store JSON size (4 MiB).
const MAX_FILE_STATE_BYTES: u64 = 4 * 1024 * 1024;
/// Upper bound on remembered per-file states in `file_state.json`.
pub const MAX_FILE_STATE_ENTRIES: usize = 1000;

/// Serializable snapshot of a single open tab inside `session.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTab {
    /// Tab title.
    pub title: String,
    /// Backing file path on disk, if any.
    pub path: Option<PathBuf>,
    /// Active encoding.
    pub encoding: TextEncoding,
    /// Active line ending.
    pub line_ending: LineEnding,
    /// Active syntax language name.
    pub syntax_name: String,
    /// Primary selection caret/range.
    pub primary_selection: Selection,
    /// Read-only flag.
    pub read_only: bool,
    /// Schema v2 external draft identifier (`drafts/<draft_id>.draft`).
    #[serde(default)]
    pub draft_id: Option<String>,
    /// Legacy v1 inline unsaved text (still read for seamless upgrade; always `None` in v2 writes).
    #[serde(default)]
    pub draft_text: Option<String>,
    /// Bookmarked 0-based line numbers restored across sessions.
    #[serde(default)]
    pub bookmarks: Vec<usize>,
    /// Folded 0-based start line numbers restored across sessions.
    #[serde(default)]
    pub folded_lines: Vec<usize>,
}

/// Serializable skeleton of all open tabs and search histories in a TextCraft workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    /// Schema version identifier (`1` or `2`).
    pub version: u32,
    /// Active tab index, if any.
    pub active_index: Option<usize>,
    /// Ordered open tabs (metadata only; dirty contents live in `drafts/<id>.draft`).
    pub tabs: Vec<SavedTab>,
    /// Recent search queries preserved across sessions.
    #[serde(default)]
    pub search_history: Vec<String>,
    /// Recent replacement strings preserved across sessions.
    #[serde(default)]
    pub replace_history: Vec<String>,
}

/// O(1) snapshot bundle created on the UI thread (via Arc-shared `Rope::clone()`) and handed to a
/// background persistence thread for zero-stall streaming `.draft` + `session.json` writes.
#[derive(Clone, Debug)]
pub struct PreparedSessionWrite {
    /// Lightweight JSON skeleton referencing `draft_id`s.
    pub snapshot: SessionSnapshot,
    /// Independent dirty/untitled draft payloads `(draft_id, Rope)` to stream atomically to disk.
    pub drafts: Vec<(String, Rope)>,
}

impl PreparedSessionWrite {
    /// Persists all independent `.draft` files, atomically commits `session.json` (with `.bak`),
    /// and prunes orphaned `.draft` files no longer referenced by the active session.
    pub fn write_to_disk(&self, session_path: &Path) -> Result<(), SessionError> {
        let drafts_dir = drafts_dir_for_session(session_path);
        let mut active_ids = HashSet::with_capacity(self.drafts.len());
        for (draft_id, rope) in &self.drafts {
            write_draft_rope_atomic(&drafts_dir, draft_id, rope)?;
            active_ids.insert(draft_id.clone());
        }
        save_snapshot(session_path, &self.snapshot)?;
        prune_orphan_drafts(&drafts_dir, &active_ids);
        Ok(())
    }
}

/// Remembered per-file editor state persisted in `file_state.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStateEntry {
    /// Last primary selection caret/range.
    pub primary_selection: Selection,
    /// Last encoding used for this file.
    pub encoding: TextEncoding,
    /// Last syntax language name.
    pub syntax_name: String,
    /// Bookmarked 0-based line indices.
    #[serde(default)]
    pub bookmarks: Vec<usize>,
    /// Folded 0-based line indices.
    #[serde(default)]
    pub folded_lines: Vec<usize>,
    /// Unix epoch seconds when this file was last recorded (drives LRU eviction).
    pub last_opened_unix: u64,
}

/// Bounded LRU store of per-file editor state (`file_state.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileStateStore {
    /// Schema version (`1`).
    pub version: u32,
    /// Canonical file path string -> remembered editor state.
    pub entries: BTreeMap<String, FileStateEntry>,
}

impl FileStateStore {
    /// Records or updates `entry` for `canonical_path`, evicting oldest entries beyond [`MAX_FILE_STATE_ENTRIES`].
    pub fn record(&mut self, canonical_path: String, mut entry: FileStateEntry) {
        self.version = 1;
        entry.last_opened_unix = unix_timestamp_secs();
        self.entries.insert(canonical_path, entry);
        if self.entries.len() > MAX_FILE_STATE_ENTRIES {
            let overflow = self.entries.len() - MAX_FILE_STATE_ENTRIES;
            let mut by_age: Vec<(u64, String)> = self.entries.iter().map(|(k, v)| (v.last_opened_unix, k.clone())).collect();
            by_age.sort_by_key(|(ts, _)| *ts);
            for (_, oldest_key) in by_age.into_iter().take(overflow) {
                self.entries.remove(&oldest_key);
            }
        }
    }

    /// Looks up previously remembered state for `canonical_path`.
    #[must_use]
    pub fn get(&self, canonical_path: &str) -> Option<&FileStateEntry> {
        self.entries.get(canonical_path)
    }

    /// Atomically persists the store to `path` with `.bak` backup protection.
    pub fn save_atomic(&self, path: &Path) -> Result<(), SessionError> {
        let bytes = serde_json::to_vec_pretty(self)?;
        atomic_write_with_backup(path, &bytes)?;
        Ok(())
    }

    /// Loads `file_state.json` with automatic `.bak` self-healing recovery.
    #[must_use]
    pub fn load_or_default(path: &Path) -> LoadOutcome<Self> {
        load_with_backup_recovery(path, MAX_FILE_STATE_BYTES, |bytes| serde_json::from_slice::<Self>(bytes).map_err(|e| e.to_string()))
            .unwrap_or_else(|| LoadOutcome { value: Self { version: 1, entries: BTreeMap::new() }, recovered_from_backup: false })
    }
}

/// Result returned by self-healing loaders indicating whether `.bak` fallback was triggered.
#[derive(Clone, Debug)]
pub struct LoadOutcome<T> {
    /// Loaded (or recovered) value.
    pub value: T,
    /// `true` when the primary file was corrupted, quarantined as `.corrupt-<ts>`, and recovered from `.bak`.
    pub recovered_from_backup: bool,
}

/// Errors returned while persisting or restoring a [`SessionSnapshot`].
#[derive(Debug, Error)]
pub enum SessionError {
    /// Filesystem I/O error.
    #[error("session I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization or deserialization error.
    #[error("session format error: {0}")]
    Json(#[from] serde_json::Error),
    /// Session file exceeds the safety size limit.
    #[error("session file size {size} exceeds limit {limit}")]
    TooLarge { size: u64, limit: u64 },
    /// Unsupported future schema version.
    #[error("unsupported session schema version {version}")]
    UnsupportedVersion { version: u32 },
}

/// Resolves the sibling `drafts/` folder beside `session_path`.
#[must_use]
pub fn drafts_dir_for_session(session_path: &Path) -> PathBuf {
    session_path.parent().map_or_else(|| PathBuf::from("drafts"), |p| p.join("drafts"))
}

/// Computes the backup path `<file>.bak` beside `path`.
#[must_use]
pub fn backup_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

/// Atomically writes `bytes` to `path` while rotating any existing file into `<path>.bak`.
pub fn atomic_write_with_backup(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    if path.is_file() {
        let bak = backup_path_for(path);
        let _ = std::fs::copy(path, &bak);
    }
    craft_atomic::atomic_write(path, bytes)
}

/// Loads and parses `path` with automatic `.corrupt-<ts>` quarantine + `.bak` rollback if the
/// primary file is damaged. Returns `None` if neither primary nor backup exists/parses.
pub fn load_with_backup_recovery<T, F>(path: &Path, max_bytes: u64, mut parse: F) -> Option<LoadOutcome<T>>
where
    F: FnMut(&[u8]) -> Result<T, String>,
{
    if let Ok(meta) = std::fs::metadata(path)
        && meta.len() <= max_bytes
        && let Ok(bytes) = std::fs::read(path)
    {
        if let Ok(value) = parse(&bytes) {
            return Some(LoadOutcome { value, recovered_from_backup: false });
        }
        // Quarantine the corrupted primary file so user data is never silently lost.
        let mut corrupt = path.as_os_str().to_os_string();
        corrupt.push(format!(".corrupt-{}", unix_timestamp_secs()));
        let _ = std::fs::rename(path, PathBuf::from(corrupt));
    }

    let bak = backup_path_for(path);
    if let Ok(meta) = std::fs::metadata(&bak)
        && meta.len() <= max_bytes
        && let Ok(bytes) = std::fs::read(&bak)
        && let Ok(value) = parse(&bytes)
    {
        return Some(LoadOutcome { value, recovered_from_backup: true });
    }
    None
}

/// Streams a [`Rope`] directly into `drafts/<draft_id>.draft` as raw UTF-8 via `craft-atomic`
/// without allocating a full-file `String` or escaping JSON.
pub fn write_draft_rope_atomic(drafts_dir: &Path, draft_id: &str, rope: &Rope) -> std::io::Result<()> {
    if !drafts_dir.as_os_str().is_empty() {
        std::fs::create_dir_all(drafts_dir)?;
    }
    let path = draft_file_path(drafts_dir, draft_id);
    craft_atomic::atomic_write_with(&path, |file| {
        let mut writer = BufWriter::with_capacity(STREAM_CHUNK_BYTES, file);
        for chunk in rope.chunks() {
            writer.write_all(chunk.as_bytes())?;
        }
        writer.flush()
    })
}

/// Streams an external `.draft` file directly into a [`TextBuffer`] via `RopeBuilder`.
#[must_use]
pub fn read_draft_buffer(drafts_dir: &Path, draft_id: &str, line_ending: LineEnding) -> Option<TextBuffer> {
    let path = draft_file_path(drafts_dir, draft_id);
    if !path.is_file() {
        return None;
    }
    let mut buffer = TextBuffer::build_streaming(|push_chunk| {
        stream_decode_file(&path, Some(TextEncoding::Utf8), DEFAULT_MAX_FILE_BYTES, &mut |_, _| true, push_chunk).map(|_| ())
    })
    .ok()?;
    buffer.set_line_ending(line_ending);
    Some(buffer)
}

/// Removes `.draft` files inside `drafts_dir` that are no longer referenced by `active_ids`.
pub fn prune_orphan_drafts(drafts_dir: &Path, active_ids: &HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(drafts_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("draft") {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && !active_ids.contains(stem)
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn draft_file_path(drafts_dir: &Path, draft_id: &str) -> PathBuf {
    let sanitized: String = draft_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    let stem = if sanitized.is_empty() { String::from("draft") } else { sanitized };
    drafts_dir.join(format!("{stem}.draft"))
}

/// Atomically writes `snapshot` to `path` via `craft-atomic` with `.bak` backup rotation.
pub fn save_snapshot(path: &Path, snapshot: &SessionSnapshot) -> Result<(), SessionError> {
    let bytes = serde_json::to_vec_pretty(snapshot)?;
    atomic_write_with_backup(path, &bytes)?;
    Ok(())
}

/// Reads and validates a [`SessionSnapshot`] from `path` with `.bak` self-healing recovery.
pub fn load_snapshot(path: &Path) -> Result<SessionSnapshot, SessionError> {
    if let Some(recovered) = load_with_backup_recovery(path, MAX_SESSION_BYTES, |bytes| {
        let snap: SessionSnapshot = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if snap.version == 0 || snap.version > SESSION_SCHEMA_VERSION {
            return Err(format!("unsupported version {}", snap.version));
        }
        Ok(snap)
    }) {
        return Ok(recovered.value);
    }

    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_SESSION_BYTES {
        return Err(SessionError::TooLarge { size: meta.len(), limit: MAX_SESSION_BYTES });
    }
    let bytes = std::fs::read(path)?;
    let snapshot: SessionSnapshot = serde_json::from_slice(&bytes)?;
    if snapshot.version == 0 || snapshot.version > SESSION_SCHEMA_VERSION {
        return Err(SessionError::UnsupportedVersion { version: snapshot.version });
    }
    Ok(snapshot)
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_recovery_quarantines_corrupt_primary_and_restores_bak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file_state.json");
        let mut store = FileStateStore::default();
        store.record(
            "a.rs".to_owned(),
            FileStateEntry {
                primary_selection: Selection::caret(42),
                encoding: TextEncoding::Utf8,
                syntax_name: "Rust".to_owned(),
                bookmarks: vec![3, 9],
                folded_lines: vec![5],
                last_opened_unix: 0,
            },
        );
        store.save_atomic(&path).expect("first save");
        store.save_atomic(&path).expect("second save rotates .bak");
        assert!(backup_path_for(&path).is_file());

        // Corrupt primary file.
        std::fs::write(&path, b"{ broken json").expect("corrupt write");
        let loaded = FileStateStore::load_or_default(&path);
        assert!(loaded.recovered_from_backup);
        let entry = loaded.value.get("a.rs").expect("recovered entry");
        assert_eq!(entry.primary_selection, Selection::caret(42));
        assert_eq!(entry.bookmarks, vec![3, 9]);
        assert_eq!(entry.folded_lines, vec![5]);
    }

    #[test]
    fn streaming_draft_write_read_and_orphan_prune_work() {
        let dir = tempfile::tempdir().expect("tempdir");
        let drafts = dir.path().join("drafts");
        let rope = Rope::from_str("Line 1\r\n你好 TextCraft 草稿\r\n");
        write_draft_rope_atomic(&drafts, "tab-1", &rope).expect("write tab-1");
        write_draft_rope_atomic(&drafts, "tab-stale", &Rope::from_str("old")).expect("write stale");

        let restored = read_draft_buffer(&drafts, "tab-1", LineEnding::CrLf).expect("read tab-1");
        assert_eq!(restored.text(), "Line 1\r\n你好 TextCraft 草稿\r\n");
        assert_eq!(restored.line_ending(), LineEnding::CrLf);

        let keep: HashSet<String> = ["tab-1".to_owned()].into_iter().collect();
        prune_orphan_drafts(&drafts, &keep);
        assert!(drafts.join("tab-1.draft").is_file());
        assert!(!drafts.join("tab-stale.draft").is_file());
    }
}
