//! Linear-time text search, replace, directory search and diff engine.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod diff;
pub mod files;

use regex::{NoExpand, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::diff::{DiffLine, DiffReport, DiffTag, InlineSegment, SideBySideDiff, SideBySideRow, diff_texts, side_by_side_diff, unified_diff};
pub use crate::files::{
    DirectorySearchOptions, DirectorySearchReport, DirectorySearchSummary, DirectorySearchUpdate, FileMatch, parse_glob_patterns, search_directory,
    search_directory_parallel,
};

/// Matching interpretation mode for a search query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchMode {
    /// Exact literal substring match.
    #[default]
    Literal,
    /// Literal match after unescaping `\n`, `\r`, `\t`, `\0`, and `\\`.
    Extended,
    /// Linear-time Rust regular expression.
    Regex,
}

/// Options controlling a search or replace query.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchOptions {
    /// Query matching mode.
    pub mode: SearchMode,
    /// Match letter case exactly.
    pub case_sensitive: bool,
    /// Require word boundaries around the match.
    pub whole_word: bool,
}

/// A single byte-span match within a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchSpan {
    /// Inclusive UTF-8 byte start offset.
    pub start: usize,
    /// Exclusive UTF-8 byte end offset.
    pub end: usize,
}

/// Outcome of a bulk search-and-replace operation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceResult {
    /// Resulting text after all replacements.
    pub text: String,
    /// Number of matches replaced.
    pub replacements: usize,
}

/// Errors produced when compiling a search pattern or glob filter.
#[derive(Debug, Error)]
pub enum SearchError {
    /// The regular expression failed to compile.
    #[error("invalid regular expression: {0}")]
    InvalidRegex(#[from] regex::Error),
    /// A glob include/exclude filter failed to compile.
    #[error("invalid file glob filter: {0}")]
    InvalidGlob(String),
}

/// Unescapes extended search/replacement escape sequences (`\n`, `\r`, `\t`, `\0`, `\\`).
#[must_use]
pub fn unescape_extended(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('0') => out.push('\0'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Compiles `query` according to `options` into a linear-time [`Regex`].
pub fn compile_pattern(query: &str, options: &SearchOptions) -> Result<Regex, SearchError> {
    let base = match options.mode {
        SearchMode::Literal => regex::escape(query),
        SearchMode::Extended => regex::escape(&unescape_extended(query)),
        SearchMode::Regex => query.to_owned(),
    };
    let pattern = if options.whole_word { format!(r"\b(?:{base})\b") } else { base };
    let compiled = RegexBuilder::new(&pattern).case_insensitive(!options.case_sensitive).build()?;
    Ok(compiled)
}

/// Outcome of a bounded line-streaming search across a rope or large document.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamingSearchReport {
    /// Matched UTF-8 byte spans in document order.
    pub matches: Vec<MatchSpan>,
    /// `true` if matching stopped early because `max_matches` was reached.
    pub truncated: bool,
}

/// Returns `true` when `query` under `options` cannot match across line breaks, making
/// zero-copy line-by-line streaming search exact and allocation-free.
#[must_use]
pub fn is_single_line_query(query: &str, options: &SearchOptions) -> bool {
    match options.mode {
        SearchMode::Literal => !query.contains('\n') && !query.contains('\r'),
        SearchMode::Extended => {
            let unescaped = unescape_extended(query);
            !unescaped.contains('\n') && !unescaped.contains('\r')
        }
        SearchMode::Regex => !query.contains(r"\n") && !query.contains(r"\r") && !query.contains("(?s") && !query.contains('\n'),
    }
}

/// Streams matches across lines supplied by `stream_lines` without copying the full document.
///
/// Stops early once `max_matches` spans have been collected, setting `truncated = true`.
pub fn find_streaming_lines(
    query: &str,
    options: &SearchOptions,
    max_matches: usize,
    stream_lines: impl FnOnce(&mut dyn FnMut(usize, &str) -> bool),
) -> Result<StreamingSearchReport, SearchError> {
    if query.is_empty() || max_matches == 0 {
        return Ok(StreamingSearchReport::default());
    }
    let re = compile_pattern(query, options)?;
    let mut matches = Vec::new();
    let mut truncated = false;
    stream_lines(&mut |line_start_byte, line| {
        for hit in re.find_iter(line) {
            if matches.len() >= max_matches {
                truncated = true;
                return false;
            }
            matches.push(MatchSpan { start: line_start_byte + hit.start(), end: line_start_byte + hit.end() });
        }
        true
    });
    Ok(StreamingSearchReport { matches, truncated })
}

/// Finds all non-overlapping matches of `query` in `haystack`.
pub fn find_all(haystack: &str, query: &str, options: &SearchOptions) -> Result<Vec<MatchSpan>, SearchError> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let re = compile_pattern(query, options)?;
    Ok(re.find_iter(haystack).map(|m| MatchSpan { start: m.start(), end: m.end() }).collect())
}

/// Finds the next match at or after `from_byte`, optionally wrapping around to the start.
pub fn find_next(haystack: &str, from_byte: usize, query: &str, options: &SearchOptions, wrap: bool) -> Result<Option<MatchSpan>, SearchError> {
    let hits = find_all(haystack, query, options)?;
    if let Some(&hit) = hits.iter().find(|h| h.start >= from_byte) {
        return Ok(Some(hit));
    }
    if wrap { Ok(hits.first().copied()) } else { Ok(None) }
}

/// Finds the previous match strictly before `from_byte`, optionally wrapping around to the end.
pub fn find_prev(haystack: &str, from_byte: usize, query: &str, options: &SearchOptions, wrap: bool) -> Result<Option<MatchSpan>, SearchError> {
    let hits = find_all(haystack, query, options)?;
    if let Some(&hit) = hits.iter().rev().find(|h| h.start < from_byte) {
        return Ok(Some(hit));
    }
    if wrap { Ok(hits.last().copied()) } else { Ok(None) }
}

/// Replaces all non-overlapping matches of `query` in `haystack` with `replacement`.
pub fn replace_all(haystack: &str, query: &str, replacement: &str, options: &SearchOptions) -> Result<ReplaceResult, SearchError> {
    if query.is_empty() {
        return Ok(ReplaceResult { text: haystack.to_owned(), replacements: 0 });
    }
    let re = compile_pattern(query, options)?;
    let replacements = re.find_iter(haystack).count();
    if replacements == 0 {
        return Ok(ReplaceResult { text: haystack.to_owned(), replacements: 0 });
    }
    let text = match options.mode {
        SearchMode::Literal => re.replace_all(haystack, NoExpand(replacement)).into_owned(),
        SearchMode::Extended => {
            let expanded = unescape_extended(replacement);
            re.replace_all(haystack, NoExpand(&expanded)).into_owned()
        }
        SearchMode::Regex => re.replace_all(haystack, replacement).into_owned(),
    };
    Ok(ReplaceResult { text, replacements })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use tempfile::tempdir;

    use super::{
        DirectorySearchOptions, MatchSpan, SearchMode, SearchOptions, diff_texts, find_all, find_next, find_prev, find_streaming_lines,
        is_single_line_query, replace_all, search_directory, unified_diff,
    };

    #[test]
    fn streaming_line_search_matches_and_truncates_cleanly() {
        let lines = ["alpha craft\n", "beta\n", "gamma craft craft\n"];
        let opts = SearchOptions { mode: SearchMode::Literal, case_sensitive: true, whole_word: false };
        assert!(is_single_line_query("craft", &opts));
        assert!(!is_single_line_query("a\nb", &opts));

        let full = find_streaming_lines("craft", &opts, 10, |visit| {
            let mut off = 0;
            for line in &lines {
                if !visit(off, line) {
                    break;
                }
                off += line.len();
            }
        })
        .unwrap();
        assert!(!full.truncated);
        assert_eq!(full.matches.len(), 3);
        assert_eq!(full.matches[0], MatchSpan { start: 6, end: 11 });

        let capped = find_streaming_lines("craft", &opts, 2, |visit| {
            let mut off = 0;
            for line in &lines {
                if !visit(off, line) {
                    break;
                }
                off += line.len();
            }
        })
        .unwrap();
        assert!(capped.truncated);
        assert_eq!(capped.matches.len(), 2);
    }

    #[test]
    fn literal_extended_and_regex_replace() {
        let opts = SearchOptions { mode: SearchMode::Literal, case_sensitive: false, whole_word: true };
        let hits = find_all("craft textcraft Craft", "craft", &opts).unwrap();
        assert_eq!(hits, vec![MatchSpan { start: 0, end: 5 }, MatchSpan { start: 16, end: 21 }]);
        assert_eq!(find_next("craft textcraft Craft", 6, "craft", &opts, true).unwrap(), Some(MatchSpan { start: 16, end: 21 }));
        assert_eq!(find_prev("craft textcraft Craft", 10, "craft", &opts, true).unwrap(), Some(MatchSpan { start: 0, end: 5 }));

        let ext = SearchOptions { mode: SearchMode::Extended, case_sensitive: true, whole_word: false };
        let replaced = replace_all("a\nb\nc", r"\n", r"\r\n", &ext).unwrap();
        assert_eq!(replaced.replacements, 2);
        assert_eq!(replaced.text, "a\r\nb\r\nc");

        let rx = SearchOptions { mode: SearchMode::Regex, case_sensitive: true, whole_word: false };
        let swapped = replace_all("key=42", r"(\w+)=(\d+)", "$2:$1", &rx).unwrap();
        assert_eq!(swapped.text, "42:key");
    }

    #[test]
    fn directory_search_and_diff() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), "hello world\nTextCraft rocks\n").unwrap();
        std::fs::write(dir.path().join("bin.dat"), b"hello\x00binary").unwrap();

        let report = search_directory(dir.path(), "TextCraft", &DirectorySearchOptions::default()).unwrap();
        assert_eq!(report.files_searched, 1);
        assert_eq!(report.files_skipped_binary, 1);
        assert_eq!(report.matches.len(), 1);
        assert_eq!(report.matches[0].line_number, 2);

        let diff = diff_texts("a\nb\nc\n", "a\nB\nc\nd\n");
        assert_eq!(diff.insertions, 2);
        assert_eq!(diff.deletions, 1);
        assert!(unified_diff("old", "new", "a\nb\n", "a\nB\n", 1).contains("-b"));
    }

    proptest! {
        #[test]
        fn hostile_regex_and_text_never_panic(haystack in "\\PC{0,128}", query in "\\PC{0,32}", repl in "\\PC{0,32}") {
            let rx = SearchOptions { mode: SearchMode::Regex, case_sensitive: false, whole_word: false };
            let _ = find_all(&haystack, &query, &rx);
            let _ = replace_all(&haystack, &query, &repl, &rx);
        }
    }
}
