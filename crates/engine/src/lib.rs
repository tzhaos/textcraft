//! Headless multi-tab document engine, command dispatcher and session recovery.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod session;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use textcraft_buffer::{BufferError, LineEnding, Selection, TextBuffer};
use textcraft_encoding::{EncodingIoError, TextEncoding, read_file_auto, read_file_with, write_file_atomic};
use textcraft_search::{SearchError, SearchOptions, replace_all};
use textcraft_syntax::syntax_for_extension;
use thiserror::Error;

use crate::session::{SESSION_SCHEMA_VERSION, SavedTab, SessionError, SessionSnapshot, load_snapshot, save_snapshot};

/// Stable identifier for an open document tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DocumentId(pub u64);

/// State of one open text document.
#[derive(Clone, Debug)]
pub struct Document {
    /// Unique identifier within the engine session.
    pub id: DocumentId,
    /// Display title (file name or `Untitled N`).
    pub title: String,
    /// Backing file path on disk, if saved or opened from disk.
    pub path: Option<PathBuf>,
    /// Rope-backed text content with undo/redo history and selection state.
    pub buffer: TextBuffer,
    /// Active text encoding.
    pub encoding: TextEncoding,
    /// Active syntax definition name (e.g., `"Rust"`, `"Plain Text"`).
    pub syntax_name: String,
    /// Whether edits are blocked on this document.
    pub read_only: bool,
    /// `true` if encoding metadata changed since the last save.
    encoding_dirty: bool,
}

impl Document {
    /// Returns `true` when the document has unsaved text or encoding changes.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.buffer.is_dirty() || self.encoding_dirty
    }
}

/// Typed commands accepted by [`Engine::execute`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// Creates and activates a new empty tab.
    NewTab,
    /// Closes the tab at `index`, creating a fresh untitled tab if the last tab closes.
    CloseTab { index: usize },
    /// Switches active focus to the tab at `index`.
    SwitchTab { index: usize },
    /// Opens a file from disk into a new tab with automatic encoding detection.
    OpenFile { path: PathBuf },
    /// Re-reads the active file from disk using an explicit `encoding`.
    ReopenWithEncoding { encoding: TextEncoding },
    /// Inserts text into the active document at `char_idx`.
    InsertText { char_idx: usize, text: String },
    /// Deletes character range `start..end` in the active document.
    DeleteRange { start: usize, end: usize },
    /// Replaces character range `start..end` with `text` in the active document.
    ReplaceRange { start: usize, end: usize, text: String },
    /// Replaces the entire text of the active document as one undoable transaction.
    ReplaceAllText { text: String },
    /// Undoes the last transaction in the active document.
    Undo,
    /// Redoes the last undone transaction in the active document.
    Redo,
    /// Replaces all occurrences matching `query` in the active document.
    ReplaceAll { query: String, replacement: String, options: SearchOptions },
    /// Saves the active document to its current path or `path_override`.
    Save { path_override: Option<PathBuf> },
    /// Saves every dirty document that already has a backing path on disk.
    SaveAll,
    /// Converts all line breaks in the active document to `line_ending`.
    ConvertLineEnding { line_ending: LineEnding },
    /// Changes the active document's target encoding for future saves.
    SetEncoding { encoding: TextEncoding },
    /// Sets the active document's syntax highlighting language name.
    SetLanguage { language: String },
    /// Toggles read-only protection on the active document.
    SetReadOnly { read_only: bool },
    /// Updates the primary selection/caret in the active document.
    SetSelection { selection: Selection },
    /// Reorders `doc_id` before `before` (or to the end when `None`).
    ReorderTab { doc_id: DocumentId, before: Option<DocumentId> },
}

/// Structured outcome of executing a [`Command`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandOutcome {
    /// Active document after execution, if any.
    pub active_document: Option<DocumentId>,
    /// Concise English status summary.
    pub summary: String,
    /// Number of replacements performed, when applicable.
    pub replacements: Option<usize>,
}

/// Errors produced by [`Engine::execute`].
#[derive(Debug, Error)]
pub enum EngineError {
    /// No active document exists.
    #[error("no active document")]
    NoActiveDocument,
    /// Requested tab index does not exist.
    #[error("tab index {index} out of bounds")]
    InvalidTabIndex { index: usize },
    /// Saving or reopening an untitled document without a backing path.
    #[error("document has no path; specify a destination path")]
    MissingPath,
    /// Document is currently marked read-only.
    #[error("document is read-only")]
    ReadOnly,
    /// Buffer edit failed.
    #[error(transparent)]
    Buffer(#[from] BufferError),
    /// Search pattern failed to compile.
    #[error(transparent)]
    Search(#[from] SearchError),
    /// Encoding or filesystem I/O failed.
    #[error(transparent)]
    Io(#[from] EncodingIoError),
}

/// Headless TextCraft workspace engine shared by GUI, CLI and MCP.
#[derive(Debug)]
pub struct Engine {
    next_id: u64,
    untitled_counter: u64,
    documents: Vec<Document>,
    active_index: Option<usize>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    /// Creates an engine initialized with one empty untitled document.
    #[must_use]
    pub fn new() -> Self {
        let mut engine = Self { next_id: 1, untitled_counter: 0, documents: Vec::new(), active_index: None };
        engine.create_untitled_tab();
        engine
    }

    /// Returns all open documents.
    #[must_use]
    pub fn documents(&self) -> &[Document] {
        &self.documents
    }

    /// Returns the currently active document, if any.
    #[must_use]
    pub fn active_document(&self) -> Option<&Document> {
        self.active_index.and_then(|idx| self.documents.get(idx))
    }

    /// Returns the index of the active document tab.
    #[must_use]
    pub const fn active_index(&self) -> Option<usize> {
        self.active_index
    }

    /// Switches the active tab to `index` if in range.
    pub fn set_active_index(&mut self, index: usize) -> bool {
        if index < self.documents.len() {
            self.active_index = Some(index);
            true
        } else {
            false
        }
    }

    /// Captures a serializable [`SessionSnapshot`] including unsaved draft text.
    #[must_use]
    pub fn snapshot(&self) -> SessionSnapshot {
        let tabs = self
            .documents
            .iter()
            .map(|doc| {
                let draft_text = if doc.path.is_none() || doc.is_dirty() { Some(doc.buffer.text()) } else { None };
                SavedTab {
                    title: doc.title.clone(),
                    path: doc.path.clone(),
                    encoding: doc.encoding,
                    line_ending: doc.buffer.line_ending(),
                    syntax_name: doc.syntax_name.clone(),
                    primary_selection: doc.buffer.selections().primary(),
                    read_only: doc.read_only,
                    draft_text,
                }
            })
            .collect();
        SessionSnapshot { version: SESSION_SCHEMA_VERSION, active_index: self.active_index, tabs }
    }

    /// Restores an [`Engine`] from a previously saved [`SessionSnapshot`].
    #[must_use]
    pub fn from_snapshot(snapshot: SessionSnapshot) -> Self {
        let mut engine = Self { next_id: 1, untitled_counter: 0, documents: Vec::new(), active_index: None };

        for tab in snapshot.tabs {
            let (mut buffer, dirty) = match (&tab.draft_text, &tab.path) {
                (Some(draft), _) => {
                    let mut buf = TextBuffer::from_text(draft);
                    buf.set_line_ending(tab.line_ending);
                    (buf, tab.path.is_some() || !draft.is_empty())
                }
                (None, Some(path)) => match read_file_with(path, tab.encoding) {
                    Ok(decoded) => (TextBuffer::from_text(&decoded.text), false),
                    Err(_) => continue,
                },
                (None, None) => (TextBuffer::new(), false),
            };
            buffer.set_primary_selection(tab.primary_selection);
            if !dirty {
                buffer.mark_saved();
            }
            let id = engine.alloc_id();
            engine.documents.push(Document {
                id,
                title: tab.title,
                path: tab.path,
                buffer,
                encoding: tab.encoding,
                syntax_name: tab.syntax_name,
                read_only: tab.read_only,
                encoding_dirty: dirty,
            });
        }

        if engine.documents.is_empty() {
            engine.create_untitled_tab();
        } else {
            let clamped = snapshot.active_index.unwrap_or(0).min(engine.documents.len().saturating_sub(1));
            engine.active_index = Some(clamped);
        }
        engine
    }

    /// Persists the current session snapshot atomically to `path`.
    pub fn save_session(&self, path: &Path) -> Result<(), SessionError> {
        save_snapshot(path, &self.snapshot())
    }

    /// Restores an engine from the session snapshot at `path`.
    pub fn load_session(path: &Path) -> Result<Self, SessionError> {
        let snap = load_snapshot(path)?;
        Ok(Self::from_snapshot(snap))
    }

    /// Executes a typed [`Command`] and returns its structured outcome.
    pub fn execute(&mut self, command: Command) -> Result<CommandOutcome, EngineError> {
        match command {
            Command::NewTab => {
                let id = self.create_untitled_tab();
                Ok(outcome(Some(id), "Created new tab"))
            }
            Command::CloseTab { index } => self.cmd_close_tab(index),
            Command::SwitchTab { index } => self.cmd_switch_tab(index),
            Command::OpenFile { path } => self.cmd_open_file(path),
            Command::ReopenWithEncoding { encoding } => self.cmd_reopen_with_encoding(encoding),
            Command::InsertText { char_idx, text } => self.cmd_edit(|doc| doc.buffer.insert(char_idx, &text), "Inserted text"),
            Command::DeleteRange { start, end } => self.cmd_edit(|doc| doc.buffer.remove(start, end), "Deleted range"),
            Command::ReplaceRange { start, end, text } => self.cmd_edit(|doc| doc.buffer.replace_range(start, end, &text), "Replaced range"),
            Command::ReplaceAllText { text } => self.cmd_replace_all_text(&text),
            Command::Undo => self.cmd_undo(),
            Command::Redo => self.cmd_redo(),
            Command::ReplaceAll { query, replacement, options } => self.cmd_replace_all(&query, &replacement, &options),
            Command::Save { path_override } => self.cmd_save(path_override),
            Command::SaveAll => self.cmd_save_all(),
            Command::ConvertLineEnding { line_ending } => self.cmd_convert_eol(line_ending),
            Command::SetEncoding { encoding } => self.cmd_set_encoding(encoding),
            Command::SetLanguage { language } => self.cmd_set_language(language),
            Command::SetReadOnly { read_only } => self.cmd_set_read_only(read_only),
            Command::SetSelection { selection } => self.cmd_set_selection(selection),
            Command::ReorderTab { doc_id, before } => self.cmd_reorder_tab(doc_id, before),
        }
    }

    fn cmd_close_tab(&mut self, index: usize) -> Result<CommandOutcome, EngineError> {
        if index >= self.documents.len() {
            return Err(EngineError::InvalidTabIndex { index });
        }
        let _ = self.documents.remove(index);
        if self.documents.is_empty() {
            let id = self.create_untitled_tab();
            return Ok(outcome(Some(id), "Closed tab and opened fresh untitled tab"));
        }
        let next_idx = match self.active_index {
            Some(active) if active > index => active - 1,
            Some(active) => active.min(self.documents.len().saturating_sub(1)),
            None => 0,
        };
        self.active_index = Some(next_idx);
        let id = self.active_document().map(|d| d.id);
        Ok(outcome(id, "Closed tab"))
    }

    fn cmd_switch_tab(&mut self, index: usize) -> Result<CommandOutcome, EngineError> {
        if !self.set_active_index(index) {
            return Err(EngineError::InvalidTabIndex { index });
        }
        let id = self.active_document().map(|d| d.id);
        Ok(outcome(id, "Switched active tab"))
    }

    fn cmd_open_file(&mut self, path: PathBuf) -> Result<CommandOutcome, EngineError> {
        let decoded = read_file_auto(&path)?;
        let title = file_title(&path);
        let syntax_name = detect_syntax_name(&path);
        let id = self.alloc_id();
        let mut buffer = TextBuffer::from_text(&decoded.text);
        buffer.mark_saved();
        let doc = Document {
            id,
            title,
            path: Some(path),
            buffer,
            encoding: decoded.encoding,
            syntax_name,
            read_only: decoded.is_binary,
            encoding_dirty: false,
        };
        self.documents.push(doc);
        self.active_index = Some(self.documents.len().saturating_sub(1));
        Ok(outcome(Some(id), "Opened file"))
    }

    fn cmd_reopen_with_encoding(&mut self, encoding: TextEncoding) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        let path = doc.path.clone().ok_or(EngineError::MissingPath)?;
        let decoded = read_file_with(&path, encoding)?;
        let mut buffer = TextBuffer::from_text(&decoded.text);
        buffer.mark_saved();
        doc.buffer = buffer;
        doc.encoding = encoding;
        doc.encoding_dirty = false;
        let id = doc.id;
        Ok(outcome(Some(id), "Reopened file with encoding"))
    }

    fn cmd_edit<F>(&mut self, op: F, label: &str) -> Result<CommandOutcome, EngineError>
    where
        F: FnOnce(&mut Document) -> Result<(), BufferError>,
    {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        op(doc)?;
        let id = doc.id;
        Ok(outcome(Some(id), label))
    }

    fn cmd_replace_all_text(&mut self, text: &str) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        doc.buffer.replace_all_text(text);
        let id = doc.id;
        Ok(outcome(Some(id), "Updated document text"))
    }

    fn cmd_undo(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let changed = doc.buffer.undo();
        let id = doc.id;
        Ok(outcome(Some(id), if changed { "Undid edit" } else { "Nothing to undo" }))
    }

    fn cmd_redo(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let changed = doc.buffer.redo();
        let id = doc.id;
        Ok(outcome(Some(id), if changed { "Redid edit" } else { "Nothing to redo" }))
    }

    fn cmd_replace_all(&mut self, query: &str, replacement: &str, options: &SearchOptions) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let current = doc.buffer.text();
        let result = replace_all(&current, query, replacement, options)?;
        if result.replacements > 0 {
            doc.buffer.replace_all_text(&result.text);
        }
        let id = doc.id;
        Ok(CommandOutcome {
            active_document: Some(id),
            summary: format!("Replaced {} occurrence(s)", result.replacements),
            replacements: Some(result.replacements),
        })
    }

    fn cmd_save(&mut self, path_override: Option<PathBuf>) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        let target = path_override.or_else(|| doc.path.clone()).ok_or(EngineError::MissingPath)?;
        let text = doc.buffer.text();
        let _had_unmappable = write_file_atomic(&target, &text, doc.encoding)?;
        doc.title = file_title(&target);
        doc.syntax_name = detect_syntax_name(&target);
        doc.path = Some(target);
        doc.buffer.mark_saved();
        doc.encoding_dirty = false;
        let id = doc.id;
        Ok(outcome(Some(id), "Saved document"))
    }

    fn cmd_save_all(&mut self) -> Result<CommandOutcome, EngineError> {
        let mut saved = 0usize;
        for doc in &mut self.documents {
            if !doc.is_dirty() {
                continue;
            }
            if let Some(target) = doc.path.clone() {
                let text = doc.buffer.text();
                let _ = write_file_atomic(&target, &text, doc.encoding)?;
                doc.buffer.mark_saved();
                doc.encoding_dirty = false;
                saved += 1;
            }
        }
        let id = self.active_document().map(|d| d.id);
        Ok(outcome(id, &format!("Saved {saved} document(s)")))
    }

    fn cmd_convert_eol(&mut self, line_ending: LineEnding) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let _ = doc.buffer.convert_line_endings(line_ending);
        let id = doc.id;
        Ok(outcome(Some(id), &format!("Converted line endings to {}", line_ending.label())))
    }

    fn cmd_set_encoding(&mut self, encoding: TextEncoding) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.encoding != encoding {
            doc.encoding = encoding;
            doc.encoding_dirty = true;
        }
        let id = doc.id;
        Ok(outcome(Some(id), &format!("Set encoding to {}", encoding.label())))
    }

    fn cmd_set_language(&mut self, language: String) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        doc.syntax_name = language;
        let id = doc.id;
        Ok(outcome(Some(id), "Updated syntax language"))
    }

    fn cmd_set_read_only(&mut self, read_only: bool) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        doc.read_only = read_only;
        let id = doc.id;
        Ok(outcome(Some(id), if read_only { "Enabled read-only mode" } else { "Disabled read-only mode" }))
    }

    fn cmd_set_selection(&mut self, selection: Selection) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        doc.buffer.set_primary_selection(selection);
        let id = doc.id;
        Ok(outcome(Some(id), "Updated selection"))
    }

    fn cmd_reorder_tab(&mut self, doc_id: DocumentId, before: Option<DocumentId>) -> Result<CommandOutcome, EngineError> {
        let Some(from_idx) = self.documents.iter().position(|d| d.id == doc_id) else {
            return Err(EngineError::NoActiveDocument);
        };
        let active_id = self.active_document().map(|d| d.id);
        let doc = self.documents.remove(from_idx);
        let insert_idx = before.and_then(|target| self.documents.iter().position(|d| d.id == target)).unwrap_or(self.documents.len());
        self.documents.insert(insert_idx, doc);
        if let Some(aid) = active_id {
            self.active_index = self.documents.iter().position(|d| d.id == aid);
        }
        Ok(outcome(self.active_document().map(|d| d.id), "Reordered tab"))
    }

    fn alloc_id(&mut self) -> DocumentId {
        let id = DocumentId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn create_untitled_tab(&mut self) -> DocumentId {
        self.untitled_counter = self.untitled_counter.saturating_add(1);
        let id = self.alloc_id();
        let mut buffer = TextBuffer::new();
        buffer.set_primary_selection(Selection::caret(0));
        let doc = Document {
            id,
            title: format!("Untitled {}", self.untitled_counter),
            path: None,
            buffer,
            encoding: TextEncoding::Utf8,
            syntax_name: "Plain Text".to_owned(),
            read_only: false,
            encoding_dirty: false,
        };
        self.documents.push(doc);
        self.active_index = Some(self.documents.len().saturating_sub(1));
        id
    }

    fn active_document_mut(&mut self) -> Result<&mut Document, EngineError> {
        let idx = self.active_index.ok_or(EngineError::NoActiveDocument)?;
        self.documents.get_mut(idx).ok_or(EngineError::NoActiveDocument)
    }
}

fn outcome(active_document: Option<DocumentId>, summary: &str) -> CommandOutcome {
    CommandOutcome { active_document, summary: summary.to_owned(), replacements: None }
}

fn file_title(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

fn detect_syntax_name(path: &Path) -> String {
    path.extension().and_then(|ext| ext.to_str()).map_or_else(|| "Plain Text".to_owned(), |ext| syntax_for_extension(ext).name.clone())
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;
    use textcraft_buffer::LineEnding;
    use textcraft_encoding::TextEncoding;
    use textcraft_search::{SearchMode, SearchOptions};

    use super::{Command, Engine, EngineError};

    #[test]
    fn command_undo_redo_replace_and_eol() {
        let mut engine = Engine::new();
        engine.execute(Command::InsertText { char_idx: 0, text: "foo\r\nbar\r\nfoo".to_owned() }).unwrap();
        let rep = engine
            .execute(Command::ReplaceAll {
                query: "foo".to_owned(),
                replacement: "craft".to_owned(),
                options: SearchOptions { mode: SearchMode::Literal, case_sensitive: true, whole_word: false },
            })
            .unwrap();
        assert_eq!(rep.replacements, Some(2));
        assert_eq!(engine.active_document().unwrap().buffer.text(), "craft\r\nbar\r\ncraft");

        engine.execute(Command::ConvertLineEnding { line_ending: LineEnding::Lf }).unwrap();
        assert_eq!(engine.active_document().unwrap().buffer.text(), "craft\nbar\ncraft");

        engine.execute(Command::Undo).unwrap();
        assert_eq!(engine.active_document().unwrap().buffer.text(), "craft\r\nbar\r\ncraft");
        engine.execute(Command::Redo).unwrap();
        assert_eq!(engine.active_document().unwrap().buffer.text(), "craft\nbar\ncraft");
    }

    #[test]
    fn read_only_blocks_edits_and_session_recovers_drafts() {
        let dir = tempdir().unwrap();
        let session_file = dir.path().join("session.json");

        let mut engine = Engine::new();
        engine.execute(Command::InsertText { char_idx: 0, text: "unsaved draft".to_owned() }).unwrap();
        engine.execute(Command::SetEncoding { encoding: TextEncoding::Utf8Bom }).unwrap();
        engine.save_session(&session_file).unwrap();

        let mut restored = Engine::load_session(&session_file).unwrap();
        let doc = restored.active_document().unwrap();
        assert_eq!(doc.buffer.text(), "unsaved draft");
        assert_eq!(doc.encoding, TextEncoding::Utf8Bom);
        assert!(doc.is_dirty());

        restored.execute(Command::SetReadOnly { read_only: true }).unwrap();
        let err = restored.execute(Command::InsertText { char_idx: 0, text: "x".to_owned() }).unwrap_err();
        assert!(matches!(err, EngineError::ReadOnly));
    }
}
