//! Cursor positions and multi-cursor selection primitives.

use serde::{Deserialize, Serialize};

/// Zero-based line and character-column coordinate inside a [`crate::TextBuffer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Position {
    /// Zero-based line index.
    pub line: usize,
    /// Zero-based Unicode scalar (`char`) column within `line`.
    pub col: usize,
}

impl Position {
    /// Creates a new zero-based position.
    #[must_use]
    pub const fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

/// A single directional selection defined by `anchor` and `head` character offsets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Selection {
    /// Stationary end of the selection (in `char` offsets).
    pub anchor: usize,
    /// Moving caret end of the selection (in `char` offsets).
    pub head: usize,
}

impl Selection {
    /// Creates a collapsed caret selection at `offset`.
    #[must_use]
    pub const fn caret(offset: usize) -> Self {
        Self { anchor: offset, head: offset }
    }

    /// Creates a selection from `anchor` to `head`.
    #[must_use]
    pub const fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    /// Inclusive start character offset.
    #[must_use]
    pub const fn start(self) -> usize {
        if self.anchor <= self.head { self.anchor } else { self.head }
    }

    /// Exclusive end character offset.
    #[must_use]
    pub const fn end(self) -> usize {
        if self.anchor >= self.head { self.anchor } else { self.head }
    }

    /// Returns `true` if the selection has zero length (a plain caret).
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.anchor == self.head
    }

    /// Number of selected characters.
    #[must_use]
    pub const fn len(self) -> usize {
        self.end().saturating_sub(self.start())
    }

    /// Clamps both endpoints to `0..=max_char`.
    #[must_use]
    pub fn clamp(self, max_char: usize) -> Self {
        Self { anchor: self.anchor.min(max_char), head: self.head.min(max_char) }
    }
}

/// An ordered, non-empty set of selections supporting single- and multi-cursor editing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionSet {
    selections: Vec<Selection>,
    primary: usize,
}

impl Default for SelectionSet {
    fn default() -> Self {
        Self::single(Selection::caret(0))
    }
}

impl SelectionSet {
    /// Creates a selection set with one selection.
    #[must_use]
    pub fn single(selection: Selection) -> Self {
        Self { selections: vec![selection], primary: 0 }
    }

    /// Creates a selection set from a non-empty list of selections, normalizing order and overlaps.
    #[must_use]
    pub fn from_selections(selections: Vec<Selection>, primary: usize) -> Self {
        let mut set = Self { selections, primary };
        set.normalize();
        set
    }

    /// Returns the number of active cursors/selections.
    #[must_use]
    pub fn len(&self) -> usize {
        self.selections.len()
    }

    /// Returns `true` when there are no selections (never true for a normalized set).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.selections.is_empty()
    }

    /// Returns `true` when multiple cursors/selections are active.
    #[must_use]
    pub fn is_multi(&self) -> bool {
        self.selections.len() > 1
    }

    /// Returns all selections in document order.
    #[must_use]
    pub fn as_slice(&self) -> &[Selection] {
        &self.selections
    }

    /// Returns the primary selection.
    #[must_use]
    pub fn primary(&self) -> Selection {
        self.selections.get(self.primary).copied().unwrap_or_default()
    }

    /// Replaces all selections with a single selection.
    pub fn set_primary(&mut self, selection: Selection) {
        self.selections.clear();
        self.selections.push(selection);
        self.primary = 0;
    }

    /// Adds a cursor or selection, keeping the set sorted and merging overlapping ranges.
    pub fn add(&mut self, selection: Selection) {
        self.selections.push(selection);
        self.primary = self.selections.len().saturating_sub(1);
        self.normalize();
    }

    /// Collapses multi-cursor state back to the primary selection.
    pub fn collapse_to_primary(&mut self) {
        let primary = self.primary();
        self.set_primary(primary);
    }

    /// Clamps every selection to `0..=max_char` and normalizes overlaps.
    pub fn clamp(&mut self, max_char: usize) {
        for sel in &mut self.selections {
            *sel = sel.clamp(max_char);
        }
        self.normalize();
    }

    fn normalize(&mut self) {
        if self.selections.is_empty() {
            self.selections.push(Selection::caret(0));
            self.primary = 0;
            return;
        }
        let primary_sel = self.primary();
        self.selections.sort_by_key(|s| (s.start(), s.end()));

        let mut merged: Vec<Selection> = Vec::with_capacity(self.selections.len());
        for sel in &self.selections {
            if let Some(last) = merged.last_mut() {
                let overlaps = if last.is_empty() && sel.is_empty() {
                    last.start() == sel.start()
                } else {
                    sel.start() < last.end() || (sel.start() == last.end() && (sel.is_empty() || last.is_empty()))
                };
                if overlaps {
                    let new_start = last.start().min(sel.start());
                    let new_end = last.end().max(sel.end());
                    *last = if last.anchor <= last.head { Selection::new(new_start, new_end) } else { Selection::new(new_end, new_start) };
                    continue;
                }
            }
            merged.push(*sel);
        }

        self.primary = merged
            .iter()
            .position(|s| s.start() <= primary_sel.head && primary_sel.head <= s.end())
            .unwrap_or_else(|| merged.len().saturating_sub(1));
        self.selections = merged;
    }
}
