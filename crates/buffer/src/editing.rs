//! Multi-cursor editing transactions, Notepad++-style line operations, bracket matching and code folding.

use std::collections::BTreeSet;

use crate::history::EditOp;
use crate::{BufferError, Position, Selection, SelectionSet, TextBuffer};

const MAX_BRACKET_SCAN_CHARS: usize = 64_000;
const MAX_FOLD_SCAN_LINES: usize = 2_000;

/// Character range replacement (`start..end` → `text`) used for atomic multi-cursor transactions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiEdit {
    /// Inclusive start character offset.
    pub start: usize,
    /// Exclusive end character offset.
    pub end: usize,
    /// Replacement text.
    pub text: String,
}

impl TextBuffer {
    /// Replaces the full [`SelectionSet`], clamped to buffer bounds.
    pub fn set_selections(&mut self, mut selections: SelectionSet) {
        selections.clamp(self.len_chars());
        self.selections = selections;
    }

    /// Applies multiple non-overlapping character-range edits as one atomic undoable transaction.
    ///
    /// Edits are sorted and executed from back to front so earlier offsets remain stable; the
    /// resulting [`SelectionSet`] places a collapsed caret at the end of each inserted text.
    pub fn apply_multi_edits(&mut self, mut edits: Vec<MultiEdit>) -> Result<(), BufferError> {
        if edits.is_empty() {
            return Ok(());
        }
        let len = self.rope.len_chars();
        edits.sort_by_key(|e| (e.start, e.end));
        for edit in &edits {
            if edit.start > edit.end || edit.end > len {
                return Err(BufferError::InvalidRange { start: edit.start, end: edit.end, len });
            }
        }

        let before = self.selections.clone();

        // Compute post-edit carets in ascending order using cumulative delta.
        let mut new_selections = Vec::with_capacity(edits.len());
        let mut delta: isize = 0;
        for edit in &edits {
            let ins_chars = edit.text.chars().count();
            let rem_chars = edit.end.saturating_sub(edit.start);
            let shifted_start = (edit.start as isize).saturating_add(delta).max(0) as usize;
            let caret = shifted_start.saturating_add(ins_chars);
            new_selections.push(Selection::caret(caret));
            delta = delta.saturating_add(ins_chars as isize).saturating_sub(rem_chars as isize);
        }

        // Execute in reverse document order so earlier offsets stay valid for both apply and undo/redo.
        let mut ops = Vec::with_capacity(edits.len());
        for edit in edits.into_iter().rev() {
            let removed = self.rope.slice(edit.start..edit.end).to_string();
            if removed == edit.text {
                continue;
            }
            if edit.start < edit.end {
                self.rope.remove(edit.start..edit.end);
            }
            if !edit.text.is_empty() {
                self.rope.insert(edit.start, &edit.text);
            }
            ops.push(EditOp { start: edit.start, removed, inserted: edit.text });
        }

        if ops.is_empty() {
            return Ok(());
        }

        let primary_idx = new_selections.len().saturating_sub(1);
        self.selections = SelectionSet::from_selections(new_selections, primary_idx);
        self.selections.clamp(self.rope.len_chars());
        let after = self.selections.clone();
        self.history.record(ops, before, after);
        Ok(())
    }

    /// Inserts or replaces `text` at every active selection as one atomic undo transaction.
    pub fn edit_all_selections(&mut self, text: &str) -> Result<(), BufferError> {
        let edits: Vec<MultiEdit> =
            self.selections.as_slice().iter().map(|sel| MultiEdit { start: sel.start(), end: sel.end(), text: text.to_owned() }).collect();
        self.apply_multi_edits(edits)
    }

    /// Replaces each active selection `i` with `texts[i]` in one atomic undo transaction (column/block paste).
    ///
    /// If `texts.len()` does not match the active selection count, joins `texts` and inserts the full block at every cursor.
    pub fn edit_selections_per_cursor(&mut self, texts: &[String]) -> Result<(), BufferError> {
        let sels = self.selections.as_slice();
        if sels.len() != texts.len() {
            let joined = texts.join(self.line_ending.as_str());
            return self.edit_all_selections(&joined);
        }
        let edits: Vec<MultiEdit> =
            sels.iter().zip(texts.iter()).map(|(sel, txt)| MultiEdit { start: sel.start(), end: sel.end(), text: txt.clone() }).collect();
        self.apply_multi_edits(edits)
    }

    /// Builds a rectangular column/block [`SelectionSet`] spanning from `anchor` to `head`.
    #[must_use]
    pub fn build_column_selection(&self, anchor: Position, head: Position) -> SelectionSet {
        let max_line_idx = self.len_lines().saturating_sub(1);
        let min_line = anchor.line.min(head.line).min(max_line_idx);
        let max_line = anchor.line.max(head.line).min(max_line_idx);
        let mut selections = Vec::with_capacity(max_line - min_line + 1);
        for line in min_line..=max_line {
            let line_start = self.line_to_char(line).unwrap_or(0);
            let line_len = self.line_len_chars_without_eol(line).unwrap_or(0);
            let a_off = line_start.saturating_add(anchor.col.min(line_len));
            let h_off = line_start.saturating_add(head.col.min(line_len));
            selections.push(Selection::new(a_off, h_off));
        }
        let primary_idx = if head.line >= anchor.line { selections.len().saturating_sub(1) } else { 0 };
        SelectionSet::from_selections(selections, primary_idx)
    }

    /// Performs Backspace (`backward = true`) or Delete (`backward = false`) across every active cursor.
    pub fn delete_all_selections(&mut self, backward: bool) -> Result<(), BufferError> {
        let len = self.len_chars();
        let mut edits = Vec::new();
        for sel in self.selections.as_slice() {
            let (start, end) = if !sel.is_empty() {
                (sel.start(), sel.end())
            } else if backward && sel.head > 0 {
                (sel.head - 1, sel.head)
            } else if !backward && sel.head < len {
                (sel.head, sel.head + 1)
            } else {
                continue;
            };
            edits.push(MultiEdit { start, end, text: String::new() });
        }
        self.apply_multi_edits(edits)
    }

    /// Adds a vertical cursor one line above (`up = true`) or below (`up = false`) the primary caret.
    pub fn add_cursor_vertical(&mut self, up: bool) {
        let primary = self.selections.primary();
        let Ok(pos) = self.char_to_position(primary.head) else {
            return;
        };
        let target_line = if up { pos.line.saturating_sub(1) } else { (pos.line + 1).min(self.len_lines().saturating_sub(1)) };
        if target_line == pos.line {
            return;
        }
        if let Ok(offset) = self.position_to_char(Position::new(target_line, pos.col)) {
            self.add_selection(Selection::caret(offset));
        }
    }

    /// Selects the next occurrence of the primary selection (or word under caret if collapsed).
    pub fn select_next_occurrence(&mut self) -> bool {
        let primary = self.selections.primary();
        if primary.is_empty() {
            let (ws, we) = self.word_bounds_at(primary.head);
            if ws < we {
                self.set_primary_selection(Selection::new(ws, we));
                return true;
            }
            return false;
        }
        let Ok(needle) = self.slice(primary.start(), primary.end()) else {
            return false;
        };
        if needle.is_empty() {
            return false;
        }
        let full = self.text();
        let needle_chars = needle.chars().count();
        let search_from_byte = self.char_to_byte(primary.end()).unwrap_or(full.len());

        let found_byte = full[search_from_byte..].find(&needle).map(|rel| search_from_byte + rel).or_else(|| full[..search_from_byte].find(&needle));

        let Some(byte_pos) = found_byte else {
            return false;
        };
        let Ok(char_start) = self.byte_to_char(byte_pos) else {
            return false;
        };
        let candidate = Selection::new(char_start, char_start + needle_chars);
        if self.selections.as_slice().contains(&candidate) {
            return false;
        }
        self.add_selection(candidate);
        true
    }

    /// Selects every occurrence of the primary selection (or word under caret if collapsed).
    pub fn select_all_occurrences(&mut self) -> usize {
        let primary = self.selections.primary();
        let range = if primary.is_empty() {
            let (ws, we) = self.word_bounds_at(primary.head);
            if ws >= we {
                return 0;
            }
            (ws, we)
        } else {
            (primary.start(), primary.end())
        };
        let Ok(needle) = self.slice(range.0, range.1) else {
            return 0;
        };
        if needle.is_empty() {
            return 0;
        }
        let full = self.text();
        let needle_chars = needle.chars().count();
        let mut found = Vec::new();
        for (byte_idx, _) in full.match_indices(&needle) {
            if let Ok(char_start) = self.byte_to_char(byte_idx) {
                found.push(Selection::new(char_start, char_start + needle_chars));
            }
        }
        let count = found.len();
        if count > 0 {
            self.set_selections(SelectionSet::from_selections(found, 0));
        }
        count
    }

    /// Duplicates active selections (when non-empty) or active lines (when collapsed) as one transaction.
    pub fn duplicate_lines_or_selections(&mut self) -> Result<(), BufferError> {
        let any_non_empty = self.selections.as_slice().iter().any(|s| !s.is_empty());
        if any_non_empty {
            let mut edits = Vec::new();
            for sel in self.selections.as_slice() {
                if sel.is_empty() {
                    continue;
                }
                let text = self.slice(sel.start(), sel.end())?;
                edits.push(MultiEdit { start: sel.end(), end: sel.end(), text });
            }
            return self.apply_multi_edits(edits);
        }

        let eol = self.line_ending.as_str();
        let mut lines = BTreeSet::new();
        for sel in self.selections.as_slice() {
            if let Ok(line_idx) = self.char_to_line(sel.head) {
                let _ = lines.insert(line_idx);
            }
        }
        let mut edits = Vec::new();
        for line_idx in lines {
            let line_start = self.line_to_char(line_idx)?;
            let line_body = self.line_without_eol(line_idx).unwrap_or_default();
            let line_end_no_eol = line_start.saturating_add(line_body.chars().count());
            edits.push(MultiEdit { start: line_end_no_eol, end: line_end_no_eol, text: format!("{eol}{line_body}") });
        }
        self.apply_multi_edits(edits)
    }

    /// Moves the line range covered by the primary selection up (`up = true`) or down (`up = false`).
    pub fn move_selected_lines(&mut self, up: bool) -> bool {
        let primary = self.selections.primary();
        let Ok(start_line) = self.char_to_line(primary.start()) else {
            return false;
        };
        let Ok(mut end_line) = self.char_to_line(primary.end()) else {
            return false;
        };
        if !primary.is_empty()
            && let Ok(line_start) = self.line_to_char(end_line)
            && primary.end() == line_start
            && end_line > start_line
        {
            end_line -= 1;
        }

        let total = self.len_lines();
        if up && start_line == 0 {
            return false;
        }
        if !up && end_line + 1 >= total {
            return false;
        }

        let mut lines: Vec<String> = (0..total).map(|i| self.line_without_eol(i).unwrap_or_default()).collect();
        let eol = self.line_ending.as_str();
        let had_trailing_eol = self.text().ends_with('\n') || self.text().ends_with('\r');

        let new_start_line = if up {
            let swapped = lines.remove(start_line - 1);
            lines.insert(end_line, swapped);
            start_line - 1
        } else {
            let swapped = lines.remove(end_line + 1);
            lines.insert(start_line, swapped);
            start_line + 1
        };

        let mut rebuilt = lines.join(eol);
        if had_trailing_eol && !rebuilt.ends_with(eol) {
            rebuilt.push_str(eol);
        }
        let col = self.char_to_position(primary.head).map_or(0, |p| p.col);
        self.replace_all_text(&rebuilt);
        if let Ok(caret) = self.position_to_char(Position::new(new_start_line, col)) {
            self.set_primary_selection(Selection::caret(caret));
        }
        true
    }

    /// Deletes every line touched by any active cursor/selection as one atomic transaction.
    pub fn delete_selected_lines(&mut self) -> Result<(), BufferError> {
        let mut target_lines = BTreeSet::new();
        for sel in self.selections.as_slice() {
            let s_line = self.char_to_line(sel.start())?;
            let e_line = self.char_to_line(sel.end())?;
            for l in s_line..=e_line {
                let _ = target_lines.insert(l);
            }
        }
        let total = self.len_lines();
        let eol = self.line_ending.as_str();
        let remaining: Vec<String> = (0..total).filter(|i| !target_lines.contains(i)).map(|i| self.line_without_eol(i).unwrap_or_default()).collect();
        let first_deleted = target_lines.iter().next().copied().unwrap_or(0);
        let rebuilt = remaining.join(eol);
        self.replace_all_text(&rebuilt);
        let next_line = first_deleted.min(self.len_lines().saturating_sub(1));
        if let Ok(offset) = self.line_to_char(next_line) {
            self.set_primary_selection(Selection::caret(offset));
        }
        Ok(())
    }

    /// Sorts lines in the selected range (or all lines if selection is on a single line).
    pub fn sort_lines(&mut self, descending: bool) -> bool {
        let total = self.len_lines();
        if total <= 1 {
            return false;
        }
        let primary = self.selections.primary();
        let s_line = self.char_to_line(primary.start()).unwrap_or(0);
        let e_line = self.char_to_line(primary.end()).unwrap_or(0);
        let (from, to) = if e_line > s_line { (s_line, e_line) } else { (0, total - 1) };

        let mut all_lines: Vec<String> = (0..total).map(|i| self.line_without_eol(i).unwrap_or_default()).collect();
        let before_slice = all_lines[from..=to].to_vec();
        if descending {
            all_lines[from..=to].sort_by(|a, b| b.cmp(a));
        } else {
            all_lines[from..=to].sort();
        }
        if all_lines[from..=to] == before_slice {
            return false;
        }
        let rebuilt = all_lines.join(self.line_ending.as_str());
        self.replace_all_text(&rebuilt);
        true
    }

    /// Trims trailing spaces and tabs from every line, returning how many lines changed.
    pub fn trim_trailing_whitespace(&mut self) -> usize {
        let total = self.len_lines();
        let mut changed = 0usize;
        let mut out = Vec::with_capacity(total);
        for i in 0..total {
            let line = self.line_without_eol(i).unwrap_or_default();
            let trimmed = line.trim_end_matches([' ', '\t']);
            if trimmed.len() != line.len() {
                changed += 1;
            }
            out.push(trimmed.to_owned());
        }
        if changed > 0 {
            let had_trailing = self.text().ends_with('\n') || self.text().ends_with('\r');
            let eol = self.line_ending.as_str();
            let mut rebuilt = out.join(eol);
            if had_trailing && !rebuilt.ends_with(eol) {
                rebuilt.push_str(eol);
            }
            self.replace_all_text(&rebuilt);
        }
        changed
    }

    /// Removes empty or whitespace-only lines, returning how many lines were removed.
    pub fn remove_empty_lines(&mut self) -> usize {
        let total = self.len_lines();
        let mut kept = Vec::with_capacity(total);
        let mut removed = 0usize;
        for i in 0..total {
            let line = self.line_without_eol(i).unwrap_or_default();
            if line.trim().is_empty() {
                removed += 1;
            } else {
                kept.push(line);
            }
        }
        if removed > 0 {
            self.replace_all_text(&kept.join(self.line_ending.as_str()));
        }
        removed
    }

    /// Transforms selected text (or word under caret) to uppercase or lowercase.
    pub fn transform_case(&mut self, uppercase: bool) -> Result<bool, BufferError> {
        let mut edits = Vec::new();
        for sel in self.selections.as_slice() {
            let (start, end) = if sel.is_empty() { self.word_bounds_at(sel.head) } else { (sel.start(), sel.end()) };
            if start >= end {
                continue;
            }
            let slice = self.slice(start, end)?;
            let next = if uppercase { slice.to_uppercase() } else { slice.to_lowercase() };
            if next != slice {
                edits.push(MultiEdit { start, end, text: next });
            }
        }
        if edits.is_empty() {
            return Ok(false);
        }
        self.apply_multi_edits(edits)?;
        Ok(true)
    }

    /// Toggles line comment prefix `prefix` (e.g. `"//"`, `"#"`) on every line covered by active selections.
    pub fn toggle_line_comment(&mut self, prefix: &str) -> Result<(), BufferError> {
        if prefix.is_empty() {
            return Ok(());
        }
        let mut lines = BTreeSet::new();
        for sel in self.selections.as_slice() {
            let s = self.char_to_line(sel.start())?;
            let e = self.char_to_line(sel.end())?;
            for l in s..=e {
                let _ = lines.insert(l);
            }
        }
        let all_commented = lines.iter().all(|&l| {
            let body = self.line_without_eol(l).unwrap_or_default();
            body.trim().is_empty() || body.trim_start().starts_with(prefix)
        });
        let prefix_with_space = format!("{prefix} ");
        let mut edits = Vec::new();
        for line_idx in lines {
            let body = self.line_without_eol(line_idx).unwrap_or_default();
            if body.trim().is_empty() {
                continue;
            }
            let line_start = self.line_to_char(line_idx)?;
            let leading_ws: usize = body.chars().take_while(|c| *c == ' ' || *c == '\t').count();
            let trimmed_start = body.trim_start();
            if all_commented {
                let remove_len = if trimmed_start.starts_with(&prefix_with_space) {
                    prefix_with_space.chars().count()
                } else if trimmed_start.starts_with(prefix) {
                    prefix.chars().count()
                } else {
                    0
                };
                if remove_len > 0 {
                    edits.push(MultiEdit { start: line_start + leading_ws, end: line_start + leading_ws + remove_len, text: String::new() });
                }
            } else {
                edits.push(MultiEdit { start: line_start + leading_ws, end: line_start + leading_ws, text: prefix_with_space.clone() });
            }
        }
        self.apply_multi_edits(edits)
    }

    /// Indents (`outdent == false`) or outdents (`outdent == true`) every line covered by active
    /// selections as a single atomic undoable transaction.
    pub fn indent_selected_lines(&mut self, tab_width: usize, expand_tabs: bool, outdent: bool) -> Result<(), BufferError> {
        let width = tab_width.max(1);
        let mut lines = BTreeSet::new();
        for sel in self.selections.as_slice() {
            let start_line = self.char_to_line(sel.start())?;
            let mut end_line = self.char_to_line(sel.end())?;
            if !sel.is_empty()
                && end_line > start_line
                && let Ok(end_line_start) = self.line_to_char(end_line)
                && sel.end() == end_line_start
            {
                end_line -= 1;
            }
            for l in start_line..=end_line {
                let _ = lines.insert(l);
            }
        }
        let multi_line = lines.len() > 1;
        let indent_str = if expand_tabs { " ".repeat(width) } else { "\t".to_owned() };
        let mut edits = Vec::new();
        for line_idx in lines {
            let line_start = self.line_to_char(line_idx)?;
            let body = self.line_without_eol(line_idx).unwrap_or_default();
            if outdent {
                if body.starts_with('\t') {
                    edits.push(MultiEdit { start: line_start, end: line_start + 1, text: String::new() });
                } else {
                    let spaces = body.chars().take_while(|c| *c == ' ').count().min(width);
                    if spaces > 0 {
                        edits.push(MultiEdit { start: line_start, end: line_start + spaces, text: String::new() });
                    }
                }
            } else if !multi_line || !body.is_empty() {
                edits.push(MultiEdit { start: line_start, end: line_start, text: indent_str.clone() });
            }
        }
        self.apply_multi_edits(edits)
    }

    /// Returns `(start_char, end_char)` bounds of the identifier/word at `char_offset`.
    #[must_use]
    pub fn word_bounds_at(&self, char_offset: usize) -> (usize, usize) {
        let Ok(pos) = self.char_to_position(char_offset) else {
            return (char_offset, char_offset);
        };
        let Ok(line_start) = self.line_to_char(pos.line) else {
            return (char_offset, char_offset);
        };
        let line = self.line_without_eol(pos.line).unwrap_or_default();
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            return (line_start, line_start);
        }
        let col = pos.col.min(chars.len().saturating_sub(1));
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        if !is_word(chars[col]) {
            return (line_start + col, line_start + col);
        }
        let mut start = col;
        while start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        let mut end = col + 1;
        while end < chars.len() && is_word(chars[end]) {
            end += 1;
        }
        (line_start + start, line_start + end)
    }

    /// Returns the character at `char_idx`, if in bounds.
    #[must_use]
    pub fn char_at(&self, char_idx: usize) -> Option<char> {
        self.rope.get_char(char_idx)
    }
}

/// Finds the matching bracket pair `(`↔`)`, `[`↔`]`, `{`↔`}` adjacent to `caret_char`.
///
/// Scans up to 64,000 characters in the matching direction so huge files remain frame-budget safe.
#[must_use]
pub fn find_matching_bracket(buffer: &TextBuffer, caret_char: usize) -> Option<(usize, usize)> {
    let candidates = [Some(caret_char), caret_char.checked_sub(1)];
    for pos in candidates.into_iter().flatten() {
        let ch = buffer.char_at(pos)?;
        let (target, forward) = match ch {
            '(' => (')', true),
            '[' => (']', true),
            '{' => ('}', true),
            ')' => ('(', false),
            ']' => ('[', false),
            '}' => ('{', false),
            _ => continue,
        };
        let mut depth = 1usize;
        if forward {
            let max_idx = buffer.len_chars().min(pos.saturating_add(MAX_BRACKET_SCAN_CHARS));
            for i in (pos + 1)..max_idx {
                if let Some(c) = buffer.char_at(i) {
                    if c == ch {
                        depth += 1;
                    } else if c == target {
                        depth -= 1;
                        if depth == 0 {
                            return Some((pos, i));
                        }
                    }
                }
            }
        } else {
            let min_idx = pos.saturating_sub(MAX_BRACKET_SCAN_CHARS);
            let mut i = pos;
            while i > min_idx {
                i -= 1;
                if let Some(c) = buffer.char_at(i) {
                    if c == ch {
                        depth += 1;
                    } else if c == target {
                        depth -= 1;
                        if depth == 0 {
                            return Some((pos, i));
                        }
                    }
                }
            }
        }
    }
    None
}

fn line_indent_width(line: &str) -> usize {
    let mut width = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => width += 1,
            '\t' => width += 4,
            _ => break,
        }
    }
    width
}

/// Computes the inclusive ending line of a foldable indentation/brace block starting at `start_line`.
///
/// Returns `Some(end_line)` with `end_line > start_line` when `start_line` begins a foldable block.
#[must_use]
pub fn fold_range_at(buffer: &TextBuffer, start_line: usize) -> Option<usize> {
    let total = buffer.len_lines();
    if start_line + 1 >= total {
        return None;
    }
    let header = buffer.line_without_eol(start_line)?;
    if header.trim().is_empty() {
        return None;
    }
    let base_indent = line_indent_width(&header);
    let scan_end = total.min(start_line.saturating_add(MAX_FOLD_SCAN_LINES));

    // Find the first non-blank line after `start_line`.
    let mut first_body = None;
    for line_idx in (start_line + 1)..scan_end {
        let body = buffer.line_without_eol(line_idx).unwrap_or_default();
        if !body.trim().is_empty() {
            if line_indent_width(&body) > base_indent {
                first_body = Some(line_idx);
            }
            break;
        }
    }
    let first_body = first_body?;

    let mut last_folded = first_body;
    for line_idx in (first_body + 1)..scan_end {
        let body = buffer.line_without_eol(line_idx).unwrap_or_default();
        let trimmed = body.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = line_indent_width(&body);
        if indent > base_indent {
            last_folded = line_idx;
        } else {
            // Include a matching closing brace/bracket line at `base_indent` (e.g., `}` or `},`).
            if indent == base_indent && trimmed.starts_with(['}', ']', ')']) {
                last_folded = line_idx;
            }
            break;
        }
    }

    (last_folded > start_line).then_some(last_folded)
}

#[cfg(test)]
mod tests {
    use super::{find_matching_bracket, fold_range_at};
    use crate::{Selection, TextBuffer};

    #[test]
    fn multi_cursor_edit_and_atomic_undo_redo() {
        let mut buf = TextBuffer::from_text("alpha\nbeta\ngamma");
        buf.set_primary_selection(Selection::caret(0));
        buf.add_selection(Selection::caret(6));
        buf.add_selection(Selection::caret(11));

        buf.edit_all_selections("- ").unwrap();
        assert_eq!(buf.text(), "- alpha\n- beta\n- gamma");
        assert_eq!(buf.selections().len(), 3);

        assert!(buf.undo());
        assert_eq!(buf.text(), "alpha\nbeta\ngamma");
        assert!(buf.redo());
        assert_eq!(buf.text(), "- alpha\n- beta\n- gamma");
    }

    #[test]
    fn duplicate_move_sort_trim_and_comment_lines() {
        let mut buf = TextBuffer::from_text("b  \n\na\t\nc");
        assert_eq!(buf.trim_trailing_whitespace(), 2);
        assert_eq!(buf.text(), "b\n\na\nc");
        assert_eq!(buf.remove_empty_lines(), 1);
        assert_eq!(buf.text(), "b\na\nc");
        assert!(buf.sort_lines(false));
        assert_eq!(buf.text(), "a\nb\nc");

        buf.set_primary_selection(Selection::caret(0));
        buf.duplicate_lines_or_selections().unwrap();
        assert_eq!(buf.text(), "a\na\nb\nc");

        buf.set_primary_selection(Selection::caret(2));
        assert!(buf.move_selected_lines(false));
        assert_eq!(buf.text(), "a\nb\na\nc");

        buf.set_primary_selection(Selection::new(0, 3));
        buf.toggle_line_comment("//").unwrap();
        assert_eq!(buf.text(), "// a\n// b\na\nc");
        buf.toggle_line_comment("//").unwrap();
        assert_eq!(buf.text(), "a\nb\na\nc");
    }

    #[test]
    fn bracket_matching_and_folding_work() {
        let code = "fn demo() {\n    let x = (1 + (2 * 3));\n    println!(\"{x}\");\n}\nlet after = 1;\n";
        let buf = TextBuffer::from_text(code);
        let open_brace = code.find('{').unwrap();
        let close_brace = code.rfind('}').unwrap();
        assert_eq!(find_matching_bracket(&buf, open_brace), Some((open_brace, close_brace)));
        assert_eq!(find_matching_bracket(&buf, close_brace), Some((close_brace, open_brace)));
        assert_eq!(fold_range_at(&buf, 0), Some(3));
        assert_eq!(fold_range_at(&buf, 1), None);
    }

    #[test]
    fn column_selection_and_block_paste_are_atomic() {
        let mut buf = TextBuffer::from_text("aa11xx\nbb22yy\ncc\ndd44ww");
        let block = buf.build_column_selection(crate::Position::new(0, 2), crate::Position::new(3, 4));
        assert_eq!(block.len(), 4);
        buf.set_selections(block);

        let lines: Vec<String> = buf.selections().as_slice().iter().map(|s| buf.slice(s.start(), s.end()).unwrap_or_default()).collect();
        assert_eq!(lines, vec!["11", "22", "", "44"]);

        buf.edit_selections_per_cursor(&["A".to_owned(), "B".to_owned(), "C".to_owned(), "D".to_owned()]).unwrap();
        assert_eq!(buf.text(), "aaAxx\nbbByy\nccC\nddDww");
        assert!(buf.undo());
        assert_eq!(buf.text(), "aa11xx\nbb22yy\ncc\ndd44ww");
    }

    #[test]
    fn indent_and_outdent_lines_are_atomic_and_preserve_undo() {
        let mut buf = TextBuffer::from_text("alpha\nbeta\ngamma");
        buf.set_primary_selection(Selection::new(0, 10));
        assert!(buf.indent_selected_lines(2, true, false).is_ok());
        assert_eq!(buf.text(), "  alpha\n  beta\ngamma");
        buf.set_primary_selection(Selection::new(0, 14));
        assert!(buf.indent_selected_lines(2, true, true).is_ok());
        assert_eq!(buf.text(), "alpha\nbeta\ngamma");
        assert!(buf.undo());
        assert_eq!(buf.text(), "  alpha\n  beta\ngamma");
    }
}
