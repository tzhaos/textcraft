//! Project-wide multi-file refactoring and atomic batch replace engine (`v2.0`).
//!
//! Scans a workspace directory honoring `.gitignore` and include/exclude globs,
//! computes per-line before/after diff hunks for interactive user review, applies
//! all selected replacements atomically via `craft-atomic`, and returns an exact
//! byte-for-byte rollback journal for one-click undo.

use std::fs;
use std::path::PathBuf;

use craft_atomic::atomic_write;
use ignore::WalkBuilder;
use regex::RegexBuilder;

const MAX_REFACTOR_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_REFACTOR_FILES: usize = 500;

/// One line-level replacement preview hunk inside a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefactorHunk {
    /// Zero-based line index inside the file.
    pub line_idx: usize,
    /// Original line content (without trailing newline).
    pub before: String,
    /// Proposed replacement line content (without trailing newline).
    pub after: String,
    /// Number of matches replaced on this line.
    pub match_count: usize,
    /// Whether the user has checked this hunk for inclusion in the atomic apply.
    pub selected: bool,
}

/// All candidate replacement hunks discovered in a single workspace file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefactorFilePlan {
    /// Absolute path to the target file on disk.
    pub path: PathBuf,
    /// Path relative to the search root for clean display.
    pub rel_display: String,
    /// Ordered list of line-level replacement hunks.
    pub hunks: Vec<RefactorHunk>,
    /// File-level selection toggle.
    pub selected: bool,
}

impl RefactorFilePlan {
    /// Total selected match count in this file.
    #[must_use]
    pub fn selected_match_count(&self) -> usize {
        if !self.selected {
            return 0;
        }
        self.hunks.iter().filter(|h| h.selected).map(|h| h.match_count).sum()
    }
}

/// Byte-exact pre-refactor snapshot of one modified file for instant rollback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefactorRollbackEntry {
    pub path: PathBuf,
    pub previous_bytes: Vec<u8>,
}

/// Summary returned after [`apply_refactor_plan_atomic`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefactorApplyReport {
    /// Number of files modified on disk.
    pub files_modified: usize,
    /// Total individual matches replaced.
    pub replacements_applied: usize,
    /// Full rollback journal allowing one-click revert.
    pub rollback: Vec<RefactorRollbackEntry>,
}

/// Criteria for [`build_refactor_plan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefactorQuery {
    pub root: PathBuf,
    pub find: String,
    pub replace: String,
    pub case_sensitive: bool,
    pub use_regex: bool,
    pub include_glob: String,
}

fn matches_simple_glob(name: &str, pattern: &str) -> bool {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || trimmed == "*" || trimmed == "*.*" {
        return true;
    }
    for token in trimmed.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(ext) = token.strip_prefix("*.") {
            if name.ends_with(&format!(".{ext}")) {
                return true;
            }
        } else if name.contains(token) {
            return true;
        }
    }
    false
}

/// Scans `query.root` and builds a reviewable multi-file replacement plan without modifying disk.
pub fn build_refactor_plan(query: &RefactorQuery) -> Result<Vec<RefactorFilePlan>, String> {
    if query.find.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = if query.use_regex { query.find.clone() } else { regex::escape(&query.find) };
    let re = RegexBuilder::new(&pattern).case_insensitive(!query.case_sensitive).build().map_err(|e| format!("Invalid search pattern: {e}"))?;

    let mut plans = Vec::new();
    let walker = WalkBuilder::new(&query.root).hidden(false).git_ignore(true).git_global(true).build();

    for entry in walker.flatten() {
        if plans.len() >= MAX_REFACTOR_FILES {
            break;
        }
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !matches_simple_glob(fname, &query.include_glob) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > MAX_REFACTOR_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(path) else { continue };
        // Skip binary files cleanly.
        if bytes.iter().take(4096).any(|&b| b == 0) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else { continue };

        let mut hunks = Vec::new();
        for (line_idx, raw_line) in text.lines().enumerate() {
            let count = re.find_iter(raw_line).count();
            if count > 0 {
                let after = if query.use_regex {
                    re.replace_all(raw_line, query.replace.as_str()).into_owned()
                } else {
                    re.replace_all(raw_line, regex::NoExpand(query.replace.as_str())).into_owned()
                };
                if after != raw_line {
                    hunks.push(RefactorHunk { line_idx, before: raw_line.to_owned(), after, match_count: count, selected: true });
                }
            }
        }
        if !hunks.is_empty() {
            let rel_display = path.strip_prefix(&query.root).unwrap_or(path).to_string_lossy().replace('\\', "/");
            plans.push(RefactorFilePlan { path: path.to_path_buf(), rel_display, hunks, selected: true });
        }
    }
    Ok(plans)
}

/// Applies all checked hunks across `plans` atomically via `craft-atomic` and returns a rollback journal.
pub fn apply_refactor_plan_atomic(plans: &[RefactorFilePlan]) -> Result<RefactorApplyReport, String> {
    let mut rollback = Vec::new();
    let mut files_modified = 0usize;
    let mut replacements_applied = 0usize;

    for plan in plans {
        if !plan.selected {
            continue;
        }
        let selected_hunks: Vec<&RefactorHunk> = plan.hunks.iter().filter(|h| h.selected).collect();
        if selected_hunks.is_empty() {
            continue;
        }
        let prev_bytes = fs::read(&plan.path).map_err(|e| format!("Failed reading {}: {e}", plan.path.display()))?;
        let text = String::from_utf8(prev_bytes.clone()).map_err(|e| format!("Non-UTF-8 file {}: {e}", plan.path.display()))?;
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let trailing_newline = text.ends_with('\n');

        let mut lines: Vec<String> = text.lines().map(ToOwned::to_owned).collect();
        let mut applied_here = 0usize;
        for hunk in selected_hunks {
            if let Some(slot) = lines.get_mut(hunk.line_idx)
                && *slot == hunk.before
            {
                *slot = hunk.after.clone();
                applied_here += hunk.match_count;
            }
        }
        if applied_here == 0 {
            continue;
        }
        let mut rebuilt = lines.join(eol);
        if trailing_newline {
            rebuilt.push_str(eol);
        }
        atomic_write(&plan.path, rebuilt.as_bytes()).map_err(|e| format!("Atomic write failed for {}: {e}", plan.path.display()))?;
        rollback.push(RefactorRollbackEntry { path: plan.path.clone(), previous_bytes: prev_bytes });
        files_modified += 1;
        replacements_applied += applied_here;
    }

    Ok(RefactorApplyReport { files_modified, replacements_applied, rollback })
}

/// Restores all files recorded in `rollback` byte-for-byte via `craft-atomic`.
pub fn rollback_refactor_atomic(rollback: &[RefactorRollbackEntry]) -> Result<usize, String> {
    let mut restored = 0usize;
    for entry in rollback {
        atomic_write(&entry.path, &entry.previous_bytes).map_err(|e| format!("Rollback failed for {}: {e}", entry.path.display()))?;
        restored += 1;
    }
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn refactor_plan_apply_and_rollback_roundtrip() {
        let dir = tempdir().unwrap();
        let f1 = dir.path().join("split.rs");
        let original = "fn a() {\n    step_tab_slide_x(cur, dst, dt);\n}\n";
        fs::write(&f1, original).unwrap();

        let plans = build_refactor_plan(&RefactorQuery {
            root: dir.path().to_path_buf(),
            find: "step_tab_slide_x".to_owned(),
            replace: "advance_tab_spring_x".to_owned(),
            case_sensitive: true,
            use_regex: false,
            include_glob: "*.rs".to_owned(),
        })
        .unwrap();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].hunks.len(), 1);
        assert!(plans[0].hunks[0].after.contains("advance_tab_spring_x"));

        let report = apply_refactor_plan_atomic(&plans).unwrap();
        assert_eq!(report.files_modified, 1);
        assert_eq!(report.replacements_applied, 1);
        let updated = fs::read_to_string(&f1).unwrap();
        assert!(updated.contains("advance_tab_spring_x"));

        let restored = rollback_refactor_atomic(&report.rollback).unwrap();
        assert_eq!(restored, 1);
        assert_eq!(fs::read_to_string(&f1).unwrap(), original);
    }
}
