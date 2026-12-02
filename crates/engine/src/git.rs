//! Pure-Rust Git workspace discovery, branch resolution, line-level gutter diffing,
//! hunk revert calculation, and optional background blame parsing.
//!
//! Discovering `.git` roots, reading `.git/HEAD` branch names, and recomputing live
//! line diffs + hunks on every keystroke run 100% in-process in pure Rust with zero
//! external subprocess overhead.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use similar::{ChangeTag, TextDiff};

/// Resolved repository paths for a file living inside a Git working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitRepoPaths {
    /// Working tree root directory containing `.git`.
    pub work_root: PathBuf,
    /// Actual Git metadata directory (handles both standard `.git/` and worktree `gitdir:` files).
    pub git_dir: PathBuf,
    /// POSIX-style path of the target file relative to `work_root` (e.g. `"crates/engine/src/lib.rs"`).
    pub rel_posix: String,
}

/// Visual status for one zero-based line in the editor's Git gutter lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitLineMark {
    /// Line newly inserted compared to `HEAD`.
    Added,
    /// Line modified compared to `HEAD`.
    Modified,
    /// One or more lines were deleted immediately before/at this line.
    DeletedBefore,
}

/// One contiguous diff hunk between `HEAD` and the current editor buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHunk {
    /// Zero-based starting line in the current buffer.
    pub new_start: usize,
    /// Number of lines in the current buffer belonging to this hunk (`0` for pure deletion).
    pub new_len: usize,
    /// Zero-based starting line in `HEAD`.
    pub old_start: usize,
    /// Original `HEAD` lines (without trailing newlines) for Inline Peek & Revert.
    pub old_lines: Vec<String>,
    /// Current buffer lines (without trailing newlines) for Inline Peek display.
    pub new_lines: Vec<String>,
}

impl GitHunk {
    /// Returns `true` if the zero-based `line` lies inside (or anchors) this hunk.
    #[must_use]
    pub const fn contains_line(&self, line: usize) -> bool {
        if self.new_len == 0 {
            line == self.new_start || (self.new_start > 0 && line + 1 == self.new_start)
        } else {
            line >= self.new_start && line < self.new_start + self.new_len
        }
    }

    /// Computes `(start_char, end_char, replacement)` in `current_text` to revert ONLY this hunk
    /// back to its `HEAD` content in one atomic undoable transaction.
    #[must_use]
    pub fn revert_char_range(&self, current_text: &str) -> (usize, usize, String) {
        let eol = if current_text.contains("\r\n") { "\r\n" } else { "\n" };
        let line_starts = compute_line_char_starts(current_text);
        let total_chars = current_text.chars().count();
        let line_count = line_starts.len();

        let start_line = self.new_start.min(line_count);
        let end_line = (self.new_start + self.new_len).min(line_count);

        let start_char = line_starts.get(start_line).copied().unwrap_or(total_chars);
        let end_char = line_starts.get(end_line).copied().unwrap_or(total_chars);

        let mut replacement = String::new();
        for (idx, line) in self.old_lines.iter().enumerate() {
            replacement.push_str(line);
            let is_last_of_file = end_line >= line_count && !current_text.ends_with('\n');
            if idx + 1 < self.old_lines.len() || !is_last_of_file || end_line < line_count {
                replacement.push_str(eol);
            }
        }
        (start_char, end_char, replacement)
    }
}

/// Complete line-level Git diff snapshot computed in memory for an open buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitFileDiff {
    /// Map of zero-based line index → gutter bar mark.
    pub marks: BTreeMap<usize, GitLineMark>,
    /// Ordered list of contiguous hunks for Inline Hunk Peek and hunk navigation.
    pub hunks: Vec<GitHunk>,
    /// Total added lines across all hunks.
    pub added_count: usize,
    /// Total deleted lines across all hunks.
    pub deleted_count: usize,
}

impl GitFileDiff {
    /// Looks up the first hunk covering zero-based `line`.
    #[must_use]
    pub fn hunk_at_line(&self, line: usize) -> Option<(usize, &GitHunk)> {
        self.hunks.iter().enumerate().find(|(_, h)| h.contains_line(line))
    }
}

/// Parsed single-line Git blame metadata for subtle ghost end-of-line annotation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitLineBlame {
    /// Short 7-char commit hash (or `"0000000"` for uncommitted local edits).
    pub short_sha: String,
    /// Commit author display name.
    pub author: String,
    /// Compact relative age string (e.g. `"2h ago"`, `"3d ago"`, `"Uncommitted"`).
    pub age: String,
    /// Commit subject line.
    pub summary: String,
}

impl GitLineBlame {
    /// Formats a restrained one-line ghost annotation matching TextCraft's v2.0 design spec.
    #[must_use]
    pub fn format_inline(&self) -> String {
        if self.short_sha.starts_with("0000000") {
            return "You · Uncommitted changes".to_owned();
        }
        if self.summary.is_empty() {
            format!("{} · {}", self.author, self.age)
        } else {
            let trimmed: String = self.summary.chars().take(52).collect();
            format!("{} · {} · {trimmed}", self.author, self.age)
        }
    }
}

/// Cached repository baseline loaded off the UI thread for one file path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHeadBaseline {
    /// Resolved branch name (e.g. `"main"`) or detached short SHA.
    pub branch: String,
    /// Canonical `HEAD` text of the file (`None` if untracked / new file).
    pub head_text: Option<String>,
    /// Optional per-line blame metadata indexed by zero-based line.
    pub blame: Vec<Option<GitLineBlame>>,
}

fn compute_line_char_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    let mut char_pos = 0usize;
    for ch in text.chars() {
        char_pos += 1;
        if ch == '\n' {
            starts.push(char_pos);
        }
    }
    starts
}

/// Walks upward from `file_path` to locate the enclosing `.git` repository (pure Rust, zero spawns).
#[must_use]
pub fn find_git_root(file_path: &Path) -> Option<GitRepoPaths> {
    let canonical_start = file_path.parent()?;
    let mut cur = canonical_start.to_path_buf();
    loop {
        let dot_git = cur.join(".git");
        if dot_git.is_dir() {
            let rel = file_path.strip_prefix(&cur).ok()?;
            let rel_posix = rel.to_string_lossy().replace('\\', "/");
            return Some(GitRepoPaths { work_root: cur, git_dir: dot_git, rel_posix });
        }
        if dot_git.is_file()
            && let Ok(content) = fs::read_to_string(&dot_git)
            && let Some(rest) = content.trim().strip_prefix("gitdir:")
        {
            let raw = PathBuf::from(rest.trim());
            let git_dir = if raw.is_absolute() { raw } else { cur.join(raw) };
            let rel = file_path.strip_prefix(&cur).ok()?;
            let rel_posix = rel.to_string_lossy().replace('\\', "/");
            return Some(GitRepoPaths { work_root: cur, git_dir, rel_posix });
        }
        if !cur.pop() {
            return None;
        }
    }
}

/// Reads `.git/HEAD` directly in pure Rust to return the active branch name or short detached SHA.
#[must_use]
pub fn read_head_branch(git_dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    parse_head_contents(&raw)
}

/// Parses raw `.git/HEAD` text into a clean branch label.
#[must_use]
pub fn parse_head_contents(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(ref_path) = trimmed.strip_prefix("ref:") {
        let r = ref_path.trim();
        let branch = r.strip_prefix("refs/heads/").unwrap_or(r);
        return Some(branch.to_owned());
    }
    let short: String = trimmed.chars().take(7).collect();
    if short.is_empty() { None } else { Some(short) }
}

/// Computes exact line-level gutter marks and contiguous diff hunks between `head_text` and `current_text`.
#[must_use]
pub fn compute_git_diff(head_text: &str, current_text: &str) -> GitFileDiff {
    if head_text == current_text {
        return GitFileDiff::default();
    }
    let norm_old = head_text.replace("\r\n", "\n");
    let norm_new = current_text.replace("\r\n", "\n");
    let diff = TextDiff::from_lines(&norm_old, &norm_new);

    let mut out = GitFileDiff::default();
    let mut old_line = 0usize;
    let mut new_line = 0usize;

    let mut cur_old: Vec<String> = Vec::new();
    let mut cur_new: Vec<String> = Vec::new();
    let mut hunk_old_start = 0usize;
    let mut hunk_new_start = 0usize;
    let mut in_hunk = false;

    let flush_hunk = |out: &mut GitFileDiff,
                      in_hunk: &mut bool,
                      hunk_old_start: usize,
                      hunk_new_start: usize,
                      cur_old: &mut Vec<String>,
                      cur_new: &mut Vec<String>| {
        if !*in_hunk {
            return;
        }
        *in_hunk = false;
        let old_len = cur_old.len();
        let new_len = cur_new.len();
        out.deleted_count += old_len;
        out.added_count += new_len;

        if new_len == 0 && old_len > 0 {
            out.marks.entry(hunk_new_start).or_insert(GitLineMark::DeletedBefore);
        } else if old_len == 0 && new_len > 0 {
            for l in hunk_new_start..(hunk_new_start + new_len) {
                out.marks.insert(l, GitLineMark::Added);
            }
        } else {
            let mod_count = old_len.min(new_len);
            for l in hunk_new_start..(hunk_new_start + mod_count) {
                out.marks.insert(l, GitLineMark::Modified);
            }
            for l in (hunk_new_start + mod_count)..(hunk_new_start + new_len) {
                out.marks.insert(l, GitLineMark::Added);
            }
        }

        out.hunks.push(GitHunk {
            new_start: hunk_new_start,
            new_len,
            old_start: hunk_old_start,
            old_lines: std::mem::take(cur_old),
            new_lines: std::mem::take(cur_new),
        });
    };

    for change in diff.iter_all_changes() {
        let text = change.value().trim_end_matches('\n').to_owned();
        match change.tag() {
            ChangeTag::Equal => {
                flush_hunk(&mut out, &mut in_hunk, hunk_old_start, hunk_new_start, &mut cur_old, &mut cur_new);
                old_line += 1;
                new_line += 1;
            }
            ChangeTag::Delete => {
                if !in_hunk {
                    in_hunk = true;
                    hunk_old_start = old_line;
                    hunk_new_start = new_line;
                }
                cur_old.push(text);
                old_line += 1;
            }
            ChangeTag::Insert => {
                if !in_hunk {
                    in_hunk = true;
                    hunk_old_start = old_line;
                    hunk_new_start = new_line;
                }
                cur_new.push(text);
                new_line += 1;
            }
        }
    }
    flush_hunk(&mut out, &mut in_hunk, hunk_old_start, hunk_new_start, &mut cur_old, &mut cur_new);
    out
}

/// Loads the repository branch, `HEAD` file blob, and optional porcelain blame for `file_path`.
/// Designed to run on a background worker thread so UI frames never block on I/O.
#[must_use]
pub fn load_git_head_baseline(file_path: &Path, include_blame: bool) -> Option<GitHeadBaseline> {
    let repo = find_git_root(file_path)?;
    let branch = read_head_branch(&repo.git_dir).unwrap_or_else(|| "HEAD".to_owned());

    // Fetch HEAD blob via git if available; gracefully returns None for untracked files or no git binary.
    let spec = format!("HEAD:{}", repo.rel_posix);
    let head_text = run_git_hidden(&repo.work_root, &["show", &spec]);

    let blame = if include_blame && head_text.is_some() {
        run_git_hidden(&repo.work_root, &["blame", "--line-porcelain", "--", &repo.rel_posix])
            .map(|raw| parse_porcelain_blame(&raw, current_unix_secs()))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    Some(GitHeadBaseline { branch, head_text, blame })
}

fn current_unix_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn run_git_hidden(cwd: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn format_relative_age(commit_unix: i64, now_unix: i64) -> String {
    if commit_unix <= 0 || now_unix <= commit_unix {
        return "just now".to_owned();
    }
    let diff = now_unix - commit_unix;
    if diff < 60 {
        "just now".to_owned()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86_400 {
        format!("{}h ago", diff / 3600)
    } else if diff < 86_400 * 30 {
        format!("{}d ago", diff / 86_400)
    } else if diff < 86_400 * 365 {
        format!("{}mo ago", diff / (86_400 * 30))
    } else {
        format!("{}y ago", diff / (86_400 * 365))
    }
}

/// Parses `git blame --line-porcelain` output into per-line [`GitLineBlame`] records.
#[must_use]
pub fn parse_porcelain_blame(raw: &str, now_unix: i64) -> Vec<Option<GitLineBlame>> {
    let mut result = Vec::new();
    let mut sha = String::new();
    let mut author = String::new();
    let mut author_time: i64 = 0;
    let mut summary = String::new();

    for line in raw.lines() {
        if line.starts_with('\t') {
            let short_sha: String = sha.chars().take(7).collect();
            let age = if short_sha.starts_with("0000000") { "Uncommitted".to_owned() } else { format_relative_age(author_time, now_unix) };
            result.push(Some(GitLineBlame {
                short_sha,
                author: if author.is_empty() { "Unknown".to_owned() } else { author.clone() },
                age,
                summary: summary.clone(),
            }));
            sha.clear();
            author.clear();
            author_time = 0;
            summary.clear();
            continue;
        }
        if sha.is_empty() {
            if let Some(first) = line.split_whitespace().next()
                && first.len() >= 7
                && first.bytes().all(|b| b.is_ascii_hexdigit())
            {
                sha = first.to_owned();
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("author ") {
            author = rest.trim().to_owned();
        } else if let Some(rest) = line.strip_prefix("author-time ") {
            author_time = rest.trim().parse::<i64>().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("summary ") {
            summary = rest.trim().to_owned();
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_head_branch_and_detached_sha() {
        assert_eq!(parse_head_contents("ref: refs/heads/main\n").as_deref(), Some("main"));
        assert_eq!(parse_head_contents("ref: refs/heads/feat/v2-git\r\n").as_deref(), Some("feat/v2-git"));
        assert_eq!(parse_head_contents("a1b2c3d4e5f67890").as_deref(), Some("a1b2c3d"));
        assert_eq!(parse_head_contents("   "), None);
    }

    #[test]
    fn computes_git_diff_marks_and_reverts_hunk_cleanly() {
        let head = "line1\nlet alpha = 0.22;\nline3\nline4\n";
        let cur = "line1\nlet clamped = dt;\nlet alpha = exp();\nline3\nline4\n";
        let diff = compute_git_diff(head, cur);
        assert_eq!(diff.added_count, 2);
        assert_eq!(diff.deleted_count, 1);
        assert_eq!(diff.marks.get(&1), Some(&GitLineMark::Modified));
        assert_eq!(diff.marks.get(&2), Some(&GitLineMark::Added));
        assert_eq!(diff.hunks.len(), 1);

        let (start, end, repl) = diff.hunks[0].revert_char_range(cur);
        let chars: Vec<char> = cur.chars().collect();
        let mut rebuilt: String = chars[..start].iter().collect();
        rebuilt.push_str(&repl);
        rebuilt.extend(&chars[end..]);
        assert_eq!(rebuilt, head);
    }

    #[test]
    fn parses_porcelain_blame_entries() {
        let sample =
            "a1b2c3d4e5f6789012345678901234567890abcd 1 1 1\nauthor tzhaos\nauthor-time 1700000000\nsummary perf: smooth tab slide\n\tfn main() {}\n";
        let blame = parse_porcelain_blame(sample, 1_700_007_200);
        assert_eq!(blame.len(), 1);
        let item = blame[0].as_ref().unwrap();
        assert_eq!(item.author, "tzhaos");
        assert_eq!(item.age, "2h ago");
        assert_eq!(item.summary, "perf: smooth tab slide");
        assert!(item.format_inline().contains("tzhaos · 2h ago · perf: smooth tab slide"));
    }
}
