//! Shortcuts, mouse-wheel zoom, menu bar actions, command palette actions, Settings actions,
//! macro playback, split/diff workflows, and Windows shell integration for [`TextCraftApp`].

use std::collections::HashSet;

use craft_theme::{ContrastChoice, ModeChoice, ThemeDef, builtins};
use egui::Key;
use textcraft_buffer::Selection;
use textcraft_encoding::read_file_auto;
use textcraft_engine::shell_integration::{
    DEFAULT_CONTEXT_MENU_LABEL, install_windows_context_menu, query_shell_integration_status, resolve_gui_executable, uninstall_windows_context_menu,
};
use textcraft_engine::{Command, DocumentId};

use crate::TextCraftApp;
use crate::app_workspace::{DEFAULT_FONT_SIZE, FONT_ZOOM_STEP, MAX_FONT_SIZE, MIN_FONT_SIZE, accumulate_zoom_wheel_step};
use crate::command_palette::PaletteCommand;
use crate::diagnostics::LogCategory;
use crate::diff_view::DiffSession;
use crate::fonts;
use crate::i18n::tr;
use crate::markdown::{MarkdownFormatAction, MarkdownViewMode, MarkdownWorkbench};
use crate::menu_bar::MenuAction;
use crate::panels::SearchStudioTab;
use crate::settings_view::{SETTINGS_DOC_ID, SettingsAction, SettingsSection, accent_rgba_for_preset, is_recording_shortcut};
use crate::shortcuts::ShortcutContext;
use crate::split::{PaneId, SplitDirection};
use crate::storage::{ExternalChangePolicy, PersistedSettings, WorkbenchTier};
use crate::workers::ASYNC_DIFF_THRESHOLD_BYTES;

impl TextCraftApp {
    pub(crate) fn handle_global_shortcuts(&mut self, ctx: &egui::Context) {
        if is_recording_shortcut(ctx) {
            return;
        }
        self.handle_mouse_wheel_zoom(ctx);
        let pressed: Vec<(Key, egui::Modifiers)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect()
        });
        for (key, modifiers) in pressed {
            let cmd = modifiers.command || modifiers.ctrl;
            let active_is_md = self.engine.active_document().is_some_and(MarkdownWorkbench::is_markdown_doc);
            if active_is_md && cmd && !modifiers.alt {
                let md_fmt = match (key, modifiers.shift) {
                    (Key::B, false) => Some(MarkdownFormatAction::Bold),
                    (Key::I, false) => Some(MarkdownFormatAction::Italic),
                    (Key::K, false) => Some(MarkdownFormatAction::Link),
                    (Key::X, true) => Some(MarkdownFormatAction::Strike),
                    _ => None,
                };
                if let Some(fmt_action) = md_fmt {
                    self.apply_markdown_format(fmt_action);
                    continue;
                }
            }
            let sctx = ShortcutContext { find_open: self.find_replace.open, goto_open: self.goto_line.open, diff_open: self.diff_session.is_some() };
            if let Some(action) = self.keymap.resolve(key, modifiers, sctx) {
                self.apply_menu_action(ctx, action);
            }
        }
    }

    pub(crate) fn handle_mouse_wheel_zoom(&mut self, ctx: &egui::Context) {
        if self.split.active_doc_id() == Some(SETTINGS_DOC_ID) {
            self.zoom_wheel_accum = 0.0;
            return;
        }
        let (zoom_delta, ctrl_middle_clicked) = ctx.input(|i| {
            let cmd = i.modifiers.ctrl || i.modifiers.command;
            let middle = cmd && i.pointer.button_clicked(egui::PointerButton::Middle);
            (i.zoom_delta(), middle)
        });
        if self.prefs.middle_click_reset_zoom && ctrl_middle_clicked {
            self.zoom_wheel_accum = 0.0;
            if (self.editor_config.font_size - DEFAULT_FONT_SIZE).abs() > 0.01 {
                self.editor_config.font_size = DEFAULT_FONT_SIZE;
                self.settings_dirty = true;
                self.status_note = tr("Zoom reset to 100% (14 pt)").to_owned();
                ctx.request_repaint();
            }
            return;
        }
        if !self.prefs.mouse_wheel_zoom {
            self.zoom_wheel_accum = 0.0;
            return;
        }
        if let Some(next_pt) = accumulate_zoom_wheel_step(self.editor_config.font_size, &mut self.zoom_wheel_accum, zoom_delta) {
            self.editor_config.font_size = next_pt;
            self.settings_dirty = true;
            let pct = ((next_pt / DEFAULT_FONT_SIZE) * 100.0).round() as u32;
            let pt_s = if (next_pt - next_pt.round()).abs() < 0.05 { format!("{next_pt:.0}") } else { format!("{next_pt:.1}") };
            self.status_note = format!("{pct}% ({pt_s} pt)");
            ctx.request_repaint();
        }
    }

    pub(crate) fn pick_suite_theme(&mut self, ctx: &egui::Context, theme: &ThemeDef) {
        self.suite_theme.pick_theme(theme, &mut self.env);
        self.diagnostics.record(LogCategory::Theme, "theme.pick", theme.id.as_str());
        ctx.request_repaint();
    }

    pub(crate) fn set_suite_mode(&mut self, ctx: &egui::Context, mode: ModeChoice) {
        self.suite_theme.set_mode(mode, &mut self.env);
        self.diagnostics.record(LogCategory::Theme, "mode.set", format!("{mode:?}"));
        ctx.request_repaint();
    }

    pub(crate) fn set_suite_contrast(&mut self, ctx: &egui::Context, contrast: ContrastChoice) {
        self.suite_theme.set_contrast(contrast, &mut self.env);
        self.diagnostics.record(LogCategory::Theme, "contrast.set", format!("{contrast:?}"));
        ctx.request_repaint();
    }

    pub(crate) fn apply_menu_action(&mut self, ctx: &egui::Context, action: MenuAction) {
        match action {
            MenuAction::Command(cmd) => self.run_command(cmd),
            MenuAction::OpenDialog => self.spawn_open_dialog(ctx),
            MenuAction::OpenFolderDialog => self.spawn_open_folder_dialog(ctx),
            MenuAction::OpenRecent(path) => self.open_file_smart(ctx, path),
            MenuAction::ClearRecent => {
                self.recent_files.clear();
                self.settings_dirty = true;
                self.status_note = String::from("Cleared recent files");
            }
            MenuAction::SaveSmart => {
                if self.engine.active_document().is_some_and(|d| d.path.is_some()) {
                    self.run_command(Command::Save { path_override: None });
                } else {
                    self.spawn_save_as_dialog(ctx);
                }
            }
            MenuAction::SaveAsDialog => self.spawn_save_as_dialog(ctx),
            MenuAction::ExportPdfDialog => self.spawn_export_pdf_dialog(ctx),
            MenuAction::OpenSettings => {
                self.diff_session = None;
                self.split.open_doc_in_active_pane(SETTINGS_DOC_ID, true);
                self.diagnostics.record(LogCategory::UiAction, "settings.open", "tab");
            }
            MenuAction::OpenToolbarSettings => {
                self.diff_session = None;
                self.settings_section = SettingsSection::Toolbar;
                self.split.open_doc_in_active_pane(SETTINGS_DOC_ID, true);
                self.diagnostics.record(LogCategory::UiAction, "settings.open", "toolbar");
            }
            MenuAction::SetWorkbenchTier(tier) => self.set_workbench_tier(tier),
            MenuAction::CloseActiveTab => {
                if let Some(doc_id) = self.split.active_doc_id() {
                    self.request_close_tab(self.split.active_pane(), doc_id);
                }
            }
            MenuAction::OpenFind { replace } => {
                self.open_find_with_selection(replace);
            }
            MenuAction::OpenFindInFiles => {
                self.find_in_files.open = true;
                self.find_replace.open_tab(SearchStudioTab::InFiles);
            }
            MenuAction::OpenGoToLine => {
                self.goto_line.open = true;
                self.goto_line.focus_input = true;
            }
            MenuAction::ToggleBookmarkAtCaret => {
                let line = self.active_caret_line();
                self.run_command(Command::ToggleBookmark { line });
            }
            MenuAction::JumpBookmark { forward } => self.run_command(Command::JumpBookmark { forward }),
            MenuAction::ToggleFoldAtCaret => {
                let line = self.active_caret_line();
                self.run_command(Command::ToggleFold { line });
            }
            MenuAction::ToggleGutter => {
                self.editor_config.show_gutter = !self.editor_config.show_gutter;
                self.settings_dirty = true;
            }
            MenuAction::ToggleWhitespace => {
                self.editor_config.show_whitespace = !self.editor_config.show_whitespace;
                self.settings_dirty = true;
            }
            MenuAction::ToggleExpandTabs => {
                self.editor_config.expand_tabs = !self.editor_config.expand_tabs;
                self.settings_dirty = true;
            }
            MenuAction::ToggleWordWrap => {
                self.editor_config.word_wrap = !self.editor_config.word_wrap;
                self.settings_dirty = true;
            }
            MenuAction::ToggleFollowTail => {
                let next = !self.engine.active_document().is_some_and(|d| d.follow_tail);
                self.run_command(Command::SetFollowTail { follow: next });
                if next
                    && let Some(doc) = self.engine.active_document()
                    && doc.follow_tail
                {
                    let last_line = doc.buffer.len_lines().saturating_sub(1);
                    let eof = doc.buffer.len_chars();
                    let _ = self.engine.execute(Command::SetSelection { selection: Selection::caret(eof) });
                    if let Some(editor) = self.split.active_editor_mut() {
                        editor.pending_scroll_line = Some(last_line);
                    }
                }
            }
            MenuAction::OpenCommandPalette => {
                self.command_palette.open_fresh();
            }
            MenuAction::OpenQuickSwitcher => {
                let active_path = self.engine.active_document().and_then(|d| d.path.as_deref());
                self.quick_switcher.open_fresh(active_path);
            }
            MenuAction::CycleMruTab => {
                self.cycle_mru_tab();
            }
            MenuAction::ToggleLiveFilter => {
                if self.live_filter.open {
                    self.live_filter.open = false;
                } else {
                    self.live_filter.open_fresh();
                }
            }
            MenuAction::ToggleOutline => self.toggle_outline(),
            MenuAction::ToggleMarkdownPreview => {
                if let Some(doc_id) = self.engine.active_document().map(|d| d.id) {
                    let md = self.markdown.get_or_insert_with(|| Box::new(MarkdownWorkbench::default()));
                    let next = if self.prefs.workbench_tier == WorkbenchTier::Minimal {
                        if md.mode_for(doc_id) == MarkdownViewMode::Live { MarkdownViewMode::Source } else { MarkdownViewMode::Live }
                    } else if md.mode_for(doc_id) == MarkdownViewMode::Split {
                        MarkdownViewMode::Source
                    } else {
                        MarkdownViewMode::Split
                    };
                    md.set_mode_for(doc_id, next);
                }
            }
            MenuAction::ToggleMarkdownLive => {
                if let Some(doc_id) = self.engine.active_document().map(|d| d.id) {
                    let md = self.markdown.get_or_insert_with(|| Box::new(MarkdownWorkbench::default()));
                    let next = if md.mode_for(doc_id) == MarkdownViewMode::Live { MarkdownViewMode::Source } else { MarkdownViewMode::Live };
                    md.set_mode_for(doc_id, next);
                }
            }
            MenuAction::SetMarkdownStyle(style) => {
                self.prefs.markdown_style = style;
                self.settings_dirty = true;
                ctx.request_repaint();
            }
            MenuAction::ToggleRainbowCsv => {
                self.prefs.rainbow_csv_enabled = !self.prefs.rainbow_csv_enabled;
                self.settings_dirty = true;
            }
            MenuAction::SplitPane(dir) => self.split_pane_in_direction(self.split.active_pane(), dir),
            MenuAction::ToggleSyncScroll => {
                self.split.sync_scroll = !self.split.sync_scroll;
                self.prefs.sync_scroll = self.split.sync_scroll;
                self.settings_dirty = true;
                self.status_note =
                    if self.split.sync_scroll { String::from("Split sync scroll enabled") } else { String::from("Split sync scroll disabled") };
                self.diagnostics.record(LogCategory::UiAction, "split.sync_scroll", format!("enabled={}", self.split.sync_scroll));
            }
            MenuAction::FocusNextPane => self.focus_next_pane(true),
            MenuAction::FocusPrevPane => self.focus_next_pane(false),
            MenuAction::CloseActivePane => self.close_split_pane(self.split.active_pane()),
            MenuAction::ResetSinglePane => {
                if let Some(active_id) = self.engine.active_document().map(|d| d.id) {
                    let all_ids: Vec<DocumentId> = self.engine.documents().iter().map(|d| d.id).collect();
                    self.split.reset_single(&all_ids, active_id);
                    self.status_note = String::from("Returned to single-pane layout");
                    self.diagnostics.record(LogCategory::UiAction, "split.reset", "single_pane");
                }
            }
            MenuAction::CompareWithDisk => self.compare_active_with_disk(),
            MenuAction::CompareWithTab(other_id) => self.compare_active_with_tab(other_id),
            MenuAction::CompareSplitPanes => self.compare_split_panes(),
            MenuAction::JumpDiffHunk { forward } => {
                if let Some(session) = self.diff_session.as_mut() {
                    session.jump_hunk(forward);
                }
            }
            MenuAction::CloseDiff => {
                self.diff_session = None;
                self.status_note = String::from("Closed diff viewer");
            }
            MenuAction::ZoomIn => {
                self.editor_config.font_size = (((self.editor_config.font_size + FONT_ZOOM_STEP) * 2.0).round() / 2.0).min(MAX_FONT_SIZE);
                self.settings_dirty = true;
            }
            MenuAction::ZoomOut => {
                self.editor_config.font_size = (((self.editor_config.font_size - FONT_ZOOM_STEP) * 2.0).round() / 2.0).max(MIN_FONT_SIZE);
                self.settings_dirty = true;
            }
            MenuAction::ZoomReset => {
                self.editor_config.font_size = DEFAULT_FONT_SIZE;
                self.settings_dirty = true;
            }
            MenuAction::SetMode(mode) => self.set_suite_mode(ctx, mode),
            MenuAction::ToggleHighContrast => {
                let next = if self.env.contrast == ContrastChoice::High { ContrastChoice::Standard } else { ContrastChoice::High };
                self.set_suite_contrast(ctx, next);
            }
            MenuAction::PickTheme(index) => {
                if let Some(theme) = builtins().get(index) {
                    self.pick_suite_theme(ctx, theme);
                }
            }
            MenuAction::ToggleMacroRecording => self.toggle_macro_recording(),
            MenuAction::PlayMacro { times } => self.play_macro(times),
            MenuAction::PlayMacroUntilEof => self.play_macro_until_eof(),
            MenuAction::CheckForUpdates => self.updater.check_now_interactive(ctx, &mut self.notifications),
        }
    }

    pub(crate) fn toggle_macro_recording(&mut self) {
        let started = self.macro_recorder.toggle_recording();
        if started {
            self.status_note = tr("Macro recording started (Ctrl+Shift+R to stop)").to_owned();
            self.diagnostics.record(LogCategory::UiAction, "macro.record", "started");
        } else {
            let steps = self.macro_recorder.step_count();
            if let Some(ref path) = self.macro_path {
                self.macro_recorder.save_last_macro(path);
            }
            self.status_note = format!("Recorded macro ({steps} step(s))");
            self.diagnostics.record(LogCategory::UiAction, "macro.record", format!("stopped steps={steps}"));
        }
    }

    pub(crate) fn play_macro(&mut self, times: usize) {
        if self.macro_recorder.is_recording() {
            return;
        }
        match self.macro_recorder.play(&mut self.engine, times) {
            Ok(ran) => {
                self.session_dirty = true;
                if self.find_replace.open {
                    self.recompute_search_matches();
                }
                self.status_note = if ran == 0 { String::from("No macro recorded yet") } else { format!("Played macro {ran}x") };
                self.diagnostics.record(LogCategory::UiAction, "macro.play", format!("times={ran}"));
            }
            Err(err) => {
                self.status_note = err.to_string();
                self.diagnostics.record(LogCategory::Error, "macro.play", err.to_string());
            }
        }
    }

    pub(crate) fn play_macro_until_eof(&mut self) {
        if self.macro_recorder.is_recording() {
            return;
        }
        match self.macro_recorder.play_until_eof(&mut self.engine) {
            Ok(ran) => {
                self.session_dirty = true;
                if self.find_replace.open {
                    self.recompute_search_matches();
                }
                self.status_note = if ran == 0 { String::from("No macro recorded yet") } else { format!("Played macro {ran}x to EOF") };
                self.diagnostics.record(LogCategory::UiAction, "macro.play_eof", format!("times={ran}"));
            }
            Err(err) => {
                self.status_note = err.to_string();
                self.diagnostics.record(LogCategory::Error, "macro.play_eof", err.to_string());
            }
        }
    }

    pub(crate) fn split_pane_in_direction(&mut self, pane: PaneId, dir: SplitDirection) {
        if self.prefs.workbench_tier == WorkbenchTier::Minimal {
            self.status_note = tr("Switch to Standard or Workspace mode for Split View").to_owned();
            return;
        }
        let Some(doc_id) = self.split.active_doc_id().or_else(|| self.engine.active_document().map(|d| d.id)) else {
            return;
        };
        let _ = self.split.split_pane(pane, dir, doc_id);
        self.status_note = format!("Split view ({} groups)", self.split.pane_count());
        self.diagnostics.record(LogCategory::UiAction, "split.open", format!("dir={dir:?} panes={}", self.split.pane_count()));
    }

    pub(crate) fn close_split_pane(&mut self, pane: PaneId) {
        if let Some(doc_id) = self.split.close_pane(pane) {
            self.sync_engine_to_doc(doc_id);
            self.status_note = format!("Closed pane ({} remaining)", self.split.pane_count());
            self.diagnostics.record(LogCategory::UiAction, "split.close", format!("panes={}", self.split.pane_count()));
        }
    }

    pub(crate) fn focus_next_pane(&mut self, forward: bool) {
        if let Some(doc_id) = self.split.focus_cycle(forward) {
            self.sync_engine_to_doc(doc_id);
            self.diagnostics.record(LogCategory::UiAction, "split.focus", format!("pane={:?}", self.split.active_pane()));
        }
    }

    pub(crate) fn record_mru_doc(&mut self, doc_id: DocumentId) {
        self.mru_tabs.retain(|&id| id != doc_id);
        self.mru_tabs.insert(0, doc_id);
        let valid: HashSet<DocumentId> = self.engine.documents().iter().map(|d| d.id).collect();
        self.mru_tabs.retain(|id| valid.contains(id));
    }

    pub(crate) fn cycle_mru_tab(&mut self) {
        let active_id = self.engine.active_document().map(|d| d.id);
        let valid: HashSet<DocumentId> = self.engine.documents().iter().map(|d| d.id).collect();
        self.mru_tabs.retain(|id| valid.contains(id));
        let target = self
            .mru_tabs
            .iter()
            .copied()
            .find(|&id| Some(id) != active_id)
            .or_else(|| self.engine.documents().iter().map(|d| d.id).find(|&id| Some(id) != active_id));
        if let Some(target_id) = target {
            self.split.open_doc_in_active_pane(target_id, true);
            self.sync_engine_to_doc(target_id);
        }
    }

    pub(crate) fn sync_engine_to_doc(&mut self, doc_id: DocumentId) {
        self.record_mru_doc(doc_id);
        if self.engine.active_document().is_some_and(|d| d.id == doc_id) {
            return;
        }
        if let Some(index) = self.doc_index(doc_id) {
            let _ = self.engine.execute(Command::SwitchTab { index });
            if self.find_replace.open {
                self.recompute_search_matches();
            }
        }
    }

    pub(crate) fn compare_active_with_disk(&mut self) {
        let Some(doc) = self.engine.active_document() else {
            return;
        };
        let Some(path) = doc.path.clone() else {
            self.status_note = String::from("Save the file first to compare with disk");
            return;
        };
        let title = doc.title.clone();
        let current = doc.buffer.text();
        match read_file_auto(&path) {
            Ok(disk) => {
                let session = DiffSession::new(format!("{title} (Disk)"), disk.text, format!("{title} (Buffer)"), current);
                self.status_note = format!("Diff: +{} -{} lines", session.side_by_side.insertions, session.side_by_side.deletions);
                self.diagnostics.record(LogCategory::UiAction, "diff.disk", self.status_note.clone());
                self.diff_session = Some(session);
            }
            Err(err) => {
                self.status_note = format!("Compare failed: {err}");
            }
        }
    }

    pub(crate) fn compare_active_with_tab(&mut self, other_id: DocumentId) {
        let Some(active_id) = self.engine.active_document().map(|d| d.id) else {
            return;
        };
        if active_id == other_id {
            return;
        }
        // Hydrate the target tab if it is still lazy-loaded, then restore active tab focus.
        let prev_idx = self.engine.active_index();
        if let Some(other_idx) = self.doc_index(other_id)
            && self.engine.documents().get(other_idx).is_some_and(|d| d.pending_load)
        {
            let _ = self.engine.execute(Command::SwitchTab { index: other_idx });
            if let Some(prev) = prev_idx {
                let _ = self.engine.execute(Command::SwitchTab { index: prev });
            }
        }
        let Some(left) = self.engine.documents().iter().find(|d| d.id == active_id) else {
            return;
        };
        let Some(right) = self.engine.documents().iter().find(|d| d.id == other_id) else {
            return;
        };
        let session = DiffSession::new(left.title.clone(), left.buffer.text(), right.title.clone(), right.buffer.text());
        self.status_note = format!("Diff: +{} -{} lines", session.side_by_side.insertions, session.side_by_side.deletions);
        self.diagnostics.record(LogCategory::UiAction, "diff.tabs", self.status_note.clone());
        self.diff_session = Some(session);
    }

    pub(crate) fn compare_active_with_file(&mut self, ctx: &egui::Context, other_path: &std::path::Path) {
        let Some(doc) = self.engine.active_document() else {
            return;
        };
        let active_title = doc.title.clone();
        let active_text = doc.buffer.text();
        match read_file_auto(other_path) {
            Ok(other) => {
                let other_title = other_path.file_name().map_or_else(|| other_path.display().to_string(), |n| n.to_string_lossy().into_owned());
                if active_text.len() + other.text.len() >= ASYNC_DIFF_THRESHOLD_BYTES {
                    self.workers.spawn_diff(ctx, active_title, active_text, other_title, other.text, &mut self.notifications);
                } else {
                    let session = DiffSession::new(active_title, active_text, other_title, other.text);
                    self.status_note = format!("Diff: +{} -{} lines", session.side_by_side.insertions, session.side_by_side.deletions);
                    self.diagnostics.record(LogCategory::UiAction, "diff.file", self.status_note.clone());
                    self.diff_session = Some(session);
                }
            }
            Err(err) => {
                let msg = err.to_string();
                self.status_note = format!("Compare failed: {msg}");
                self.notifications.push_error(tr("Compare failed"), msg);
            }
        }
    }

    pub(crate) fn execute_palette_command(&mut self, ctx: &egui::Context, cmd: PaletteCommand) {
        match cmd {
            PaletteCommand::NewTab => self.apply_menu_action(ctx, MenuAction::Command(Command::NewTab)),
            PaletteCommand::OpenFile => self.apply_menu_action(ctx, MenuAction::OpenDialog),
            PaletteCommand::OpenFolder => self.apply_menu_action(ctx, MenuAction::OpenFolderDialog),
            PaletteCommand::OpenSettings => self.apply_menu_action(ctx, MenuAction::OpenSettings),
            PaletteCommand::CustomizeToolbar => self.apply_menu_action(ctx, MenuAction::OpenToolbarSettings),
            PaletteCommand::ModeMinimal => self.apply_menu_action(ctx, MenuAction::SetWorkbenchTier(WorkbenchTier::Minimal)),
            PaletteCommand::ModeStandard => self.apply_menu_action(ctx, MenuAction::SetWorkbenchTier(WorkbenchTier::Standard)),
            PaletteCommand::ModeWorkspace => self.apply_menu_action(ctx, MenuAction::SetWorkbenchTier(WorkbenchTier::Workspace)),
            PaletteCommand::Save => self.apply_menu_action(ctx, MenuAction::SaveSmart),
            PaletteCommand::SaveAs => self.apply_menu_action(ctx, MenuAction::SaveAsDialog),
            PaletteCommand::SaveAll => self.apply_menu_action(ctx, MenuAction::Command(Command::SaveAll)),
            PaletteCommand::ExportPdf => self.apply_menu_action(ctx, MenuAction::ExportPdfDialog),
            PaletteCommand::CloseTab => self.apply_menu_action(ctx, MenuAction::CloseActiveTab),
            PaletteCommand::Find => self.apply_menu_action(ctx, MenuAction::OpenFind { replace: false }),
            PaletteCommand::Replace => self.apply_menu_action(ctx, MenuAction::OpenFind { replace: true }),
            PaletteCommand::FindInFiles => self.apply_menu_action(ctx, MenuAction::OpenFindInFiles),
            PaletteCommand::GoToLine => self.apply_menu_action(ctx, MenuAction::OpenGoToLine),
            PaletteCommand::BookmarkAll => {
                let query = self.find_replace.query.clone();
                let options = self.find_replace.options.clone();
                self.run_command(Command::BookmarkAllMatches { query, options });
            }
            PaletteCommand::ExtractMatchingLines => {
                let query = self.find_replace.query.clone();
                let options = self.find_replace.options.clone();
                self.run_command(Command::ExtractMatchingLines { query, options, include_line_numbers: true });
            }
            PaletteCommand::ToggleBookmark => self.apply_menu_action(ctx, MenuAction::ToggleBookmarkAtCaret),
            PaletteCommand::NextBookmark => self.apply_menu_action(ctx, MenuAction::JumpBookmark { forward: true }),
            PaletteCommand::PrevBookmark => self.apply_menu_action(ctx, MenuAction::JumpBookmark { forward: false }),
            PaletteCommand::ClearBookmarks => self.apply_menu_action(ctx, MenuAction::Command(Command::ClearBookmarks)),
            PaletteCommand::Split(dir) => self.apply_menu_action(ctx, MenuAction::SplitPane(dir)),
            PaletteCommand::ToggleSyncScroll => self.apply_menu_action(ctx, MenuAction::ToggleSyncScroll),
            PaletteCommand::FocusNextPane => self.apply_menu_action(ctx, MenuAction::FocusNextPane),
            PaletteCommand::CloseActivePane => self.apply_menu_action(ctx, MenuAction::CloseActivePane),
            PaletteCommand::ResetSinglePane => self.apply_menu_action(ctx, MenuAction::ResetSinglePane),
            PaletteCommand::CompareWithDisk => self.apply_menu_action(ctx, MenuAction::CompareWithDisk),
            PaletteCommand::CompareSplitPanes => self.apply_menu_action(ctx, MenuAction::CompareSplitPanes),
            PaletteCommand::CloseDiff => self.apply_menu_action(ctx, MenuAction::CloseDiff),
            PaletteCommand::ToggleWordWrap => self.apply_menu_action(ctx, MenuAction::ToggleWordWrap),
            PaletteCommand::ToggleFollowTail => self.apply_menu_action(ctx, MenuAction::ToggleFollowTail),
            PaletteCommand::ExtractLogErrors => self.run_command(Command::ExtractMatchingLines {
                query: r"\b(ERROR|FATAL|CRITICAL|PANIC)\b".to_owned(),
                options: textcraft_search::SearchOptions { mode: textcraft_search::SearchMode::Regex, case_sensitive: false, whole_word: false },
                include_line_numbers: true,
            }),
            PaletteCommand::ExtractLogWarnErrors => self.run_command(Command::ExtractMatchingLines {
                query: r"\b(WARN|WARNING|ERROR|FATAL|CRITICAL|PANIC)\b".to_owned(),
                options: textcraft_search::SearchOptions { mode: textcraft_search::SearchMode::Regex, case_sensitive: false, whole_word: false },
                include_line_numbers: true,
            }),
            PaletteCommand::ToggleLineNumbers => self.apply_menu_action(ctx, MenuAction::ToggleGutter),
            PaletteCommand::ToggleWhitespace => self.apply_menu_action(ctx, MenuAction::ToggleWhitespace),
            PaletteCommand::FoldAll => self.apply_menu_action(ctx, MenuAction::Command(Command::FoldAll)),
            PaletteCommand::UnfoldAll => self.apply_menu_action(ctx, MenuAction::Command(Command::UnfoldAll)),
            PaletteCommand::DuplicateLines => self.apply_menu_action(ctx, MenuAction::Command(Command::DuplicateLines)),
            PaletteCommand::DeleteLines => self.apply_menu_action(ctx, MenuAction::Command(Command::DeleteLines)),
            PaletteCommand::SortLinesAsc => self.apply_menu_action(ctx, MenuAction::Command(Command::SortLines { descending: false })),
            PaletteCommand::SortLinesDesc => self.apply_menu_action(ctx, MenuAction::Command(Command::SortLines { descending: true })),
            PaletteCommand::SortLinesNumericAsc => self.apply_menu_action(ctx, MenuAction::Command(Command::SortLinesNumeric { descending: false })),
            PaletteCommand::SortLinesNumericDesc => self.apply_menu_action(ctx, MenuAction::Command(Command::SortLinesNumeric { descending: true })),
            PaletteCommand::DeduplicateLines => self.apply_menu_action(ctx, MenuAction::Command(Command::DeduplicateLines)),
            PaletteCommand::ReverseLines => self.apply_menu_action(ctx, MenuAction::Command(Command::ReverseLines)),
            PaletteCommand::JoinLines => self.apply_menu_action(ctx, MenuAction::Command(Command::JoinLines { separator: " ".to_owned() })),
            PaletteCommand::NumberLines => {
                self.apply_menu_action(ctx, MenuAction::Command(Command::NumberLines { start: 1, step: 1, pad_width: 0, separator: ". ".to_owned() }))
            }
            PaletteCommand::TrimLeadingWhitespace => self.apply_menu_action(ctx, MenuAction::Command(Command::TrimLeadingWhitespace)),
            PaletteCommand::TrimTrailingWhitespace => self.apply_menu_action(ctx, MenuAction::Command(Command::TrimTrailingWhitespace)),
            PaletteCommand::RemoveEmptyLines => self.apply_menu_action(ctx, MenuAction::Command(Command::RemoveEmptyLines)),
            PaletteCommand::FormatJsonPretty => {
                self.apply_menu_action(ctx, MenuAction::Command(Command::FormatJson { pretty: true, indent: self.editor_config.tab_width }))
            }
            PaletteCommand::MinifyJson => self.apply_menu_action(ctx, MenuAction::Command(Command::FormatJson { pretty: false, indent: 2 })),
            PaletteCommand::FormatXmlPretty => {
                self.apply_menu_action(ctx, MenuAction::Command(Command::FormatXml { pretty: true, indent: self.editor_config.tab_width }))
            }
            PaletteCommand::MinifyXml => self.apply_menu_action(ctx, MenuAction::Command(Command::FormatXml { pretty: false, indent: 2 })),
            PaletteCommand::FormatToml => self.apply_menu_action(ctx, MenuAction::Command(Command::FormatToml)),
            PaletteCommand::OpenQuickSwitcher => self.apply_menu_action(ctx, MenuAction::OpenQuickSwitcher),
            PaletteCommand::ToggleLiveFilter => self.apply_menu_action(ctx, MenuAction::ToggleLiveFilter),
            PaletteCommand::ToggleOutline => self.apply_menu_action(ctx, MenuAction::ToggleOutline),
            PaletteCommand::ToggleMarkdownPreview => self.apply_menu_action(ctx, MenuAction::ToggleMarkdownPreview),
            PaletteCommand::ToggleMarkdownLive => self.apply_menu_action(ctx, MenuAction::ToggleMarkdownLive),
            PaletteCommand::ToggleRainbowCsv => self.apply_menu_action(ctx, MenuAction::ToggleRainbowCsv),
            PaletteCommand::Base64Encode => self.apply_menu_action(ctx, MenuAction::Command(Command::Base64Transform { encode: true })),
            PaletteCommand::Base64Decode => self.apply_menu_action(ctx, MenuAction::Command(Command::Base64Transform { encode: false })),
            PaletteCommand::UrlEncode => self.apply_menu_action(ctx, MenuAction::Command(Command::UrlTransform { encode: true })),
            PaletteCommand::UrlDecode => self.apply_menu_action(ctx, MenuAction::Command(Command::UrlTransform { encode: false })),
            PaletteCommand::UnicodeEscape => self.apply_menu_action(ctx, MenuAction::Command(Command::UnicodeEscape { escape: true })),
            PaletteCommand::UnicodeUnescape => self.apply_menu_action(ctx, MenuAction::Command(Command::UnicodeEscape { escape: false })),
            PaletteCommand::AlignByEquals => {
                self.apply_menu_action(ctx, MenuAction::Command(Command::AlignByDelimiter { delimiter: "=".to_owned() }))
            }
            PaletteCommand::AlignByColon => self.apply_menu_action(ctx, MenuAction::Command(Command::AlignByDelimiter { delimiter: ":".to_owned() })),
            PaletteCommand::AlignColumnsComma => {
                self.apply_menu_action(ctx, MenuAction::Command(Command::AlignByDelimiter { delimiter: ",".to_owned() }))
            }
            PaletteCommand::AlignColumnsTab => {
                self.apply_menu_action(ctx, MenuAction::Command(Command::AlignByDelimiter { delimiter: "\t".to_owned() }))
            }
            PaletteCommand::ToggleMacroRecording => self.toggle_macro_recording(),
            PaletteCommand::PlayMacro => self.play_macro(1),
            PaletteCommand::PlayMacro5x => self.play_macro(5),
            PaletteCommand::PlayMacroUntilEof => self.play_macro_until_eof(),
            PaletteCommand::ToggleLineComment => self.apply_menu_action(ctx, MenuAction::Command(Command::ToggleLineComment)),
            PaletteCommand::Uppercase => self.apply_menu_action(ctx, MenuAction::Command(Command::TransformCase { uppercase: true })),
            PaletteCommand::Lowercase => self.apply_menu_action(ctx, MenuAction::Command(Command::TransformCase { uppercase: false })),
            PaletteCommand::ZoomIn => self.apply_menu_action(ctx, MenuAction::ZoomIn),
            PaletteCommand::ZoomOut => self.apply_menu_action(ctx, MenuAction::ZoomOut),
            PaletteCommand::ZoomReset => self.apply_menu_action(ctx, MenuAction::ZoomReset),
            PaletteCommand::ModeDark => self.apply_menu_action(ctx, MenuAction::SetMode(ModeChoice::Dark)),
            PaletteCommand::ModeLight => self.apply_menu_action(ctx, MenuAction::SetMode(ModeChoice::Light)),
            PaletteCommand::ToggleHighContrast => self.apply_menu_action(ctx, MenuAction::ToggleHighContrast),
            PaletteCommand::RegisterShellContextMenu => self.register_windows_context_menu(),
            PaletteCommand::UnregisterShellContextMenu => self.unregister_windows_context_menu(),
            PaletteCommand::CheckForUpdates => self.updater.check_now_interactive(ctx, &mut self.notifications),
        }
    }

    pub(crate) fn open_find_with_selection(&mut self, replace: bool) {
        if let Some(doc) = self.engine.active_document() {
            let sel = doc.buffer.selections().primary();
            if !sel.is_empty()
                && let (Ok(sb), Ok(eb)) = (doc.buffer.char_to_byte(sel.start()), doc.buffer.char_to_byte(sel.end()))
            {
                let selected = doc.buffer.slice(sel.start(), sel.end()).unwrap_or_default();
                if selected.contains('\n') || selected.contains('\r') {
                    self.find_replace.in_selection = true;
                    self.find_replace.selection_scope = Some((sb, eb));
                } else {
                    self.find_replace.in_selection = false;
                    self.find_replace.selection_scope = Some((sb, eb));
                    if sel.len() <= 200 {
                        self.find_replace.query = selected;
                    }
                }
            } else {
                self.find_replace.in_selection = false;
                self.find_replace.selection_scope = None;
            }
        }
        let target_tab = if replace { SearchStudioTab::Replace } else { SearchStudioTab::Find };
        self.find_replace.open_tab(target_tab);
        self.recompute_search_matches();
    }

    pub(crate) fn apply_settings_action(&mut self, ctx: &egui::Context, action: SettingsAction) {
        match action {
            SettingsAction::SelectSection(section) => self.settings_section = section,
            SettingsAction::SetLanguage(pref) => {
                crate::i18n::set_language_pref(pref);
                self.settings_dirty = true;
                ctx.request_repaint();
            }
            SettingsAction::SetMode(mode) => self.set_suite_mode(ctx, mode),
            SettingsAction::SetHighContrast(high) => {
                self.set_suite_contrast(ctx, if high { ContrastChoice::High } else { ContrastChoice::Standard });
            }
            SettingsAction::PickTheme(idx) => {
                if let Some(theme) = builtins().get(idx) {
                    self.pick_suite_theme(ctx, theme);
                }
            }
            SettingsAction::SetAccentPreset(preset) => {
                self.accent_preset = preset;
                self.env = self.env.clone().accent(accent_rgba_for_preset(&self.accent_preset));
                self.settings_dirty = true;
                ctx.request_repaint();
            }
            SettingsAction::SetDensity(density) => {
                self.env.density = density;
                self.settings_dirty = true;
                ctx.request_repaint();
            }
            SettingsAction::SetShowStatusBar(on) => {
                self.prefs.show_status_bar = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetWorkbenchTier(tier) => self.set_workbench_tier(tier),
            SettingsAction::SetToolbarConfig(cfg) => {
                self.prefs.toolbar = cfg;
                self.settings_dirty = true;
            }
            SettingsAction::SetMarkdownStyle(style) => {
                self.prefs.markdown_style = style;
                self.settings_dirty = true;
                ctx.request_repaint();
            }
            SettingsAction::SetUiScale(scale) => {
                self.prefs.ui_scale = scale;
                self.settings_dirty = true;
                ctx.request_repaint();
            }
            SettingsAction::SetRefreshRateMode(mode) => {
                self.prefs.refresh_rate_mode = mode;
                self.editor_config.refresh_rate_mode = mode;
                self.settings_dirty = true;
                self.status_note = tr("Refresh mode updated (swapchain latency applies on next launch)").to_owned();
                ctx.request_repaint();
            }
            SettingsAction::SetSmoothScrolling(on) => {
                self.prefs.smooth_scrolling = on;
                self.editor_config.smooth_scrolling = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetPixelSharpRendering(on) => {
                self.prefs.pixel_sharp_rendering = on;
                self.editor_config.pixel_sharp_rendering = on;
                self.settings_dirty = true;
                ctx.request_repaint();
            }
            SettingsAction::SetFontFamily(family) => {
                self.font_family = family;
                self.editor_config.font_revision = self.editor_config.font_revision.wrapping_add(1);
                self.settings_dirty = true;
                fonts::ensure_os_fonts_installed(ctx, &self.font_family);
                ctx.request_repaint();
            }
            SettingsAction::SetFontSize(size) => {
                self.editor_config.font_size = ((size * 2.0).round() / 2.0).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
                self.settings_dirty = true;
            }
            SettingsAction::SetLineHeight(scale) => {
                self.editor_config.line_height_scale = scale.clamp(1.15, 2.2);
                self.settings_dirty = true;
            }
            SettingsAction::SetMouseWheelZoom(on) => {
                self.prefs.mouse_wheel_zoom = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetMiddleClickResetZoom(on) => {
                self.prefs.middle_click_reset_zoom = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetWordWrap(on) => {
                self.editor_config.word_wrap = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetShowGutter(on) => {
                self.editor_config.show_gutter = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetRelativeLineNumbers(on) => {
                self.editor_config.relative_line_numbers = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetHighlightCurrentLine(on) => {
                self.editor_config.highlight_current_line = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetHighlightMatchingBrackets(on) => {
                self.editor_config.highlight_matching_brackets = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetHighlightWordOccurrences(on) => {
                self.editor_config.highlight_word_occurrences = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetShowOverviewMarks(on) => {
                self.editor_config.show_overview_marks = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetShowIndentGuides(on) => {
                self.editor_config.show_indent_guides = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetShowWhitespace(on) => {
                self.editor_config.show_whitespace = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetRulerColumn(col) => {
                self.editor_config.ruler_column = if col == 0 { 0 } else { col.clamp(40, 200) };
                self.settings_dirty = true;
            }
            SettingsAction::SetScrollPastEnd(on) => {
                self.editor_config.scroll_past_end = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetCursorStyle(style) => {
                self.editor_config.cursor_style = style;
                self.settings_dirty = true;
            }
            SettingsAction::SetCursorWidth(w) => {
                self.editor_config.cursor_width = w.clamp(1.0, 4.0);
                self.settings_dirty = true;
            }
            SettingsAction::SetAutoIndent(on) => {
                self.editor_config.auto_indent = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetAutoCloseBrackets(on) => {
                self.editor_config.auto_close_brackets = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetExpandTabs(on) => {
                self.editor_config.expand_tabs = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetTabWidth(width) => {
                self.editor_config.tab_width = width.clamp(1, 16);
                self.settings_dirty = true;
            }
            SettingsAction::SetDefaultLineEnding(pref) => {
                self.prefs.default_line_ending = pref;
                self.settings_dirty = true;
            }
            SettingsAction::SetDefaultEncoding(pref) => {
                self.prefs.default_encoding = pref;
                self.settings_dirty = true;
            }
            SettingsAction::SetTrimTrailingWhitespaceOnSave(on) => {
                self.prefs.trim_trailing_whitespace_on_save = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetEnsureFinalNewlineOnSave(on) => {
                self.prefs.ensure_final_newline_on_save = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetRestoreSessionOnStartup(on) => {
                self.prefs.restore_session_on_startup = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetCloseWithoutPromptKeepDrafts(on) => {
                self.prefs.close_without_prompt_keep_drafts = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetAutoSaveOnFocusLoss(on) => {
                self.prefs.auto_save_on_focus_loss = on;
                self.settings_dirty = true;
            }
            SettingsAction::ClearRecentFiles => {
                self.recent_files.clear();
                self.settings_dirty = true;
                self.status_note = tr("Cleared recent files").to_owned();
            }
            SettingsAction::SetSyncScroll(on) => {
                self.prefs.sync_scroll = on;
                self.split.sync_scroll = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetDragToSplit(on) => {
                self.prefs.drag_to_split = on;
                self.split.drag_to_split = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetLargeFileThresholdMib(mib) => {
                self.editor_config.large_file_threshold_mib = mib.clamp(4, 128);
                self.settings_dirty = true;
            }
            SettingsAction::SetExternalChangePolicy(policy) => {
                self.prefs.external_change_policy = policy;
                if policy == ExternalChangePolicy::Ignore {
                    self.externally_changed.clear();
                }
                self.settings_dirty = true;
            }
            SettingsAction::SetShortcut(id, binding) => {
                self.keymap.set_override(id, binding);
                self.settings_dirty = true;
            }
            SettingsAction::ResetShortcut(id) => {
                self.keymap.reset(id);
                self.settings_dirty = true;
            }
            SettingsAction::ResetAllShortcuts => {
                self.keymap.reset_all();
                self.settings_dirty = true;
                self.status_note = tr("Restored default shortcuts").to_owned();
            }
            SettingsAction::RegisterShellContextMenu => self.register_windows_context_menu(),
            SettingsAction::UnregisterShellContextMenu => self.unregister_windows_context_menu(),
            SettingsAction::SetAutoCheckUpdates(on) => {
                self.prefs.auto_check_updates = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetUpdateDownloadThreads(threads) => {
                self.prefs.update_download_threads = threads.clamp(1, 8);
                self.sync_updater_prefs();
                self.settings_dirty = true;
            }
            SettingsAction::SetUpdateIncludePrereleases(on) => {
                self.prefs.update_include_prereleases = on;
                self.sync_updater_prefs();
                self.settings_dirty = true;
            }
            SettingsAction::SetUpdateMirrorPrefix(prefix) => {
                self.prefs.update_mirror_prefix = prefix.trim().to_owned();
                self.sync_updater_prefs();
                self.settings_dirty = true;
            }
            SettingsAction::CheckForUpdatesNow => {
                self.sync_updater_prefs();
                self.updater.check_now_interactive(ctx, &mut self.notifications);
            }
            SettingsAction::ResetAllSettings => {
                let defaults = PersistedSettings::default();
                let default_density = defaults.density();
                self.editor_config = defaults.to_editor_config();
                self.editor_config.font_revision = self.editor_config.font_revision.wrapping_add(1);
                self.prefs = defaults.prefs;
                self.sync_updater_prefs();
                self.set_workbench_tier(self.prefs.workbench_tier);
                self.keymap = defaults.keymap;
                self.split.sync_scroll = self.prefs.sync_scroll;
                self.split.drag_to_split = self.prefs.drag_to_split;
                self.font_family = defaults.font_family;
                self.accent_preset = defaults.accent_preset;
                self.env = self.env.clone().accent(accent_rgba_for_preset(&self.accent_preset));
                self.env.density = default_density;
                fonts::ensure_os_fonts_installed(ctx, &self.font_family);
                self.settings_dirty = true;
                self.status_note = tr("Restored default settings").to_owned();
                self.notifications.push_info(tr("Settings reset"), tr("All TextCraft settings were restored to defaults."));
                ctx.request_repaint();
            }
        }
    }

    pub(crate) fn register_windows_context_menu(&mut self) {
        match resolve_gui_executable(None).and_then(|exe| install_windows_context_menu(&exe, DEFAULT_CONTEXT_MENU_LABEL)) {
            Ok(msg) => {
                self.shell_status = Some(query_shell_integration_status());
                self.shell_feedback = Some(msg.clone());
                self.status_note = msg.clone();
                self.notifications.push_success(tr("Windows Context Menu"), msg.clone());
                self.diagnostics.record(LogCategory::UiAction, "shell.register", msg);
            }
            Err(err) => {
                self.shell_feedback = Some(err.clone());
                self.status_note = err.clone();
                self.notifications.push_error(tr("Windows Context Menu"), err.clone());
                self.diagnostics.record(LogCategory::Warning, "shell.register.error", err);
            }
        }
    }

    pub(crate) fn unregister_windows_context_menu(&mut self) {
        match uninstall_windows_context_menu() {
            Ok(msg) => {
                self.shell_status = Some(query_shell_integration_status());
                self.shell_feedback = Some(msg.clone());
                self.status_note = msg.clone();
                self.notifications.push_info(tr("Windows Context Menu"), msg.clone());
                self.diagnostics.record(LogCategory::UiAction, "shell.unregister", msg);
            }
            Err(err) => {
                self.shell_feedback = Some(err.clone());
                self.status_note = err.clone();
                self.notifications.push_error(tr("Windows Context Menu"), err.clone());
                self.diagnostics.record(LogCategory::Warning, "shell.unregister.error", err);
            }
        }
    }

    pub(crate) fn request_close_tab(&mut self, pane: PaneId, doc_id: DocumentId) {
        if doc_id == SETTINGS_DOC_ID {
            let _ = self.split.close_tab_in_pane(pane, doc_id);
            return;
        }
        if let Some((key, entry)) = self.engine.capture_file_state(doc_id) {
            self.file_states.record(key, entry);
            self.file_states_dirty = true;
        }
        let is_last_view = self.split.doc_view_count(doc_id) <= 1;
        let is_dirty = self.engine.documents().iter().find(|d| d.id == doc_id).is_some_and(textcraft_engine::Document::is_dirty);
        if is_last_view && is_dirty && !self.prefs.close_without_prompt_keep_drafts {
            self.sync_engine_to_doc(doc_id);
            self.pending_close = Some((pane, doc_id));
        } else {
            self.force_close_tab(pane, doc_id);
        }
    }

    pub(crate) fn force_close_tab(&mut self, pane: PaneId, doc_id: DocumentId) {
        if self.split.close_tab_in_pane(pane, doc_id) {
            if let Some(md) = self.markdown.as_mut() {
                md.remove_doc(doc_id);
            }
            if let Some(index) = self.doc_index(doc_id) {
                self.run_command(Command::CloseTab { index });
            }
        } else if let Some(active) = self.split.active_doc_id() {
            self.sync_engine_to_doc(active);
        }
    }

    pub(crate) fn compare_split_panes(&mut self) {
        let Some(active_id) = self.split.active_doc_id() else {
            return;
        };
        if let Some(other) = self.engine.documents().iter().find(|d| d.id != active_id && self.split.doc_view_count(d.id) > 0) {
            let other_id = other.id;
            self.compare_active_with_tab(other_id);
        } else {
            self.status_note = String::from("Open two different files in split panes to compare them");
        }
    }
}
