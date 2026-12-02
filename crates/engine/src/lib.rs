//! Headless multi-tab document engine, command dispatcher and session recovery.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod export_html;
pub mod format;
pub mod git;
pub mod macros;
pub mod outline;
pub mod pdf_export;
pub mod refactor;
pub mod session;
pub mod shell_integration;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use textcraft_buffer::{BufferError, LineEnding, Position, Selection, SelectionSet, TextBuffer, fold_range_at};
use textcraft_encoding::{DEFAULT_MAX_FILE_BYTES, EncodingIoError, TextEncoding, stream_decode_file, write_chunks_atomic};
use textcraft_search::{SearchError, SearchOptions, compile_pattern, replace_all};
use textcraft_syntax::fast_syntax_name_for_extension;
use thiserror::Error;

use crate::session::{
    FileStateEntry, PreparedSessionWrite, SESSION_SCHEMA_VERSION, SavedTab, SessionError, SessionSnapshot, drafts_dir_for_session, load_snapshot,
    read_draft_buffer,
};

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
    /// Whether live log tail (`Tail -f`) automatically reloads and scrolls to the bottom on disk changes.
    pub follow_tail: bool,
    /// Zero-based line indices marked with user bookmarks (`Ctrl+F2` / gutter click).
    pub bookmarks: BTreeSet<usize>,
    /// Zero-based starting line indices of currently folded code blocks.
    pub folded_lines: BTreeSet<usize>,
    /// `true` when this background tab has not yet read its backing file from disk.
    pub pending_load: bool,
    /// `true` if encoding metadata changed since the last save.
    encoding_dirty: bool,
}

impl Document {
    /// Returns `true` when the document has unsaved text or encoding changes.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        !self.pending_load && (self.buffer.is_dirty() || self.encoding_dirty)
    }

    fn clamp_line_markers(&mut self) {
        let max_lines = self.buffer.len_lines();
        self.bookmarks.retain(|&l| l < max_lines);
        self.folded_lines.retain(|&l| l < max_lines && fold_range_at(&self.buffer, l).is_some());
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
    /// Registers a file tab lazily without reading disk until the tab is activated.
    OpenFileLazy { path: PathBuf },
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
    /// Enables or disables Live Log Tail (`Tail -f`) auto-reload and scroll-to-end on the active document.
    SetFollowTail { follow: bool },
    /// Updates the primary selection/caret in the active document.
    SetSelection { selection: Selection },
    /// Replaces the full multi-cursor selection set in the active document.
    SetSelections { selections: SelectionSet },
    /// Replaces all active selections/cursors with `text` in one atomic undo transaction.
    EditSelections { text: String },
    /// Replaces each active selection `i` with `texts[i]` in one atomic undo transaction (column/block paste).
    EditSelectionsPerCursor { texts: Vec<String> },
    /// Deletes backward (Backspace) or forward (Delete) at every active cursor.
    DeleteSelections { backward: bool },
    /// Adds a vertical cursor one line above (`up = true`) or below (`up = false`).
    AddCursorVertical { up: bool },
    /// Selects the next occurrence of the primary selection (or word under caret).
    SelectNextOccurrence,
    /// Selects every occurrence of the primary selection (or word under caret).
    SelectAllOccurrences,
    /// Duplicates active selections or lines (`Ctrl+D`).
    DuplicateLines,
    /// Moves selected lines up (`Alt+Up`) or down (`Alt+Down`).
    MoveLines { up: bool },
    /// Deletes all lines touched by active selections (`Ctrl+Shift+K`).
    DeleteLines,
    /// Sorts selected lines (or whole document) lexicographically.
    SortLines { descending: bool },
    /// Sorts selected lines (or whole document) numerically by leading number.
    SortLinesNumeric { descending: bool },
    /// Trims trailing spaces and tabs across all lines.
    TrimTrailingWhitespace,
    /// Trims leading spaces and tabs across selected lines (or whole document).
    TrimLeadingWhitespace,
    /// Removes empty and whitespace-only lines.
    RemoveEmptyLines,
    /// Joins selected lines (or whole document) into a single line separated by `separator`.
    JoinLines { separator: String },
    /// Prefixes selected lines (or whole document) with sequential line numbers.
    NumberLines { start: usize, step: usize, pad_width: usize, separator: String },
    /// Removes duplicate lines while preserving first-occurrence order (selection or whole document).
    DeduplicateLines,
    /// Reverses line order (selection or whole document).
    ReverseLines,
    /// Pretty-prints (`pretty = true`) or minifies (`pretty = false`) JSON in selection or whole document.
    FormatJson { pretty: bool, indent: usize },
    /// Pretty-prints (`pretty = true`) or minifies (`pretty = false`) XML in selection or whole document.
    FormatXml { pretty: bool, indent: usize },
    /// Pretty-prints TOML in selection or whole document.
    FormatToml,
    /// Encodes (`encode = true`) or decodes (`encode = false`) Base64 in selection or whole document.
    Base64Transform { encode: bool },
    /// Percent-encodes (`encode = true`) or decodes (`encode = false`) URL text in selection or whole document.
    UrlTransform { encode: bool },
    /// Escapes (`escape = true`) or unescapes (`escape = false`) `\uXXXX` Unicode sequences.
    UnicodeEscape { escape: bool },
    /// Aligns selected lines (or whole document) vertically by `delimiter` (e.g. `"="`, `":"`, `","`, `"\t"`).
    AlignByDelimiter { delimiter: String },
    /// Converts active selections (or word under caret) to uppercase or lowercase.
    TransformCase { uppercase: bool },
    /// Toggles line comments on all lines covered by active selections (`Ctrl+/`).
    ToggleLineComment,
    /// Indents (`outdent = false`) or outdents (`outdent = true`) selected lines atomically.
    IndentLines { tab_width: usize, expand_tabs: bool, outdent: bool },
    /// Toggles a bookmark on zero-based `line`.
    ToggleBookmark { line: usize },
    /// Jumps the primary caret to the next (`forward = true`) or previous bookmark.
    JumpBookmark { forward: bool },
    /// Removes all bookmarks from the active document.
    ClearBookmarks,
    /// Bookmarks every line matching `query` under `options` in the active document.
    BookmarkAllMatches { query: String, options: SearchOptions },
    /// Extracts all lines matching `query` into a new tab (optionally prefixed with line numbers).
    ExtractMatchingLines { query: String, options: SearchOptions, include_line_numbers: bool },
    /// Filters the active document in-place (undoable), keeping or removing lines matching `query`.
    FilterLines { query: String, options: SearchOptions, keep_matching: bool },
    /// Toggles code folding at zero-based `line`.
    ToggleFold { line: usize },
    /// Folds all top-level foldable blocks in the active document.
    FoldAll,
    /// Unfolds all folded blocks in the active document.
    UnfoldAll,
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
    /// Structured text formatting failed (e.g. invalid JSON).
    #[error("{0}")]
    InvalidFormat(String),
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

/// Full document state transferred across windows during a tab tear-off operation.
#[derive(Clone, Debug)]
pub struct TransferredDocument {
    /// Tab display title.
    pub title: String,
    /// Optional backing file path on disk.
    pub path: Option<PathBuf>,
    /// Exact UTF-8 buffer content (preserving unsaved edits).
    pub text: String,
    /// Whether the transferred tab had unsaved modifications.
    pub dirty: bool,
    /// Character encoding associated with the document.
    pub encoding: TextEncoding,
    /// Dominant line-ending convention.
    pub line_ending: LineEnding,
    /// Active syntax grammar name (e.g. `"Markdown"`, `"Rust"`).
    pub syntax_name: String,
    /// Whether the tab was marked read-only.
    pub read_only: bool,
    /// Primary caret offset in Unicode scalar values (`char`s).
    pub cursor_char: usize,
    /// Bookmarked 0-based line numbers.
    pub bookmarks: Vec<usize>,
    /// Folded 0-based line numbers.
    pub folded_lines: Vec<usize>,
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
    /// Creates a lightweight v1-compatible in-memory [`SessionSnapshot`] (used by tests & callers).
    pub fn snapshot(&self) -> SessionSnapshot {
        let tabs = self
            .documents
            .iter()
            .map(|doc| {
                let draft_text = if doc.pending_load {
                    None
                } else if doc.path.is_none() || doc.is_dirty() {
                    Some(doc.buffer.text())
                } else {
                    None
                };
                SavedTab {
                    title: doc.title.clone(),
                    path: doc.path.clone(),
                    encoding: doc.encoding,
                    line_ending: doc.buffer.line_ending(),
                    syntax_name: doc.syntax_name.clone(),
                    primary_selection: doc.buffer.selections().primary(),
                    read_only: doc.read_only,
                    draft_id: None,
                    draft_text,
                    bookmarks: doc.bookmarks.iter().copied().collect(),
                    folded_lines: doc.folded_lines.iter().copied().collect(),
                }
            })
            .collect();
        SessionSnapshot {
            version: SESSION_SCHEMA_VERSION,
            active_index: self.active_index,
            tabs,
            search_history: Vec::new(),
            replace_history: Vec::new(),
        }
    }

    /// Prepares a zero-stall v2 [`PreparedSessionWrite`] on the UI thread in `O(1)` time by
    /// structurally cloning (`Arc`) dirty/untitled `Rope`s so a background persistence thread can
    /// stream independent `drafts/<id>.draft` files without blocking rendering.
    #[must_use]
    pub fn prepare_session_write(&self, search_history: Vec<String>, replace_history: Vec<String>) -> PreparedSessionWrite {
        let mut drafts = Vec::new();
        let tabs = self
            .documents
            .iter()
            .enumerate()
            .map(|(idx, doc)| {
                let draft_id = if !doc.pending_load && (doc.path.is_none() || doc.is_dirty()) {
                    let id_str = format!("tab-{}-{idx}", doc.id.0);
                    drafts.push((id_str.clone(), doc.buffer.clone_rope()));
                    Some(id_str)
                } else {
                    None
                };
                SavedTab {
                    title: doc.title.clone(),
                    path: doc.path.clone(),
                    encoding: doc.encoding,
                    line_ending: doc.buffer.line_ending(),
                    syntax_name: doc.syntax_name.clone(),
                    primary_selection: doc.buffer.selections().primary(),
                    read_only: doc.read_only,
                    draft_id,
                    draft_text: None,
                    bookmarks: doc.bookmarks.iter().copied().collect(),
                    folded_lines: doc.folded_lines.iter().copied().collect(),
                }
            })
            .collect();
        PreparedSessionWrite {
            snapshot: SessionSnapshot { version: SESSION_SCHEMA_VERSION, active_index: self.active_index, tabs, search_history, replace_history },
            drafts,
        }
    }

    /// Restores an [`Engine`] from a previously saved [`SessionSnapshot`] (and optional sibling `drafts/` directory).
    #[must_use]
    pub fn from_snapshot(snapshot: SessionSnapshot) -> Self {
        Self::from_snapshot_with_drafts(snapshot, None)
    }

    /// Restores an [`Engine`] from a [`SessionSnapshot`], streaming external v2 `.draft` files from `drafts_dir`.
    #[must_use]
    pub fn from_snapshot_with_drafts(snapshot: SessionSnapshot, drafts_dir: Option<&Path>) -> Self {
        let mut engine = Self { next_id: 1, untitled_counter: 0, documents: Vec::new(), active_index: None };

        let active_target = snapshot.active_index.unwrap_or(0).min(snapshot.tabs.len().saturating_sub(1));
        for (idx, tab) in snapshot.tabs.into_iter().enumerate() {
            let is_active = idx == active_target;
            let external_draft = tab.draft_id.as_deref().and_then(|id| drafts_dir.and_then(|d| read_draft_buffer(d, id, tab.line_ending)));
            let (mut buffer, dirty, pending_load) = match (external_draft, &tab.draft_text, &tab.path) {
                (Some(buf), _, _) => {
                    let is_dirty = tab.path.is_some() || !buf.is_empty();
                    (buf, is_dirty, false)
                }
                (None, Some(draft), _) => {
                    let mut buf = TextBuffer::from_text(draft);
                    buf.set_line_ending(tab.line_ending);
                    (buf, tab.path.is_some() || !draft.is_empty(), false)
                }
                (None, None, Some(path)) if !is_active => {
                    if !path.is_file() {
                        continue;
                    }
                    let mut buf = TextBuffer::new();
                    buf.set_line_ending(tab.line_ending);
                    (buf, false, true)
                }
                (None, None, Some(path)) => match load_buffer_streaming(path, Some(tab.encoding)) {
                    Ok((buf, _)) => (buf, false, false),
                    Err(_) => continue,
                },
                (None, None, None) => (TextBuffer::new(), false, false),
            };
            if !pending_load {
                buffer.set_primary_selection(tab.primary_selection);
            }
            if !dirty {
                buffer.mark_saved();
            }
            let id = engine.alloc_id();
            if tab.path.is_none()
                && let Some(num) = tab.title.strip_prefix("Untitled ").and_then(|s| s.parse::<u64>().ok())
            {
                engine.untitled_counter = engine.untitled_counter.max(num);
            }
            let mut doc = Document {
                id,
                title: tab.title,
                path: tab.path,
                buffer,
                encoding: tab.encoding,
                syntax_name: tab.syntax_name,
                read_only: tab.read_only,
                follow_tail: false,
                bookmarks: tab.bookmarks.into_iter().collect(),
                folded_lines: tab.folded_lines.into_iter().collect(),
                pending_load,
                encoding_dirty: dirty,
            };
            if !pending_load {
                doc.clamp_line_markers();
            }
            engine.documents.push(doc);
        }

        if engine.documents.is_empty() {
            engine.create_untitled_tab();
        } else {
            let clamped = snapshot.active_index.unwrap_or(0).min(engine.documents.len().saturating_sub(1));
            engine.active_index = Some(clamped);
            let _ = engine.hydrate_index(clamped);
        }
        engine
    }

    /// Persists the current session snapshot + independent streaming `.draft` files atomically to `path`.
    pub fn save_session(&self, path: &Path) -> Result<(), SessionError> {
        let prepared = self.prepare_session_write(Vec::new(), Vec::new());
        prepared.write_to_disk(path)
    }

    /// Restores an engine from the session snapshot at `path` (including external v2 `.draft` files).
    pub fn load_session(path: &Path) -> Result<Self, SessionError> {
        let (engine, _, _) = Self::load_session_with_histories(path)?;
        Ok(engine)
    }

    /// Restores an engine along with persisted `(search_history, replace_history)` from `path`.
    pub fn load_session_with_histories(path: &Path) -> Result<(Self, Vec<String>, Vec<String>), SessionError> {
        let snap = load_snapshot(path)?;
        let search_history = snap.search_history.clone();
        let replace_history = snap.replace_history.clone();
        let drafts_dir = drafts_dir_for_session(path);
        Ok((Self::from_snapshot_with_drafts(snap, Some(&drafts_dir)), search_history, replace_history))
    }

    /// Captures a remembered [`FileStateEntry`] for `doc_id` when it is backed by a file on disk.
    #[must_use]
    pub fn capture_file_state(&self, doc_id: DocumentId) -> Option<(String, FileStateEntry)> {
        let doc = self.documents.iter().find(|d| d.id == doc_id)?;
        if doc.pending_load {
            return None;
        }
        let path = doc.path.as_ref()?;
        let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        Some((
            canon.display().to_string(),
            FileStateEntry {
                primary_selection: doc.buffer.selections().primary(),
                encoding: doc.encoding,
                syntax_name: doc.syntax_name.clone(),
                bookmarks: doc.bookmarks.iter().copied().collect(),
                folded_lines: doc.folded_lines.iter().copied().collect(),
                last_opened_unix: 0,
            },
        ))
    }

    /// Applies previously remembered cursor, bookmarks, and folded lines to `doc_id`.
    pub fn apply_file_state(&mut self, doc_id: DocumentId, state: &FileStateEntry) {
        if let Some(doc) = self.documents.iter_mut().find(|d| d.id == doc_id)
            && !doc.pending_load
        {
            doc.buffer.set_primary_selection(state.primary_selection);
            doc.bookmarks = state.bookmarks.iter().copied().collect();
            doc.folded_lines = state.folded_lines.iter().copied().collect();
            doc.clamp_line_markers();
        }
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
            Command::OpenFileLazy { path } => self.cmd_open_file_lazy(path),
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
            Command::SetFollowTail { follow } => self.cmd_set_follow_tail(follow),
            Command::SetSelection { selection } => self.cmd_set_selection(selection),
            Command::SetSelections { selections } => self.cmd_set_selections(selections),
            Command::EditSelections { text } => self.cmd_edit(|doc| doc.buffer.edit_all_selections(&text), "Edited selections"),
            Command::EditSelectionsPerCursor { texts } => self.cmd_edit(|doc| doc.buffer.edit_selections_per_cursor(&texts), "Pasted column block"),
            Command::DeleteSelections { backward } => self.cmd_edit(|doc| doc.buffer.delete_all_selections(backward), "Deleted at cursors"),
            Command::AddCursorVertical { up } => self.cmd_add_cursor_vertical(up),
            Command::SelectNextOccurrence => self.cmd_select_next_occurrence(),
            Command::SelectAllOccurrences => self.cmd_select_all_occurrences(),
            Command::DuplicateLines => self.cmd_edit(|doc| doc.buffer.duplicate_lines_or_selections(), "Duplicated selection/line"),
            Command::MoveLines { up } => self.cmd_move_lines(up),
            Command::DeleteLines => self.cmd_edit(|doc| doc.buffer.delete_selected_lines(), "Deleted line(s)"),
            Command::SortLines { descending } => self.cmd_sort_lines(descending),
            Command::SortLinesNumeric { descending } => self.cmd_sort_lines_numeric(descending),
            Command::TrimTrailingWhitespace => self.cmd_trim_trailing_whitespace(),
            Command::TrimLeadingWhitespace => self.cmd_trim_leading_whitespace(),
            Command::RemoveEmptyLines => self.cmd_remove_empty_lines(),
            Command::JoinLines { separator } => self.cmd_join_lines(&separator),
            Command::NumberLines { start, step, pad_width, separator } => self.cmd_number_lines(start, step, pad_width, &separator),
            Command::DeduplicateLines => self.cmd_deduplicate_lines(),
            Command::ReverseLines => self.cmd_reverse_lines(),
            Command::FormatJson { pretty, indent } => self.cmd_format_json(pretty, indent),
            Command::FormatXml { pretty, indent } => self.cmd_format_xml(pretty, indent),
            Command::FormatToml => self.cmd_format_toml(),
            Command::Base64Transform { encode } => self.cmd_text_transform(if encode { "Encoded Base64" } else { "Decoded Base64" }, |src| {
                if encode { Ok(crate::format::base64_encode(src)) } else { crate::format::base64_decode(src) }
            }),
            Command::UrlTransform { encode } => self.cmd_text_transform(if encode { "URL-encoded text" } else { "URL-decoded text" }, |src| {
                if encode { Ok(crate::format::url_encode(src)) } else { crate::format::url_decode(src) }
            }),
            Command::UnicodeEscape { escape } => {
                self.cmd_text_transform(if escape { "Escaped Unicode (\\uXXXX)" } else { "Unescaped Unicode (\\uXXXX)" }, |src| {
                    if escape { Ok(crate::format::unicode_escape(src)) } else { crate::format::unicode_unescape(src) }
                })
            }
            Command::AlignByDelimiter { delimiter } => self.cmd_align_by_delimiter(&delimiter),
            Command::TransformCase { uppercase } => self.cmd_transform_case(uppercase),
            Command::ToggleLineComment => self.cmd_toggle_line_comment(),
            Command::IndentLines { tab_width, expand_tabs, outdent } => {
                let msg = if outdent { "Outdented line(s)" } else { "Indented line(s)" };
                self.cmd_edit(|doc| doc.buffer.indent_selected_lines(tab_width, expand_tabs, outdent), msg)
            }
            Command::ToggleBookmark { line } => self.cmd_toggle_bookmark(line),
            Command::JumpBookmark { forward } => self.cmd_jump_bookmark(forward),
            Command::ClearBookmarks => self.cmd_clear_bookmarks(),
            Command::BookmarkAllMatches { query, options } => self.cmd_bookmark_all_matches(&query, &options),
            Command::ExtractMatchingLines { query, options, include_line_numbers } => {
                self.cmd_extract_matching_lines(&query, &options, include_line_numbers)
            }
            Command::FilterLines { query, options, keep_matching } => self.cmd_filter_lines(&query, &options, keep_matching),
            Command::ToggleFold { line } => self.cmd_toggle_fold(line),
            Command::FoldAll => self.cmd_fold_all(),
            Command::UnfoldAll => self.cmd_unfold_all(),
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
        self.hydrate_index(index)?;
        let id = self.active_document().map(|d| d.id);
        Ok(outcome(id, "Switched active tab"))
    }

    fn hydrate_index(&mut self, index: usize) -> Result<(), EngineError> {
        let Some(doc) = self.documents.get_mut(index) else {
            return Ok(());
        };
        if !doc.pending_load {
            return Ok(());
        }
        let Some(path) = doc.path.clone() else {
            doc.pending_load = false;
            return Ok(());
        };
        let (buffer, meta) = load_buffer_streaming(&path, None)?;
        doc.buffer = buffer;
        doc.encoding = meta.encoding;
        doc.read_only = doc.read_only || meta.is_binary;
        doc.pending_load = false;
        doc.encoding_dirty = false;
        Ok(())
    }

    /// Inserts an already-decoded [`TextBuffer`] loaded on a background worker thread into the workspace.
    pub fn open_preloaded_document(&mut self, path: PathBuf, mut buffer: TextBuffer, encoding: TextEncoding, is_binary: bool) -> DocumentId {
        let title = file_title(&path);
        let syntax_name = detect_syntax_name(&path);
        let id = self.alloc_id();
        buffer.mark_saved();
        let doc = Document {
            id,
            title,
            path: Some(path),
            buffer,
            encoding,
            syntax_name,
            read_only: is_binary,
            follow_tail: false,
            bookmarks: BTreeSet::new(),
            folded_lines: BTreeSet::new(),
            pending_load: false,
            encoding_dirty: false,
        };
        self.documents.push(doc);
        self.active_index = Some(self.documents.len().saturating_sub(1));
        id
    }

    /// Opens an in-memory virtual document (such as Release Notes) marked clean (non-dirty) so
    /// closing the tab never triggers an unsaved-changes prompt.
    pub fn open_virtual_document(&mut self, title: String, text: &str, syntax_name: &str, read_only: bool) -> DocumentId {
        let id = self.alloc_id();
        let mut buffer = TextBuffer::from_text(text);
        buffer.mark_saved();
        let doc = Document {
            id,
            title,
            path: None,
            buffer,
            encoding: TextEncoding::Utf8,
            syntax_name: syntax_name.to_owned(),
            read_only,
            follow_tail: false,
            bookmarks: BTreeSet::new(),
            folded_lines: BTreeSet::new(),
            pending_load: false,
            encoding_dirty: false,
        };
        self.documents.push(doc);
        self.active_index = Some(self.documents.len().saturating_sub(1));
        id
    }

    /// Opens a document transferred from another TextCraft window (e.g. via tab tear-off),
    /// preserving unsaved text, dirty state, encoding, line endings, syntax, cursor, and line markers.
    pub fn open_transferred_document(&mut self, spec: TransferredDocument) -> DocumentId {
        let id = self.alloc_id();
        let mut buffer = TextBuffer::from_text(&spec.text);
        buffer.set_line_ending(spec.line_ending);
        let caret = spec.cursor_char.min(buffer.len_chars());
        buffer.set_primary_selection(Selection::caret(caret));
        buffer.mark_saved();
        let mut doc = Document {
            id,
            title: spec.title,
            path: spec.path,
            buffer,
            encoding: spec.encoding,
            syntax_name: spec.syntax_name,
            read_only: spec.read_only,
            follow_tail: false,
            bookmarks: spec.bookmarks.into_iter().collect(),
            folded_lines: spec.folded_lines.into_iter().collect(),
            pending_load: false,
            encoding_dirty: spec.dirty,
        };
        doc.clamp_line_markers();
        self.documents.push(doc);
        self.active_index = Some(self.documents.len().saturating_sub(1));
        id
    }

    fn cmd_open_file(&mut self, path: PathBuf) -> Result<CommandOutcome, EngineError> {
        let (buffer, meta) = load_buffer_streaming(&path, None)?;
        let id = self.open_preloaded_document(path, buffer, meta.encoding, meta.is_binary);
        Ok(outcome(Some(id), "Opened file"))
    }

    fn cmd_open_file_lazy(&mut self, path: PathBuf) -> Result<CommandOutcome, EngineError> {
        let title = file_title(&path);
        let syntax_name = detect_syntax_name(&path);
        let id = self.alloc_id();
        let mut buffer = TextBuffer::new();
        buffer.mark_saved();
        let doc = Document {
            id,
            title,
            path: Some(path),
            buffer,
            encoding: TextEncoding::Utf8,
            syntax_name,
            read_only: false,
            follow_tail: false,
            bookmarks: BTreeSet::new(),
            folded_lines: BTreeSet::new(),
            pending_load: true,
            encoding_dirty: false,
        };
        self.documents.push(doc);
        Ok(outcome(Some(id), "Queued background tab"))
    }

    fn cmd_reopen_with_encoding(&mut self, encoding: TextEncoding) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        let path = doc.path.clone().ok_or(EngineError::MissingPath)?;
        let (buffer, _meta) = load_buffer_streaming(&path, Some(encoding))?;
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
        doc.clamp_line_markers();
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
        let _had_unmappable = write_chunks_atomic(&target, doc.buffer.chunks(), doc.encoding)?;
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
                let _ = write_chunks_atomic(&target, doc.buffer.chunks(), doc.encoding)?;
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

    fn cmd_set_follow_tail(&mut self, follow: bool) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if follow && doc.path.is_none() {
            return Err(EngineError::MissingPath);
        }
        doc.follow_tail = follow;
        let id = doc.id;
        Ok(outcome(Some(id), if follow { "Follow Tail enabled (Live Log)" } else { "Follow Tail disabled" }))
    }

    fn cmd_set_selection(&mut self, selection: Selection) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        doc.buffer.set_primary_selection(selection);
        let id = doc.id;
        Ok(outcome(Some(id), "Updated selection"))
    }

    fn cmd_set_selections(&mut self, selections: SelectionSet) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        doc.buffer.set_selections(selections);
        let count = doc.buffer.selections().len();
        let id = doc.id;
        Ok(outcome(Some(id), &format!("{count} active cursor(s)")))
    }

    fn cmd_add_cursor_vertical(&mut self, up: bool) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        doc.buffer.add_cursor_vertical(up);
        let count = doc.buffer.selections().len();
        let id = doc.id;
        Ok(outcome(Some(id), &format!("{count} active cursor(s)")))
    }

    fn cmd_select_next_occurrence(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        let added = doc.buffer.select_next_occurrence();
        let count = doc.buffer.selections().len();
        let id = doc.id;
        let msg = if added { format!("{count} selection(s)") } else { "No further occurrence".to_owned() };
        Ok(outcome(Some(id), &msg))
    }

    fn cmd_select_all_occurrences(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        let count = doc.buffer.select_all_occurrences();
        let id = doc.id;
        Ok(outcome(Some(id), &format!("Selected {count} occurrence(s)")))
    }

    fn cmd_move_lines(&mut self, up: bool) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let moved = doc.buffer.move_selected_lines(up);
        doc.clamp_line_markers();
        let id = doc.id;
        Ok(outcome(Some(id), if moved { if up { "Moved line(s) up" } else { "Moved line(s) down" } } else { "Line already at edge" }))
    }

    fn cmd_sort_lines(&mut self, descending: bool) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let changed = doc.buffer.sort_lines(descending);
        doc.clamp_line_markers();
        let id = doc.id;
        Ok(outcome(Some(id), if changed { "Sorted lines" } else { "Lines already sorted" }))
    }

    fn cmd_sort_lines_numeric(&mut self, descending: bool) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let (start, end, source) = selected_lines_or_whole(doc)?;
        let eol = doc.buffer.line_ending().as_str();
        let sorted = crate::format::sort_lines_numeric(&source, eol, descending);
        let changed = sorted != source;
        if changed {
            doc.buffer.replace_range(start, end, &sorted)?;
            doc.clamp_line_markers();
        }
        let id = doc.id;
        Ok(outcome(Some(id), if changed { "Sorted lines numerically" } else { "Lines already sorted" }))
    }

    fn cmd_trim_trailing_whitespace(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let n = doc.buffer.trim_trailing_whitespace();
        let id = doc.id;
        Ok(outcome(Some(id), &format!("Trimmed trailing whitespace on {n} line(s)")))
    }

    fn cmd_trim_leading_whitespace(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let (start, end, source) = selected_lines_or_whole(doc)?;
        let eol = doc.buffer.line_ending().as_str();
        let (trimmed, n) = crate::format::trim_leading_whitespace(&source, eol);
        if n > 0 {
            doc.buffer.replace_range(start, end, &trimmed)?;
        }
        let id = doc.id;
        Ok(outcome(Some(id), &format!("Trimmed leading whitespace on {n} line(s)")))
    }

    fn cmd_join_lines(&mut self, separator: &str) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let (start, end, source) = selected_lines_or_whole(doc)?;
        let eol = doc.buffer.line_ending().as_str().to_owned();
        let joined = crate::format::join_lines(&source, separator);
        let normalized = if eol == "\n" { joined } else { joined.replace('\n', &eol) };
        if normalized != source {
            doc.buffer.replace_range(start, end, &normalized)?;
            doc.clamp_line_markers();
        }
        let id = doc.id;
        Ok(outcome(Some(id), "Joined lines"))
    }

    fn cmd_number_lines(&mut self, start_num: usize, step: usize, pad_width: usize, separator: &str) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let (start, end, source) = selected_lines_or_whole(doc)?;
        let eol = doc.buffer.line_ending().as_str();
        let numbered = crate::format::number_lines(&source, eol, start_num, step, pad_width, separator);
        if numbered != source {
            doc.buffer.replace_range(start, end, &numbered)?;
        }
        let id = doc.id;
        Ok(outcome(Some(id), "Numbered lines"))
    }

    fn cmd_format_toml(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let sel = doc.buffer.selections().primary();
        let whole_doc = sel.is_empty();
        let (start, end, source) = if whole_doc {
            (0, doc.buffer.len_chars(), doc.buffer.slice(0, doc.buffer.len_chars())?)
        } else {
            (sel.start(), sel.end(), doc.buffer.slice(sel.start(), sel.end())?)
        };
        let eol = doc.buffer.line_ending().as_str().to_owned();
        let formatted = crate::format::format_toml(&source).map_err(EngineError::InvalidFormat)?;
        let normalized = if eol == "\n" { formatted } else { formatted.replace('\n', &eol) };
        if normalized != source {
            doc.buffer.replace_range(start, end, &normalized)?;
            doc.clamp_line_markers();
        }
        if whole_doc && doc.syntax_name == "Plain Text" {
            doc.syntax_name = "TOML".to_owned();
        }
        let id = doc.id;
        Ok(outcome(Some(id), "Formatted TOML"))
    }

    fn cmd_remove_empty_lines(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let n = doc.buffer.remove_empty_lines();
        doc.clamp_line_markers();
        let id = doc.id;
        Ok(outcome(Some(id), &format!("Removed {n} empty line(s)")))
    }

    fn cmd_deduplicate_lines(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let (start, end, source) = selected_lines_or_whole(doc)?;
        let eol = doc.buffer.line_ending().as_str();
        let (deduped, removed) = crate::format::deduplicate_lines(&source, eol);
        let id = doc.id;
        if removed == 0 {
            return Ok(outcome(Some(id), "No duplicate lines found"));
        }
        doc.buffer.replace_range(start, end, &deduped)?;
        doc.clamp_line_markers();
        Ok(CommandOutcome { active_document: Some(id), summary: format!("Removed {removed} duplicate line(s)"), replacements: Some(removed) })
    }

    fn cmd_reverse_lines(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let (start, end, source) = selected_lines_or_whole(doc)?;
        let eol = doc.buffer.line_ending().as_str();
        let reversed = crate::format::reverse_lines(&source, eol);
        if reversed != source {
            doc.buffer.replace_range(start, end, &reversed)?;
            doc.clamp_line_markers();
        }
        let id = doc.id;
        Ok(outcome(Some(id), "Reversed line order"))
    }

    fn cmd_format_xml(&mut self, pretty: bool, indent: usize) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let sel = doc.buffer.selections().primary();
        let whole_doc = sel.is_empty();
        let (start, end, source) = if whole_doc {
            (0, doc.buffer.len_chars(), doc.buffer.slice(0, doc.buffer.len_chars())?)
        } else {
            (sel.start(), sel.end(), doc.buffer.slice(sel.start(), sel.end())?)
        };
        let eol = doc.buffer.line_ending().as_str().to_owned();
        let formatted = crate::format::format_xml(&source, pretty, indent).map_err(EngineError::InvalidFormat)?;
        let normalized = if eol == "\n" { formatted } else { formatted.replace('\n', &eol) };
        if normalized != source {
            doc.buffer.replace_range(start, end, &normalized)?;
            doc.clamp_line_markers();
        }
        if whole_doc && doc.syntax_name == "Plain Text" {
            doc.syntax_name = "XML".to_owned();
        }
        let id = doc.id;
        Ok(outcome(Some(id), if pretty { "Formatted XML" } else { "Minified XML" }))
    }

    fn cmd_text_transform<F>(&mut self, summary: &str, f: F) -> Result<CommandOutcome, EngineError>
    where
        F: FnOnce(&str) -> Result<String, String>,
    {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let sel = doc.buffer.selections().primary();
        let (start, end, source) = if sel.is_empty() {
            (0, doc.buffer.len_chars(), doc.buffer.slice(0, doc.buffer.len_chars())?)
        } else {
            (sel.start(), sel.end(), doc.buffer.slice(sel.start(), sel.end())?)
        };
        let transformed = f(&source).map_err(EngineError::InvalidFormat)?;
        if transformed != source {
            doc.buffer.replace_range(start, end, &transformed)?;
            doc.clamp_line_markers();
        }
        let id = doc.id;
        Ok(outcome(Some(id), summary))
    }

    fn cmd_format_json(&mut self, pretty: bool, indent: usize) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let sel = doc.buffer.selections().primary();
        let whole_doc = sel.is_empty();
        let (start, end, source) = if whole_doc {
            (0, doc.buffer.len_chars(), doc.buffer.slice(0, doc.buffer.len_chars())?)
        } else {
            (sel.start(), sel.end(), doc.buffer.slice(sel.start(), sel.end())?)
        };
        let eol = doc.buffer.line_ending().as_str().to_owned();
        match crate::format::format_json(&source, pretty, indent) {
            Ok(formatted) => {
                let normalized = if eol == "\n" { formatted } else { formatted.replace('\n', &eol) };
                if normalized != source {
                    doc.buffer.replace_range(start, end, &normalized)?;
                    doc.clamp_line_markers();
                }
                if whole_doc && doc.syntax_name == "Plain Text" {
                    doc.syntax_name = "JSON".to_owned();
                }
                let id = doc.id;
                Ok(outcome(Some(id), if pretty { "Formatted JSON" } else { "Minified JSON" }))
            }
            Err(err) => {
                // Move caret directly to the syntax error so the user can fix it immediately.
                let base_line = doc.buffer.char_to_line(start).unwrap_or(0);
                let target_line = base_line.saturating_add(err.line.saturating_sub(1));
                let target_col = err.column.saturating_sub(1);
                if let Ok(offset) = doc.buffer.position_to_char(Position::new(target_line, target_col)) {
                    doc.buffer.set_primary_selection(Selection::caret(offset));
                }
                Err(EngineError::InvalidFormat(err.to_string()))
            }
        }
    }

    fn cmd_align_by_delimiter(&mut self, delimiter: &str) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let sel = doc.buffer.selections().primary();
        let (start, end, source) = if sel.is_empty() {
            (0, doc.buffer.len_chars(), doc.buffer.slice(0, doc.buffer.len_chars())?)
        } else {
            let start_line = doc.buffer.char_to_line(sel.start()).unwrap_or(0);
            let end_line = doc.buffer.char_to_line(sel.end().saturating_sub(1).max(sel.start())).unwrap_or(start_line);
            let line_start = doc.buffer.line_to_char(start_line).unwrap_or(0);
            let line_end = if end_line + 1 < doc.buffer.len_lines() {
                doc.buffer.line_to_char(end_line + 1).unwrap_or(doc.buffer.len_chars())
            } else {
                doc.buffer.len_chars()
            };
            (line_start, line_end, doc.buffer.slice(line_start, line_end)?)
        };
        let eol = doc.buffer.line_ending().as_str();
        let (aligned, count) = crate::format::align_by_delimiter(&source, delimiter, eol);
        let id = doc.id;
        if count == 0 || aligned == source {
            return Ok(outcome(Some(id), "No lines needed alignment"));
        }
        doc.buffer.replace_range(start, end, &aligned)?;
        doc.clamp_line_markers();
        Ok(outcome(Some(id), &format!("Aligned {count} line(s)")))
    }

    fn cmd_transform_case(&mut self, uppercase: bool) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let changed = doc.buffer.transform_case(uppercase)?;
        let id = doc.id;
        Ok(outcome(Some(id), if changed { if uppercase { "Converted to UPPERCASE" } else { "Converted to lowercase" } } else { "No case change" }))
    }

    fn cmd_toggle_line_comment(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let prefix = comment_prefix_for_language(&doc.syntax_name);
        doc.buffer.toggle_line_comment(prefix)?;
        let id = doc.id;
        Ok(outcome(Some(id), "Toggled line comment"))
    }

    fn cmd_toggle_bookmark(&mut self, line: usize) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        let clamped = line.min(doc.buffer.len_lines().saturating_sub(1));
        let added = if doc.bookmarks.contains(&clamped) {
            let _ = doc.bookmarks.remove(&clamped);
            false
        } else {
            let _ = doc.bookmarks.insert(clamped);
            true
        };
        let id = doc.id;
        Ok(outcome(Some(id), &format!("{} bookmark on line {}", if added { "Added" } else { "Removed" }, clamped + 1)))
    }

    fn cmd_jump_bookmark(&mut self, forward: bool) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        if doc.bookmarks.is_empty() {
            let id = doc.id;
            return Ok(outcome(Some(id), "No bookmarks in document"));
        }
        let current_line = doc.buffer.char_to_line(doc.buffer.selections().primary().head).unwrap_or(0);
        let target = if forward {
            doc.bookmarks.range((current_line + 1)..).next().or_else(|| doc.bookmarks.iter().next()).copied()
        } else {
            doc.bookmarks.range(..current_line).next_back().or_else(|| doc.bookmarks.iter().next_back()).copied()
        };
        if let Some(line) = target
            && let Ok(offset) = doc.buffer.position_to_char(Position::new(line, 0))
        {
            doc.buffer.set_primary_selection(Selection::caret(offset));
            let id = doc.id;
            return Ok(outcome(Some(id), &format!("Jumped to bookmark on line {}", line + 1)));
        }
        let id = doc.id;
        Ok(outcome(Some(id), "No bookmarks in document"))
    }

    fn cmd_clear_bookmarks(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        doc.bookmarks.clear();
        let id = doc.id;
        Ok(outcome(Some(id), "Cleared bookmarks"))
    }

    fn cmd_toggle_fold(&mut self, line: usize) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        let id = doc.id;
        if doc.folded_lines.remove(&line) {
            return Ok(outcome(Some(id), &format!("Unfolded block at line {}", line + 1)));
        }
        if let Some(end) = fold_range_at(&doc.buffer, line) {
            let _ = doc.folded_lines.insert(line);
            return Ok(outcome(Some(id), &format!("Folded lines {}..={}", line + 1, end + 1)));
        }
        Ok(outcome(Some(id), "Line is not foldable"))
    }

    fn cmd_fold_all(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        let total = doc.buffer.len_lines().min(20_000);
        let mut line = 0usize;
        while line < total {
            if let Some(end) = fold_range_at(&doc.buffer, line) {
                let _ = doc.folded_lines.insert(line);
                line = end + 1;
            } else {
                line += 1;
            }
        }
        let count = doc.folded_lines.len();
        let id = doc.id;
        Ok(outcome(Some(id), &format!("Folded {count} block(s)")))
    }

    fn cmd_unfold_all(&mut self) -> Result<CommandOutcome, EngineError> {
        let doc = self.active_document_mut()?;
        doc.folded_lines.clear();
        let id = doc.id;
        Ok(outcome(Some(id), "Unfolded all blocks"))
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
            follow_tail: false,
            bookmarks: BTreeSet::new(),
            folded_lines: BTreeSet::new(),
            pending_load: false,
            encoding_dirty: false,
        };
        self.documents.push(doc);
        self.active_index = Some(self.documents.len().saturating_sub(1));
        id
    }

    fn cmd_bookmark_all_matches(&mut self, query: &str, options: &SearchOptions) -> Result<CommandOutcome, EngineError> {
        if query.is_empty() {
            return Ok(outcome(self.active_document().map(|d| d.id), "Enter a search query first"));
        }
        let re = compile_pattern(query, options)?;
        let doc = self.active_document_mut()?;
        let mut matched_lines = Vec::new();
        let mut line_idx = 0usize;
        doc.buffer.visit_lines(|_, line| {
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if re.is_match(trimmed) {
                matched_lines.push(line_idx);
            }
            line_idx += 1;
            true
        });
        let count = matched_lines.len();
        for l in matched_lines {
            let _ = doc.bookmarks.insert(l);
        }
        let id = doc.id;
        Ok(CommandOutcome { active_document: Some(id), summary: format!("Bookmarked {count} matching line(s)"), replacements: Some(count) })
    }

    fn cmd_extract_matching_lines(
        &mut self,
        query: &str,
        options: &SearchOptions,
        include_line_numbers: bool,
    ) -> Result<CommandOutcome, EngineError> {
        if query.is_empty() {
            return Ok(outcome(self.active_document().map(|d| d.id), "Enter a search query first"));
        }
        let re = compile_pattern(query, options)?;
        let (source_title, syntax_name, eol, extracted, count) = {
            let doc = self.active_document().ok_or(EngineError::NoActiveDocument)?;
            let eol_str = doc.buffer.line_ending().as_str();
            let mut out = String::new();
            let mut count = 0usize;
            let mut line_idx = 0usize;
            doc.buffer.visit_lines(|_, line| {
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if re.is_match(trimmed) {
                    if include_line_numbers {
                        out.push_str(&format!("L{}: ", line_idx + 1));
                    }
                    out.push_str(trimmed);
                    out.push_str(eol_str);
                    count += 1;
                }
                line_idx += 1;
                true
            });
            (doc.title.clone(), doc.syntax_name.clone(), doc.buffer.line_ending(), out, count)
        };
        if count == 0 {
            return Ok(outcome(self.active_document().map(|d| d.id), "No matching lines to extract"));
        }
        let id = self.alloc_id();
        let mut buffer = TextBuffer::from_text(&extracted);
        buffer.set_line_ending(eol);
        let doc = Document {
            id,
            title: format!("{source_title} (matches)"),
            path: None,
            buffer,
            encoding: TextEncoding::Utf8,
            syntax_name,
            read_only: false,
            follow_tail: false,
            bookmarks: BTreeSet::new(),
            folded_lines: BTreeSet::new(),
            pending_load: false,
            encoding_dirty: false,
        };
        self.documents.push(doc);
        self.active_index = Some(self.documents.len().saturating_sub(1));
        Ok(CommandOutcome {
            active_document: Some(id),
            summary: format!("Extracted {count} matching line(s) into new tab"),
            replacements: Some(count),
        })
    }

    fn cmd_filter_lines(&mut self, query: &str, options: &SearchOptions, keep_matching: bool) -> Result<CommandOutcome, EngineError> {
        if query.is_empty() {
            return Ok(outcome(self.active_document().map(|d| d.id), "Enter a search query first"));
        }
        let re = compile_pattern(query, options)?;
        let doc = self.active_document_mut()?;
        if doc.read_only {
            return Err(EngineError::ReadOnly);
        }
        let eol_str = doc.buffer.line_ending().as_str();
        let mut kept_lines: Vec<String> = Vec::new();
        let mut total_lines = 0usize;
        doc.buffer.visit_lines(|_, line| {
            let trimmed = line.trim_end_matches(['\r', '\n']);
            let matches = re.is_match(trimmed);
            if matches == keep_matching {
                kept_lines.push(trimmed.to_owned());
            }
            total_lines += 1;
            true
        });
        let kept_count = kept_lines.len();
        let removed_count = total_lines.saturating_sub(kept_count);
        let filtered = kept_lines.join(eol_str);
        doc.buffer.replace_all_text(&filtered);
        doc.clamp_line_markers();
        let id = doc.id;
        Ok(CommandOutcome {
            active_document: Some(id),
            summary: format!("Filtered lines: kept {kept_count}, removed {removed_count} (Ctrl+Z to undo)"),
            replacements: Some(removed_count),
        })
    }

    fn active_document_mut(&mut self) -> Result<&mut Document, EngineError> {
        let idx = self.active_index.ok_or(EngineError::NoActiveDocument)?;
        self.documents.get_mut(idx).ok_or(EngineError::NoActiveDocument)
    }
}

fn selected_lines_or_whole(doc: &Document) -> Result<(usize, usize, String), BufferError> {
    let sel = doc.buffer.selections().primary();
    if sel.is_empty() {
        let len = doc.buffer.len_chars();
        return Ok((0, len, doc.buffer.slice(0, len)?));
    }
    let start_line = doc.buffer.char_to_line(sel.start()).unwrap_or(0);
    let end_line = doc.buffer.char_to_line(sel.end().saturating_sub(1).max(sel.start())).unwrap_or(start_line);
    let line_start = doc.buffer.line_to_char(start_line).unwrap_or(0);
    let line_end = if end_line + 1 < doc.buffer.len_lines() {
        doc.buffer.line_to_char(end_line + 1).unwrap_or(doc.buffer.len_chars())
    } else {
        doc.buffer.len_chars()
    };
    Ok((line_start, line_end, doc.buffer.slice(line_start, line_end)?))
}

/// Loads `path` into a [`TextBuffer`] via `256 KiB` streaming chunks without intermediate full-file `String`s.
pub fn load_buffer_streaming(
    path: &Path,
    forced_encoding: Option<TextEncoding>,
) -> Result<(TextBuffer, textcraft_encoding::DecodedStreamMeta), EngineError> {
    load_buffer_streaming_with_progress(path, forced_encoding, &mut |_, _| true)
}

/// Like [`load_buffer_streaming`], reporting `(bytes_done, total_bytes)` progress and supporting cancellation.
pub fn load_buffer_streaming_with_progress(
    path: &Path,
    forced_encoding: Option<TextEncoding>,
    on_progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<(TextBuffer, textcraft_encoding::DecodedStreamMeta), EngineError> {
    let mut meta_out = None;
    let mut buffer = TextBuffer::build_streaming(|push_chunk| {
        let meta = stream_decode_file(path, forced_encoding, DEFAULT_MAX_FILE_BYTES, on_progress, push_chunk)?;
        meta_out = Some(meta);
        Ok::<(), EncodingIoError>(())
    })?;
    buffer.mark_saved();
    let meta = meta_out.unwrap_or(textcraft_encoding::DecodedStreamMeta {
        encoding: forced_encoding.unwrap_or(TextEncoding::Utf8),
        had_errors: false,
        is_binary: false,
        total_bytes: 0,
    });
    Ok((buffer, meta))
}

fn outcome(active_document: Option<DocumentId>, summary: &str) -> CommandOutcome {
    CommandOutcome { active_document, summary: summary.to_owned(), replacements: None }
}

fn file_title(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

fn detect_syntax_name(path: &Path) -> String {
    path.extension().and_then(|ext| ext.to_str()).map_or_else(|| "Plain Text".to_owned(), fast_syntax_name_for_extension)
}

fn comment_prefix_for_language(language: &str) -> &'static str {
    let lower = language.to_ascii_lowercase();
    if lower.contains("python")
        || lower.contains("toml")
        || lower.contains("yaml")
        || lower.contains("shell")
        || lower.contains("bash")
        || lower.contains("ruby")
        || lower.contains("make")
        || lower.contains("docker")
    {
        "#"
    } else if lower.contains("sql") || lower.contains("lua") || lower.contains("haskell") {
        "--"
    } else {
        "//"
    }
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

    #[test]
    fn bookmarks_folding_and_line_commands_work() {
        let mut engine = Engine::new();
        engine
            .execute(Command::InsertText {
                char_idx: 0,
                text: "fn a() {\n    let x = 1;\n    let y = 2;\n}\nfn b() {\n    let z = 3;\n}\n".to_owned(),
            })
            .unwrap();

        engine.execute(Command::ToggleBookmark { line: 4 }).unwrap();
        engine.execute(Command::ToggleBookmark { line: 1 }).unwrap();
        assert_eq!(engine.active_document().unwrap().bookmarks.len(), 2);

        engine.execute(Command::SetSelection { selection: textcraft_buffer::Selection::caret(0) }).unwrap();
        engine.execute(Command::JumpBookmark { forward: true }).unwrap();
        let pos =
            engine.active_document().unwrap().buffer.char_to_position(engine.active_document().unwrap().buffer.selections().primary().head).unwrap();
        assert_eq!(pos.line, 1);

        engine.execute(Command::ToggleFold { line: 0 }).unwrap();
        assert!(engine.active_document().unwrap().folded_lines.contains(&0));
        engine.execute(Command::UnfoldAll).unwrap();
        assert!(engine.active_document().unwrap().folded_lines.is_empty());

        engine.execute(Command::SetLanguage { language: "Rust".to_owned() }).unwrap();
        engine.execute(Command::SetSelection { selection: textcraft_buffer::Selection::caret(0) }).unwrap();
        engine.execute(Command::ToggleLineComment).unwrap();
        assert!(engine.active_document().unwrap().buffer.line_without_eol(0).unwrap().starts_with("// "));
    }

    #[test]
    fn lazy_session_restore_hydrates_only_on_tab_switch() {
        let dir = tempdir().unwrap();
        let f1 = dir.path().join("first.txt");
        let f2 = dir.path().join("second.txt");
        let session_file = dir.path().join("session.json");
        std::fs::write(&f1, "content one").unwrap();
        std::fs::write(&f2, "content two").unwrap();

        let mut engine = Engine::new();
        engine.execute(Command::OpenFile { path: f1 }).unwrap();
        engine.execute(Command::OpenFile { path: f2 }).unwrap();
        engine.execute(Command::CloseTab { index: 0 }).unwrap(); // close Untitled
        engine.save_session(&session_file).unwrap();

        let mut restored = Engine::load_session(&session_file).unwrap();
        assert_eq!(restored.documents().len(), 2);
        // Active tab (index 1) hydrated immediately; background tab (index 0) stays lazy.
        assert!(restored.documents()[0].pending_load);
        assert!(restored.documents()[0].buffer.is_empty());
        assert!(!restored.documents()[1].pending_load);
        assert_eq!(restored.documents()[1].buffer.text(), "content two");

        restored.execute(Command::SwitchTab { index: 0 }).unwrap();
        assert!(!restored.documents()[0].pending_load);
        assert_eq!(restored.documents()[0].buffer.text(), "content one");
    }

    #[test]
    fn bookmark_extract_and_filter_matching_lines_work() {
        let mut engine = Engine::new();
        engine.execute(Command::InsertText { char_idx: 0, text: "INFO start\nERROR disk full\nINFO retry\nERROR timeout\n".to_owned() }).unwrap();
        let opts = SearchOptions { mode: SearchMode::Literal, case_sensitive: true, whole_word: false };

        let bm = engine.execute(Command::BookmarkAllMatches { query: "ERROR".to_owned(), options: opts.clone() }).unwrap();
        assert_eq!(bm.replacements, Some(2));
        assert_eq!(engine.active_document().unwrap().bookmarks.iter().copied().collect::<Vec<_>>(), vec![1, 3]);

        let ext =
            engine.execute(Command::ExtractMatchingLines { query: "ERROR".to_owned(), options: opts.clone(), include_line_numbers: true }).unwrap();
        assert_eq!(ext.replacements, Some(2));
        assert_eq!(engine.documents().len(), 2);
        let extracted_text = engine.active_document().unwrap().buffer.text();
        assert!(extracted_text.contains("L2: ERROR disk full"));
        assert!(extracted_text.contains("L4: ERROR timeout"));

        // Switch back to original log tab and filter in place, then undo.
        engine.execute(Command::SwitchTab { index: 0 }).unwrap();
        engine.execute(Command::FilterLines { query: "ERROR".to_owned(), options: opts, keep_matching: true }).unwrap();
        assert_eq!(engine.active_document().unwrap().buffer.text().replace("\r\n", "\n"), "ERROR disk full\nERROR timeout");
        engine.execute(Command::Undo).unwrap();
        assert!(engine.active_document().unwrap().buffer.text().contains("INFO start"));
    }

    #[test]
    fn xml_encoding_dedupe_and_reverse_commands_roundtrip_and_undo() {
        let mut engine = Engine::new();
        engine.execute(Command::InsertText { char_idx: 0, text: "<root><a>1</a><b>2</b></root>".to_owned() }).unwrap();
        engine.execute(Command::FormatXml { pretty: true, indent: 2 }).unwrap();
        assert!(engine.active_document().unwrap().buffer.text().contains("  <a>1</a>"));
        engine.execute(Command::FormatXml { pretty: false, indent: 2 }).unwrap();
        assert_eq!(engine.active_document().unwrap().buffer.text(), "<root><a>1</a><b>2</b></root>");

        engine.execute(Command::Base64Transform { encode: true }).unwrap();
        engine.execute(Command::Base64Transform { encode: false }).unwrap();
        assert_eq!(engine.active_document().unwrap().buffer.text(), "<root><a>1</a><b>2</b></root>");

        engine.execute(Command::ReplaceAllText { text: "a\nb\na\nc\n".to_owned() }).unwrap();
        engine.execute(Command::DeduplicateLines).unwrap();
        assert_eq!(engine.active_document().unwrap().buffer.text().replace("\r\n", "\n"), "a\nb\nc\n");
        engine.execute(Command::ReverseLines).unwrap();
        assert_eq!(engine.active_document().unwrap().buffer.text().replace("\r\n", "\n"), "c\nb\na\n");
        engine.execute(Command::Undo).unwrap();
        assert_eq!(engine.active_document().unwrap().buffer.text().replace("\r\n", "\n"), "a\nb\nc\n");
    }
}
