//! ArtCraft-native `egui` workbench for TextCraft built directly on `craft-ui` and `craft-theme`.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod editor_view;
pub mod palette;
pub mod panels;
pub mod storage;
pub mod watcher;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use craft_behavior::placement::Defaults;
use craft_theme::{ContrastChoice, ModeChoice, ThemeDef, builtins};
use craft_ui::contract::BodyCx;
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::runtime::frame::{FrameInput, FrameOutput};
use craft_ui::shell::AppShell;
use craft_ui::shell::app::{AppSpec, ShellApp};
use craft_ui::shell::embed::CloseDecision;
use egui::{Key, Ui};
use textcraft_buffer::{LineEnding, Position, Selection};
use textcraft_encoding::TextEncoding;
use textcraft_engine::{Command, Engine};
use textcraft_search::{DirectorySearchOptions, find_all, search_directory};
use textcraft_syntax::available_languages;
use web_time::Instant;

use crate::editor_view::{EditorAction, EditorConfig, EditorFrame, EditorViewState, show_editor_view};
use crate::palette::EditorPalette;
use crate::panels::{
    FindInFilesEvent, FindInFilesState, FindReplaceEvent, FindReplaceState, GoToLineState, show_find_in_files_panel, show_find_replace_bar,
    show_goto_line_bar,
};
use crate::storage::{SuiteThemeBridge, default_session_path, default_settings_path, load_editor_config, save_editor_config};
use crate::watcher::FileWatcher;

/// Default reverse-DNS bundle identifier for TextCraft (Community Craft App convention).
pub const APP_ID: &str = "io.github.textcraft.textcraft";
/// Window title.
pub const APP_TITLE: &str = "TextCraft";
/// Environment variable set by ArtCraft Launcher when managing updates for TextCraft.
pub const MANAGED_BY_ENV: &str = "TEXTCRAFT_MANAGED_BY";
/// Initial desktop window dimensions.
pub const DEFAULT_WINDOW: [f32; 2] = [1220.0, 780.0];
/// Minimum desktop window dimensions.
pub const MIN_WINDOW: [f32; 2] = [560.0, 400.0];

const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(15);
const THEME_SYNC_INTERVAL: Duration = Duration::from_secs(2);

const POPULAR_LANGUAGES: &[&str] = &[
    "Plain Text",
    "Rust",
    "Markdown",
    "JSON",
    "TOML",
    "YAML",
    "Python",
    "JavaScript",
    "HTML",
    "CSS",
    "XML",
    "C++",
    "SQL",
    "Bourne Again Shell (bash)",
];

/// Startup configuration passed by `apps/textcraft`.
#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    /// Files supplied on the command line.
    pub initial_files: Vec<PathBuf>,
    /// Skip loading/saving the user's previous session snapshot (`--no-session`).
    pub no_session: bool,
    /// Value of `TEXTCRAFT_MANAGED_BY` when launched/managed by ArtCraft Launcher.
    pub managed_by: Option<String>,
}

enum DialogReply {
    OpenFiles(Vec<PathBuf>),
    SaveAs(PathBuf),
    PickSearchFolder(PathBuf),
}

/// Builds the `craft-ui` [`AppSpec`] for the desktop application.
#[must_use]
pub fn app_spec() -> AppSpec {
    AppSpec::new(APP_ID, APP_TITLE, Defaults::new(DEFAULT_WINDOW, MIN_WINDOW))
}

/// Top-level `craft-ui` shell state for TextCraft.
pub struct TextCraftApp {
    env: RootEnv,
    suite_theme: SuiteThemeBridge,
    engine: Engine,
    editor_config: EditorConfig,
    editor_state: EditorViewState,
    find_replace: FindReplaceState,
    goto_line: GoToLineState,
    find_in_files: FindInFilesState,
    watcher: FileWatcher,
    externally_changed: HashSet<PathBuf>,
    session_path: Option<PathBuf>,
    settings_path: Option<PathBuf>,
    managed_by: Option<String>,
    status_note: String,
    dialog_rx: Option<Receiver<DialogReply>>,
    last_session_save: Instant,
    last_theme_sync: Instant,
    session_dirty: bool,
    settings_dirty: bool,
}

impl TextCraftApp {
    /// Creates a new TextCraft shell with full session recovery, Suite Theme sync and file watching.
    #[must_use]
    pub fn open_with_options(options: LaunchOptions) -> Self {
        let mut env = RootEnv::default();
        let suite_theme = SuiteThemeBridge::open(options.no_session);
        suite_theme.apply_to_env(&mut env);

        let settings_path = if options.no_session { None } else { default_settings_path() };
        let session_path = if options.no_session { None } else { default_session_path() };
        let editor_config = settings_path.as_deref().map_or_else(EditorConfig::default, load_editor_config);

        let mut engine = session_path.as_deref().and_then(|p| Engine::load_session(p).ok()).unwrap_or_else(Engine::new);
        let restored_tabs = engine.documents().len();

        let mut status_note = if let Some(manager) = &options.managed_by { format!("Ready · Managed by {manager}") } else { String::from("Ready") };

        let mut watcher = FileWatcher::new();
        for doc in engine.documents() {
            if let Some(path) = &doc.path {
                watcher.watch_file(path);
            }
        }

        let mut opened_cli_files = false;
        for path in options.initial_files {
            match engine.execute(Command::OpenFile { path: path.clone() }) {
                Ok(outcome) => {
                    watcher.watch_file(&path);
                    status_note = outcome.summary;
                    opened_cli_files = true;
                }
                Err(err) => status_note = format!("Could not open file: {err}"),
            }
        }
        // Close the default blank Untitled tab if fresh startup opened CLI files.
        if opened_cli_files
            && restored_tabs == 1
            && engine.documents().first().is_some_and(|d| d.path.is_none() && d.buffer.is_empty())
            && engine.documents().len() > 1
        {
            let _ = engine.execute(Command::CloseTab { index: 0 });
        }

        let now = Instant::now();
        Self {
            env,
            suite_theme,
            engine,
            editor_config,
            editor_state: EditorViewState::default(),
            find_replace: FindReplaceState::default(),
            goto_line: GoToLineState::default(),
            find_in_files: FindInFilesState::default(),
            watcher,
            externally_changed: HashSet::new(),
            session_path,
            settings_path,
            managed_by: options.managed_by,
            status_note,
            dialog_rx: None,
            last_session_save: now,
            last_theme_sync: now,
            session_dirty: false,
            settings_dirty: false,
        }
    }

    /// Convenience constructor opening `initial_files` with default session persistence enabled.
    #[must_use]
    pub fn open(initial_files: Vec<PathBuf>) -> Self {
        let managed_by = std::env::var(MANAGED_BY_ENV).ok().filter(|v| !v.trim().is_empty());
        Self::open_with_options(LaunchOptions { initial_files, no_session: false, managed_by })
    }

    fn run_command(&mut self, command: Command) {
        let is_save = matches!(command, Command::Save { .. } | Command::SaveAll);
        if let Command::Save { path_override: Some(ref p) } = command {
            self.watcher.note_self_save(p);
        } else if is_save && let Some(path) = self.engine.active_document().and_then(|d| d.path.as_ref()) {
            self.watcher.note_self_save(path);
        }

        match self.engine.execute(command) {
            Ok(outcome) => {
                self.status_note = outcome.summary;
                self.session_dirty = true;
                if let Some(path) = self.engine.active_document().and_then(|d| d.path.clone()) {
                    self.watcher.watch_file(&path);
                    if is_save {
                        let canon = std::fs::canonicalize(&path).unwrap_or(path);
                        let _ = self.externally_changed.remove(&canon);
                    }
                }
            }
            Err(err) => self.status_note = err.to_string(),
        }
        if self.find_replace.open {
            self.recompute_search_matches();
        }
    }

    fn persist_state_now(&mut self) {
        if let Some(path) = &self.session_path {
            let _ = self.engine.save_session(path);
            self.session_dirty = false;
            self.last_session_save = Instant::now();
        }
        if self.settings_dirty
            && let Some(path) = &self.settings_path
        {
            let _ = save_editor_config(path, self.editor_config);
            self.settings_dirty = false;
        }
    }

    fn poll_external_changes(&mut self) {
        for changed in self.watcher.drain_modified() {
            let matches_open = self
                .engine
                .documents()
                .iter()
                .any(|doc| doc.path.as_ref().is_some_and(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()) == changed));
            if matches_open {
                let _ = self.externally_changed.insert(changed);
            }
        }
    }

    fn active_doc_canonical_path(&self) -> Option<PathBuf> {
        let path = self.engine.active_document()?.path.as_ref()?;
        Some(std::fs::canonicalize(path).unwrap_or_else(|_| path.clone()))
    }

    fn recompute_search_matches(&mut self) {
        let Some(doc) = self.engine.active_document() else {
            self.find_replace.matches.clear();
            self.find_replace.active_match = None;
            return;
        };
        if self.find_replace.query.is_empty() {
            self.find_replace.matches.clear();
            self.find_replace.active_match = None;
            self.find_replace.error = None;
            return;
        }
        let text = doc.buffer.text();
        match find_all(&text, &self.find_replace.query, &self.find_replace.options) {
            Ok(hits) => {
                self.find_replace.error = None;
                self.find_replace.matches = hits;
                self.find_replace.active_match = if self.find_replace.matches.is_empty() {
                    None
                } else {
                    Some(self.find_replace.active_match.unwrap_or(0).min(self.find_replace.matches.len() - 1))
                };
            }
            Err(err) => {
                self.find_replace.matches.clear();
                self.find_replace.active_match = None;
                self.find_replace.error = Some(err.to_string());
            }
        }
    }

    fn jump_to_match(&mut self, forward: bool) {
        if self.find_replace.matches.is_empty() {
            self.recompute_search_matches();
        }
        let count = self.find_replace.matches.len();
        if count == 0 {
            return;
        }
        let next_idx = match self.find_replace.active_match {
            Some(i) if forward => (i + 1) % count,
            Some(i) => (i + count - 1) % count,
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
            if let Ok(pos) = doc.buffer.char_to_position(s_char) {
                self.editor_state.pending_scroll_line = Some(pos.line);
            }
            let _ = self.engine.execute(Command::SetSelection { selection: Selection::new(s_char, e_char) });
        }
    }

    fn replace_current_match(&mut self) {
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
            let replacement = self.find_replace.replacement.clone();
            self.run_command(Command::ReplaceRange { start: s_char, end: e_char, text: replacement });
            self.jump_to_match(true);
        }
    }

    fn spawn_open_dialog(&mut self, ctx: &egui::Context) {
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

    fn spawn_save_as_dialog(&mut self, ctx: &egui::Context) {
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

    fn spawn_pick_folder_dialog(&mut self, ctx: &egui::Context) {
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

    fn poll_dialogs(&mut self) {
        let Some(rx) = self.dialog_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(DialogReply::OpenFiles(paths)) => {
                self.dialog_rx = None;
                for path in paths {
                    self.run_command(Command::OpenFile { path });
                }
            }
            Ok(DialogReply::SaveAs(path)) => {
                self.dialog_rx = None;
                self.run_command(Command::Save { path_override: Some(path) });
            }
            Ok(DialogReply::PickSearchFolder(dir)) => {
                self.dialog_rx = None;
                self.find_in_files.directory = dir.display().to_string();
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.dialog_rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for path in dropped {
            self.run_command(Command::OpenFile { path });
        }
    }

    fn handle_global_shortcuts(&mut self, ctx: &egui::Context) {
        let (cmd, shift, keys) = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let shift = i.modifiers.shift;
            let pressed: Vec<Key> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed: true, .. } => Some(*key),
                    _ => None,
                })
                .collect();
            (cmd, shift, pressed)
        });
        if !cmd {
            return;
        }
        for key in keys {
            match key {
                Key::N => self.run_command(Command::NewTab),
                Key::O => self.spawn_open_dialog(ctx),
                Key::S if shift => self.spawn_save_as_dialog(ctx),
                Key::S => {
                    if self.engine.active_document().is_some_and(|d| d.path.is_some()) {
                        self.run_command(Command::Save { path_override: None });
                    } else {
                        self.spawn_save_as_dialog(ctx);
                    }
                }
                Key::W => {
                    if let Some(idx) = self.engine.active_index() {
                        self.run_command(Command::CloseTab { index: idx });
                    }
                }
                Key::F if shift => self.find_in_files.open = true,
                Key::F => {
                    self.find_replace.open = true;
                    self.find_replace.focus_query = true;
                    self.recompute_search_matches();
                }
                Key::H => {
                    self.find_replace.open = true;
                    self.find_replace.show_replace = true;
                    self.find_replace.focus_query = true;
                    self.recompute_search_matches();
                }
                Key::G => {
                    self.goto_line.open = true;
                    self.goto_line.focus_input = true;
                }
                Key::Plus | Key::Equals => {
                    self.editor_config.font_size = (self.editor_config.font_size + 1.0).min(32.0);
                    self.settings_dirty = true;
                }
                Key::Minus => {
                    self.editor_config.font_size = (self.editor_config.font_size - 1.0).max(9.0);
                    self.settings_dirty = true;
                }
                Key::Num0 => {
                    self.editor_config.font_size = 14.0;
                    self.settings_dirty = true;
                }
                _ => {}
            }
        }
    }

    fn pick_suite_theme(&mut self, theme: &ThemeDef) {
        self.suite_theme.pick_theme(theme, &mut self.env);
    }

    fn set_suite_mode(&mut self, mode: ModeChoice) {
        self.suite_theme.set_mode(mode, &mut self.env);
    }

    fn set_suite_contrast(&mut self, contrast: ContrastChoice) {
        self.suite_theme.set_contrast(contrast, &mut self.env);
    }
}

fn show_top_menu_bar(ui: &mut Ui, app: &mut TextCraftApp) {
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        ui.menu_button("File", |ui| {
            if ui.button("New Tab  (Ctrl+N)").clicked() {
                app.run_command(Command::NewTab);
                ui.close();
            }
            if ui.button("Open…  (Ctrl+O)").clicked() {
                app.spawn_open_dialog(&ctx);
                ui.close();
            }
            if ui.button("Save  (Ctrl+S)").clicked() {
                if app.engine.active_document().is_some_and(|d| d.path.is_some()) {
                    app.run_command(Command::Save { path_override: None });
                } else {
                    app.spawn_save_as_dialog(&ctx);
                }
                ui.close();
            }
            if ui.button("Save As…  (Ctrl+Shift+S)").clicked() {
                app.spawn_save_as_dialog(&ctx);
                ui.close();
            }
            if ui.button("Save All").clicked() {
                app.run_command(Command::SaveAll);
                ui.close();
            }
            ui.separator();
            if ui.button("Close Tab  (Ctrl+W)").clicked() {
                if let Some(idx) = app.engine.active_index() {
                    app.run_command(Command::CloseTab { index: idx });
                }
                ui.close();
            }
        });

        ui.menu_button("Edit", |ui| {
            if ui.button("Undo  (Ctrl+Z)").clicked() {
                app.run_command(Command::Undo);
                ui.close();
            }
            if ui.button("Redo  (Ctrl+Y)").clicked() {
                app.run_command(Command::Redo);
                ui.close();
            }
            ui.separator();
            let ro = app.engine.active_document().is_some_and(|d| d.read_only);
            if ui.checkbox(&mut { ro }, "Read-Only Mode").clicked() {
                app.run_command(Command::SetReadOnly { read_only: !ro });
                ui.close();
            }
        });

        ui.menu_button("Search", |ui| {
            if ui.button("Find…  (Ctrl+F)").clicked() {
                app.find_replace.open = true;
                app.find_replace.focus_query = true;
                app.recompute_search_matches();
                ui.close();
            }
            if ui.button("Replace…  (Ctrl+H)").clicked() {
                app.find_replace.open = true;
                app.find_replace.show_replace = true;
                app.find_replace.focus_query = true;
                app.recompute_search_matches();
                ui.close();
            }
            if ui.button("Find in Files…  (Ctrl+Shift+F)").clicked() {
                app.find_in_files.open = true;
                ui.close();
            }
            if ui.button("Go to Line…  (Ctrl+G)").clicked() {
                app.goto_line.open = true;
                app.goto_line.focus_input = true;
                ui.close();
            }
        });

        ui.menu_button("View", |ui| {
            if ui.checkbox(&mut app.editor_config.show_gutter, "Line Numbers").changed()
                || ui.checkbox(&mut app.editor_config.show_whitespace, "Show Whitespace").changed()
                || ui.checkbox(&mut app.editor_config.expand_tabs, "Insert Spaces for Tab").changed()
            {
                app.settings_dirty = true;
            }
            ui.separator();
            if ui.button("Zoom In  (Ctrl++)").clicked() {
                app.editor_config.font_size = (app.editor_config.font_size + 1.0).min(32.0);
                app.settings_dirty = true;
                ui.close();
            }
            if ui.button("Zoom Out  (Ctrl+-)").clicked() {
                app.editor_config.font_size = (app.editor_config.font_size - 1.0).max(9.0);
                app.settings_dirty = true;
                ui.close();
            }
            if ui.button("Reset Zoom  (Ctrl+0)").clicked() {
                app.editor_config.font_size = 14.0;
                app.settings_dirty = true;
                ui.close();
            }
        });

        ui.menu_button("Theme", |ui| {
            ui.label("Appearance (Synced with Craft Suite)");
            for (label, mode) in [("System", ModeChoice::System), ("Light", ModeChoice::Light), ("Dark", ModeChoice::Dark)] {
                if ui.selectable_label(app.env.mode == mode, label).clicked() {
                    app.set_suite_mode(mode);
                    ui.close();
                }
            }
            let hc = app.env.contrast == ContrastChoice::High;
            if ui.selectable_label(hc, "High Contrast").clicked() {
                app.set_suite_contrast(if hc { ContrastChoice::Standard } else { ContrastChoice::High });
                ui.close();
            }
            ui.separator();
            ui.label("ArtCraft Suite Themes");
            let active_id = app.env.theme_id().clone();
            for theme in builtins() {
                if ui.selectable_label(active_id == theme.id, &theme.name).clicked() {
                    app.pick_suite_theme(theme);
                    ui.close();
                }
            }
        });

        if let Some(manager) = &app.managed_by {
            ui.separator();
            ui.small(format!("Managed by {manager}"));
        }
    });
}

fn show_external_change_banner(ui: &mut Ui, app: &mut TextCraftApp) {
    let Some(canon) = app.active_doc_canonical_path() else {
        return;
    };
    if !app.externally_changed.contains(&canon) {
        return;
    }
    let encoding = app.engine.active_document().map_or(TextEncoding::Utf8, |d| d.encoding);
    ui.horizontal(|ui| {
        ui.strong("This file was modified outside TextCraft.");
        if ui.button("Reload from Disk").clicked() {
            app.run_command(Command::ReopenWithEncoding { encoding });
            let _ = app.externally_changed.remove(&canon);
        }
        if ui.button("Keep Current").clicked() {
            let _ = app.externally_changed.remove(&canon);
        }
    });
    ui.separator();
}

fn show_tab_strip(ui: &mut Ui, app: &mut TextCraftApp) {
    let mut switch_to = None;
    let mut close_idx = None;
    let active_idx = app.engine.active_index();

    ui.horizontal_wrapped(|ui| {
        for (idx, doc) in app.engine.documents().iter().enumerate() {
            let label = if doc.is_dirty() { format!("• {}", doc.title) } else { doc.title.clone() };
            let selected = active_idx == Some(idx);
            let resp = ui.selectable_label(selected, label);
            if resp.clicked() {
                switch_to = Some(idx);
            }
            if resp.middle_clicked() {
                close_idx = Some(idx);
            }
            if ui.small_button("×").on_hover_text("Close tab").clicked() {
                close_idx = Some(idx);
            }
            ui.separator();
        }
        if ui.small_button("+").on_hover_text("New Tab (Ctrl+N)").clicked() {
            app.run_command(Command::NewTab);
        }
    });

    if let Some(idx) = close_idx {
        app.run_command(Command::CloseTab { index: idx });
    } else if let Some(idx) = switch_to {
        app.run_command(Command::SwitchTab { index: idx });
    }
}

fn show_status_bar(ui: &mut Ui, app: &mut TextCraftApp) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let sel = doc.buffer.selections().primary();
    let pos = doc.buffer.char_to_position(sel.head).unwrap_or_default();
    let lines = doc.buffer.len_lines();
    let chars = doc.buffer.len_chars();
    let enc = doc.encoding;
    let eol = doc.buffer.line_ending();
    let lang = doc.syntax_name.clone();
    let has_path = doc.path.is_some();
    let read_only = doc.read_only;

    ui.horizontal(|ui| {
        if sel.is_empty() {
            ui.label(format!("Ln {}, Col {}", pos.line + 1, pos.col + 1));
        } else {
            ui.label(format!("Ln {}, Col {}  ({} sel)", pos.line + 1, pos.col + 1, sel.len()));
        }
        ui.separator();
        ui.label(format!("{lines} lines · {chars} chars"));
        ui.separator();

        ui.menu_button(enc.label(), |ui| {
            ui.label("Save with Encoding");
            for &candidate in TextEncoding::ALL {
                if ui.selectable_label(candidate == enc, candidate.label()).clicked() {
                    app.run_command(Command::SetEncoding { encoding: candidate });
                    ui.close();
                }
            }
            if has_path {
                ui.separator();
                ui.label("Reopen with Encoding");
                for &candidate in &[
                    TextEncoding::Utf8,
                    TextEncoding::Utf8Bom,
                    TextEncoding::Utf16Le,
                    TextEncoding::Gb18030,
                    TextEncoding::Big5,
                    TextEncoding::ShiftJis,
                    TextEncoding::Windows1252,
                ] {
                    if ui.button(format!("Reopen as {}", candidate.label())).clicked() {
                        app.run_command(Command::ReopenWithEncoding { encoding: candidate });
                        ui.close();
                    }
                }
            }
        });

        ui.separator();
        ui.menu_button(eol.label(), |ui| {
            for target in [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr] {
                if ui.selectable_label(target == eol, target.label()).clicked() {
                    app.run_command(Command::ConvertLineEnding { line_ending: target });
                    ui.close();
                }
            }
        });

        ui.separator();
        ui.menu_button(&lang, |ui| {
            for &popular in POPULAR_LANGUAGES {
                if ui.selectable_label(lang == popular, popular).clicked() {
                    app.run_command(Command::SetLanguage { language: popular.to_owned() });
                    ui.close();
                }
            }
            ui.separator();
            ui.menu_button("All Languages", |ui| {
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for name in available_languages() {
                        if ui.selectable_label(lang == name, name).clicked() {
                            app.run_command(Command::SetLanguage { language: name.to_owned() });
                            ui.close();
                        }
                    }
                });
            });
        });

        if read_only {
            ui.separator();
            ui.strong("RO");
        }
        ui.separator();
        ui.label(format!("{}%", ((app.editor_config.font_size / 14.0) * 100.0).round() as u32));
        ui.separator();
        ui.label(&app.status_note);
    });
}

fn workbench_body(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let ctx = ui.ctx().clone();
    app.poll_dialogs();
    app.poll_external_changes();
    app.handle_dropped_files(&ctx);
    app.handle_global_shortcuts(&ctx);

    let palette = EditorPalette::resolve_from_env(&app.env, &ctx);

    show_top_menu_bar(ui, app);
    ui.separator();
    show_tab_strip(ui, app);
    ui.separator();
    show_external_change_banner(ui, app);

    let read_only = app.engine.active_document().is_some_and(|d| d.read_only);
    if let Some(ev) = show_find_replace_bar(ui, &mut app.find_replace, read_only) {
        handle_find_replace_event(app, ev);
    }

    let max_lines = app.engine.active_document().map_or(1, |d| d.buffer.len_lines());
    if let Some(target_line) = show_goto_line_bar(ui, &mut app.goto_line, max_lines) {
        jump_to_line(app, target_line);
    }

    let bottom_reserve = if app.find_in_files.open { 235.0 } else { 32.0 };
    let editor_height = (ui.available_height() - bottom_reserve).max(140.0);

    let actions = ui
        .allocate_ui(egui::Vec2::new(ui.available_width(), editor_height), |ui| {
            if let Some(doc) = app.engine.active_document() {
                let frame = EditorFrame {
                    doc_id: doc.id,
                    buffer: &doc.buffer,
                    syntax_name: &doc.syntax_name,
                    read_only: doc.read_only,
                    palette: &palette,
                    config: app.editor_config,
                    search_matches: &app.find_replace.matches,
                    active_match: app.find_replace.active_match,
                };
                show_editor_view(ui, &frame, &mut app.editor_state)
            } else {
                Vec::new()
            }
        })
        .inner;

    for action in actions {
        apply_editor_action(app, action);
    }

    if let Some(ev) = show_find_in_files_panel(ui, &mut app.find_in_files) {
        handle_find_in_files_event(app, &ctx, ev);
    }

    ui.separator();
    show_status_bar(ui, app);
}

fn apply_editor_action(app: &mut TextCraftApp, action: EditorAction) {
    match action {
        EditorAction::ReplaceRange { start, end, text } => app.run_command(Command::ReplaceRange { start, end, text }),
        EditorAction::SetSelection(selection) => {
            let _ = app.engine.execute(Command::SetSelection { selection });
        }
        EditorAction::Undo => app.run_command(Command::Undo),
        EditorAction::Redo => app.run_command(Command::Redo),
    }
}

fn jump_to_line(app: &mut TextCraftApp, target_line: usize) {
    if let Some(doc) = app.engine.active_document()
        && let Ok(offset) = doc.buffer.position_to_char(Position::new(target_line, 0))
    {
        app.editor_state.pending_scroll_line = Some(target_line);
        let _ = app.engine.execute(Command::SetSelection { selection: Selection::caret(offset) });
    }
}

fn handle_find_replace_event(app: &mut TextCraftApp, event: FindReplaceEvent) {
    match event {
        FindReplaceEvent::Recompute => app.recompute_search_matches(),
        FindReplaceEvent::Next => app.jump_to_match(true),
        FindReplaceEvent::Prev => app.jump_to_match(false),
        FindReplaceEvent::ReplaceOne => app.replace_current_match(),
        FindReplaceEvent::ReplaceAll => {
            let query = app.find_replace.query.clone();
            let replacement = app.find_replace.replacement.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::ReplaceAll { query, replacement, options });
        }
        FindReplaceEvent::Close => {
            app.find_replace.open = false;
            app.find_replace.matches.clear();
            app.find_replace.active_match = None;
        }
    }
}

fn handle_find_in_files_event(app: &mut TextCraftApp, ctx: &egui::Context, event: FindInFilesEvent) {
    match event {
        FindInFilesEvent::BrowseDirectory => app.spawn_pick_folder_dialog(ctx),
        FindInFilesEvent::RunSearch => {
            let root = PathBuf::from(&app.find_in_files.directory);
            match search_directory(&root, &app.find_in_files.query, &DirectorySearchOptions::default()) {
                Ok(report) => {
                    app.find_in_files.error = None;
                    app.find_in_files.report = Some(report);
                }
                Err(err) => {
                    app.find_in_files.error = Some(err.to_string());
                    app.find_in_files.report = None;
                }
            }
        }
        FindInFilesEvent::OpenMatch { path, line_number } => {
            app.run_command(Command::OpenFile { path });
            jump_to_line(app, line_number.saturating_sub(1));
        }
    }
}

impl ShellApp for TextCraftApp {
    fn frame_input(&mut self) -> FrameInput {
        FrameInput::new(self.env.clone())
    }

    fn output(&mut self, _output: FrameOutput) {}

    fn tick(&mut self, now: Instant) -> Option<Instant> {
        if now.saturating_duration_since(self.last_theme_sync) >= THEME_SYNC_INTERVAL {
            self.last_theme_sync = now;
            let _ = self.suite_theme.sync_from_suite(&mut self.env);
        }
        if (self.session_dirty || self.settings_dirty) && now.saturating_duration_since(self.last_session_save) >= AUTOSAVE_INTERVAL {
            self.persist_state_now();
        }
        Some(now + THEME_SYNC_INTERVAL)
    }

    fn close_requested(&mut self) -> CloseDecision {
        self.persist_state_now();
        CloseDecision::Close
    }

    fn ui(&mut self, ui: &mut Ui) {
        AppShell::new(WindowKey::main()).body_label("TextCraft Workbench").body(workbench_body).show(ui, self);
    }
}

#[cfg(test)]
mod tests {
    use craft_theme::{Appearance, Contrast, Mode, Size, TextSize, builtins, resolve};
    use textcraft_buffer::TextBuffer;
    use textcraft_engine::DocumentId;

    use crate::editor_view::SyntaxCache;
    use crate::storage::SuiteThemeBridge;

    #[test]
    fn all_builtin_craft_themes_resolve_cleanly() {
        for theme in builtins() {
            for mode in [Mode::Light, Mode::Dark] {
                for contrast in [Contrast::Standard, Contrast::High] {
                    let appearance = Appearance { mode, contrast, size: Size::Compact, text_size: TextSize::default(), reduced_motion: false };
                    let resolved = resolve(theme, appearance, None);
                    assert_ne!(resolved.tokens.color.surface.sunken, resolved.tokens.color.text.normal);
                }
            }
        }
    }

    #[test]
    fn syntax_cache_handles_large_buffers_incrementally() {
        let mut text = String::new();
        for i in 0..500 {
            text.push_str(&format!("fn line_{i}() -> usize {{ {i} }}\n"));
        }
        let buf = TextBuffer::from_text(&text);
        let mut cache = SyntaxCache::default();
        cache.ensure_through(DocumentId(1), &buf, "Rust", 50);
        assert!(cache.line_spans(0).is_some());
        assert!(cache.line_spans(50).is_some());
    }

    #[test]
    fn suite_theme_bridge_roundtrips_in_memory() {
        let mut bridge = SuiteThemeBridge::open(true);
        let mut env = craft_ui::runtime::env::RootEnv::default();
        bridge.apply_to_env(&mut env);
        let target = &builtins()[1];
        bridge.pick_theme(target, &mut env);
        assert_eq!(env.theme_id(), &target.id);
    }
}
