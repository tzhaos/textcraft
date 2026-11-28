//! Line-oriented diff engine backed by `similar`.

use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

/// Kind of change represented by a [`DiffLine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffTag {
    /// Line is identical in both inputs.
    Equal,
    /// Line exists only in the old input.
    Delete,
    /// Line exists only in the new input.
    Insert,
}

/// One line in a computed diff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    /// Change classification.
    pub tag: DiffTag,
    /// One-based line number in the old text, if present.
    pub old_line: Option<usize>,
    /// One-based line number in the new text, if present.
    pub new_line: Option<usize>,
    /// Line text without trailing newline.
    pub text: String,
}

/// Structured line-by-line comparison between two texts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffReport {
    /// Ordered diff lines.
    pub lines: Vec<DiffLine>,
    /// Total inserted lines.
    pub insertions: usize,
    /// Total deleted lines.
    pub deletions: usize,
    /// Total unchanged lines.
    pub unchanged: usize,
}

/// Computes a structured line diff between `old` and `new`.
#[must_use]
pub fn diff_texts(old: &str, new: &str) -> DiffReport {
    let diff = TextDiff::from_lines(old, new);
    let mut report = DiffReport::default();

    for change in diff.iter_all_changes() {
        let tag = match change.tag() {
            ChangeTag::Equal => {
                report.unchanged += 1;
                DiffTag::Equal
            }
            ChangeTag::Delete => {
                report.deletions += 1;
                DiffTag::Delete
            }
            ChangeTag::Insert => {
                report.insertions += 1;
                DiffTag::Insert
            }
        };
        let mut text = change.value().to_owned();
        while text.ends_with('\n') || text.ends_with('\r') {
            let _ = text.pop();
        }
        report.lines.push(DiffLine { tag, old_line: change.old_index().map(|i| i + 1), new_line: change.new_index().map(|i| i + 1), text });
    }

    report
}

/// Formats a standard unified diff with `context_lines` lines of context.
#[must_use]
pub fn unified_diff(old_label: &str, new_label: &str, old: &str, new: &str, context_lines: usize) -> String {
    let diff = TextDiff::from_lines(old, new);
    diff.unified_diff().context_radius(context_lines).header(old_label, new_label).to_string()
}
