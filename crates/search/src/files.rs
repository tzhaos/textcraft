//! Fast `.gitignore`-aware directory search ("Find in Files") with multi-encoding support.

use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};
use textcraft_encoding::read_file_capped;

use crate::{SearchError, SearchOptions, compile_pattern};

/// Configuration and safety bounds for directory search.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectorySearchOptions {
    /// Pattern matching options.
    pub search: SearchOptions,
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
            max_results: 5_000,
            max_file_bytes: 16 * 1024 * 1024,
            respect_gitignore: true,
            include_hidden: false,
        }
    }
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

/// Searches files under `root` for `query`, respecting encoding auto-detection and safety bounds.
pub fn search_directory(root: &Path, query: &str, options: &DirectorySearchOptions) -> Result<DirectorySearchReport, SearchError> {
    if query.is_empty() {
        return Ok(DirectorySearchReport::default());
    }
    let re = compile_pattern(query, &options.search)?;
    let mut report = DirectorySearchReport::default();

    let mut walker = WalkBuilder::new(root);
    walker
        .git_ignore(options.respect_gitignore)
        .git_global(options.respect_gitignore)
        .git_exclude(options.respect_gitignore)
        .ignore(options.respect_gitignore)
        .hidden(!options.include_hidden);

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
            Err(textcraft_encoding::EncodingIoError::Io(_)) => continue,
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
