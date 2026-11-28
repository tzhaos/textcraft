//! Line-oriented and side-by-side diff engine backed by `similar`, with inline character highlights.

use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

/// Maximum single-line length eligible for inline character-level diffing (protects against minified blobs).
const MAX_INLINE_DIFF_BYTES: usize = 4_096;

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

/// One span inside a diff line indicating whether it changed relative to its paired line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineSegment {
    /// `true` when this character span was deleted or inserted within a modified line pair.
    pub emphasized: bool,
    /// UTF-8 text slice for this segment.
    pub text: String,
}

/// One aligned row in a side-by-side comparison.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideBySideRow {
    /// One-based line number on the left (old) side, if present.
    pub left_line: Option<usize>,
    /// One-based line number on the right (new) side, if present.
    pub right_line: Option<usize>,
    /// Change tag for the left cell (`None` indicates a blank alignment filler).
    pub left_tag: Option<DiffTag>,
    /// Change tag for the right cell (`None` indicates a blank alignment filler).
    pub right_tag: Option<DiffTag>,
    /// Inline character segments on the left side.
    pub left_segments: Vec<InlineSegment>,
    /// Inline character segments on the right side.
    pub right_segments: Vec<InlineSegment>,
}

/// Complete side-by-side comparison report with hunk indices for `F7`/`Shift+F7` navigation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideBySideDiff {
    /// Synchronized display rows.
    pub rows: Vec<SideBySideRow>,
    /// Starting row indices of each contiguous non-equal change hunk.
    pub hunk_rows: Vec<usize>,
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

/// Computes an aligned side-by-side diff with inline character-level emphasis and hunk indices.
#[must_use]
pub fn side_by_side_diff(old: &str, new: &str) -> SideBySideDiff {
    let linear = diff_texts(old, new);
    let mut out = SideBySideDiff {
        rows: Vec::with_capacity(linear.lines.len()),
        hunk_rows: Vec::new(),
        insertions: linear.insertions,
        deletions: linear.deletions,
        unchanged: linear.unchanged,
    };

    let mut idx = 0usize;
    let total = linear.lines.len();
    while idx < total {
        let Some(line) = linear.lines.get(idx) else {
            break;
        };
        if line.tag == DiffTag::Equal {
            let seg = vec![InlineSegment { emphasized: false, text: line.text.clone() }];
            out.rows.push(SideBySideRow {
                left_line: line.old_line,
                right_line: line.new_line,
                left_tag: Some(DiffTag::Equal),
                right_tag: Some(DiffTag::Equal),
                left_segments: seg.clone(),
                right_segments: seg,
            });
            idx += 1;
            continue;
        }

        // Collect a contiguous change hunk of deletes and inserts and pair them side by side.
        out.hunk_rows.push(out.rows.len());
        let mut deletes: Vec<&DiffLine> = Vec::new();
        let mut inserts: Vec<&DiffLine> = Vec::new();
        while let Some(item) = linear.lines.get(idx) {
            match item.tag {
                DiffTag::Delete => deletes.push(item),
                DiffTag::Insert => inserts.push(item),
                DiffTag::Equal => break,
            }
            idx += 1;
        }

        let pairs = deletes.len().max(inserts.len());
        for p in 0..pairs {
            match (deletes.get(p).copied(), inserts.get(p).copied()) {
                (Some(del), Some(ins)) => {
                    let (left_segments, right_segments) = inline_char_diff(&del.text, &ins.text);
                    out.rows.push(SideBySideRow {
                        left_line: del.old_line,
                        right_line: ins.new_line,
                        left_tag: Some(DiffTag::Delete),
                        right_tag: Some(DiffTag::Insert),
                        left_segments,
                        right_segments,
                    });
                }
                (Some(del), None) => {
                    out.rows.push(SideBySideRow {
                        left_line: del.old_line,
                        right_line: None,
                        left_tag: Some(DiffTag::Delete),
                        right_tag: None,
                        left_segments: vec![InlineSegment { emphasized: false, text: del.text.clone() }],
                        right_segments: Vec::new(),
                    });
                }
                (None, Some(ins)) => {
                    out.rows.push(SideBySideRow {
                        left_line: None,
                        right_line: ins.new_line,
                        left_tag: None,
                        right_tag: Some(DiffTag::Insert),
                        left_segments: Vec::new(),
                        right_segments: vec![InlineSegment { emphasized: false, text: ins.text.clone() }],
                    });
                }
                (None, None) => {}
            }
        }
    }

    out
}

fn inline_char_diff(left: &str, right: &str) -> (Vec<InlineSegment>, Vec<InlineSegment>) {
    if left.len() > MAX_INLINE_DIFF_BYTES || right.len() > MAX_INLINE_DIFF_BYTES {
        return (vec![InlineSegment { emphasized: false, text: left.to_owned() }], vec![InlineSegment { emphasized: false, text: right.to_owned() }]);
    }
    let diff = TextDiff::from_chars(left, right);
    let mut left_out: Vec<InlineSegment> = Vec::new();
    let mut right_out: Vec<InlineSegment> = Vec::new();

    for change in diff.iter_all_changes() {
        let slice = change.value();
        match change.tag() {
            ChangeTag::Equal => {
                push_segment(&mut left_out, false, slice);
                push_segment(&mut right_out, false, slice);
            }
            ChangeTag::Delete => push_segment(&mut left_out, true, slice),
            ChangeTag::Insert => push_segment(&mut right_out, true, slice),
        }
    }
    (left_out, right_out)
}

fn push_segment(target: &mut Vec<InlineSegment>, emphasized: bool, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = target.last_mut()
        && last.emphasized == emphasized
    {
        last.text.push_str(text);
        return;
    }
    target.push(InlineSegment { emphasized, text: text.to_owned() });
}

/// Formats a standard unified diff with `context_lines` lines of context.
#[must_use]
pub fn unified_diff(old_label: &str, new_label: &str, old: &str, new: &str, context_lines: usize) -> String {
    let diff = TextDiff::from_lines(old, new);
    diff.unified_diff().context_radius(context_lines).header(old_label, new_label).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_by_side_pairs_modifications_and_inline_segments() {
        let old = "alpha\nlet count = 10;\nremoved_line\nomega\n";
        let new = "alpha\nlet count = 20;\nomega\nadded_tail\n";
        let sbs = side_by_side_diff(old, new);

        assert_eq!(sbs.unchanged, 2);
        assert_eq!(sbs.deletions, 2);
        assert_eq!(sbs.insertions, 2);
        assert_eq!(sbs.hunk_rows, vec![1, 4]);

        let modified = &sbs.rows[1];
        assert_eq!(modified.left_tag, Some(DiffTag::Delete));
        assert_eq!(modified.right_tag, Some(DiffTag::Insert));
        assert!(modified.left_segments.iter().any(|s| s.emphasized && s.text.contains('1')));
        assert!(modified.right_segments.iter().any(|s| s.emphasized && s.text.contains('2')));
    }
}
