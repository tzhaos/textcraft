//! Fast `.gitignore`-aware multi-threaded directory search ("Find in Files") with glob filters
//! and multi-encoding support.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ignore::overrides::OverrideBuilder;
use ignore::{WalkBuilder, WalkState};
use serde::{Deserialize, Serialize};
use textcraft_encoding::read_file_capped;

use crate::{SearchError, SearchOptions, compile_pattern};

/// Configuration and safety bounds for directory search.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectorySearchOptions {
    /// Pattern matching options.
    pub search: SearchOptions,
    /// Optional include/exclude glob filters (e.g. `["*.rs", "!target/**"]`).
    #[serde(default)]
    pub globs: Vec<String>,
    /// Maximum number of matches returned before truncating.
    pub max_results: usize,
    /// Maximum single-file size in bytes (larger files are skipped).
    pub max_file_bytes: u64,
    /// Respect `.gitignore` / `.ignore` rules.
    pub respect_gitignore: bool,
    /// Include hidden files and directories.
    pub include_hidden: bool,
}

impl Default for DirectorySearchOptions {
    fn default() -> Self {
        Self {
            search: SearchOptions::default(),
            globs: Vec::new(),
            max_results: 5_000,
            max_file_bytes: 16 * 1024 * 1024,
            respect_gitignore: true,
            include_hidden: false,
        }
    }
}

/// Parses a comma- or semicolon-separated glob filter string (e.g. `"*.rs, *.toml, !target/**"`).
#[must_use]
pub fn parse_glob_patterns(input: &str) -> Vec<String> {
    input.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

/// One matching occurrence inside a file on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMatch {
    /// Path to the matched file.
    pub path: PathBuf,
    /// One-based line number.
    pub line_number: usize,
    /// One-based Unicode character column of the match start.
    pub column: usize,
    /// Matched text snippet.
    pub matched_text: String,
    /// Trimmed single-line context around the match.
    pub line_text: String,
}

/// Completion counters emitted when a parallel directory search finishes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectorySearchSummary {
    /// Number of text files scanned.
    pub files_searched: usize,
    /// Number of files skipped because they appeared binary.
    pub files_skipped_binary: usize,
    /// Number of files skipped because they exceeded `max_file_bytes`.
    pub files_skipped_large: usize,
    /// `true` if `max_results` was reached before scanning every file.
    pub truncated: bool,
    /// `true` if the caller cancelled the search before completion.
    pub cancelled: bool,
}

/// Streaming update sent by [`search_directory_parallel`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectorySearchUpdate {
    /// A batch of matches discovered in one scanned file.
    Matches(Vec<FileMatch>),
    /// Final statistics once all worker threads complete.
    Finished(DirectorySearchSummary),
}

/// Summary and results of [`search_directory`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectorySearchReport {
    /// Matching occurrences in walk order.
    pub matches: Vec<FileMatch>,
    /// Number of text files scanned.
    pub files_searched: usize,
    /// Number of files skipped because they appeared binary.
    pub files_skipped_binary: usize,
    /// Number of files skipped because they exceeded `max_file_bytes`.
    pub files_skipped_large: usize,
    /// `true` if `max_results` was reached before scanning every file.
    pub truncated: bool,
}

fn build_walker(root: &Path, options: &DirectorySearchOptions) -> Result<WalkBuilder, SearchError> {
    let mut walker = WalkBuilder::new(root);
    walker
        .git_ignore(options.respect_gitignore)
        .git_global(options.respect_gitignore)
        .git_exclude(options.respect_gitignore)
        .ignore(options.respect_gitignore)
        .hidden(!options.include_hidden);

    if !options.globs.is_empty() {
        let mut overrides = OverrideBuilder::new(root);
        for glob in &options.globs {
            let trimmed = glob.trim();
            if !trimmed.is_empty() {
                overrides.add(trimmed).map_err(|e| SearchError::InvalidGlob(e.to_string()))?;
            }
        }
        let built = overrides.build().map_err(|e| SearchError::InvalidGlob(e.to_string()))?;
        walker.overrides(built);
    }
    Ok(walker)
}

/// Searches files under `root` in parallel across CPU cores, streaming batches to `on_update`.
pub fn search_directory_parallel(
    root: &Path,
    query: &str,
    options: &DirectorySearchOptions,
    cancel: &AtomicBool,
    on_update: &(dyn Fn(DirectorySearchUpdate) + Send + Sync),
) -> Result<(), SearchError> {
    if query.is_empty() {
        on_update(DirectorySearchUpdate::Finished(DirectorySearchSummary::default()));
        return Ok(());
    }
    let re = compile_pattern(query, &options.search)?;
    let walker = build_walker(root, options)?;

    let files_searched = AtomicUsize::new(0);
    let files_skipped_binary = AtomicUsize::new(0);
    let files_skipped_large = AtomicUsize::new(0);
    let total_matches = AtomicUsize::new(0);
    let truncated = AtomicBool::new(false);
    let max_results = options.max_results;
    let max_file_bytes = options.max_file_bytes;

    let files_searched_ref = &files_searched;
    let files_skipped_binary_ref = &files_skipped_binary;
    let files_skipped_large_ref = &files_skipped_large;
    let total_matches_ref = &total_matches;
    let truncated_ref = &truncated;

    walker.build_parallel().run(|| {
        let re = re.clone();
        Box::new(move |entry_res| {
            if cancel.load(Ordering::Relaxed) || truncated_ref.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            let Ok(entry) = entry_res else {
                return WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                return WalkState::Continue;
            }
            let path = entry.path();
            let decoded = match read_file_capped(path, max_file_bytes) {
                Ok(decoded) => decoded,
                Err(textcraft_encoding::EncodingIoError::FileTooLarge { .. }) => {
                    files_skipped_large_ref.fetch_add(1, Ordering::Relaxed);
                    return WalkState::Continue;
                }
                Err(textcraft_encoding::EncodingIoError::Io(_) | textcraft_encoding::EncodingIoError::Cancelled) => return WalkState::Continue,
            };
            if decoded.is_binary {
                files_skipped_binary_ref.fetch_add(1, Ordering::Relaxed);
                return WalkState::Continue;
            }
            files_searched_ref.fetch_add(1, Ordering::Relaxed);

            let mut file_hits = Vec::new();
            for (line_idx, raw_line) in decoded.text.lines().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return WalkState::Quit;
                }
                for m in re.find_iter(raw_line) {
                    let prev = total_matches_ref.fetch_add(1, Ordering::Relaxed);
                    if prev >= max_results {
                        truncated_ref.store(true, Ordering::Relaxed);
                        if !file_hits.is_empty() {
                            on_update(DirectorySearchUpdate::Matches(file_hits));
                        }
                        return WalkState::Quit;
                    }
                    let prefix = raw_line.get(..m.start()).unwrap_or_default();
                    let column = prefix.chars().count() + 1;
                    file_hits.push(FileMatch {
                        path: path.to_path_buf(),
                        line_number: line_idx + 1,
                        column,
                        matched_text: m.as_str().to_owned(),
                        line_text: raw_line.chars().take(240).collect(),
                    });
                }
            }
            if !file_hits.is_empty() {
                on_update(DirectorySearchUpdate::Matches(file_hits));
            }
            WalkState::Continue
        })
    });

    on_update(DirectorySearchUpdate::Finished(DirectorySearchSummary {
        files_searched: files_searched.load(Ordering::Relaxed),
        files_skipped_binary: files_skipped_binary.load(Ordering::Relaxed),
        files_skipped_large: files_skipped_large.load(Ordering::Relaxed),
        truncated: truncated.load(Ordering::Relaxed),
        cancelled: cancel.load(Ordering::Relaxed),
    }));
    Ok(())
}

/// Searches files under `root` for `query`, respecting glob filters, encoding auto-detection, and safety bounds.
pub fn search_directory(root: &Path, query: &str, options: &DirectorySearchOptions) -> Result<DirectorySearchReport, SearchError> {
    if query.is_empty() {
        return Ok(DirectorySearchReport::default());
    }
    let re = compile_pattern(query, &options.search)?;
    let mut report = DirectorySearchReport::default();
    let walker = build_walker(root, options)?;

    for entry in walker.build().flatten() {
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let path = entry.path();
        let decoded = match read_file_capped(path, options.max_file_bytes) {
            Ok(decoded) => decoded,
            Err(textcraft_encoding::EncodingIoError::FileTooLarge { .. }) => {
                report.files_skipped_large += 1;
                continue;
            }
            Err(textcraft_encoding::EncodingIoError::Io(_) | textcraft_encoding::EncodingIoError::Cancelled) => continue,
        };
        if decoded.is_binary {
            report.files_skipped_binary += 1;
            continue;
        }
        report.files_searched += 1;

        for (line_idx, raw_line) in decoded.text.lines().enumerate() {
            for m in re.find_iter(raw_line) {
                if report.matches.len() >= options.max_results {
                    report.truncated = true;
                    return Ok(report);
                }
                let prefix = raw_line.get(..m.start()).unwrap_or_default();
                let column = prefix.chars().count() + 1;
                report.matches.push(FileMatch {
                    path: path.to_path_buf(),
                    line_number: line_idx + 1,
                    column,
                    matched_text: m.as_str().to_owned(),
                    line_text: raw_line.chars().take(240).collect(),
                });
            }
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn parallel_search_respects_globs_and_cancellation() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("keep.rs"), "fn needle_hit() {}\n").expect("write rs");
        std::fs::write(dir.path().join("skip.txt"), "needle_hit in txt\n").expect("write txt");
        std::fs::create_dir_all(dir.path().join("ignored_dir")).expect("mkdir");
        std::fs::write(dir.path().join("ignored_dir/drop.rs"), "fn needle_hit() {}\n").expect("write drop");

        let opts = DirectorySearchOptions { globs: parse_glob_patterns("*.rs, !ignored_dir/**"), ..DirectorySearchOptions::default() };
        let collected = Mutex::new(Vec::new());
        let summary = Mutex::new(None);
        let cancel = AtomicBool::new(false);

        search_directory_parallel(dir.path(), "needle_hit", &opts, &cancel, &|update| match update {
            DirectorySearchUpdate::Matches(mut batch) => {
                if let Ok(mut guard) = collected.lock() {
                    guard.append(&mut batch);
                }
            }
            DirectorySearchUpdate::Finished(sum) => {
                if let Ok(mut guard) = summary.lock() {
                    *guard = Some(sum);
                }
            }
        })
        .expect("parallel search");

        let hits = collected.lock().expect("lock");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("keep.rs"));
        let sum = summary.lock().expect("lock").expect("summary");
        assert_eq!(sum.files_searched, 1);
        assert!(!sum.cancelled);
    }
}
