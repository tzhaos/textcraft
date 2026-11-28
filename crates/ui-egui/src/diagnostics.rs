//! Structured diagnostics and ring-buffered event log for closed-loop UI & Agent QA.

use std::collections::VecDeque;

use chrono::Utc;
use serde::{Deserialize, Serialize};

const MAX_LOG_ENTRIES: usize = 512;

/// Severity / category of a structured diagnostic entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogCategory {
    /// Engine command executed.
    Command,
    /// GUI interaction (click, key, shortcut, menu, tab).
    UiAction,
    /// Theme, mode or contrast change.
    Theme,
    /// Filesystem watcher or session persistence event.
    Storage,
    /// Recoverable warning or non-fatal anomaly.
    Warning,
    /// Operation error surfaced to user or automation caller.
    Error,
}

/// One timestamped structured diagnostic record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticEntry {
    /// UTC ISO-8601 timestamp.
    pub timestamp: String,
    /// Event category.
    pub category: LogCategory,
    /// Short machine-friendly event name.
    pub event: String,
    /// Detailed context message.
    pub detail: String,
}

/// Bounded in-memory diagnostic log exposed to GUI automation, MCP and crash reports.
#[derive(Clone, Debug, Default)]
pub struct DiagnosticLog {
    entries: VecDeque<DiagnosticEntry>,
}

impl DiagnosticLog {
    /// Appends a timestamped entry to the ring buffer.
    pub fn record(&mut self, category: LogCategory, event: impl Into<String>, detail: impl Into<String>) {
        if self.entries.len() >= MAX_LOG_ENTRIES {
            let _ = self.entries.pop_front();
        }
        self.entries.push_back(DiagnosticEntry { timestamp: Utc::now().to_rfc3339(), category, event: event.into(), detail: detail.into() });
    }

    /// Returns all recorded entries in chronological order.
    #[must_use]
    pub fn entries(&self) -> Vec<DiagnosticEntry> {
        self.entries.iter().cloned().collect()
    }

    /// Returns the number of recorded entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no entries have been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
