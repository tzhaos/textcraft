//! Rope-backed text buffer, line-ending model, transactional undo/redo and selections.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod editing;
pub mod history;
pub mod selection;

use ropey::{Rope, RopeBuilder};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::editing::{MultiEdit, find_matching_bracket, fold_range_at};
use crate::history::{EditOp, History};
pub use crate::selection::{Position, Selection, SelectionSet};

/// Byte-size threshold (16 MiB) above which Large File Protection Mode activates automatically.
pub const LARGE_FILE_THRESHOLD_BYTES: usize = 16 * 1024 * 1024;

/// Line-ending convention detected or requested for a text document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineEnding {
    /// Unix / macOS (`\n`).
    #[default]
    Lf,
    /// Windows (`\r\n`).
    CrLf,
    /// Legacy Mac (`\r`).
    Cr,
}

/// Counts of each line-ending style seen in a text sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineEndingStats {
    /// Count of standalone `\n`.
    pub lf: usize,
    /// Count of `\r\n` pairs.
    pub crlf: usize,
    /// Count of standalone `\r`.
    pub cr: usize,
}

impl LineEndingStats {
    /// Returns `true` if more than one line-ending style is present.
    #[must_use]
    pub const fn is_mixed(self) -> bool {
        let kinds = (self.lf > 0) as u8 + (self.crlf > 0) as u8 + (self.cr > 0) as u8;
        kinds > 1
    }

    /// Returns the dominant line ending, defaulting to [`LineEnding::Lf`] when none exist.
    #[must_use]
    pub const fn dominant(self) -> LineEnding {
        if self.crlf >= self.lf && self.crlf >= self.cr && self.crlf > 0 {
            LineEnding::CrLf
        } else if self.cr > self.lf && self.cr > 0 {
            LineEnding::Cr
        } else {
            LineEnding::Lf
        }
    }
}

impl LineEnding {
    /// Returns the separator string for this line-ending convention.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }

    /// Returns a concise display label for status bars.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }

    /// Counts all line endings in `text`.
    #[must_use]
    pub fn analyze(text: &str) -> LineEndingStats {
        let bytes = text.as_bytes();
        let mut stats = LineEndingStats::default();
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes.get(i) {
                Some(b'\r') => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        stats.crlf += 1;
                        i += 2;
                    } else {
                        stats.cr += 1;
                        i += 1;
                    }
                }
                Some(b'\n') => {
                    stats.lf += 1;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        stats
    }

    /// Detects the dominant line ending in `text`, defaulting to [`LineEnding::Lf`].
    #[must_use]
    pub fn detect(text: &str) -> Self {
        Self::analyze(text).dominant()
    }
}

/// Errors produced by safe buffer operations.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum BufferError {
    /// A character index was outside the buffer's valid range.
    #[error("character index {index} out of bounds (len {len})")]
    CharIndexOutOfBounds { index: usize, len: usize },
    /// A byte index was outside the buffer's valid range.
    #[error("byte index {index} out of bounds (len {len})")]
    ByteIndexOutOfBounds { index: usize, len: usize },
    /// A line index was outside the buffer's valid range.
    #[error("line index {line} out of bounds (lines {lines})")]
    LineIndexOutOfBounds { line: usize, lines: usize },
    /// A range had `start > end` or exceeded the buffer length.
    #[error("invalid character range {start}..{end} (len {len})")]
    InvalidRange { start: usize, end: usize, len: usize },
}

/// A Rope-backed text buffer with transactional undo/redo and multi-cursor selection state.
#[derive(Clone, Debug)]
pub struct TextBuffer {
    rope: Rope,
    line_ending: LineEnding,
    selections: SelectionSet,
    history: History,
}

impl Default for TextBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextBuffer {
    /// Creates an empty buffer using the platform's natural default line ending.
    #[must_use]
    pub fn new() -> Self {
        #[cfg(windows)]
        let line_ending = LineEnding::CrLf;
        #[cfg(not(windows))]
        let line_ending = LineEnding::Lf;
        Self { rope: Rope::new(), line_ending, selections: SelectionSet::default(), history: History::new() }
    }

    /// Creates a buffer initialized from `text`, auto-detecting its dominant line ending.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        let line_ending = LineEnding::detect(text);
        Self { rope: Rope::from_str(text), line_ending, selections: SelectionSet::default(), history: History::new() }
    }

    /// Creates a buffer directly from an already-constructed [`Rope`] and detected [`LineEnding`].
    #[must_use]
    pub fn from_rope(rope: Rope, line_ending: LineEnding) -> Self {
        Self { rope, line_ending, selections: SelectionSet::default(), history: History::new() }
    }

    /// Streams UTF-8 chunks directly into a [`RopeBuilder`] without allocating an intermediate
    /// whole-file `String`, sampling the first `64 KiB` of chunks for dominant line endings.
    pub fn build_streaming<F, E>(feed: F) -> Result<Self, E>
    where
        F: FnOnce(&mut dyn FnMut(&str)) -> Result<(), E>,
    {
        const EOL_SAMPLE_LIMIT: usize = 64 * 1024;
        let mut builder = RopeBuilder::new();
        let mut eol_stats = LineEndingStats::default();
        let mut sampled_bytes = 0usize;
        let mut trailing_cr = false;

        let mut push_chunk = |chunk: &str| {
            builder.append(chunk);
            if sampled_bytes < EOL_SAMPLE_LIMIT {
                let take = (EOL_SAMPLE_LIMIT - sampled_bytes).min(chunk.len());
                let slice = chunk.get(..take).unwrap_or(chunk);
                let bytes = slice.as_bytes();
                let mut start = 0usize;
                if trailing_cr && bytes.first() == Some(&b'\n') {
                    eol_stats.crlf += 1;
                    eol_stats.cr = eol_stats.cr.saturating_sub(1);
                    start = 1;
                }
                let sub = slice.get(start..).unwrap_or_default();
                let chunk_stats = LineEnding::analyze(sub);
                eol_stats.lf += chunk_stats.lf;
                eol_stats.crlf += chunk_stats.crlf;
                eol_stats.cr += chunk_stats.cr;
                trailing_cr = sub.as_bytes().last() == Some(&b'\r');
                sampled_bytes = sampled_bytes.saturating_add(slice.len());
            }
        };

        feed(&mut push_chunk)?;
        Ok(Self::from_rope(builder.finish(), eol_stats.dominant()))
    }

    /// Returns a zero-copy iterator over the underlying Rope's UTF-8 string chunks.
    pub fn chunks(&self) -> impl Iterator<Item = &str> + '_ {
        self.rope.chunks()
    }

    /// Returns an `O(1)` structurally shared (`Arc`) clone of the underlying [`Rope`] for
    /// lock-free background tasks (async draft persistence, background search, diff, PDF export).
    #[must_use]
    pub fn clone_rope(&self) -> Rope {
        self.rope.clone()
    }

    /// Returns the total number of Unicode scalar values (`char`s) in the buffer.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Returns the total number of UTF-8 bytes in the buffer.
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Returns the number of lines in the buffer (at least 1).
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Returns `true` when the buffer contains no characters.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    /// Returns `true` when the buffer exceeds [`LARGE_FILE_THRESHOLD_BYTES`] (16 MiB).
    #[must_use]
    pub fn is_large_file(&self) -> bool {
        self.rope.len_bytes() >= LARGE_FILE_THRESHOLD_BYTES
    }

    /// Returns the active line-ending convention.
    #[must_use]
    pub const fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Sets the active line-ending convention metadata without rewriting existing line breaks.
    pub const fn set_line_ending(&mut self, line_ending: LineEnding) {
        self.line_ending = line_ending;
    }

    /// Returns the current selection set.
    #[must_use]
    pub const fn selections(&self) -> &SelectionSet {
        &self.selections
    }

    /// Sets the primary selection, clamped to buffer bounds.
    pub fn set_primary_selection(&mut self, selection: Selection) {
        let clamped = selection.clamp(self.len_chars());
        self.selections.set_primary(clamped);
    }

    /// Adds a secondary cursor/selection, clamped to buffer bounds.
    pub fn add_selection(&mut self, selection: Selection) {
        let clamped = selection.clamp(self.len_chars());
        self.selections.add(clamped);
    }

    /// Marks the current buffer revision as saved.
    pub const fn mark_saved(&mut self) {
        self.history.mark_saved();
    }

    /// Returns `true` when the buffer differs from its saved revision.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    /// Returns the current monotonic edit revision number.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.history.revision()
    }

    /// Returns `true` if [`Self::undo`] can revert an edit.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Returns `true` if [`Self::redo`] can reapply an undone edit.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Converts a zero-based line index to its starting character offset.
    pub fn line_to_char(&self, line_idx: usize) -> Result<usize, BufferError> {
        let lines = self.rope.len_lines();
        if line_idx >= lines {
            return Err(BufferError::LineIndexOutOfBounds { line: line_idx, lines });
        }
        Ok(self.rope.line_to_char(line_idx))
    }

    /// Converts a zero-based line index to its starting UTF-8 byte offset.
    pub fn line_to_byte(&self, line_idx: usize) -> Result<usize, BufferError> {
        let lines = self.rope.len_lines();
        if line_idx >= lines {
            return Err(BufferError::LineIndexOutOfBounds { line: line_idx, lines });
        }
        Ok(self.rope.line_to_byte(line_idx))
    }

    /// Converts a character offset to its zero-based line index.
    pub fn char_to_line(&self, char_idx: usize) -> Result<usize, BufferError> {
        let len = self.rope.len_chars();
        if char_idx > len {
            return Err(BufferError::CharIndexOutOfBounds { index: char_idx, len });
        }
        Ok(self.rope.char_to_line(char_idx))
    }

    /// Converts a character offset to a zero-based `(line, col)` [`Position`].
    pub fn char_to_position(&self, char_idx: usize) -> Result<Position, BufferError> {
        let line = self.char_to_line(char_idx)?;
        let line_start = self.rope.line_to_char(line);
        Ok(Position::new(line, char_idx.saturating_sub(line_start)))
    }

    /// Converts a zero-based [`Position`] to a character offset, clamping column to the line's length.
    pub fn position_to_char(&self, pos: Position) -> Result<usize, BufferError> {
        let line_start = self.line_to_char(pos.line)?;
        let line_len = self.line_len_chars_without_eol(pos.line).unwrap_or(0);
        Ok(line_start.saturating_add(pos.col.min(line_len)))
    }

    /// Converts a character offset to a UTF-8 byte offset.
    pub fn char_to_byte(&self, char_idx: usize) -> Result<usize, BufferError> {
        let len = self.rope.len_chars();
        if char_idx > len {
            return Err(BufferError::CharIndexOutOfBounds { index: char_idx, len });
        }
        Ok(self.rope.char_to_byte(char_idx))
    }

    /// Converts a UTF-8 byte offset to a character offset.
    pub fn byte_to_char(&self, byte_idx: usize) -> Result<usize, BufferError> {
        let len = self.rope.len_bytes();
        if byte_idx > len {
            return Err(BufferError::ByteIndexOutOfBounds { index: byte_idx, len });
        }
        Ok(self.rope.byte_to_char(byte_idx))
    }

    /// Returns the character length of `line_idx` excluding trailing `\r` / `\n` characters.
    #[must_use]
    pub fn line_len_chars_without_eol(&self, line_idx: usize) -> Option<usize> {
        let slice = self.rope.get_line(line_idx)?;
        let mut len = slice.len_chars();
        while len > 0 {
            match slice.get_char(len - 1) {
                Some('\n' | '\r') => len -= 1,
                _ => break,
            }
        }
        Some(len)
    }

    /// Returns a character-range slice as an owned `String`.
    pub fn slice(&self, start: usize, end: usize) -> Result<String, BufferError> {
        let len = self.rope.len_chars();
        if start > end || end > len {
            return Err(BufferError::InvalidRange { start, end, len });
        }
        Ok(self.rope.slice(start..end).to_string())
    }

    /// Replaces character range `start..end` with `text` as one undoable transaction.
    pub fn replace_range(&mut self, start: usize, end: usize, text: &str) -> Result<(), BufferError> {
        let len = self.rope.len_chars();
        if start > end || end > len {
            return Err(BufferError::InvalidRange { start, end, len });
        }
        let removed = self.rope.slice(start..end).to_string();
        if removed == text {
            return Ok(());
        }

        let before = self.selections.clone();
        if start < end {
            self.rope.remove(start..end);
        }
        if !text.is_empty() {
            self.rope.insert(start, text);
        }
        let inserted_chars = text.chars().count();
        self.selections.set_primary(Selection::caret(start.saturating_add(inserted_chars)));
        let after = self.selections.clone();

        self.history.record(vec![EditOp { start, removed, inserted: text.to_owned() }], before, after);
        Ok(())
    }

    /// Inserts `text` at character index `char_idx` as an undoable transaction.
    pub fn insert(&mut self, char_idx: usize, text: &str) -> Result<(), BufferError> {
        let len = self.rope.len_chars();
        if char_idx > len {
            return Err(BufferError::CharIndexOutOfBounds { index: char_idx, len });
        }
        self.replace_range(char_idx, char_idx, text)
    }

    /// Removes the character range `start..end` as an undoable transaction.
    pub fn remove(&mut self, start: usize, end: usize) -> Result<(), BufferError> {
        self.replace_range(start, end, "")
    }

    /// Replaces the entire buffer content as one undoable transaction.
    pub fn replace_all_text(&mut self, text: &str) {
        let len = self.len_chars();
        let _ = self.replace_range(0, len, text);
    }

    /// Rewrites all line breaks in the buffer to `target` as a single undoable transaction.
    /// Returns `true` if any characters changed.
    pub fn convert_line_endings(&mut self, target: LineEnding) -> bool {
        self.line_ending = target;
        let current = self.text();
        let normalized = normalize_line_endings(&current, target);
        if normalized == current {
            return false;
        }
        self.replace_all_text(&normalized);
        true
    }

    /// Reverts the most recent transaction. Returns `true` if an undo occurred.
    pub fn undo(&mut self) -> bool {
        let Some(tx) = self.history.pop_undo() else {
            return false;
        };
        for op in tx.ops.iter().rev() {
            let ins_len = op.inserted.chars().count();
            let end = op.start.saturating_add(ins_len).min(self.rope.len_chars());
            let start = op.start.min(end);
            if start < end {
                self.rope.remove(start..end);
            }
            if !op.removed.is_empty() {
                self.rope.insert(start, &op.removed);
            }
        }
        self.selections = tx.before_selections;
        self.selections.clamp(self.rope.len_chars());
        true
    }

    /// Reapplies the most recently undone transaction. Returns `true` if a redo occurred.
    pub fn redo(&mut self) -> bool {
        let Some(tx) = self.history.pop_redo() else {
            return false;
        };
        for op in &tx.ops {
            let rem_len = op.removed.chars().count();
            let end = op.start.saturating_add(rem_len).min(self.rope.len_chars());
            let start = op.start.min(end);
            if start < end {
                self.rope.remove(start..end);
            }
            if !op.inserted.is_empty() {
                self.rope.insert(start, &op.inserted);
            }
        }
        self.selections = tx.after_selections;
        self.selections.clamp(self.rope.len_chars());
        true
    }

    /// Returns the full buffer content as a `String`.
    #[must_use]
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Returns line `line_idx` (including any trailing line ending) as a `String`, or `None` if out of range.
    #[must_use]
    pub fn line(&self, line_idx: usize) -> Option<String> {
        self.rope.get_line(line_idx).map(|slice| slice.to_string())
    }

    /// Returns line `line_idx` without trailing `\r` / `\n`, or `None` if out of range.
    #[must_use]
    pub fn line_without_eol(&self, line_idx: usize) -> Option<String> {
        let mut s = self.line(line_idx)?;
        while s.ends_with('\n') || s.ends_with('\r') {
            let _ = s.pop();
        }
        Some(s)
    }

    /// Returns up to `max_chars` characters of `line_idx` (excluding trailing `\r`/`\n`) without
    /// allocating the full line when a minified file has megabytes on a single line.
    ///
    /// The boolean flag is `true` if the line was truncated at `max_chars`.
    #[must_use]
    pub fn line_prefix_without_eol(&self, line_idx: usize, max_chars: usize) -> Option<(String, bool)> {
        let slice = self.rope.get_line(line_idx)?;
        let mut len = slice.len_chars();
        while len > 0 {
            match slice.get_char(len - 1) {
                Some('\n' | '\r') => len -= 1,
                _ => break,
            }
        }
        let truncated = len > max_chars;
        let take = len.min(max_chars);
        Some((slice.slice(..take).to_string(), truncated))
    }

    /// Streams every line `(line_start_byte, line_str)` directly from the Rope without cloning
    /// the entire document into a contiguous `String`. Stops early if `visitor` returns `false`.
    pub fn visit_lines(&self, mut visitor: impl FnMut(usize, &str) -> bool) {
        let mut byte_offset = 0usize;
        for line_slice in self.rope.lines() {
            let line_bytes = line_slice.len_bytes();
            let keep_going = if let Some(contiguous) = line_slice.as_str() {
                visitor(byte_offset, contiguous)
            } else {
                let owned = line_slice.to_string();
                visitor(byte_offset, &owned)
            };
            if !keep_going {
                break;
            }
            byte_offset = byte_offset.saturating_add(line_bytes);
        }
    }
}

/// Normalizes all `\r\n`, `\n`, and `\r` sequences in `text` to `target`.
#[must_use]
pub fn normalize_line_endings(text: &str, target: LineEnding) -> String {
    let sep = target.as_str();
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                out.push_str(sep);
            }
            '\n' => out.push_str(sep),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{BufferError, LineEnding, Position, Selection, TextBuffer};

    #[test]
    fn detect_and_analyze_line_endings() {
        assert_eq!(LineEnding::detect("a\r\nb\r\n"), LineEnding::CrLf);
        assert_eq!(LineEnding::detect("a\nb\n"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("a\rb\r"), LineEnding::Cr);
        assert_eq!(LineEnding::detect("single line"), LineEnding::Lf);
        assert!(LineEnding::analyze("a\r\nb\nc").is_mixed());
        assert!(!LineEnding::analyze("a\r\nb\r\nc").is_mixed());
    }

    #[test]
    fn undo_redo_and_save_point_dirty_tracking() {
        let mut buf = TextBuffer::from_text("hello");
        assert!(!buf.is_dirty());
        buf.insert(5, " world").unwrap();
        assert_eq!(buf.text(), "hello world");
        assert!(buf.is_dirty());

        assert!(buf.undo());
        assert_eq!(buf.text(), "hello");
        assert!(!buf.is_dirty());

        assert!(buf.redo());
        assert_eq!(buf.text(), "hello world");
        assert!(buf.is_dirty());

        buf.mark_saved();
        assert!(!buf.is_dirty());
        buf.remove(5, 11).unwrap();
        assert!(buf.is_dirty());
        assert!(buf.undo());
        assert!(!buf.is_dirty());
    }

    #[test]
    fn positions_and_eol_conversion() {
        let mut buf = TextBuffer::from_text("abc\r\n你好\nxyz");
        assert_eq!(buf.char_to_position(5), Ok(Position::new(1, 0)));
        assert_eq!(buf.position_to_char(Position::new(1, 2)), Ok(7));
        assert_eq!(buf.line_without_eol(1).as_deref(), Some("你好"));

        assert!(buf.convert_line_endings(LineEnding::Lf));
        assert_eq!(buf.text(), "abc\n你好\nxyz");
        assert!(buf.undo());
        assert_eq!(buf.text(), "abc\r\n你好\nxyz");
    }

    #[test]
    fn multi_cursor_merges_overlaps() {
        let mut buf = TextBuffer::from_text("0123456789");
        buf.set_primary_selection(Selection::new(2, 5));
        buf.add_selection(Selection::new(4, 7));
        assert_eq!(buf.selections().as_slice(), &[Selection::new(2, 7)]);
        assert_eq!(buf.insert(99, "x"), Err(BufferError::CharIndexOutOfBounds { index: 99, len: 10 }));
    }

    #[test]
    fn line_prefix_and_visit_lines_handle_long_lines() {
        let long_line = "a".repeat(20_000);
        let text = format!("{long_line}\nshort\n");
        let buf = TextBuffer::from_text(&text);
        let (prefix, truncated) = buf.line_prefix_without_eol(0, 128).unwrap();
        assert_eq!(prefix.len(), 128);
        assert!(truncated);
        let (short_prefix, short_trunc) = buf.line_prefix_without_eol(1, 128).unwrap();
        assert_eq!(short_prefix, "short");
        assert!(!short_trunc);

        let mut offsets = Vec::new();
        buf.visit_lines(|byte_off, line| {
            offsets.push((byte_off, line.len()));
            true
        });
        assert_eq!(offsets[0], (0, 20_001));
        assert_eq!(offsets[1], (20_001, 6));
    }

    proptest! {
        #[test]
        fn arbitrary_edits_and_full_undo_restore_original(
            initial in "\\PC{0,64}",
            ops in prop::collection::vec((0usize..80, 0usize..16, "\\PC{0,12}"), 1..25),
        ) {
            let mut buf = TextBuffer::from_text(&initial);
            let mut snapshots = vec![initial.clone()];

            for (pos_raw, del_len, insert_str) in ops {
                let len = buf.len_chars();
                let start = pos_raw % (len + 1);
                let end = (start + del_len).min(len);
                buf.replace_range(start, end, &insert_str).unwrap();
                let text = buf.text();
                if snapshots.last().is_none_or(|prev| prev != &text) {
                    snapshots.push(text);
                }
            }

            while buf.undo() {}
            prop_assert_eq!(buf.text(), initial);
            prop_assert!(!buf.is_dirty());

            while buf.redo() {}
            prop_assert_eq!(buf.text(), snapshots.last().cloned().unwrap_or_default());
        }
    }
}
