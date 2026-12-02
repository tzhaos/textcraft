//! Persistence, file watching, native dialogs, single-instance IPC, search matching,
//! and background worker polling for [`TextCraftApp`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use textcraft_buffer::Selection;
use textcraft_encoding::TextEncoding;
use textcraft_engine::{Command, DocumentId};
use textcraft_search::{
    DirectorySearchOptions, DirectorySearchUpdate, find_all, find_streaming_lines, is_single_line_query, parse_glob_patterns,
    search_directory_parallel,
};
use web_time::Instant;

use crate::diagnostics::LogCategory;
use crate::i18n::{tr, tr_fmt};
use crate::markdown::MarkdownWorkbench;
use crate::panels::apply_preserve_case;
use crate::storage::{ExternalChangePolicy, PersistedSettings, record_recent_file};
use crate::workers::ASYNC_OPEN_THRESHOLD_BYTES;
use crate::{DialogReply, MAX_UI_SEARCH_MATCHES, TextCraftApp};

impl TextCraftApp {
    pub(crate) fn apply_save_hygiene(&mut self, all_tabs: bool) {
        if !self.prefs.trim_trailing_whitespace_on_save && !self.prefs.ensure_final_newline_on_save {
            return;
        }
        let prev_idx = self.engine.active_index();
        let indices: Vec<usize> = if all_tabs { (0..self.engine.documents().len()).collect() } else { prev_idx.into_iter().collect() };
        for idx in indices {
            if all_tabs {
                let _ = self.engine.execute(Command::SwitchTab { index: idx });
            }
            let Some(doc) = self.engine.active_document() else {
                continue;
            };
            if doc.read_only || (all_tabs && doc.path.is_none()) {
                continue;
            }
            if self.prefs.trim_trailing_whitespace_on_save {
                let _ = self.engine.execute(Command::TrimTrailingWhitespace);
            }
            if self.prefs.ensure_final_newline_on_save
                && let Some(doc) = self.engine.active_document()
                && !doc.buffer.is_empty()
            {
                let len = doc.buffer.len_chars();
                let ends_with_nl = doc.buffer.slice(len.saturating_sub(1), len).is_ok_and(|s| s.ends_with('\n') || s.ends_with('\r'));
                if !ends_with_nl {
                    let eol = doc.buffer.line_ending().as_str().to_owned();
                    let _ = self.engine.execute(Command::ReplaceRange { start: len, end: len, text: eol });
                }
            }
        }
        if all_tabs && let Some(idx) = prev_idx {
            let _ = self.engine.execute(Command::SwitchTab { index: idx });
        }
    }

    pub(crate) fn persist_state_now(&mut self) {
        self.persist_state_async();
    }

    pub(crate) fn persist_state_async(&mut self) {
        if self.session_dirty
            && let Some(path) = self.session_path.clone()
        {
            let prepared = self.engine.prepare_session_write(self.find_replace.history.clone(), self.find_replace.replace_history.clone());
            self.persistence.enqueue_session(path, prepared);
            self.session_dirty = false;
            self.last_session_save = Instant::now();
        }
        if self.settings_dirty
            && let Some(path) = self.settings_path.clone()
        {
            let snapshot = PersistedSettings::from_state(
                self.editor_config,
                self.prefs.clone(),
                self.font_family.clone(),
                self.accent_preset.clone(),
                self.env.density,
                crate::i18n::language_pref(),
                self.recent_files.clone(),
            )
            .with_keymap(self.keymap.clone());
            self.persistence.enqueue_settings(path, snapshot);
            self.settings_dirty = false;
        }
        if self.file_states_dirty
            && let Some(path) = self.file_state_path.clone()
        {
            self.persistence.enqueue_file_states(path, self.file_states.clone());
            self.file_states_dirty = false;
        }
    }

    pub(crate) fn flush_persistence_on_exit(&mut self) {
        for doc in self.engine.documents() {
            if let Some((key, entry)) = self.engine.capture_file_state(doc.id) {
                self.file_states.record(key, entry);
                self.file_states_dirty = true;
            }
        }
        self.session_dirty = true;
        self.persist_state_async();
        self.persistence.flush_blocking();
    }

    pub(crate) fn active_caret_line(&self) -> usize {
        self.engine.active_document().and_then(|d| d.buffer.char_to_line(d.buffer.selections().primary().head).ok()).unwrap_or(0)
    }

    pub(crate) fn poll_external_changes(&mut self) {
        let modified = self.watcher.drain_modified();
        if modified.is_empty() {
            return;
        }
        let prev_active = self.engine.active_index();
        for changed in modified {
            let matching_idx = self
                .engine
                .documents()
                .iter()
                .position(|doc| doc.path.as_ref().is_some_and(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()) == changed));
            let Some(idx) = matching_idx else {
                continue;
            };
            let (is_dirty, enc, follow_tail, doc_id) = self
                .engine
                .documents()
                .get(idx)
                .map_or((true, TextEncoding::Utf8, false, DocumentId(0)), |d| (d.is_dirty(), d.encoding, d.follow_tail, d.id));
            if !follow_tail && self.prefs.external_change_policy == ExternalChangePolicy::Ignore {
                continue;
            }
            if (follow_tail || self.prefs.external_change_policy == ExternalChangePolicy::AutoReload) && !is_dirty {
                let _ = self.engine.execute(Command::SwitchTab { index: idx });
                if self.engine.execute(Command::ReopenWithEncoding { encoding: enc }).is_ok() {
                    if follow_tail {
                        if let Some(doc) = self.engine.active_document() {
                            let last_line = doc.buffer.len_lines().saturating_sub(1);
                            let eof = doc.buffer.len_chars();
                            let _ = self.engine.execute(Command::SetSelection { selection: Selection::caret(eof) });
                            if self.split.active_doc_id() == Some(doc_id)
                                && let Some(editor) = self.split.active_editor_mut()
                            {
                                editor.pending_scroll_line = Some(last_line);
                            }
                        }
                        self.status_note = tr("Reloaded modified file from disk").to_owned();
                    } else {
                        self.status_note = tr("Reloaded modified file from disk").to_owned();
                    }
                }
                if let Some(prev) = prev_active {
                    let _ = self.engine.execute(Command::SwitchTab { index: prev });
                }
            } else {
                let _ = self.externally_changed.insert(changed);
            }
        }
    }

    pub(crate) fn active_doc_canonical_path(&self) -> Option<PathBuf> {
        let path = self.engine.active_document()?.path.as_ref()?;
        Some(std::fs::canonicalize(path).unwrap_or_else(|_| path.clone()))
    }

    pub(crate) fn recompute_search_matches(&mut self) {
        let Some(doc) = self.engine.active_document() else {
            self.find_replace.matches.clear();
            self.find_replace.truncated = false;
            self.find_replace.active_match = None;
            return;
        };
        if self.find_replace.query.is_empty() {
            self.find_replace.matches.clear();
            self.find_replace.truncated = false;
            self.find_replace.active_match = None;
            self.find_replace.error = None;
            return;
        }
        let result = if is_single_line_query(&self.find_replace.query, &self.find_replace.options) {
            find_streaming_lines(&self.find_replace.query, &self.find_replace.options, MAX_UI_SEARCH_MATCHES, |visit| {
                doc.buffer.visit_lines(|offset, line| visit(offset, line));
            })
        } else {
            let text = doc.buffer.text();
            find_all(&text, &self.find_replace.query, &self.find_replace.options).map(|mut hits| {
                let truncated = hits.len() > MAX_UI_SEARCH_MATCHES;
                if truncated {
                    hits.truncate(MAX_UI_SEARCH_MATCHES);
                }
                textcraft_search::StreamingSearchReport { matches: hits, truncated }
            })
        };
        match result {
            Ok(mut report) => {
                if self.find_replace.in_selection
                    && let Some((scope_start, scope_end)) = self.find_replace.selection_scope
                {
                    report.matches.retain(|m| m.start >= scope_start && m.end <= scope_end);
                }
                self.find_replace.error = None;
                self.find_replace.matches = report.matches;
                self.find_replace.truncated = report.truncated;
                self.find_replace.active_match = if self.find_replace.matches.is_empty() {
                    None
                } else {
                    Some(self.find_replace.active_match.unwrap_or(0).min(self.find_replace.matches.len() - 1))
                };
            }
            Err(err) => {
                self.find_replace.matches.clear();
                self.find_replace.truncated = false;
                self.find_replace.active_match = None;
                self.find_replace.error = Some(err.to_string());
            }
        }
    }

    pub(crate) fn jump_to_match(&mut self, forward: bool) {
        if self.find_replace.matches.is_empty() {
            self.recompute_search_matches();
        }
        let count = self.find_replace.matches.len();
        if count == 0 {
            return;
        }
        let next_idx = match self.find_replace.active_match {
            Some(i) if forward => {
                if i + 1 < count {
                    i + 1
                } else if self.find_replace.wrap_around {
                    0
                } else {
                    i
                }
            }
            Some(i) => {
                if i > 0 {
                    i - 1
                } else if self.find_replace.wrap_around {
                    count - 1
                } else {
                    0
                }
            }
            None => 0,
        };
        self.find_replace.active_match = Some(next_idx);
        let Some(span) = self.find_replace.matches.get(next_idx).copied() else {
            return;
        };
        let Some(doc) = self.engine.active_document() else {
            return;
        };
        if let (Ok(s_char), Ok(e_char)) = (doc.buffer.byte_to_char(span.start), doc.buffer.byte_to_char(span.end)) {
            if let Ok(pos) = doc.buffer.char_to_position(s_char)
                && let Some(editor) = self.split.active_editor_mut()
            {
                editor.pending_scroll_line = Some(pos.line);
            }
            let _ = self.engine.execute(Command::SetSelection { selection: Selection::new(s_char, e_char) });
        }
    }

    pub(crate) fn replace_current_match(&mut self) {
        let Some(idx) = self.find_replace.active_match else {
            self.jump_to_match(true);
            return;
        };
        let Some(span) = self.find_replace.matches.get(idx).copied() else {
            return;
        };
        let Some(doc) = self.engine.active_document() else {
            return;
        };
        if let (Ok(s_char), Ok(e_char)) = (doc.buffer.byte_to_char(span.start), doc.buffer.byte_to_char(span.end)) {
            let replacement = if self.find_replace.preserve_case {
                let matched = doc.buffer.slice(s_char, e_char).unwrap_or_default();
                apply_preserve_case(&matched, &self.find_replace.replacement)
            } else {
                self.find_replace.replacement.clone()
            };
            self.run_command(Command::ReplaceRange { start: s_char, end: e_char, text: replacement });
            self.jump_to_match(true);
        }
    }

    pub(crate) fn spawn_open_dialog(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.dialog_rx = Some(rx);
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(paths) = rfd::FileDialog::new().set_title("Open File").pick_files() {
                let _ = tx.send(DialogReply::OpenFiles(paths));
                repaint_ctx.request_repaint();
            }
        });
    }

    pub(crate) fn spawn_save_as_dialog(&mut self, ctx: &egui::Context) {
        let suggested = self.engine.active_document().map_or_else(|| "untitled.txt".to_owned(), |d| d.title.clone());
        let (tx, rx) = mpsc::channel();
        self.dialog_rx = Some(rx);
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new().set_title("Save As").set_file_name(&suggested).save_file() {
                let _ = tx.send(DialogReply::SaveAs(path));
                repaint_ctx.request_repaint();
            }
        });
    }

    pub(crate) fn spawn_export_pdf_dialog(&mut self, ctx: &egui::Context) {
        let stem = self.engine.active_document().map_or_else(
            || "document".to_owned(),
            |d| std::path::Path::new(&d.title).file_stem().map_or_else(|| d.title.clone(), |s| s.to_string_lossy().into_owned()),
        );
        let suggested = format!("{stem}.pdf");
        let (tx, rx) = mpsc::channel();
        self.dialog_rx = Some(rx);
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(path) =
                rfd::FileDialog::new().set_title("Export as PDF").add_filter("PDF Document", &["pdf"]).set_file_name(&suggested).save_file()
            {
                let _ = tx.send(DialogReply::ExportPdf(path));
                repaint_ctx.request_repaint();
            }
        });
    }

    pub(crate) fn spawn_export_html_dialog(&mut self, ctx: &egui::Context, opts: textcraft_engine::export_html::HtmlExportOptions) {
        let stem = self.engine.active_document().map_or_else(
            || "document".to_owned(),
            |d| std::path::Path::new(&d.title).file_stem().map_or_else(|| d.title.clone(), |s| s.to_string_lossy().into_owned()),
        );
        let suggested = format!("{stem}.html");
        let (tx, rx) = mpsc::channel();
        self.dialog_rx = Some(rx);
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Export Styled HTML")
                .add_filter("HTML Document", &["html", "htm"])
                .set_file_name(&suggested)
                .save_file()
            {
                let _ = tx.send(DialogReply::ExportHtml { path, opts });
                repaint_ctx.request_repaint();
            }
        });
    }

    pub(crate) fn spawn_pick_folder_dialog(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.dialog_rx = Some(rx);
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(dir) = rfd::FileDialog::new().set_title("Select Search Folder").pick_folder() {
                let _ = tx.send(DialogReply::PickSearchFolder(dir));
                repaint_ctx.request_repaint();
            }
        });
    }

    pub(crate) fn spawn_compare_file_dialog(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.dialog_rx = Some(rx);
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new().set_title("Select File to Compare").pick_file() {
                let _ = tx.send(DialogReply::CompareWithFile(path));
                repaint_ctx.request_repaint();
            }
        });
    }

    pub(crate) fn poll_ipc_requests(&mut self, ctx: &egui::Context) {
        let Some(server) = self.ipc_server.as_ref() else {
            return;
        };
        server.bind_context(ctx);
        let batches = server.drain_requests();
        if batches.is_empty() {
            return;
        }
        for batch in batches {
            let count = batch.len();
            for (idx, path) in batch.into_iter().enumerate() {
                let target_canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if let Some(existing_idx) = self
                    .engine
                    .documents()
                    .iter()
                    .position(|d| d.path.as_ref().is_some_and(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()) == target_canon))
                {
                    if idx + 1 == count {
                        self.run_command(Command::SwitchTab { index: existing_idx });
                    }
                    continue;
                }
                if idx + 1 < count {
                    self.run_command(Command::OpenFileLazy { path });
                } else {
                    self.run_command(Command::OpenFile { path });
                }
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    pub(crate) fn start_background_find_in_files(&mut self, ctx: &egui::Context) {
        self.cancel_background_find_in_files();
        self.find_in_files.error = None;
        self.find_in_files.matches.clear();
        self.find_in_files.summary = None;

        let query = self.find_in_files.query.clone();
        if query.is_empty() {
            return;
        }
        let root = PathBuf::from(&self.find_in_files.directory);
        let options = DirectorySearchOptions {
            search: self.find_in_files.options.clone(),
            globs: parse_glob_patterns(&self.find_in_files.globs),
            ..DirectorySearchOptions::default()
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let repaint_ctx = ctx.clone();

        self.fif_cancel = Some(cancel);
        self.fif_rx = Some(rx);
        self.find_in_files.searching = true;
        self.diagnostics.record(LogCategory::UiAction, "find_in_files.start", format!("dir={} globs={:?}", root.display(), options.globs));

        std::thread::spawn(move || {
            let res = search_directory_parallel(&root, &query, &options, &cancel_worker, &|update| {
                let _ = tx.send(Ok(update));
                repaint_ctx.request_repaint();
            });
            if let Err(err) = res {
                let _ = tx.send(Err(err.to_string()));
                repaint_ctx.request_repaint();
            }
        });
    }

    pub(crate) fn cancel_background_find_in_files(&mut self) {
        if let Some(flag) = self.fif_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.fif_rx = None;
        self.find_in_files.searching = false;
    }

    pub(crate) fn poll_find_in_files(&mut self) {
        let mut finished = false;
        if let Some(rx) = self.fif_rx.as_ref() {
            for _ in 0..256 {
                match rx.try_recv() {
                    Ok(Ok(DirectorySearchUpdate::Matches(mut batch))) => {
                        self.find_in_files.matches.append(&mut batch);
                    }
                    Ok(Ok(DirectorySearchUpdate::Finished(summary))) => {
                        self.find_in_files.summary = Some(summary);
                        self.find_in_files.searching = false;
                        finished = true;
                        break;
                    }
                    Ok(Err(err)) => {
                        self.find_in_files.error = Some(err);
                        self.find_in_files.searching = false;
                        finished = true;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.find_in_files.searching = false;
                        finished = true;
                        break;
                    }
                }
            }
        }
        if finished {
            self.fif_rx = None;
            self.fif_cancel = None;
        }
    }

    pub(crate) fn poll_dialogs(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.dialog_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(DialogReply::OpenFiles(paths)) => {
                self.dialog_rx = None;
                for path in paths {
                    self.open_file_smart(ctx, path);
                }
            }
            Ok(DialogReply::SaveAs(path)) => {
                self.dialog_rx = None;
                self.run_command(Command::Save { path_override: Some(path) });
            }
            Ok(DialogReply::ExportPdf(path)) => {
                self.dialog_rx = None;
                if let Some(doc) = self.engine.active_document() {
                    let opts = textcraft_engine::pdf_export::PdfExportOptions {
                        title: doc.title.clone(),
                        show_line_numbers: self.editor_config.show_gutter,
                        tab_width: self.editor_config.tab_width,
                    };
                    let rope = doc.buffer.clone_rope();
                    self.workers.spawn_pdf_export(ctx, path, rope, opts, &mut self.notifications);
                }
            }
            Ok(DialogReply::ExportHtml { path, opts }) => {
                self.dialog_rx = None;
                if let Some(doc) = self.engine.active_document() {
                    let md = doc.buffer.text();
                    match textcraft_engine::export_html::export_markdown_html_atomic(&md, &path, &opts) {
                        Ok(()) => {
                            let msg = format!("Exported standalone HTML to {}", path.display());
                            self.status_note = msg.clone();
                            self.notifications.push_success(tr("Exported Styled HTML"), msg);
                        }
                        Err(err) => {
                            self.notifications.push_error(tr("HTML Export Failed"), err);
                        }
                    }
                }
            }
            Ok(DialogReply::PickSearchFolder(dir)) => {
                self.dialog_rx = None;
                self.find_in_files.directory = dir.display().to_string();
            }
            Ok(DialogReply::CompareWithFile(path)) => {
                self.dialog_rx = None;
                self.compare_active_with_file(ctx, &path);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.dialog_rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    pub(crate) fn open_file_smart(&mut self, ctx: &egui::Context, path: PathBuf) {
        let is_large = std::fs::metadata(&path).is_ok_and(|m| m.len() >= ASYNC_OPEN_THRESHOLD_BYTES);
        if is_large {
            self.workers.spawn_open_file(ctx, path, &mut self.notifications);
        } else {
            self.run_command(Command::OpenFile { path });
        }
    }

    pub(crate) fn poll_workers(&mut self) {
        let events = self.workers.poll(&mut self.notifications);
        if let Some(note) = events.status_note {
            self.status_note = note;
        }
        for loaded in events.loaded_files {
            let path = loaded.path.clone();
            let id = self.engine.open_preloaded_document(loaded.path, loaded.buffer, loaded.encoding, loaded.is_binary);
            self.reconcile_all_windows(id);
            self.focused_workspace_mut().open_doc_in_active_pane(id, true);
            self.watcher.watch_file(&path);
            record_recent_file(&mut self.recent_files, path.clone());
            let canon = std::fs::canonicalize(&path).unwrap_or(path);
            if let Some(saved) = self.file_states.get(&canon.display().to_string()).cloned() {
                self.engine.apply_file_state(id, &saved);
            }
            self.session_dirty = true;
            self.settings_dirty = true;
        }
        if let Some(search_res) = events.search_result
            && self.find_replace.open
            && self.engine.active_document().is_some_and(|d| d.id == search_res.doc_id && d.buffer.revision() == search_res.revision)
        {
            match search_res.outcome {
                Ok((matches, truncated)) => {
                    self.find_replace.error = None;
                    self.find_replace.matches = matches;
                    self.find_replace.truncated = truncated;
                    self.find_replace.active_match = if self.find_replace.matches.is_empty() {
                        None
                    } else {
                        Some(self.find_replace.active_match.unwrap_or(0).min(self.find_replace.matches.len() - 1))
                    };
                }
                Err(err) => {
                    self.find_replace.matches.clear();
                    self.find_replace.truncated = false;
                    self.find_replace.active_match = None;
                    self.find_replace.error = Some(err);
                }
            }
        }
        if let Some(session) = events.diff_session {
            self.diff_session = Some(session);
        }
    }

    pub(crate) fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if dropped.is_empty() {
            return;
        }
        let active_md_info = self
            .engine
            .active_document()
            .filter(|d| !d.read_only && MarkdownWorkbench::is_markdown_doc(d))
            .map(|d| (d.path.clone(), d.buffer.line_ending().as_str().to_owned()));

        let mut inserted_snippets = Vec::new();
        for path in dropped {
            if let Some((doc_path, _)) = &active_md_info
                && is_markdown_image_path(&path)
                && path.is_file()
            {
                match prepare_markdown_image_reference(&path, doc_path.as_deref()) {
                    Ok((alt, target)) => inserted_snippets.push(format!("![{alt}]({target})")),
                    Err(err) => {
                        let _ = self.notifications.push_error(tr("Could not insert image"), err);
                    }
                }
            } else {
                self.open_file_smart(ctx, path);
            }
        }

        if !inserted_snippets.is_empty()
            && let Some((_, eol)) = active_md_info
        {
            let count_s = inserted_snippets.len().to_string();
            let combined = inserted_snippets.join(&eol);
            self.run_command(Command::EditSelections { text: combined });
            self.status_note = tr_fmt("Inserted {count} image(s)", &[("count", &count_s)]);
        }
    }
}

/// Returns `true` when `path` has a common raster/vector image extension supported in Markdown.
fn is_markdown_image_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg")
}

/// Resolves a dropped local image into `(alt_text, markdown_path)` for a Markdown document.
///
/// - If `doc_path` is saved on disk and `src` already lives inside `<doc_dir>`, returns a clean
///   relative path with forward slashes without duplicating the file.
/// - If `doc_path` is saved on disk and `src` is external, copies `src` into `<doc_dir>/assets/`
///   using a collision-free filename and returns `assets/<name>`.
/// - If `doc_path` is unsaved (`None`), returns a normalized path directly to `src`.
fn prepare_markdown_image_reference(src: &Path, doc_path: Option<&Path>) -> Result<(String, String), String> {
    let raw_stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let alt: String = raw_stem.chars().map(|c| if matches!(c, '[' | ']' | '\r' | '\n') { ' ' } else { c }).collect();
    let alt = if alt.trim().is_empty() { "image".to_owned() } else { alt.trim().to_owned() };

    let Some(doc_dir) = doc_path.and_then(Path::parent) else {
        return Ok((alt, format_markdown_path(src)));
    };

    let src_canon = std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
    let dir_canon = std::fs::canonicalize(doc_dir).unwrap_or_else(|_| doc_dir.to_path_buf());
    if let Ok(rel) = src_canon.strip_prefix(&dir_canon) {
        return Ok((alt, format_markdown_path(rel)));
    }

    let assets_dir = doc_dir.join("assets");
    std::fs::create_dir_all(&assets_dir).map_err(|e| format!("Failed to create assets directory ({e})."))?;
    let dest = unique_asset_path(&assets_dir, src);
    std::fs::copy(src, &dest).map_err(|e| format!("Failed to copy image into assets/ ({e})."))?;
    let file_name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("image.png");
    Ok((alt, format!("assets/{}", encode_md_path_spaces(file_name))))
}

fn unique_asset_path(assets_dir: &Path, src: &Path) -> PathBuf {
    let stem = src.file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or("image");
    let ext = src.extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty());
    let candidate_name = |suffix: Option<usize>| match (suffix, ext) {
        (None, Some(e)) => format!("{stem}.{e}"),
        (None, None) => stem.to_owned(),
        (Some(n), Some(e)) => format!("{stem}-{n}.{e}"),
        (Some(n), None) => format!("{stem}-{n}"),
    };
    let first = assets_dir.join(candidate_name(None));
    if !first.exists() {
        return first;
    }
    for n in 1..10_000usize {
        let next = assets_dir.join(candidate_name(Some(n)));
        if !next.exists() {
            return next;
        }
    }
    first
}

fn format_markdown_path(path: &Path) -> String {
    let slash = path.to_string_lossy().replace('\\', "/");
    encode_md_path_spaces(&slash)
}

fn encode_md_path_spaces(raw: &str) -> String {
    raw.replace(' ', "%20")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{is_markdown_image_path, prepare_markdown_image_reference};

    #[test]
    fn recognizes_markdown_image_extensions_case_insensitively() {
        assert!(is_markdown_image_path(Path::new("shot.PNG")));
        assert!(is_markdown_image_path(Path::new("dir/photo.jpeg")));
        assert!(is_markdown_image_path(Path::new("diagram.svg")));
        assert!(is_markdown_image_path(Path::new("hero.webp")));
        assert!(!is_markdown_image_path(Path::new("notes.md")));
        assert!(!is_markdown_image_path(Path::new("archive.zip")));
    }

    #[test]
    fn copies_external_image_into_assets_with_collision_avoidance_and_keeps_internal_relative() {
        let root = std::env::temp_dir().join(format!("textcraft_md_img_drop_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let doc_dir = root.join("doc_root");
        let ext_dir = root.join("external");
        let internal_dir = doc_dir.join("images");
        std::fs::create_dir_all(&internal_dir).expect("internal dir");
        std::fs::create_dir_all(&ext_dir).expect("external dir");

        let doc_path = doc_dir.join("notes.md");
        std::fs::write(&doc_path, "# Notes\n").expect("write doc");

        let ext_img = ext_dir.join("my screen.png");
        std::fs::write(&ext_img, b"fake-png-bytes").expect("write ext img");

        let (alt1, rel1) = prepare_markdown_image_reference(&ext_img, Some(&doc_path)).expect("copy 1");
        assert_eq!(alt1, "my screen");
        assert_eq!(rel1, "assets/my%20screen.png");
        assert!(doc_dir.join("assets").join("my screen.png").is_file());

        let (_, rel2) = prepare_markdown_image_reference(&ext_img, Some(&doc_path)).expect("copy 2");
        assert_eq!(rel2, "assets/my%20screen-1.png");
        assert!(doc_dir.join("assets").join("my screen-1.png").is_file());

        let internal_img = internal_dir.join("arch.svg");
        std::fs::write(&internal_img, b"<svg/>").expect("write internal img");
        let (alt_in, rel_in) = prepare_markdown_image_reference(&internal_img, Some(&doc_path)).expect("internal rel");
        assert_eq!(alt_in, "arch");
        assert_eq!(rel_in, "images/arch.svg");

        let _ = std::fs::remove_dir_all(&root);
    }
}
