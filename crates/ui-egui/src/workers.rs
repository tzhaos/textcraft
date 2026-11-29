//! Parallel background worker pool for TextCraft:
//!
//! Offloads heavy file loading (>2 MiB), large-document search (>1 MiB), Diff computation (>256 KiB),
//! and PDF export off the UI thread using `O(1)` Arc-cloned `Rope` snapshots, generation tokens,
//! cancellation atomics, and live [`NotificationCenter`] progress cards.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use egui::Context;
use ropey::Rope;
use textcraft_buffer::TextBuffer;
use textcraft_encoding::{EncodingIoError, TextEncoding};
use textcraft_engine::pdf_export::{PdfExportOptions, export_text_to_pdf_file};
use textcraft_engine::{DocumentId, EngineError, load_buffer_streaming_with_progress};
use textcraft_search::{MatchSpan, SearchOptions, find_all, find_streaming_lines, is_single_line_query};

use crate::diff_view::DiffSession;
use crate::i18n::{tr, tr_fmt};
use crate::notifications::{NotificationAction, NotificationActionId, NotificationCenter, NotificationSpec, NotificationTone};

/// Files above `2 MiB` open asynchronously with streaming progress in [`NotificationCenter`].
pub const ASYNC_OPEN_THRESHOLD_BYTES: u64 = 2 * 1024 * 1024;
/// Documents above `1 MiB` run incremental search asynchronously on a worker thread.
pub const ASYNC_SEARCH_THRESHOLD_BYTES: usize = 1024 * 1024;
/// Diff inputs whose combined size exceeds `256 KiB` run off the UI thread.
pub const ASYNC_DIFF_THRESHOLD_BYTES: usize = 256 * 1024;

const OPEN_NOTIF_KEY: &str = "textcraft_async_open";
const PDF_NOTIF_KEY: &str = "textcraft_async_pdf";
const DIFF_NOTIF_KEY: &str = "textcraft_async_diff";

/// Completed background file load ready to insert into [`textcraft_engine::Engine`].
pub struct LoadedFileResult {
    /// Source file path.
    pub path: PathBuf,
    /// Stream-decoded Rope buffer.
    pub buffer: TextBuffer,
    /// Detected text encoding.
    pub encoding: TextEncoding,
    /// Whether the file was detected as binary.
    pub is_binary: bool,
}

/// Completed background document search result tagged with its generation & document identity.
pub struct AsyncSearchResult {
    /// Monotonic generation matching the latest issued search request.
    pub generation: u64,
    /// Target document identifier.
    pub doc_id: DocumentId,
    /// Buffer revision at the moment the search started.
    pub revision: u64,
    /// Outcome (`Ok((matches, truncated))` or pattern compile error).
    pub outcome: Result<(Vec<MatchSpan>, bool), String>,
}

/// Events drained from [`BackgroundWorkers::poll`] each frame.
#[derive(Default)]
pub struct WorkerPollEvents {
    /// Finished streaming file opens.
    pub loaded_files: Vec<LoadedFileResult>,
    /// Latest matching search result (older generations already discarded).
    pub search_result: Option<AsyncSearchResult>,
    /// Finished diff session ready to display.
    pub diff_session: Option<DiffSession>,
    /// Optional status-bar note update.
    pub status_note: Option<String>,
}

enum OpenWorkerMsg {
    Progress { done: u64, total: u64 },
    Done(LoadedFileResult),
    Cancelled,
    Failed(String),
}

enum PdfWorkerMsg {
    Done { path: PathBuf, pages: usize },
    Failed(String),
}

enum DiffWorkerMsg {
    Done(DiffSession),
}

/// Parameters bundled for [`BackgroundWorkers::spawn_search`].
pub struct AsyncSearchRequest {
    /// Target document identifier.
    pub doc_id: DocumentId,
    /// Active buffer revision when the search was issued.
    pub revision: u64,
    /// `O(1)` Arc-cloned Rope snapshot.
    pub rope: Rope,
    /// Query pattern text.
    pub query: String,
    /// Matching options.
    pub options: SearchOptions,
    /// UI match highlight cap.
    pub max_matches: usize,
    /// Optional `(start_byte, end_byte)` selection restriction.
    pub selection_scope: Option<(usize, usize)>,
}

/// Owns all active non-blocking background workers and their cancellation/generation state.
#[derive(Default)]
pub struct BackgroundWorkers {
    open_rx: Option<Receiver<OpenWorkerMsg>>,
    open_cancel: Option<Arc<AtomicBool>>,
    open_label: String,

    search_gen: Arc<AtomicU64>,
    search_rx: Option<Receiver<AsyncSearchResult>>,

    pdf_rx: Option<Receiver<PdfWorkerMsg>>,
    diff_rx: Option<Receiver<DiffWorkerMsg>>,
}

impl BackgroundWorkers {
    /// Starts streaming-decoding `path` on a background thread with live progress notifications.
    pub fn spawn_open_file(&mut self, ctx: &Context, path: PathBuf, notifications: &mut NotificationCenter) {
        self.cancel_open();
        let file_name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        self.open_label = file_name.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();

        notifications.upsert(
            NotificationSpec::new(
                NotificationTone::Progress,
                tr_fmt("Opening {name}", &[("name", &file_name)]),
                tr("Streaming file in 256 KiB chunks…"),
            )
            .with_key(OPEN_NOTIF_KEY)
            .with_progress(Some(0.0), tr("Reading…"))
            .with_actions(vec![NotificationAction::secondary(tr("Cancel"), NotificationActionId::CancelBackgroundTask)]),
        );

        let _ = thread::Builder::new().name(String::from("textcraft-async-open")).spawn(move || {
            let mut last_pct: i32 = -1;
            let res = load_buffer_streaming_with_progress(&path, None, &mut |done, total| {
                if worker_cancel.load(Ordering::Relaxed) {
                    return false;
                }
                let pct = done.saturating_mul(100).checked_div(total).unwrap_or(0) as i32;
                if pct != last_pct {
                    last_pct = pct;
                    let _ = tx.send(OpenWorkerMsg::Progress { done, total });
                    worker_ctx.request_repaint();
                }
                true
            });
            match res {
                Ok((buffer, meta)) => {
                    let _ = tx.send(OpenWorkerMsg::Done(LoadedFileResult { path, buffer, encoding: meta.encoding, is_binary: meta.is_binary }));
                }
                Err(EngineError::Io(EncodingIoError::Cancelled)) => {
                    let _ = tx.send(OpenWorkerMsg::Cancelled);
                }
                Err(err) => {
                    let _ = tx.send(OpenWorkerMsg::Failed(err.to_string()));
                }
            }
            worker_ctx.request_repaint();
        });

        self.open_rx = Some(rx);
        self.open_cancel = Some(cancel);
    }

    /// Cancels an active background file open if running.
    pub fn cancel_open(&mut self) {
        if let Some(flag) = self.open_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    /// Spawns a generational, lock-free background document search over an `O(1)` Arc-cloned [`Rope`].
    pub fn spawn_search(&mut self, ctx: &Context, req: AsyncSearchRequest) {
        let AsyncSearchRequest { doc_id, revision, rope, query, options, max_matches, selection_scope } = req;
        let generation = self.search_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let shared_gen = Arc::clone(&self.search_gen);
        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();

        let _ = thread::Builder::new().name(String::from("textcraft-async-search")).spawn(move || {
            if shared_gen.load(Ordering::Acquire) != generation {
                return;
            }
            let result = if is_single_line_query(&query, &options) {
                find_streaming_lines(&query, &options, max_matches, |visit| {
                    let mut byte_offset = 0usize;
                    for line in rope.lines() {
                        if shared_gen.load(Ordering::Acquire) != generation {
                            break;
                        }
                        if let Some(s) = line.as_str() {
                            let len = s.len();
                            if !visit(byte_offset, s) {
                                break;
                            }
                            byte_offset += len;
                        } else {
                            let owned = line.to_string();
                            let len = owned.len();
                            if !visit(byte_offset, &owned) {
                                break;
                            }
                            byte_offset += len;
                        }
                    }
                })
                .map(|r| (r.matches, r.truncated))
                .map_err(|e| e.to_string())
            } else {
                let text = rope.to_string();
                find_all(&text, &query, &options)
                    .map(|mut hits| {
                        let truncated = hits.len() > max_matches;
                        if truncated {
                            hits.truncate(max_matches);
                        }
                        (hits, truncated)
                    })
                    .map_err(|e| e.to_string())
            };

            if shared_gen.load(Ordering::Acquire) != generation {
                return;
            }
            let outcome = result.map(|(mut matches, truncated)| {
                if let Some((sb, eb)) = selection_scope {
                    matches.retain(|m| m.start >= sb && m.end <= eb);
                }
                (matches, truncated)
            });
            let _ = tx.send(AsyncSearchResult { generation, doc_id, revision, outcome });
            worker_ctx.request_repaint();
        });

        self.search_rx = Some(rx);
    }

    /// Runs PDF 1.7 export on a background worker thread using an `O(1)` Arc-cloned [`Rope`].
    pub fn spawn_pdf_export(&mut self, ctx: &Context, path: PathBuf, rope: Rope, opts: PdfExportOptions, notifications: &mut NotificationCenter) {
        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();
        notifications.upsert(
            NotificationSpec::new(NotificationTone::Progress, tr("Exporting PDF"), tr("Rendering paginated A4 document in the background…"))
                .with_key(PDF_NOTIF_KEY)
                .with_progress(None, path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())),
        );
        let _ = thread::Builder::new().name(String::from("textcraft-async-pdf")).spawn(move || {
            let text = rope.to_string();
            let msg = match export_text_to_pdf_file(&path, &text, &opts) {
                Ok(pages) => PdfWorkerMsg::Done { path, pages },
                Err(err) => PdfWorkerMsg::Failed(err.to_string()),
            };
            let _ = tx.send(msg);
            worker_ctx.request_repaint();
        });
        self.pdf_rx = Some(rx);
    }

    /// Computes a large side-by-side + unified diff off the UI thread.
    pub fn spawn_diff(
        &mut self,
        ctx: &Context,
        left_title: String,
        left_text: String,
        right_title: String,
        right_text: String,
        notifications: &mut NotificationCenter,
    ) {
        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();
        notifications.upsert(
            NotificationSpec::new(NotificationTone::Progress, tr("Computing diff"), format!("{left_title} vs {right_title}"))
                .with_key(DIFF_NOTIF_KEY)
                .with_progress(None, tr("Aligning lines and character spans…")),
        );
        let _ = thread::Builder::new().name(String::from("textcraft-async-diff")).spawn(move || {
            let session = DiffSession::new(left_title, left_text, right_title, right_text);
            let _ = tx.send(DiffWorkerMsg::Done(session));
            worker_ctx.request_repaint();
        });
        self.diff_rx = Some(rx);
    }

    /// Polls all active background workers without blocking and updates [`NotificationCenter`].
    pub fn poll(&mut self, notifications: &mut NotificationCenter) -> WorkerPollEvents {
        let mut out = WorkerPollEvents::default();
        self.poll_open(notifications, &mut out);
        self.poll_search(&mut out);
        self.poll_pdf(notifications, &mut out);
        self.poll_diff(notifications, &mut out);
        out
    }

    fn poll_open(&mut self, notifications: &mut NotificationCenter, out: &mut WorkerPollEvents) {
        let Some(rx) = self.open_rx.as_ref() else {
            return;
        };
        let mut finished = false;
        loop {
            match rx.try_recv() {
                Ok(OpenWorkerMsg::Progress { done, total }) => {
                    let frac = if total > 0 { Some((done as f64 / total as f64).clamp(0.0, 1.0) as f32) } else { None };
                    let pct = frac.map_or(0, |f| (f * 100.0).round() as u32);
                    let detail = format!("{} / {} · {pct}%", format_bytes_short(done), format_bytes_short(total));
                    notifications.upsert(
                        NotificationSpec::new(
                            NotificationTone::Progress,
                            tr_fmt("Opening {name}", &[("name", &self.open_label)]),
                            tr("Streaming file in 256 KiB chunks…"),
                        )
                        .with_key(OPEN_NOTIF_KEY)
                        .with_progress(frac, detail)
                        .with_actions(vec![NotificationAction::secondary(tr("Cancel"), NotificationActionId::CancelBackgroundTask)]),
                    );
                }
                Ok(OpenWorkerMsg::Done(loaded)) => {
                    notifications.dismiss_toast_by_key(OPEN_NOTIF_KEY);
                    out.loaded_files.push(loaded);
                    out.status_note = Some(tr("Opened file").to_owned());
                    finished = true;
                    break;
                }
                Ok(OpenWorkerMsg::Cancelled) => {
                    notifications.upsert(
                        NotificationSpec::new(NotificationTone::Info, tr("File open cancelled"), self.open_label.clone()).with_key(OPEN_NOTIF_KEY),
                    );
                    finished = true;
                    break;
                }
                Ok(OpenWorkerMsg::Failed(err)) => {
                    notifications.upsert(NotificationSpec::new(NotificationTone::Error, tr("Could not open file"), err).with_key(OPEN_NOTIF_KEY));
                    finished = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.open_rx = None;
            self.open_cancel = None;
        }
    }

    fn poll_search(&mut self, out: &mut WorkerPollEvents) {
        let Some(rx) = self.search_rx.as_ref() else {
            return;
        };
        let current_gen = self.search_gen.load(Ordering::Acquire);
        let mut finished = false;
        loop {
            match rx.try_recv() {
                Ok(res) => {
                    if res.generation == current_gen {
                        out.search_result = Some(res);
                    }
                    finished = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.search_rx = None;
        }
    }

    fn poll_pdf(&mut self, notifications: &mut NotificationCenter, out: &mut WorkerPollEvents) {
        let Some(rx) = self.pdf_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(PdfWorkerMsg::Done { path, pages }) => {
                let pages_s = pages.to_string();
                let msg = tr_fmt("Exported {pages} page(s) to PDF", &[("pages", &pages_s)]);
                out.status_note = Some(msg.clone());
                notifications.upsert(
                    NotificationSpec::new(NotificationTone::Success, tr("PDF exported"), msg)
                        .with_key(PDF_NOTIF_KEY)
                        .with_actions(vec![NotificationAction::secondary(tr("Reveal in Explorer"), NotificationActionId::RevealPath(path))]),
                );
                self.pdf_rx = None;
            }
            Ok(PdfWorkerMsg::Failed(err)) => {
                out.status_note = Some(format!("PDF export failed: {err}"));
                notifications.upsert(NotificationSpec::new(NotificationTone::Error, tr("PDF export failed"), err).with_key(PDF_NOTIF_KEY));
                self.pdf_rx = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.pdf_rx = None,
        }
    }

    fn poll_diff(&mut self, notifications: &mut NotificationCenter, out: &mut WorkerPollEvents) {
        let Some(rx) = self.diff_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(DiffWorkerMsg::Done(session)) => {
                notifications.dismiss_toast_by_key(DIFF_NOTIF_KEY);
                out.status_note = Some(format!("Diff: +{} -{} lines", session.side_by_side.insertions, session.side_by_side.deletions));
                out.diff_session = Some(session);
                self.diff_rx = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.diff_rx = None,
        }
    }
}

fn format_bytes_short(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}
