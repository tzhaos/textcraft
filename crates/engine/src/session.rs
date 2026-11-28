//! Crash-safe workspace session snapshots and unsaved draft recovery.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use textcraft_buffer::{LineEnding, Selection};
use textcraft_encoding::TextEncoding;
use thiserror::Error;

/// Current on-disk session snapshot schema version.
pub const SESSION_SCHEMA_VERSION: u32 = 1;
/// Maximum session JSON size (32 MiB) accepted when restoring from disk.
const MAX_SESSION_BYTES: u64 = 32 * 1024 * 1024;

/// Serializable snapshot of a single open tab.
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
    /// Unsaved recovery content (populated for untitled or dirty tabs).
    pub draft_text: Option<String>,
}

/// Serializable snapshot of all open tabs in a TextCraft workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    /// Schema version identifier.
    pub version: u32,
    /// Active tab index, if any.
    pub active_index: Option<usize>,
    /// Ordered open tabs.
    pub tabs: Vec<SavedTab>,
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

/// Atomically writes `snapshot` to `path` via `craft-atomic`.
pub fn save_snapshot(path: &Path, snapshot: &SessionSnapshot) -> Result<(), SessionError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(snapshot)?;
    craft_atomic::atomic_write(path, &bytes)?;
    Ok(())
}

/// Reads and validates a [`SessionSnapshot`] from `path`.
pub fn load_snapshot(path: &Path) -> Result<SessionSnapshot, SessionError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_SESSION_BYTES {
        return Err(SessionError::TooLarge { size: meta.len(), limit: MAX_SESSION_BYTES });
    }
    let bytes = std::fs::read(path)?;
    let snapshot: SessionSnapshot = serde_json::from_slice(&bytes)?;
    if snapshot.version != SESSION_SCHEMA_VERSION {
        return Err(SessionError::UnsupportedVersion { version: snapshot.version });
    }
    Ok(snapshot)
}
