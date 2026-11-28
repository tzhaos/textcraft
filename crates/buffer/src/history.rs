//! Bounded transactional undo/redo history for [`crate::TextBuffer`].

use std::collections::VecDeque;

use crate::selection::SelectionSet;

/// Upper bound on retained undo transactions to prevent unbounded memory growth.
const MAX_HISTORY_LEN: usize = 10_000;

/// One atomic text replacement operation in character-offset coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditOp {
    /// Character offset where `removed` was replaced by `inserted`.
    pub start: usize,
    /// Exact text removed by this operation.
    pub removed: String,
    /// Exact text inserted by this operation.
    pub inserted: String,
}

/// A reversible transaction recorded on the undo/redo stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transaction {
    /// Ordered edit operations applied in this transaction.
    pub ops: Vec<EditOp>,
    /// Selections immediately before the transaction.
    pub before_selections: SelectionSet,
    /// Selections immediately after the transaction.
    pub after_selections: SelectionSet,
    /// Revision id prior to applying this transaction.
    pub prev_revision: u64,
    /// Revision id after applying this transaction.
    pub next_revision: u64,
}

/// Linear undo/redo history with save-point revision tracking.
#[derive(Clone, Debug)]
pub struct History {
    undo_stack: VecDeque<Transaction>,
    redo_stack: Vec<Transaction>,
    next_revision_id: u64,
    current_revision: u64,
    saved_revision: u64,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    /// Creates a fresh history at revision 0 marked as saved.
    #[must_use]
    pub fn new() -> Self {
        Self { undo_stack: VecDeque::new(), redo_stack: Vec::new(), next_revision_id: 1, current_revision: 0, saved_revision: 0 }
    }

    /// Records a new transaction and clears the redo stack.
    pub fn record(&mut self, ops: Vec<EditOp>, before_selections: SelectionSet, after_selections: SelectionSet) {
        if ops.is_empty() {
            return;
        }
        let prev_revision = self.current_revision;
        let next_revision = self.next_revision_id;
        self.next_revision_id = self.next_revision_id.saturating_add(1);
        self.current_revision = next_revision;

        if self.undo_stack.len() >= MAX_HISTORY_LEN {
            let _ = self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(Transaction { ops, before_selections, after_selections, prev_revision, next_revision });
        self.redo_stack.clear();
    }

    /// Pops the most recent transaction to undo and moves it to the redo stack.
    pub fn pop_undo(&mut self) -> Option<Transaction> {
        let tx = self.undo_stack.pop_back()?;
        self.current_revision = tx.prev_revision;
        self.redo_stack.push(tx.clone());
        Some(tx)
    }

    /// Pops the most recent undone transaction to redo and pushes it back onto the undo stack.
    pub fn pop_redo(&mut self) -> Option<Transaction> {
        let tx = self.redo_stack.pop()?;
        self.current_revision = tx.next_revision;
        if self.undo_stack.len() >= MAX_HISTORY_LEN {
            let _ = self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(tx.clone());
        Some(tx)
    }

    /// Returns `true` if an undo step is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Returns `true` if a redo step is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Marks the current revision as matching the saved state on disk.
    pub const fn mark_saved(&mut self) {
        self.saved_revision = self.current_revision;
    }

    /// Returns `true` when the current buffer revision differs from the last saved revision.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.current_revision != self.saved_revision
    }

    /// Returns the monotonic revision identifier of the buffer state.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.current_revision
    }
}
