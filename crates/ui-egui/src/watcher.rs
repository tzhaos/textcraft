//! Non-blocking filesystem watcher (`notify`) for detecting external edits to open files.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use web_time::Instant;

/// Cooldown window during which TextCraft's own saves are ignored as external modifications.
const SELF_SAVE_IGNORE_WINDOW: Duration = Duration::from_millis(1500);

/// Watches parent folders of open documents and reports external modifications.
pub struct FileWatcher {
    watcher: Option<RecommendedWatcher>,
    rx: Receiver<PathBuf>,
    watched_dirs: HashSet<PathBuf>,
    recent_self_saves: HashMap<PathBuf, Instant>,
}

impl Default for FileWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl FileWatcher {
    /// Creates a new filesystem watcher; degrades gracefully if OS watching is unavailable.
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            if let Ok(event) = res
                && matches!(event.kind, EventKind::Modify(_) | EventKind::Create(_))
            {
                for path in event.paths {
                    let _ = tx.send(path);
                }
            }
        })
        .ok();

        Self { watcher, rx, watched_dirs: HashSet::new(), recent_self_saves: HashMap::new() }
    }

    /// Ensures the parent directory of `file_path` is being watched.
    pub fn watch_file(&mut self, file_path: &Path) {
        let Some(parent) = file_path.parent() else {
            return;
        };
        let parent_buf = parent.to_path_buf();
        if self.watched_dirs.contains(&parent_buf) {
            return;
        }
        if let Some(watcher) = self.watcher.as_mut()
            && watcher.watch(&parent_buf, RecursiveMode::NonRecursive).is_ok()
        {
            let _ = self.watched_dirs.insert(parent_buf);
        }
    }

    /// Records that TextCraft itself just saved `file_path` so the resulting OS event is ignored.
    pub fn note_self_save(&mut self, file_path: &Path) {
        let key = std::fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
        let _ = self.recent_self_saves.insert(key, Instant::now());
    }

    /// Drains any externally modified paths received since the previous poll.
    pub fn drain_modified(&mut self) -> Vec<PathBuf> {
        let now = Instant::now();
        self.recent_self_saves.retain(|_, ts| now.saturating_duration_since(*ts) < SELF_SAVE_IGNORE_WINDOW);

        let mut modified = Vec::new();
        while let Ok(path) = self.rx.try_recv() {
            let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if self.recent_self_saves.contains_key(&key) {
                continue;
            }
            if !modified.contains(&key) {
                modified.push(key);
            }
        }
        modified
    }
}
