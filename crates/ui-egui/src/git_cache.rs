//! Non-blocking background Git baseline & revision-cached line-diff manager for `TextCraftApp`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use textcraft_engine::DocumentId;
use textcraft_engine::git::{GitFileDiff, GitHeadBaseline, GitLineBlame, compute_git_diff, load_git_head_baseline};

struct CachedGitDoc {
    path: PathBuf,
    include_blame: bool,
    baseline: Option<GitHeadBaseline>,
    diff_revision: u64,
    diff: GitFileDiff,
}

type GitBaselineReq = (DocumentId, PathBuf, bool, egui::Context);
type GitBaselineReply = (DocumentId, PathBuf, bool, Option<GitHeadBaseline>);

/// Non-blocking per-document Git metadata cache (0 ms UI-thread I/O, revision-memoized diffs).
#[derive(Default)]
pub struct GitWorkspaceCache {
    docs: HashMap<DocumentId, CachedGitDoc>,
    in_flight: HashSet<(DocumentId, PathBuf, bool)>,
    req_tx: Option<Sender<GitBaselineReq>>,
    resp_rx: Option<Receiver<GitBaselineReply>>,
}

impl GitWorkspaceCache {
    /// Polls completed background Git baseline loads without blocking the UI thread.
    pub fn poll(&mut self) {
        let Some(rx) = self.resp_rx.as_ref() else { return };
        let mut ready = Vec::new();
        while let Ok(item) = rx.try_recv() {
            ready.push(item);
        }
        for (doc_id, path, include_blame, baseline) in ready {
            self.in_flight.remove(&(doc_id, path.clone(), include_blame));
            self.docs.insert(doc_id, CachedGitDoc { path, include_blame, baseline, diff_revision: u64::MAX, diff: GitFileDiff::default() });
        }
    }

    /// Invalidates cached baseline for `doc_id` (e.g. after Save or external disk reload).
    pub fn invalidate(&mut self, doc_id: DocumentId) {
        self.docs.remove(&doc_id);
    }

    /// Ensures a background load is scheduled if `path` or `include_blame` is not yet cached.
    pub fn ensure_loaded(&mut self, ctx: &egui::Context, doc_id: DocumentId, path: &Path, include_blame: bool) {
        if let Some(existing) = self.docs.get(&doc_id)
            && existing.path == path
            && (!include_blame || existing.include_blame)
        {
            return;
        }
        let key = (doc_id, path.to_path_buf(), include_blame);
        if self.in_flight.contains(&key) {
            return;
        }
        if self.req_tx.is_none() {
            let (tx, rx) = mpsc::channel::<(DocumentId, PathBuf, bool, egui::Context)>();
            let (rtx, rrx) = mpsc::channel::<(DocumentId, PathBuf, bool, Option<GitHeadBaseline>)>();
            let spawned = std::thread::Builder::new().name("textcraft-git".to_owned()).spawn(move || {
                while let Ok((id, p, blame, repaint_ctx)) = rx.recv() {
                    let base = load_git_head_baseline(&p, blame);
                    if rtx.send((id, p, blame, base)).is_err() {
                        break;
                    }
                    repaint_ctx.request_repaint();
                }
            });
            if spawned.is_ok() {
                self.req_tx = Some(tx);
                self.resp_rx = Some(rrx);
            }
        }
        if let Some(tx) = self.req_tx.as_ref()
            && tx.send((doc_id, path.to_path_buf(), include_blame, ctx.clone())).is_ok()
        {
            self.in_flight.insert(key);
        }
    }

    /// Recomputes `GitFileDiff` only when `revision` changes; returns `None` outside Git repos.
    pub fn diff_for(&mut self, doc_id: DocumentId, revision: u64, current_text: impl FnOnce() -> String) -> Option<&GitFileDiff> {
        let entry = self.docs.get_mut(&doc_id)?;
        let baseline = entry.baseline.as_ref()?;
        let head_text = baseline.head_text.as_deref()?;
        if entry.diff_revision != revision {
            let cur = current_text();
            entry.diff = compute_git_diff(head_text, &cur);
            entry.diff_revision = revision;
        }
        Some(&entry.diff)
    }

    /// Returns cached `(branch_name, added_count, deleted_count)` for the Status Bar chip.
    #[must_use]
    pub fn branch_summary(&self, doc_id: DocumentId) -> Option<(&str, usize, usize)> {
        let entry = self.docs.get(&doc_id)?;
        let baseline = entry.baseline.as_ref()?;
        Some((baseline.branch.as_str(), entry.diff.added_count, entry.diff.deleted_count))
    }

    /// Returns cached per-line blame slice (empty when unavailable or disabled).
    #[must_use]
    pub fn blame_for(&self, doc_id: DocumentId) -> &[Option<GitLineBlame>] {
        self.docs.get(&doc_id).and_then(|e| e.baseline.as_ref()).map_or(&[], |b| b.blame.as_slice())
    }
}
