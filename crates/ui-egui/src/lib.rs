//! ArtCraft-native `egui` workbench for TextCraft built directly on `craft-ui` and `craft-theme`.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod app_icon;
#[cfg(feature = "snapshot")]
pub mod automation;
pub mod command_palette;
pub mod context_menus;
pub mod diagnostics;
pub mod diff_view;
pub mod dropdown;
pub mod editor_view;
pub mod file_tree;
pub mod fonts;
pub mod i18n;
pub mod palette;
pub mod panels;
pub mod settings_view;
pub mod single_instance;
pub mod split;
pub mod storage;
pub mod watcher;

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use craft_behavior::IconId;
use craft_behavior::placement::Defaults;
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{ContrastChoice, ModeChoice, ThemeDef, ThemeId, Variant, builtins};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::{Button, IconButton, PushButtonLook};
use craft_ui::contract::{BodyCx, Gap, MoveBandCursor, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Badge, Divider, Elide, Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::list::CommandHighlight;
use craft_ui::menu::{Menu, MenuBar, MenuItem, MenuTitle, MenuTitleLook};
use craft_ui::runtime::env::{RootEnv, WindowKey, with_env};
use craft_ui::runtime::frame::{FrameInput, FrameOutput};
use craft_ui::shell::app::{AppSpec, ShellApp};
use craft_ui::shell::embed::CloseDecision;
use craft_ui::shell::{AppShell, Slot, SlotSize, TitleBar};
use craft_ui::tabs::DocumentTabLook;
use egui::{Key, Ui};
use textcraft_buffer::{LineEnding, Position, Selection};
use textcraft_encoding::{TextEncoding, read_file_auto};
use textcraft_engine::shell_integration::{
    DEFAULT_CONTEXT_MENU_LABEL, ShellIntegrationStatus, install_windows_context_menu, query_shell_integration_status, resolve_gui_executable,
    uninstall_windows_context_menu,
};
use textcraft_engine::{Command, DocumentId, Engine};
use textcraft_search::{
    DirectorySearchOptions, DirectorySearchUpdate, find_all, find_streaming_lines, is_single_line_query, parse_glob_patterns,
    search_directory_parallel,
};
use textcraft_syntax::{available_languages, warm_up_background};
use web_time::Instant;

use crate::command_palette::{CommandPaletteState, PaletteCommand, show_command_palette};
use crate::context_menus::{EditorContextAction, TabBarContextAction, TabContextAction, reveal_in_file_explorer};
use crate::diagnostics::{DiagnosticEntry, DiagnosticLog, LogCategory};
use crate::diff_view::{DiffSession, DiffUiEvent, show_diff_viewer};
use crate::dropdown::{DropdownConfig, DropdownEntry, PopupPlacement, RowHighlight, is_dropdown_open, show_dropdown_popup, toggle_dropdown};
use crate::editor_view::{EditorAction, EditorConfig};
use crate::file_tree::{FileTreeEvent, FileTreeState, show_file_tree_sidebar};
use crate::i18n::{menu_title, tr, tr_fmt};
use crate::palette::EditorPalette;
use crate::panels::{
    FindInFilesEvent, FindInFilesState, FindReplaceEvent, FindReplaceState, GoToLineState, show_find_in_files_panel, show_find_replace_overlay,
    show_goto_line_overlay,
};
use crate::settings_view::{SETTINGS_DOC_ID, SettingsAction, SettingsSection, SettingsSnapshot, accent_rgba_for_preset};
use crate::single_instance::SingleInstanceServer;
use crate::split::{PaneId, SplitDirection, SplitRenderContext, SplitUiEvent, SplitWorkspace, show_split_workspace};
use crate::storage::{
    PersistedSettings, SuiteThemeBridge, default_session_path, default_settings_path, load_persisted_settings, record_recent_file,
    save_persisted_settings,
};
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
const MAX_UI_SEARCH_MATCHES: usize = 10_000;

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

const REOPEN_ENCODINGS: &[TextEncoding] = &[
    TextEncoding::Utf8,
    TextEncoding::Utf8Bom,
    TextEncoding::Utf16Le,
    TextEncoding::Gb18030,
    TextEncoding::Big5,
    TextEncoding::ShiftJis,
    TextEncoding::Windows1252,
];

/// Startup configuration passed by `apps/textcraft`.
#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    /// Files supplied on the command line.
    pub initial_files: Vec<PathBuf>,
    /// Skip loading/saving the user's previous session snapshot (`--no-session`).
    pub no_session: bool,
    /// Open an isolated window without registering single-instance IPC (`--new-window`).
    pub new_window: bool,
    /// Value of `TEXTCRAFT_MANAGED_BY` when launched/managed by ArtCraft Launcher.
    pub managed_by: Option<String>,
}

enum DialogReply {
    OpenFiles(Vec<PathBuf>),
    SaveAs(PathBuf),
    PickSearchFolder(PathBuf),
    PickWorkspaceFolder(PathBuf),
}

enum MenuAction {
    Command(Command),
    OpenDialog,
    OpenRecent(PathBuf),
    ClearRecent,
    SaveSmart,
    SaveAsDialog,
    OpenSettings,
    CloseActiveTab,
    OpenFind { replace: bool },
    OpenFindInFiles,
    OpenGoToLine,
    ToggleBookmarkAtCaret,
    JumpBookmark { forward: bool },
    ToggleFoldAtCaret,
    ToggleGutter,
    ToggleWhitespace,
    ToggleExpandTabs,
    ToggleWordWrap,
    ToggleFileTree,
    OpenCommandPalette,
    SplitPane(SplitDirection),
    ToggleSyncScroll,
    FocusNextPane,
    CloseActivePane,
    ResetSinglePane,
    CompareWithDisk,
    CompareWithTab(DocumentId),
    CompareSplitPanes,
    JumpDiffHunk { forward: bool },
    CloseDiff,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    SetMode(ModeChoice),
    ToggleHighContrast,
    PickTheme(usize),
}

/// Builds the `craft-ui` [`AppSpec`] for the desktop application with ArtCraft integrated title-bar chrome.
#[must_use]
pub fn app_spec() -> AppSpec {
    let frame = craft_window::policy::decide_for(
        craft_window::Prefix::new("TEXTCRAFT"),
        craft_window::policy::Backend::from_env(),
        craft_window::policy::TitleBarPref::Integrated,
    );
    AppSpec::new(APP_ID, APP_TITLE, Defaults::new(DEFAULT_WINDOW, MIN_WINDOW)).frame(frame)
}

struct NativeShellDriver<A> {
    app: A,
}

impl<A: ShellApp> eframe::App for NativeShellDriver<A> {
    fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
        craft_ui::shell::embed::before_input(ctx, |output| {
            self.app.output(output);
            self.app.frame_input()
        });
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.app.logic(ctx);
        let now = craft_ui::runtime::motion::now();
        if let Some(due) = self.app.tick(now) {
            craft_ui::runtime::frame::request_repaint_after(ctx, due.saturating_duration_since(now).as_secs_f64());
        }
        craft_ui::shell::embed::logic(ctx, || self.app.close_requested());
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        craft_ui::shell::embed::before_ui(ui.ctx(), frame);
        self.app.ui(ui);
    }
}

/// Launches the TextCraft native desktop window with the embedded 256×256 Notebook+Pencil icon
/// attached directly to `eframe::NativeOptions::viewport` so Windows sets both `ICON_BIG`
/// (Taskbar / Alt+Tab) and `ICON_SMALL` (title bar) at window creation time.
pub fn run_native_app(launch: LaunchOptions) -> Result<(), String> {
    let spec = app_spec();
    let mut native = craft_ui::shell::app::native_options(&spec);
    if let Some(icon) = app_icon::decode_embedded_icon() {
        native.viewport = native.viewport.with_icon(Arc::new(icon));
    }
    let title = spec.app_id.clone();
    eframe::run_native(
        &title,
        native,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let system = craft_ui::runtime::env::SystemReader::start(move || ctx.request_repaint());
            let mut install =
                craft_ui::InstallSpec::new(spec.shell_info, spec.window_system).placement(spec.placement).system(system).app_id(spec.app_id.clone());
            if let Some(decision) = spec.frame {
                install = install.frame(decision);
            }
            let fonts = craft_ui::fonts::UiFonts::new(&craft_ui::fonts::I18nScripts)
                .interface_font(craft_theme::InterfaceFont::System)
                .cjk_rows(craft_ui::fonts::CjkRows::Grow)
                .ui_language(crate::i18n::active_code());
            craft_ui::shell::embed::install(&cc.egui_ctx, install, &fonts).map_err(|error| format!("the runtime could not be installed: {error}"))?;
            Ok(Box::new(NativeShellDriver { app: TextCraftApp::open_with_options(launch) }))
        }),
    )
    .map_err(|err| err.to_string())
}

/// Top-level `craft-ui` shell state for TextCraft.
pub struct TextCraftApp {
    env: RootEnv,
    suite_theme: SuiteThemeBridge,
    engine: Engine,
    editor_config: EditorConfig,
    split: SplitWorkspace,
    diff_session: Option<DiffSession>,
    command_palette: CommandPaletteState,
    file_tree: FileTreeState,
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
    fif_rx: Option<Receiver<Result<DirectorySearchUpdate, String>>>,
    fif_cancel: Option<Arc<AtomicBool>>,
    last_session_save: Instant,
    last_theme_sync: Instant,
    session_dirty: bool,
    settings_dirty: bool,
    recent_files: Vec<PathBuf>,
    ipc_server: Option<SingleInstanceServer>,
    diagnostics: DiagnosticLog,
    settings_section: SettingsSection,
    font_family: String,
    accent_preset: String,
    shell_status: Option<ShellIntegrationStatus>,
    shell_feedback: Option<String>,
}

impl TextCraftApp {
    /// Creates a new TextCraft shell with full session recovery, Suite Theme sync and file watching.
    #[must_use]
    pub fn open_with_options(options: LaunchOptions) -> Self {
        let mut env = RootEnv::default();
        env.sizes = crate::storage::textcraft_app_sizes();
        env.values.set(MoveBandCursor::Arrow);
        env.values.set(DocumentTabLook::Semibold);
        env.values.set(MenuTitleLook::Button);
        env.values.set(PushButtonLook::Filled);
        let suite_theme = SuiteThemeBridge::open(options.no_session);
        suite_theme.apply_to_env(&mut env);

        let settings_path = if options.no_session { None } else { default_settings_path() };
        let session_path = if options.no_session { None } else { default_session_path() };
        let persisted = settings_path.as_deref().map_or_else(PersistedSettings::default, load_persisted_settings);
        crate::i18n::set_language_pref(persisted.language_pref());
        let editor_config = persisted.to_editor_config();
        let font_family = persisted.font_family.clone();
        let accent_preset = persisted.accent_preset.clone();
        env.density = persisted.density();
        env = env.accent(accent_rgba_for_preset(&accent_preset));
        let mut recent_files = persisted.recent_files;

        let mut engine = session_path.as_deref().and_then(|p| Engine::load_session(p).ok()).unwrap_or_else(Engine::new);
        let restored_tabs = engine.documents().len();

        let mut status_note = String::new();

        let mut watcher = FileWatcher::new();
        for doc in engine.documents() {
            if let Some(path) = &doc.path {
                watcher.watch_file(path);
            }
        }

        let mut opened_cli_files = false;
        let file_count = options.initial_files.len();
        for (idx, path) in options.initial_files.into_iter().enumerate() {
            let cmd = if idx + 1 < file_count { Command::OpenFileLazy { path: path.clone() } } else { Command::OpenFile { path: path.clone() } };
            match engine.execute(cmd) {
                Ok(outcome) => {
                    watcher.watch_file(&path);
                    record_recent_file(&mut recent_files, path);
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

        let ipc_server = if options.no_session || options.new_window { None } else { SingleInstanceServer::start_default() };
        let initial_tabs: Vec<DocumentId> = engine.documents().iter().map(|d| d.id).collect();
        let initial_doc = engine.active_document().map_or(DocumentId(1), |d| d.id);
        let initial_tree_root = engine
            .active_document()
            .and_then(|d| d.path.as_deref())
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let now = Instant::now();
        Self {
            env,
            suite_theme,
            engine,
            editor_config,
            split: SplitWorkspace::new(initial_tabs, initial_doc),
            diff_session: None,
            command_palette: CommandPaletteState::default(),
            file_tree: FileTreeState::with_root(initial_tree_root),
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
            fif_rx: None,
            fif_cancel: None,
            last_session_save: now,
            last_theme_sync: now,
            session_dirty: false,
            settings_dirty: opened_cli_files,
            recent_files,
            ipc_server,
            diagnostics: DiagnosticLog::default(),
            settings_section: SettingsSection::default(),
            font_family,
            accent_preset,
            shell_status: None,
            shell_feedback: None,
        }
    }

    /// Returns a snapshot of the current [`RootEnv`] for automation drivers.
    #[must_use]
    pub fn env_snapshot(&self) -> RootEnv {
        self.env.clone()
    }

    /// Returns the active document title, if any.
    #[must_use]
    pub fn active_title(&self) -> Option<String> {
        self.engine.active_document().map(|d| d.title.clone())
    }

    /// Returns the number of open tabs.
    #[must_use]
    pub fn tab_count(&self) -> usize {
        self.engine.documents().len()
    }

    /// Returns the number of open split panes.
    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.split.pane_count()
    }

    /// Splits the active pane in `dir` for automated visual testing.
    pub fn split_active_for_automation(&mut self, dir: SplitDirection) {
        self.split_pane_in_direction(self.split.active_pane(), dir);
    }

    /// Toggles synchronized scrolling across split panes for automated testing.
    pub fn set_sync_scroll_for_automation(&mut self, enabled: bool) {
        self.split.sync_scroll = enabled;
        self.diagnostics.record(LogCategory::UiAction, "split.sync_scroll", format!("enabled={enabled}"));
    }

    /// Opens the built-in Side-by-Side Diff viewer for automated visual testing.
    pub fn open_diff_for_automation(&mut self, left_title: &str, left_text: &str, right_title: &str, right_text: &str) {
        let session = DiffSession::new(left_title.to_owned(), left_text.to_owned(), right_title.to_owned(), right_text.to_owned());
        self.diagnostics.record(
            LogCategory::UiAction,
            "diff.open",
            format!("+{} -{} hunks={}", session.side_by_side.insertions, session.side_by_side.deletions, session.hunk_count()),
        );
        self.diff_session = Some(session);
    }

    /// Closes the built-in Diff viewer for automated testing.
    pub fn close_diff_for_automation(&mut self) {
        self.diff_session = None;
    }

    /// Opens or closes the collapsible Workspace File Tree sidebar for automated testing.
    pub fn set_file_tree_for_automation(&mut self, open: bool, root: Option<PathBuf>) {
        if let Some(dir) = root {
            self.file_tree.set_root(dir);
        }
        self.file_tree.open = open;
    }

    /// Opens the Command Palette with `query` for automated visual testing.
    pub fn open_command_palette_for_automation(&mut self, query: &str) {
        self.command_palette.open_fresh();
        self.command_palette.query = query.to_owned();
    }

    /// Opens the Settings tab in a full single-pane view for automated visual testing.
    pub fn open_settings_for_automation(&mut self) {
        self.command_palette.open = false;
        self.diff_session = None;
        let all_ids: Vec<DocumentId> = self.engine.documents().iter().map(|d| d.id).collect();
        let active_id = self.engine.active_document().map_or(SETTINGS_DOC_ID, |d| d.id);
        self.split.reset_single(&all_ids, active_id);
        self.split.open_doc_in_active_pane(SETTINGS_DOC_ID, true);
    }

    /// Selects a specific Settings sidebar category for automated visual testing.
    pub fn set_settings_section_for_automation(&mut self, section: SettingsSection) {
        self.settings_section = section;
    }

    /// Returns all structured diagnostic log entries.
    #[must_use]
    pub fn diagnostics(&self) -> Vec<DiagnosticEntry> {
        self.diagnostics.entries()
    }

    /// Appends a structured diagnostic entry.
    pub fn record_diagnostic(&mut self, category: LogCategory, event: impl Into<String>, detail: impl Into<String>) {
        self.diagnostics.record(category, event, detail);
    }

    /// Executes a command on behalf of an automation driver.
    pub fn execute_automation_command(&mut self, command: Command) {
        self.run_command(command);
    }

    /// Sets theme/mode/contrast for automated visual testing.
    pub fn set_appearance_for_automation(&mut self, theme_id: Option<ThemeId>, mode: ModeChoice, contrast: ContrastChoice) {
        if let Some(id) = theme_id {
            self.env.set_theme(id.clone());
            self.diagnostics.record(LogCategory::Theme, "theme.set", id.as_str());
        }
        self.env.mode = mode;
        self.env.contrast = contrast;
        self.diagnostics.record(LogCategory::Theme, "appearance.set", format!("{mode:?}/{contrast:?}"));
    }

    /// Enables or disables word wrap for automated visual testing.
    pub fn set_word_wrap_for_automation(&mut self, word_wrap: bool) {
        self.editor_config.word_wrap = word_wrap;
        self.diagnostics.record(LogCategory::UiAction, "view.word_wrap", format!("word_wrap={word_wrap}"));
    }

    /// Opens the Find/Replace bar with a query for automated testing.
    pub fn open_find_for_automation(&mut self, query: &str, show_replace: bool) {
        self.find_replace.open = true;
        self.find_replace.show_replace = show_replace;
        self.find_replace.query = query.to_owned();
        self.recompute_search_matches();
        self.diagnostics.record(LogCategory::UiAction, "find.open", format!("query={query:?} matches={}", self.find_replace.matches.len()));
    }

    /// Closes the Find/Replace bar for automated testing.
    pub fn close_find_for_automation(&mut self) {
        self.find_replace.open = false;
        self.find_replace.matches.clear();
        self.find_replace.active_match = None;
        self.diagnostics.record(LogCategory::UiAction, "find.close", "closed");
    }

    /// Convenience constructor opening `initial_files` with default session persistence enabled.
    #[must_use]
    pub fn open(initial_files: Vec<PathBuf>) -> Self {
        let managed_by = std::env::var(MANAGED_BY_ENV).ok().filter(|v| !v.trim().is_empty());
        Self::open_with_options(LaunchOptions { initial_files, no_session: false, new_window: false, managed_by })
    }

    fn window_title(&self) -> String {
        match self.engine.active_document() {
            Some(doc) if doc.is_dirty() => format!("• {} — {APP_TITLE}", doc.title),
            Some(doc) => format!("{} — {APP_TITLE}", doc.title),
            None => APP_TITLE.to_owned(),
        }
    }

    fn doc_index(&self, id: DocumentId) -> Option<usize> {
        self.engine.documents().iter().position(|d| d.id == id)
    }

    fn run_command(&mut self, command: Command) {
        // Fast path: pure cursor/selection motion never mutates file contents, tab lists,
        // search matches, or file watchers — avoid all allocations and OS calls during mouse drag.
        if matches!(command, Command::SetSelection { .. } | Command::SetSelections { .. }) {
            let _ = self.engine.execute(command);
            return;
        }

        let is_save = matches!(command, Command::Save { .. } | Command::SaveAll);
        let is_open_or_save = is_save || matches!(command, Command::OpenFile { .. });
        let is_jump_bookmark = matches!(command, Command::JumpBookmark { .. });
        let mutates_tab_list = matches!(
            command,
            Command::NewTab
                | Command::OpenFile { .. }
                | Command::OpenFileLazy { .. }
                | Command::CloseTab { .. }
                | Command::ExtractMatchingLines { .. }
        );
        let updates_active_pane = mutates_tab_list || matches!(command, Command::SwitchTab { .. });
        let mutates_text = matches!(
            command,
            Command::InsertText { .. }
                | Command::DeleteRange { .. }
                | Command::ReplaceRange { .. }
                | Command::EditSelections { .. }
                | Command::DeleteSelections { .. }
                | Command::Undo
                | Command::Redo
                | Command::ReplaceAll { .. }
                | Command::DuplicateLines
                | Command::DeleteLines
                | Command::MoveLines { .. }
                | Command::SortLines { .. }
                | Command::TrimTrailingWhitespace
                | Command::RemoveEmptyLines
                | Command::ToggleLineComment
                | Command::TransformCase { .. }
                | Command::FilterLines { .. }
                | Command::ConvertLineEnding { .. }
                | Command::ReopenWithEncoding { .. }
        );
        if let Command::Save { path_override: Some(ref p) } = command {
            self.watcher.note_self_save(p);
        } else if is_save && let Some(path) = self.engine.active_document().and_then(|d| d.path.as_ref()) {
            self.watcher.note_self_save(path);
        }

        let announce_in_status = is_open_or_save
            || matches!(
                command,
                Command::ReplaceAll { .. }
                    | Command::BookmarkAllMatches { .. }
                    | Command::ExtractMatchingLines { .. }
                    | Command::FilterLines { .. }
                    | Command::SortLines { .. }
                    | Command::TrimTrailingWhitespace
                    | Command::RemoveEmptyLines
            );

        let cmd_desc = format!("{command:?}");
        match self.engine.execute(command) {
            Ok(outcome) => {
                self.diagnostics.record(LogCategory::Command, "engine.ok", format!("{cmd_desc} -> {}", outcome.summary));
                if announce_in_status {
                    self.status_note = outcome.summary;
                } else {
                    self.status_note.clear();
                }
                if mutates_text || mutates_tab_list || is_open_or_save {
                    self.session_dirty = true;
                }
                if mutates_tab_list && let Some(active_id) = self.engine.active_document().map(|d| d.id) {
                    let valid_ids: Vec<DocumentId> = self.engine.documents().iter().map(|d| d.id).collect();
                    self.split.reconcile_documents(&valid_ids, active_id);
                }
                if updates_active_pane && let Some(active_id) = self.engine.active_document().map(|d| d.id) {
                    self.split.open_doc_in_active_pane(active_id, true);
                }
                if is_jump_bookmark
                    && let Some(doc) = self.engine.active_document()
                    && let Ok(pos) = doc.buffer.char_to_position(doc.buffer.selections().primary().head)
                    && let Some(editor) = self.split.active_editor_mut()
                {
                    editor.pending_scroll_line = Some(pos.line);
                }
                if is_open_or_save && let Some(path) = self.engine.active_document().and_then(|d| d.path.clone()) {
                    self.watcher.watch_file(&path);
                    record_recent_file(&mut self.recent_files, path.clone());
                    self.settings_dirty = true;
                    if is_save {
                        let canon = std::fs::canonicalize(&path).unwrap_or(path);
                        let _ = self.externally_changed.remove(&canon);
                    }
                }
            }
            Err(err) => {
                self.diagnostics.record(LogCategory::Error, "engine.err", format!("{cmd_desc} -> {err}"));
                self.status_note = err.to_string();
            }
        }
        if self.find_replace.open && (mutates_text || updates_active_pane) {
            self.recompute_search_matches();
        }
    }

    fn persist_state_now(&mut self) {
        if self.session_dirty
            && let Some(path) = &self.session_path
        {
            let _ = self.engine.save_session(path);
            self.session_dirty = false;
            self.last_session_save = Instant::now();
        }
        if self.settings_dirty
            && let Some(path) = &self.settings_path
        {
            let snapshot = PersistedSettings::from_state(
                self.editor_config,
                self.font_family.clone(),
                self.accent_preset.clone(),
                self.env.density,
                crate::i18n::language_pref(),
                self.recent_files.clone(),
            );
            let _ = save_persisted_settings(path, &snapshot);
            self.settings_dirty = false;
        }
    }

    fn active_caret_line(&self) -> usize {
        self.engine.active_document().and_then(|d| d.buffer.char_to_line(d.buffer.selections().primary().head).ok()).unwrap_or(0)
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
            Ok(report) => {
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
            if let Ok(pos) = doc.buffer.char_to_position(s_char)
                && let Some(editor) = self.split.active_editor_mut()
            {
                editor.pending_scroll_line = Some(pos.line);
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

    fn spawn_pick_workspace_folder_dialog(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.dialog_rx = Some(rx);
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(dir) = rfd::FileDialog::new().set_title("Open Workspace Folder").pick_folder() {
                let _ = tx.send(DialogReply::PickWorkspaceFolder(dir));
                repaint_ctx.request_repaint();
            }
        });
    }

    fn poll_ipc_requests(&mut self, ctx: &egui::Context) {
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

    fn start_background_find_in_files(&mut self, ctx: &egui::Context) {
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

    fn cancel_background_find_in_files(&mut self) {
        if let Some(flag) = self.fif_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.fif_rx = None;
        self.find_in_files.searching = false;
    }

    fn poll_find_in_files(&mut self) {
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
            Ok(DialogReply::PickWorkspaceFolder(dir)) => {
                self.dialog_rx = None;
                self.file_tree.set_root(dir);
                self.file_tree.open = true;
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
        let pressed: Vec<(Key, egui::Modifiers)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect()
        });
        for (key, m) in pressed {
            let cmd = m.command || m.ctrl;
            let shift = m.shift;
            let alt = m.alt;

            if key == Key::F1 && !cmd && !alt && !shift {
                self.command_palette.open_fresh();
                continue;
            }
            if key == Key::F7 {
                if let Some(session) = self.diff_session.as_mut() {
                    session.jump_hunk(!shift);
                }
                continue;
            }
            if key == Key::Escape && !cmd && !alt && !shift && !self.find_replace.open && !self.goto_line.open && self.diff_session.is_some() {
                self.diff_session = None;
                self.status_note = String::from("Closed diff viewer");
                continue;
            }
            if key == Key::F6 {
                self.focus_next_pane(!shift);
                continue;
            }
            if key == Key::F2 {
                if cmd {
                    let line = self.active_caret_line();
                    self.run_command(Command::ToggleBookmark { line });
                } else {
                    self.run_command(Command::JumpBookmark { forward: !shift });
                }
                continue;
            }
            if alt && cmd {
                match key {
                    Key::ArrowUp => self.run_command(Command::AddCursorVertical { up: true }),
                    Key::ArrowDown => self.run_command(Command::AddCursorVertical { up: false }),
                    _ => {}
                }
                continue;
            }
            if alt && !cmd {
                match key {
                    Key::ArrowUp => self.run_command(Command::MoveLines { up: true }),
                    Key::ArrowDown => self.run_command(Command::MoveLines { up: false }),
                    Key::J => self.run_command(Command::SelectNextOccurrence),
                    _ => {}
                }
                continue;
            }
            if !cmd {
                continue;
            }
            match key {
                Key::Comma => {
                    self.diff_session = None;
                    self.split.open_doc_in_active_pane(SETTINGS_DOC_ID, true);
                }
                Key::P if shift => self.command_palette.open_fresh(),
                Key::B => self.file_tree.open = !self.file_tree.open,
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
                    if self.split.active_doc_id() == Some(SETTINGS_DOC_ID) {
                        let _ = self.split.close_tab_in_pane(self.split.active_pane(), SETTINGS_DOC_ID);
                    } else if let Some(idx) = self.engine.active_index() {
                        self.run_command(Command::CloseTab { index: idx });
                    }
                }
                Key::D => self.run_command(Command::DuplicateLines),
                Key::K if shift => self.run_command(Command::DeleteLines),
                Key::L if shift => self.run_command(Command::SelectAllOccurrences),
                Key::Slash => self.run_command(Command::ToggleLineComment),
                Key::U => self.run_command(Command::TransformCase { uppercase: shift }),
                Key::OpenBracket if shift => {
                    let line = self.active_caret_line();
                    self.run_command(Command::ToggleFold { line });
                }
                Key::F if shift => self.find_in_files.open = true,
                Key::F => {
                    self.open_find_with_selection(false);
                }
                Key::H => {
                    self.open_find_with_selection(true);
                }
                Key::G => {
                    self.goto_line.open = true;
                    self.goto_line.focus_input = true;
                }
                Key::Backslash => {
                    let dir = if shift { SplitDirection::Down } else { SplitDirection::Right };
                    self.split_pane_in_direction(self.split.active_pane(), dir);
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

    fn pick_suite_theme(&mut self, ctx: &egui::Context, theme: &ThemeDef) {
        self.suite_theme.pick_theme(theme, &mut self.env);
        self.diagnostics.record(LogCategory::Theme, "theme.pick", theme.id.as_str());
        ctx.request_repaint();
    }

    fn set_suite_mode(&mut self, ctx: &egui::Context, mode: ModeChoice) {
        self.suite_theme.set_mode(mode, &mut self.env);
        self.diagnostics.record(LogCategory::Theme, "mode.set", format!("{mode:?}"));
        ctx.request_repaint();
    }

    fn set_suite_contrast(&mut self, ctx: &egui::Context, contrast: ContrastChoice) {
        self.suite_theme.set_contrast(contrast, &mut self.env);
        self.diagnostics.record(LogCategory::Theme, "contrast.set", format!("{contrast:?}"));
        ctx.request_repaint();
    }

    fn apply_menu_action(&mut self, ctx: &egui::Context, action: MenuAction) {
        match action {
            MenuAction::Command(cmd) => self.run_command(cmd),
            MenuAction::OpenDialog => self.spawn_open_dialog(ctx),
            MenuAction::OpenRecent(path) => self.run_command(Command::OpenFile { path }),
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
            MenuAction::OpenSettings => {
                self.diff_session = None;
                self.split.open_doc_in_active_pane(SETTINGS_DOC_ID, true);
                self.diagnostics.record(LogCategory::UiAction, "settings.open", "tab");
            }
            MenuAction::CloseActiveTab => {
                if let Some(idx) = self.engine.active_index() {
                    self.run_command(Command::CloseTab { index: idx });
                }
            }
            MenuAction::OpenFind { replace } => {
                self.open_find_with_selection(replace);
            }
            MenuAction::OpenFindInFiles => self.find_in_files.open = true,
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
            MenuAction::ToggleFileTree => {
                self.file_tree.open = !self.file_tree.open;
                self.diagnostics.record(LogCategory::UiAction, "view.file_tree", format!("open={}", self.file_tree.open));
            }
            MenuAction::OpenCommandPalette => {
                self.command_palette.open_fresh();
            }
            MenuAction::SplitPane(dir) => self.split_pane_in_direction(self.split.active_pane(), dir),
            MenuAction::ToggleSyncScroll => {
                self.split.sync_scroll = !self.split.sync_scroll;
                self.status_note =
                    if self.split.sync_scroll { String::from("Split sync scroll enabled") } else { String::from("Split sync scroll disabled") };
                self.diagnostics.record(LogCategory::UiAction, "split.sync_scroll", format!("enabled={}", self.split.sync_scroll));
            }
            MenuAction::FocusNextPane => self.focus_next_pane(true),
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
                self.editor_config.font_size = (self.editor_config.font_size + 1.0).min(32.0);
                self.settings_dirty = true;
            }
            MenuAction::ZoomOut => {
                self.editor_config.font_size = (self.editor_config.font_size - 1.0).max(9.0);
                self.settings_dirty = true;
            }
            MenuAction::ZoomReset => {
                self.editor_config.font_size = 14.0;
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
        }
    }

    fn split_pane_in_direction(&mut self, pane: PaneId, dir: SplitDirection) {
        let Some(doc_id) = self.split.active_doc_id().or_else(|| self.engine.active_document().map(|d| d.id)) else {
            return;
        };
        let _ = self.split.split_pane(pane, dir, doc_id);
        self.status_note = format!("Split view ({} groups)", self.split.pane_count());
        self.diagnostics.record(LogCategory::UiAction, "split.open", format!("dir={dir:?} panes={}", self.split.pane_count()));
    }

    fn close_split_pane(&mut self, pane: PaneId) {
        if let Some(doc_id) = self.split.close_pane(pane) {
            self.sync_engine_to_doc(doc_id);
            self.status_note = format!("Closed pane ({} remaining)", self.split.pane_count());
            self.diagnostics.record(LogCategory::UiAction, "split.close", format!("panes={}", self.split.pane_count()));
        }
    }

    fn focus_next_pane(&mut self, forward: bool) {
        if let Some(doc_id) = self.split.focus_cycle(forward) {
            self.sync_engine_to_doc(doc_id);
            self.diagnostics.record(LogCategory::UiAction, "split.focus", format!("pane={:?}", self.split.active_pane()));
        }
    }

    fn sync_engine_to_doc(&mut self, doc_id: DocumentId) {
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

    fn compare_active_with_disk(&mut self) {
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

    fn compare_active_with_tab(&mut self, other_id: DocumentId) {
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

    fn execute_palette_command(&mut self, ctx: &egui::Context, cmd: PaletteCommand) {
        match cmd {
            PaletteCommand::NewTab => self.apply_menu_action(ctx, MenuAction::Command(Command::NewTab)),
            PaletteCommand::OpenFile => self.apply_menu_action(ctx, MenuAction::OpenDialog),
            PaletteCommand::OpenSettings => self.apply_menu_action(ctx, MenuAction::OpenSettings),
            PaletteCommand::Save => self.apply_menu_action(ctx, MenuAction::SaveSmart),
            PaletteCommand::SaveAs => self.apply_menu_action(ctx, MenuAction::SaveAsDialog),
            PaletteCommand::SaveAll => self.apply_menu_action(ctx, MenuAction::Command(Command::SaveAll)),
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
            PaletteCommand::ToggleFileTree => self.apply_menu_action(ctx, MenuAction::ToggleFileTree),
            PaletteCommand::ToggleWordWrap => self.apply_menu_action(ctx, MenuAction::ToggleWordWrap),
            PaletteCommand::ToggleLineNumbers => self.apply_menu_action(ctx, MenuAction::ToggleGutter),
            PaletteCommand::ToggleWhitespace => self.apply_menu_action(ctx, MenuAction::ToggleWhitespace),
            PaletteCommand::FoldAll => self.apply_menu_action(ctx, MenuAction::Command(Command::FoldAll)),
            PaletteCommand::UnfoldAll => self.apply_menu_action(ctx, MenuAction::Command(Command::UnfoldAll)),
            PaletteCommand::DuplicateLines => self.apply_menu_action(ctx, MenuAction::Command(Command::DuplicateLines)),
            PaletteCommand::DeleteLines => self.apply_menu_action(ctx, MenuAction::Command(Command::DeleteLines)),
            PaletteCommand::SortLinesAsc => self.apply_menu_action(ctx, MenuAction::Command(Command::SortLines { descending: false })),
            PaletteCommand::SortLinesDesc => self.apply_menu_action(ctx, MenuAction::Command(Command::SortLines { descending: true })),
            PaletteCommand::TrimTrailingWhitespace => self.apply_menu_action(ctx, MenuAction::Command(Command::TrimTrailingWhitespace)),
            PaletteCommand::RemoveEmptyLines => self.apply_menu_action(ctx, MenuAction::Command(Command::RemoveEmptyLines)),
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
        }
    }

    fn open_find_with_selection(&mut self, replace: bool) {
        if let Some(doc) = self.engine.active_document() {
            let sel = doc.buffer.selections().primary();
            if !sel.is_empty()
                && sel.len() <= 200
                && let Ok(selected) = doc.buffer.slice(sel.start(), sel.end())
                && !selected.contains('\n')
                && !selected.contains('\r')
            {
                self.find_replace.query = selected;
            }
        }
        self.find_replace.open = true;
        if replace {
            self.find_replace.show_replace = true;
        }
        self.find_replace.focus_query = true;
        self.recompute_search_matches();
    }

    fn apply_settings_action(&mut self, ctx: &egui::Context, action: SettingsAction) {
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
            SettingsAction::SetFontFamily(family) => {
                self.font_family = family;
                self.editor_config.font_revision = self.editor_config.font_revision.wrapping_add(1);
                self.settings_dirty = true;
                fonts::ensure_os_fonts_installed(ctx, &self.font_family);
                ctx.request_repaint();
            }
            SettingsAction::SetFontSize(size) => {
                self.editor_config.font_size = size.clamp(9.0, 32.0);
                self.settings_dirty = true;
            }
            SettingsAction::SetLineHeight(scale) => {
                self.editor_config.line_height_scale = scale.clamp(1.15, 2.2);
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
            SettingsAction::SetShowWhitespace(on) => {
                self.editor_config.show_whitespace = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetExpandTabs(on) => {
                self.editor_config.expand_tabs = on;
                self.settings_dirty = true;
            }
            SettingsAction::SetTabWidth(width) => {
                self.editor_config.tab_width = width;
                self.settings_dirty = true;
            }
            SettingsAction::SetSyncScroll(on) => {
                self.split.sync_scroll = on;
            }
            SettingsAction::SetFileTreeOpen(on) => {
                self.file_tree.open = on;
            }
            SettingsAction::RegisterShellContextMenu => self.register_windows_context_menu(),
            SettingsAction::UnregisterShellContextMenu => self.unregister_windows_context_menu(),
        }
    }

    fn register_windows_context_menu(&mut self) {
        match resolve_gui_executable(None).and_then(|exe| install_windows_context_menu(&exe, DEFAULT_CONTEXT_MENU_LABEL)) {
            Ok(msg) => {
                self.shell_status = Some(query_shell_integration_status());
                self.shell_feedback = Some(msg.clone());
                self.status_note = msg.clone();
                self.diagnostics.record(LogCategory::UiAction, "shell.register", msg);
            }
            Err(err) => {
                self.shell_feedback = Some(err.clone());
                self.status_note = err.clone();
                self.diagnostics.record(LogCategory::Warning, "shell.register.error", err);
            }
        }
    }

    fn unregister_windows_context_menu(&mut self) {
        match uninstall_windows_context_menu() {
            Ok(msg) => {
                self.shell_status = Some(query_shell_integration_status());
                self.shell_feedback = Some(msg.clone());
                self.status_note = msg.clone();
                self.diagnostics.record(LogCategory::UiAction, "shell.unregister", msg);
            }
            Err(err) => {
                self.shell_feedback = Some(err.clone());
                self.status_note = err.clone();
                self.diagnostics.record(LogCategory::Warning, "shell.unregister.error", err);
            }
        }
    }

    fn compare_split_panes(&mut self) {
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

fn with_accent_menu_items(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    with_env(
        ui,
        |o| {
            o.values.set(CommandHighlight::Accent);
        },
        body,
    );
}

fn show_title_bar_slot(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let ctx = ui.ctx().clone();
    let pending: Rc<RefCell<Option<MenuAction>>> = Rc::new(RefCell::new(None));
    let mut toggle_mode = false;

    let read_only = app.engine.active_document().is_some_and(|d| d.read_only);
    let active_has_path = app.engine.active_document().is_some_and(|d| d.path.is_some());
    let active_doc_id = app.engine.active_document().map(|d| d.id);
    let other_tabs: Vec<(DocumentId, String)> =
        app.engine.documents().iter().filter(|d| Some(d.id) != active_doc_id).map(|d| (d.id, d.title.clone())).collect();
    let diff_open = app.diff_session.is_some();
    let tree_open = app.file_tree.open;
    let cfg = app.editor_config;
    let is_split = app.split.is_split();
    let sync_scroll = app.split.sync_scroll;
    let active_mode = app.env.mode;
    let high_contrast = app.env.contrast == ContrastChoice::High;
    let active_theme_id = app.env.theme_id().clone();
    let managed_by = app.managed_by.clone();
    let recent_files = app.recent_files.clone();
    let is_dark = EditorPalette::resolve_from_ui(ui).is_dark;

    let out = TitleBar::new().show_fitted(
        ui,
        |ui, _| {
            let p_file = Rc::clone(&pending);
            let p_edit = Rc::clone(&pending);
            let p_search = Rc::clone(&pending);
            let p_view = Rc::clone(&pending);
            let p_theme = Rc::clone(&pending);
            let theme_id_snap = active_theme_id.clone();
            let recent_snap = recent_files.clone();
            let other_tabs_snap = other_tabs.clone();

            let titles = vec![
                MenuTitle::new(menu_title("&File"), move |ui| {
                    with_accent_menu_items(ui, |ui| {
                        if MenuItem::new(tr("&New Tab")).shortcut("Ctrl+N").show(ui).ran {
                            *p_file.borrow_mut() = Some(MenuAction::Command(Command::NewTab));
                        }
                        if MenuItem::new(tr("&Open…")).shortcut("Ctrl+O").show(ui).ran {
                            *p_file.borrow_mut() = Some(MenuAction::OpenDialog);
                        }
                        let has_recent = !recent_snap.is_empty();
                        let _ = Menu::submenu_row_enabled(ui, tr("Recent Files"), has_recent, |ui, _| {
                            for path in &recent_snap {
                                let label = path.display().to_string();
                                if MenuItem::new(label).show(ui).ran {
                                    *p_file.borrow_mut() = Some(MenuAction::OpenRecent(path.clone()));
                                }
                            }
                            let _ = Divider::horizontal().show(ui);
                            if MenuItem::new(tr("Clear Recent Files")).show(ui).ran {
                                *p_file.borrow_mut() = Some(MenuAction::ClearRecent);
                            }
                        });
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("&Save")).shortcut("Ctrl+S").show(ui).ran {
                            *p_file.borrow_mut() = Some(MenuAction::SaveSmart);
                        }
                        if MenuItem::new(tr("Save &As…")).shortcut("Ctrl+Shift+S").show(ui).ran {
                            *p_file.borrow_mut() = Some(MenuAction::SaveAsDialog);
                        }
                        if MenuItem::new(tr("Save A&ll")).show(ui).ran {
                            *p_file.borrow_mut() = Some(MenuAction::Command(Command::SaveAll));
                        }
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("Se&ttings…")).shortcut("Ctrl+,").show(ui).ran {
                            *p_file.borrow_mut() = Some(MenuAction::OpenSettings);
                        }
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("&Close Tab")).shortcut("Ctrl+W").show(ui).ran {
                            *p_file.borrow_mut() = Some(MenuAction::CloseActiveTab);
                        }
                    });
                }),
                MenuTitle::new(menu_title("&Edit"), move |ui| {
                    with_accent_menu_items(ui, |ui| {
                        if MenuItem::new(tr("&Undo")).shortcut("Ctrl+Z").show(ui).ran {
                            *p_edit.borrow_mut() = Some(MenuAction::Command(Command::Undo));
                        }
                        if MenuItem::new(tr("&Redo")).shortcut("Ctrl+Y").show(ui).ran {
                            *p_edit.borrow_mut() = Some(MenuAction::Command(Command::Redo));
                        }
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("&Duplicate Line / Selection")).shortcut("Ctrl+D").show(ui).ran {
                            *p_edit.borrow_mut() = Some(MenuAction::Command(Command::DuplicateLines));
                        }
                        if MenuItem::new(tr("Move Line &Up")).shortcut("Alt+Up").show(ui).ran {
                            *p_edit.borrow_mut() = Some(MenuAction::Command(Command::MoveLines { up: true }));
                        }
                        if MenuItem::new(tr("Move Line Do&wn")).shortcut("Alt+Down").show(ui).ran {
                            *p_edit.borrow_mut() = Some(MenuAction::Command(Command::MoveLines { up: false }));
                        }
                        if MenuItem::new(tr("Delete &Line")).shortcut("Ctrl+Shift+K").show(ui).ran {
                            *p_edit.borrow_mut() = Some(MenuAction::Command(Command::DeleteLines));
                        }
                        if MenuItem::new(tr("Toggle Line &Comment")).shortcut("Ctrl+/").show(ui).ran {
                            *p_edit.borrow_mut() = Some(MenuAction::Command(Command::ToggleLineComment));
                        }
                        let _ = Divider::horizontal().show(ui);
                        let _ = Menu::submenu_row(ui, tr("Line Operations"), |ui, _| {
                            if MenuItem::new(tr("Sort Lines Ascending")).show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::SortLines { descending: false }));
                            }
                            if MenuItem::new(tr("Sort Lines Descending")).show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::SortLines { descending: true }));
                            }
                            let _ = Divider::horizontal().show(ui);
                            if MenuItem::new(tr("Trim Trailing Whitespace")).show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::TrimTrailingWhitespace));
                            }
                            if MenuItem::new(tr("Remove Empty Lines")).show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::RemoveEmptyLines));
                            }
                        });
                        let _ = Menu::submenu_row(ui, tr("Convert Case"), |ui, _| {
                            if MenuItem::new(tr("UPPERCASE")).shortcut("Ctrl+Shift+U").show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::TransformCase { uppercase: true }));
                            }
                            if MenuItem::new(tr("lowercase")).shortcut("Ctrl+U").show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::TransformCase { uppercase: false }));
                            }
                        });
                        let _ = Menu::submenu_row(ui, tr("Multi-Cursor"), |ui, _| {
                            if MenuItem::new(tr("Add Cursor Above")).shortcut("Ctrl+Alt+Up").show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::AddCursorVertical { up: true }));
                            }
                            if MenuItem::new(tr("Add Cursor Below")).shortcut("Ctrl+Alt+Down").show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::AddCursorVertical { up: false }));
                            }
                            if MenuItem::new(tr("Select Next Occurrence")).shortcut("Alt+J").show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::SelectNextOccurrence));
                            }
                            if MenuItem::new(tr("Select All Occurrences")).shortcut("Ctrl+Shift+L").show(ui).ran {
                                *p_edit.borrow_mut() = Some(MenuAction::Command(Command::SelectAllOccurrences));
                            }
                        });
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("&Read-Only Mode")).check(read_only).show(ui).ran {
                            *p_edit.borrow_mut() = Some(MenuAction::Command(Command::SetReadOnly { read_only: !read_only }));
                        }
                    });
                }),
                MenuTitle::new(menu_title("&Search"), move |ui| {
                    with_accent_menu_items(ui, |ui| {
                        if MenuItem::new(tr("&Find…")).shortcut("Ctrl+F").show(ui).ran {
                            *p_search.borrow_mut() = Some(MenuAction::OpenFind { replace: false });
                        }
                        if MenuItem::new(tr("&Replace…")).shortcut("Ctrl+H").show(ui).ran {
                            *p_search.borrow_mut() = Some(MenuAction::OpenFind { replace: true });
                        }
                        if MenuItem::new(tr("Find in F&iles…")).shortcut("Ctrl+Shift+F").show(ui).ran {
                            *p_search.borrow_mut() = Some(MenuAction::OpenFindInFiles);
                        }
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("&Go to Line…")).shortcut("Ctrl+G").show(ui).ran {
                            *p_search.borrow_mut() = Some(MenuAction::OpenGoToLine);
                        }
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("Toggle &Bookmark")).shortcut("Ctrl+F2").show(ui).ran {
                            *p_search.borrow_mut() = Some(MenuAction::ToggleBookmarkAtCaret);
                        }
                        if MenuItem::new(tr("&Next Bookmark")).shortcut("F2").show(ui).ran {
                            *p_search.borrow_mut() = Some(MenuAction::JumpBookmark { forward: true });
                        }
                        if MenuItem::new(tr("&Previous Bookmark")).shortcut("Shift+F2").show(ui).ran {
                            *p_search.borrow_mut() = Some(MenuAction::JumpBookmark { forward: false });
                        }
                        if MenuItem::new(tr("Clear All Bookmarks")).show(ui).ran {
                            *p_search.borrow_mut() = Some(MenuAction::Command(Command::ClearBookmarks));
                        }
                    });
                }),
                MenuTitle::new(menu_title("&View"), move |ui| {
                    with_accent_menu_items(ui, |ui| {
                        if MenuItem::new(tr("Command &Palette…")).shortcut("Ctrl+Shift+P").show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::OpenCommandPalette);
                        }
                        if MenuItem::new(tr("Workspace File &Tree")).shortcut("Ctrl+B").check(tree_open).show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::ToggleFileTree);
                        }
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("&Word Wrap")).check(cfg.word_wrap).show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::ToggleWordWrap);
                        }
                        if MenuItem::new(tr("&Line Numbers")).check(cfg.show_gutter).show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::ToggleGutter);
                        }
                        if MenuItem::new(tr("Show &Whitespace")).check(cfg.show_whitespace).show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::ToggleWhitespace);
                        }
                        if MenuItem::new(tr("Insert &Spaces for Tab")).check(cfg.expand_tabs).show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::ToggleExpandTabs);
                        }
                        let _ = Divider::horizontal().show(ui);
                        let _ = Menu::submenu_row(ui, tr("Split View"), |ui, _| {
                            if MenuItem::new(tr("Split &Right")).shortcut("Ctrl+\\").show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::SplitPane(SplitDirection::Right));
                            }
                            if MenuItem::new(tr("Split &Down")).shortcut("Ctrl+Shift+\\").show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::SplitPane(SplitDirection::Down));
                            }
                            if MenuItem::new(tr("Split &Left")).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::SplitPane(SplitDirection::Left));
                            }
                            if MenuItem::new(tr("Split &Up")).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::SplitPane(SplitDirection::Up));
                            }
                            let _ = Divider::horizontal().show(ui);
                            if MenuItem::new(tr("Sync Scroll Across Panes")).check(sync_scroll).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::ToggleSyncScroll);
                            }
                            if MenuItem::new(tr("Focus Next Pane")).shortcut("F6").enabled(is_split).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::FocusNextPane);
                            }
                            if MenuItem::new(tr("Close Active Pane")).enabled(is_split).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::CloseActivePane);
                            }
                            if MenuItem::new(tr("Reset to Single Pane")).enabled(is_split).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::ResetSinglePane);
                            }
                        });
                        let _ = Menu::submenu_row(ui, tr("Compare (Diff)"), |ui, _| {
                            if MenuItem::new(tr("Compare with Disk (Unsaved Changes)")).enabled(active_has_path).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::CompareWithDisk);
                            }
                            let _ = Menu::submenu_row_enabled(ui, tr("Compare with Tab"), !other_tabs_snap.is_empty(), |ui, _| {
                                for (tab_id, tab_title) in &other_tabs_snap {
                                    if MenuItem::new(tab_title.clone()).show(ui).ran {
                                        *p_view.borrow_mut() = Some(MenuAction::CompareWithTab(*tab_id));
                                    }
                                }
                            });
                            if MenuItem::new(tr("Compare Split Panes")).enabled(is_split).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::CompareSplitPanes);
                            }
                            let _ = Divider::horizontal().show(ui);
                            if MenuItem::new(tr("Next Diff Hunk")).shortcut("F7").enabled(diff_open).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::JumpDiffHunk { forward: true });
                            }
                            if MenuItem::new(tr("Previous Diff Hunk")).shortcut("Shift+F7").enabled(diff_open).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::JumpDiffHunk { forward: false });
                            }
                            if MenuItem::new(tr("Close Diff View")).shortcut("Esc").enabled(diff_open).show(ui).ran {
                                *p_view.borrow_mut() = Some(MenuAction::CloseDiff);
                            }
                        });
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("Toggle &Fold at Caret")).shortcut("Ctrl+Shift+[").show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::ToggleFoldAtCaret);
                        }
                        if MenuItem::new(tr("Fold All")).show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::Command(Command::FoldAll));
                        }
                        if MenuItem::new(tr("Unfold All")).show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::Command(Command::UnfoldAll));
                        }
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("Zoom &In")).shortcut("Ctrl++").show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::ZoomIn);
                        }
                        if MenuItem::new(tr("Zoom &Out")).shortcut("Ctrl+-").show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::ZoomOut);
                        }
                        if MenuItem::new(tr("&Reset Zoom")).shortcut("Ctrl+0").show(ui).ran {
                            *p_view.borrow_mut() = Some(MenuAction::ZoomReset);
                        }
                    });
                }),
                MenuTitle::new(menu_title("&Theme"), move |ui| {
                    with_accent_menu_items(ui, |ui| {
                        let _ = MenuItem::heading(tr("Appearance (Synced with Craft Suite)")).show(ui);
                        for (label, mode) in [(tr("System"), ModeChoice::System), (tr("Light"), ModeChoice::Light), (tr("Dark"), ModeChoice::Dark)] {
                            if MenuItem::new(label).radio_mark(active_mode == mode).show(ui).ran {
                                *p_theme.borrow_mut() = Some(MenuAction::SetMode(mode));
                            }
                        }
                        if MenuItem::new(tr("High Contrast")).check(high_contrast).show(ui).ran {
                            *p_theme.borrow_mut() = Some(MenuAction::ToggleHighContrast);
                        }
                        let _ = Divider::horizontal().show(ui);
                        let _ = MenuItem::heading(tr("ArtCraft Suite Themes")).show(ui);
                        for (idx, theme) in builtins().iter().enumerate() {
                            if MenuItem::new(theme.name.clone()).radio_mark(theme_id_snap == theme.id).show(ui).ran {
                                *p_theme.borrow_mut() = Some(MenuAction::PickTheme(idx));
                            }
                        }
                        let _ = Divider::horizontal().show(ui);
                        if MenuItem::new(tr("Open Settings…")).shortcut("Ctrl+,").show(ui).ran {
                            *p_theme.borrow_mut() = Some(MenuAction::OpenSettings);
                        }
                    });
                }),
            ];
            with_env(
                ui,
                |o| {
                    o.values.set(CommandHighlight::Hover);
                },
                |ui| {
                    let _ = MenuBar::new("Menu", titles).show(ui);
                },
            );
        },
        |ui, _| {
            if let Some(manager) = &managed_by {
                let _ = Text::new(tr_fmt("Managed by {manager}", &[("manager", manager)])).shade(Shade::Faint).show(ui);
            }
            let icon = if is_dark { IconId::new("sun") } else { IconId::new("moon") };
            let tip = if is_dark { tr("Switch to Light Mode") } else { tr("Switch to Dark Mode") };
            if IconButton::new(icon).label(tip).tooltip(tip).show(ui).clicked() {
                toggle_mode = true;
            }
        },
    );

    if let Some(action) = pending.borrow_mut().take() {
        app.apply_menu_action(&ctx, action);
    }
    if toggle_mode {
        let next = if is_dark { ModeChoice::Light } else { ModeChoice::Dark };
        app.set_suite_mode(&ctx, next);
    }
    if out.close_requested {
        app.persist_state_now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn show_find_in_files_slot(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let ctx = ui.ctx().clone();
    if let Some(ev) = show_find_in_files_panel(ui, &mut app.find_in_files) {
        handle_find_in_files_event(app, &ctx, ev);
    }
}

fn show_file_tree_slot(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let ctx = ui.ctx().clone();
    let active_path = app.engine.active_document().and_then(|d| d.path.clone());
    if let Some(ev) = show_file_tree_sidebar(ui, &mut app.file_tree, active_path.as_deref()) {
        match ev {
            FileTreeEvent::BrowseRoot => app.spawn_pick_workspace_folder_dialog(&ctx),
            FileTreeEvent::OpenFile(path) => {
                app.diff_session = None;
                app.run_command(Command::OpenFile { path });
            }
            FileTreeEvent::Close => app.file_tree.open = false,
        }
    }
}

fn show_status_slot(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let sel = doc.buffer.selections().primary();
    let cursor_count = doc.buffer.selections().len();
    let bookmark_count = doc.bookmarks.len();
    let pos = doc.buffer.char_to_position(sel.head).unwrap_or_default();
    let lines = doc.buffer.len_lines();
    let chars = doc.buffer.len_chars();
    let enc = doc.encoding;
    let eol = doc.buffer.line_ending();
    let lang = doc.syntax_name.clone();
    let has_path = doc.path.is_some();
    let read_only = doc.read_only;
    let large_file = doc.buffer.is_large_file();
    let word_wrap = app.editor_config.word_wrap;
    let zoom = ((app.editor_config.font_size / 14.0) * 100.0).round() as u32;
    let status_note = app.status_note.clone();

    let pending_cmd: Rc<RefCell<Option<Command>>> = Rc::new(RefCell::new(None));
    let toggle_wrap: Rc<RefCell<bool>> = Rc::new(RefCell::new(false));
    let cmd_trailing = Rc::clone(&pending_cmd);
    let wrap_trailing = Rc::clone(&toggle_wrap);

    let line_s = (pos.line + 1).to_string();
    let col_s = (pos.col + 1).to_string();
    let caret_label = if cursor_count > 1 {
        let cursors_s = cursor_count.to_string();
        tr_fmt("{cursors} cursors · Ln {line}, Col {col}", &[("cursors", &cursors_s), ("line", &line_s), ("col", &col_s)])
    } else if sel.is_empty() {
        tr_fmt("Ln {line}, Col {col}", &[("line", &line_s), ("col", &col_s)])
    } else {
        let sel_s = sel.len().to_string();
        tr_fmt("Ln {line}, Col {col} ({sel} sel)", &[("line", &line_s), ("col", &col_s), ("sel", &sel_s)])
    };
    let lines_s = lines.to_string();
    let chars_s = chars.to_string();
    let stats_label = tr_fmt("{lines} lines · {chars} chars", &[("lines", &lines_s), ("chars", &chars_s)]);
    let zoom_label = format!("{zoom}%");
    let palette = EditorPalette::resolve_from_ui(ui);

    let _ = Bar::new("Status", BarKind::Status)
        .trailing(move |ui, _| {
            let _ = Row::new().gap(Gap::Section).show(ui, |ui, _| {
                // Caret/selection readout sits leftmost inside the right-anchored trailing group:
                // width changes expand leftward into empty middle space so nothing to its right jitters.
                let _ = Text::new(caret_label.clone()).show(ui);
                let _ = Divider::vertical().show(ui);
                let _ = Text::new(stats_label.clone()).shade(Shade::Muted).show(ui);
                let _ = Divider::vertical().show(ui);

                let enc_btn = Button::new(enc.label()).variant(Variant::GHOST).tooltip(tr("File Encoding")).show(ui);
                if enc_btn.clicked() {
                    toggle_dropdown(ui.ctx(), "status_encoding");
                }
                if is_dropdown_open(ui.ctx(), "status_encoding") {
                    let mut entries = Vec::new();
                    entries.push(DropdownEntry::Heading(tr("Save with Encoding").to_owned()));
                    for &candidate in TextEncoding::ALL {
                        entries.push(DropdownEntry::Item {
                            label: candidate.label().to_owned(),
                            value: Command::SetEncoding { encoding: candidate },
                            checked: candidate == enc,
                        });
                    }
                    if has_path {
                        entries.push(DropdownEntry::Divider);
                        entries.push(DropdownEntry::Heading(tr("Reopen with Encoding").to_owned()));
                        for &candidate in REOPEN_ENCODINGS {
                            entries.push(DropdownEntry::Item {
                                label: tr_fmt("Reopen as {encoding}", &[("encoding", candidate.label())]),
                                value: Command::ReopenWithEncoding { encoding: candidate },
                                checked: false,
                            });
                        }
                    }
                    let cfg = DropdownConfig {
                        id_salt: "status_encoding",
                        anchor_rect: enc_btn.response.rect,
                        placement: PopupPlacement::Above,
                        highlight: RowHighlight::Soft,
                        min_width: 210.0,
                        searchable: false,
                        search_placeholder: "",
                    };
                    if let Some(cmd) = show_dropdown_popup(ui.ctx(), &cfg, &entries, &palette) {
                        *cmd_trailing.borrow_mut() = Some(cmd);
                    }
                }

                let _ = Divider::vertical().show(ui);

                let eol_btn = Button::new(eol.label()).variant(Variant::GHOST).tooltip(tr("Line Ending")).show(ui);
                if eol_btn.clicked() {
                    toggle_dropdown(ui.ctx(), "status_line_ending");
                }
                if is_dropdown_open(ui.ctx(), "status_line_ending") {
                    let entries: Vec<DropdownEntry<Command>> = [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr]
                        .into_iter()
                        .map(|target| DropdownEntry::Item {
                            label: target.label().to_owned(),
                            value: Command::ConvertLineEnding { line_ending: target },
                            checked: target == eol,
                        })
                        .collect();
                    let cfg = DropdownConfig {
                        id_salt: "status_line_ending",
                        anchor_rect: eol_btn.response.rect,
                        placement: PopupPlacement::Above,
                        highlight: RowHighlight::Soft,
                        min_width: 150.0,
                        searchable: false,
                        search_placeholder: "",
                    };
                    if let Some(cmd) = show_dropdown_popup(ui.ctx(), &cfg, &entries, &palette) {
                        *cmd_trailing.borrow_mut() = Some(cmd);
                    }
                }

                let _ = Divider::vertical().show(ui);

                let lang_btn = Button::new(lang.clone()).variant(Variant::GHOST).tooltip(tr("Syntax Language")).show(ui);
                if lang_btn.clicked() {
                    toggle_dropdown(ui.ctx(), "status_syntax_language");
                }
                if is_dropdown_open(ui.ctx(), "status_syntax_language") {
                    let mut entries = Vec::new();
                    entries.push(DropdownEntry::Heading(tr("Popular Languages").to_owned()));
                    for &popular in POPULAR_LANGUAGES {
                        entries.push(DropdownEntry::Item {
                            label: popular.to_owned(),
                            value: Command::SetLanguage { language: popular.to_owned() },
                            checked: lang == popular,
                        });
                    }
                    entries.push(DropdownEntry::Divider);
                    entries.push(DropdownEntry::Heading(tr("All Languages").to_owned()));
                    for name in available_languages() {
                        if POPULAR_LANGUAGES.contains(&name) {
                            continue;
                        }
                        entries.push(DropdownEntry::Item {
                            label: name.to_owned(),
                            value: Command::SetLanguage { language: name.to_owned() },
                            checked: lang == name,
                        });
                    }
                    let cfg = DropdownConfig {
                        id_salt: "status_syntax_language",
                        anchor_rect: lang_btn.response.rect,
                        placement: PopupPlacement::Above,
                        highlight: RowHighlight::Accent,
                        min_width: 248.0,
                        searchable: true,
                        search_placeholder: tr("Search languages…"),
                    };
                    if let Some(cmd) = show_dropdown_popup(ui.ctx(), &cfg, &entries, &palette) {
                        *cmd_trailing.borrow_mut() = Some(cmd);
                    }
                }

                let _ = Divider::vertical().show(ui);

                let wrap_label = if word_wrap { tr("Wrap: On") } else { tr("Wrap: Off") };
                if Button::new(wrap_label).room_for(tr("Wrap: Off")).variant(Variant::GHOST).tooltip(tr("Toggle Word Wrap")).show(ui).clicked() {
                    *wrap_trailing.borrow_mut() = true;
                }

                let _ = Divider::vertical().show(ui);
                let _ = Text::new(zoom_label.clone()).sample("100%").shade(Shade::Muted).show(ui);
            });
        })
        .show(ui, |ui, _| {
            let mut has_leading = false;
            if read_only {
                let _ = Badge::new(tr("Read-Only"))
                    .variant(Variant::look(Emphasis::Soft, Tone::Warn))
                    .tooltip(tr("Document is Read-Only (toggle via Edit -> Read-Only Mode)"))
                    .show(ui);
                has_leading = true;
            }
            if large_file {
                if has_leading {
                    let _ = Divider::vertical().show(ui);
                }
                let _ = Badge::new(tr("Large File"))
                    .variant(Variant::look(Emphasis::Soft, Tone::Info))
                    .tooltip(tr("Large File Protection Mode active (>16 MiB)"))
                    .show(ui);
                has_leading = true;
            }
            if bookmark_count > 0 {
                if has_leading {
                    let _ = Divider::vertical().show(ui);
                }
                let bm_s = bookmark_count.to_string();
                let _ = Text::new(tr_fmt("{count} bm", &[("count", &bm_s)])).shade(Shade::Muted).show(ui);
                has_leading = true;
            }
            if !status_note.is_empty() {
                if has_leading {
                    let _ = Divider::vertical().show(ui);
                }
                let _ = Text::new(status_note.clone()).shade(Shade::Muted).elide(Elide::End).show(ui);
            }
        });

    if let Some(cmd) = pending_cmd.borrow_mut().take() {
        app.run_command(cmd);
    }
    if *toggle_wrap.borrow() {
        app.editor_config.word_wrap = !app.editor_config.word_wrap;
        app.settings_dirty = true;
        app.diagnostics.record(LogCategory::UiAction, "view.word_wrap", format!("word_wrap={}", app.editor_config.word_wrap));
    }
}

fn show_external_change_banner(ui: &mut Ui, app: &mut TextCraftApp) {
    if app.externally_changed.is_empty() {
        return;
    }
    let Some(canon) = app.active_doc_canonical_path() else {
        return;
    };
    if !app.externally_changed.contains(&canon) {
        return;
    }
    let encoding = app.engine.active_document().map_or(TextEncoding::Utf8, |d| d.encoding);
    let mut reload = false;
    let mut keep = false;
    let _ = Bar::new("External File Change", BarKind::Options).show(ui, |ui, _| {
        let _ = Text::new("This file was modified outside TextCraft.").show(ui);
        if Button::new("Reload from Disk").variant(Variant::PRIMARY).show(ui).clicked() {
            reload = true;
        }
        if Button::new("Keep Current").show(ui).clicked() {
            keep = true;
        }
    });
    if reload {
        app.run_command(Command::ReopenWithEncoding { encoding });
        let _ = app.externally_changed.remove(&canon);
    } else if keep {
        let _ = app.externally_changed.remove(&canon);
    }
}

fn workbench_body(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let palette = EditorPalette::resolve_from_ui(ui);
    palette.apply_egui_visuals(ui.ctx());

    if let Some(session) = app.diff_session.as_mut() {
        if show_diff_viewer(ui, session, app.editor_config.font_size, &palette) == Some(DiffUiEvent::Close) {
            app.diff_session = None;
            app.status_note = String::from("Closed diff viewer");
        }
        return;
    }

    show_external_change_banner(ui, app);

    let search_doc_id = app.engine.active_document().map(|d| d.id);
    if app.split.doc_view_count(SETTINGS_DOC_ID) > 0 && app.shell_status.is_none() {
        app.shell_status = Some(query_shell_integration_status());
    }
    let shell_status = app.shell_status.clone().unwrap_or(ShellIntegrationStatus::NotRegistered);
    let split_ctx = SplitRenderContext {
        documents: app.engine.documents(),
        palette: &palette,
        config: app.editor_config,
        search_matches: &app.find_replace.matches,
        active_match: app.find_replace.active_match,
        search_doc_id,
        settings: SettingsSnapshot {
            active_section: app.settings_section,
            language: crate::i18n::language_pref(),
            theme_id: app.env.theme_id().clone(),
            mode: app.env.mode,
            contrast: app.env.contrast,
            accent_preset: app.accent_preset.clone(),
            density: app.env.density,
            font_family: app.font_family.clone(),
            editor: app.editor_config,
            sync_scroll: app.split.sync_scroll,
            file_tree_open: app.file_tree.open,
            shell_status,
            shell_feedback: app.shell_feedback.clone(),
        },
    };
    let egui_ctx = ui.ctx().clone();
    let events = show_split_workspace(ui, &mut app.split, &split_ctx);
    for event in events {
        match event {
            SplitUiEvent::FocusPane { pane, doc_id } => {
                let _ = app.split.focus_pane(pane);
                app.sync_engine_to_doc(doc_id);
            }
            SplitUiEvent::SelectTab { pane, doc_id } => {
                app.split.select_doc_in_pane(pane, doc_id);
                app.sync_engine_to_doc(doc_id);
            }
            SplitUiEvent::CloseTab { pane, doc_id } => {
                if app.split.close_tab_in_pane(pane, doc_id) {
                    if let Some(index) = app.doc_index(doc_id) {
                        app.run_command(Command::CloseTab { index });
                    }
                } else if let Some(active) = app.split.active_doc_id() {
                    app.sync_engine_to_doc(active);
                }
            }
            SplitUiEvent::NewTabInPane(pane) => {
                let _ = app.split.focus_pane(pane);
                app.run_command(Command::NewTab);
            }
            SplitUiEvent::TabContext { pane, action } => {
                let _ = app.split.focus_pane(pane);
                apply_tab_context_action(app, &egui_ctx, action);
            }
            SplitUiEvent::TabBarContext { pane, action } => {
                let _ = app.split.focus_pane(pane);
                apply_tab_bar_context_action(app, &egui_ctx, action);
            }
            SplitUiEvent::Editor { pane, doc_id, action } => {
                if app.split.active_pane() != pane {
                    let _ = app.split.focus_pane(pane);
                }
                app.sync_engine_to_doc(doc_id);
                apply_editor_action(app, &egui_ctx, action);
            }
            SplitUiEvent::Settings(action) => app.apply_settings_action(&egui_ctx, action),
        }
    }
}

fn apply_editor_action(app: &mut TextCraftApp, ctx: &egui::Context, action: EditorAction) {
    match action {
        EditorAction::ReplaceRange { start, end, text } => app.run_command(Command::ReplaceRange { start, end, text }),
        EditorAction::EditSelections(text) => app.run_command(Command::EditSelections { text }),
        EditorAction::DeleteSelections { backward } => app.run_command(Command::DeleteSelections { backward }),
        EditorAction::SetSelection(selection) => {
            let _ = app.engine.execute(Command::SetSelection { selection });
        }
        EditorAction::SetSelections(selections) => app.run_command(Command::SetSelections { selections }),
        EditorAction::ToggleBookmark(line) => app.run_command(Command::ToggleBookmark { line }),
        EditorAction::ToggleFold(line) => app.run_command(Command::ToggleFold { line }),
        EditorAction::Undo => app.run_command(Command::Undo),
        EditorAction::Redo => app.run_command(Command::Redo),
        EditorAction::Context(ctx_action) => match ctx_action {
            EditorContextAction::Undo => app.run_command(Command::Undo),
            EditorContextAction::Redo => app.run_command(Command::Redo),
            EditorContextAction::Cut | EditorContextAction::Copy | EditorContextAction::SelectAll => {}
            EditorContextAction::Find => app.open_find_with_selection(false),
            EditorContextAction::Replace => app.open_find_with_selection(true),
            EditorContextAction::DuplicateLines => app.run_command(Command::DuplicateLines),
            EditorContextAction::DeleteLines => app.run_command(Command::DeleteLines),
            EditorContextAction::ToggleComment => app.run_command(Command::ToggleLineComment),
            EditorContextAction::Uppercase => app.run_command(Command::TransformCase { uppercase: true }),
            EditorContextAction::Lowercase => app.run_command(Command::TransformCase { uppercase: false }),
            EditorContextAction::ToggleBookmark => app.apply_menu_action(ctx, MenuAction::ToggleBookmarkAtCaret),
            EditorContextAction::ToggleFold => app.apply_menu_action(ctx, MenuAction::ToggleFoldAtCaret),
            EditorContextAction::ToggleWordWrap => app.apply_menu_action(ctx, MenuAction::ToggleWordWrap),
            EditorContextAction::ToggleReadOnly => {
                let next = !app.engine.active_document().is_some_and(|d| d.read_only);
                app.run_command(Command::SetReadOnly { read_only: next });
            }
        },
    }
}

fn apply_tab_context_action(app: &mut TextCraftApp, ctx: &egui::Context, action: TabContextAction) {
    match action {
        TabContextAction::Close(id) => {
            if let Some(index) = app.doc_index(id) {
                app.run_command(Command::CloseTab { index });
            }
        }
        TabContextAction::CloseOthers(keep_id) => {
            let to_close: Vec<DocumentId> = app.engine.documents().iter().map(|d| d.id).filter(|&id| id != keep_id).collect();
            for id in to_close {
                if let Some(index) = app.doc_index(id) {
                    app.run_command(Command::CloseTab { index });
                }
            }
        }
        TabContextAction::CloseToRight(pivot_id) => {
            if let Some(pivot_idx) = app.doc_index(pivot_id) {
                let to_close: Vec<DocumentId> = app.engine.documents().iter().skip(pivot_idx + 1).map(|d| d.id).collect();
                for id in to_close {
                    if let Some(index) = app.doc_index(id) {
                        app.run_command(Command::CloseTab { index });
                    }
                }
            }
        }
        TabContextAction::CloseAll => {
            let count = app.engine.documents().len();
            for _ in 0..count {
                app.run_command(Command::CloseTab { index: 0 });
            }
        }
        TabContextAction::Save(id) => {
            app.sync_engine_to_doc(id);
            app.apply_menu_action(ctx, MenuAction::SaveSmart);
        }
        TabContextAction::SaveAs(id) => {
            app.sync_engine_to_doc(id);
            app.apply_menu_action(ctx, MenuAction::SaveAsDialog);
        }
        TabContextAction::CloneToSplit(id, dir) => {
            app.sync_engine_to_doc(id);
            let _ = app.split.split_pane(app.split.active_pane(), dir, id);
            app.status_note = format!("Opened in split view ({} panes)", app.split.pane_count());
        }
        TabContextAction::CompareWithActive(id) => app.compare_active_with_tab(id),
        TabContextAction::CompareWithDisk(id) => {
            app.sync_engine_to_doc(id);
            app.compare_active_with_disk();
        }
        TabContextAction::CopyPath(id) => {
            if let Some(path) = app.engine.documents().iter().find(|d| d.id == id).and_then(|d| d.path.as_ref()) {
                ctx.copy_text(path.display().to_string());
                app.status_note = String::from("Copied full file path");
            }
        }
        TabContextAction::CopyFileName(id) => {
            if let Some(title) = app.engine.documents().iter().find(|d| d.id == id).map(|d| d.title.clone()) {
                ctx.copy_text(title);
                app.status_note = String::from("Copied file name");
            }
        }
        TabContextAction::RevealInExplorer(id) => {
            if let Some(path) = app.engine.documents().iter().find(|d| d.id == id).and_then(|d| d.path.as_ref()) {
                reveal_in_file_explorer(path);
            }
        }
        TabContextAction::ToggleReadOnly(id) => {
            app.sync_engine_to_doc(id);
            let next = !app.engine.active_document().is_some_and(|d| d.read_only);
            app.run_command(Command::SetReadOnly { read_only: next });
        }
    }
}

fn apply_tab_bar_context_action(app: &mut TextCraftApp, ctx: &egui::Context, action: TabBarContextAction) {
    match action {
        TabBarContextAction::NewTab => app.run_command(Command::NewTab),
        TabBarContextAction::OpenFile => app.spawn_open_dialog(ctx),
        TabBarContextAction::OpenSettings => app.apply_menu_action(ctx, MenuAction::OpenSettings),
        TabBarContextAction::ToggleFileTree => app.apply_menu_action(ctx, MenuAction::ToggleFileTree),
        TabBarContextAction::CloseAllTabs => apply_tab_context_action(app, ctx, TabContextAction::CloseAll),
    }
}

fn jump_to_line(app: &mut TextCraftApp, target_line: usize) {
    if let Some(doc) = app.engine.active_document()
        && let Ok(offset) = doc.buffer.position_to_char(Position::new(target_line, 0))
    {
        if let Some(editor) = app.split.active_editor_mut() {
            editor.pending_scroll_line = Some(target_line);
        }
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
        FindReplaceEvent::BookmarkAll => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::BookmarkAllMatches { query, options });
        }
        FindReplaceEvent::ExtractLines => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::ExtractMatchingLines { query, options, include_line_numbers: true });
        }
        FindReplaceEvent::FilterKeepMatching => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::FilterLines { query, options, keep_matching: true });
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
        FindInFilesEvent::RunSearch => app.start_background_find_in_files(ctx),
        FindInFilesEvent::CancelSearch => app.cancel_background_find_in_files(),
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
        let ctx = ui.ctx().clone();
        app_icon::ensure_window_icon_installed(&ctx);
        fonts::ensure_os_fonts_installed(&ctx, &self.font_family);
        let warmup_ctx = ctx.clone();
        warm_up_background(move || warmup_ctx.request_repaint());
        self.poll_ipc_requests(&ctx);
        self.poll_dialogs();
        self.poll_find_in_files();
        self.poll_external_changes();
        self.handle_dropped_files(&ctx);
        self.handle_global_shortcuts(&ctx);

        let window_title = self.window_title();
        let fif_visible = self.find_in_files.open;
        let tree_visible = self.file_tree.open;

        let _ = AppShell::new(WindowKey::main())
            .window_title(window_title)
            .title_bar(|_| None, show_title_bar_slot)
            .start(
                Slot::new("workspace_tree").size(SlotSize::Content).visible(tree_visible).label("Workspace Explorer"),
                |_| None,
                show_file_tree_slot,
            )
            .bottom(Slot::new("find_in_files").size(SlotSize::Content).visible(fif_visible).label("Find in Files"), |_| None, show_find_in_files_slot)
            .status(true, |_| None, show_status_slot)
            .body_label("TextCraft Editor")
            .body(workbench_body)
            .show(ui, self);

        if self.find_replace.open || self.goto_line.open || self.command_palette.open {
            let palette = EditorPalette::resolve_from_env(&self.env, &ctx);
            if self.find_replace.open {
                let read_only = self.engine.active_document().is_some_and(|d| d.read_only);
                if let Some(ev) = show_find_replace_overlay(&ctx, &mut self.find_replace, read_only, &palette) {
                    handle_find_replace_event(self, ev);
                }
            }
            if self.goto_line.open {
                let max_lines = self.engine.active_document().map_or(1, |d| d.buffer.len_lines());
                if let Some(target_line) = show_goto_line_overlay(&ctx, &mut self.goto_line, max_lines, &palette) {
                    jump_to_line(self, target_line);
                }
            }
            if self.command_palette.open
                && let Some(cmd) = show_command_palette(&ctx, &mut self.command_palette, &palette)
            {
                self.execute_palette_command(&ctx, cmd);
            }
        }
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
        let _ = textcraft_syntax::syntax_set();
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

    #[test]
    fn multi_doc_syntax_cache_retains_tabs_across_rapid_switching() {
        let _ = textcraft_syntax::syntax_set();
        let rust_a = TextBuffer::from_text("fn alpha() -> usize { 1 }\n");
        let rust_b = TextBuffer::from_text("fn beta() -> usize { 2 }\n");
        let mut cache = SyntaxCache::default();
        cache.ensure_through(DocumentId(1), &rust_a, "Rust", 0);
        assert_eq!(cache.cached_line_count(DocumentId(1)), 1);
        cache.ensure_through(DocumentId(2), &rust_b, "Rust", 0);
        assert_eq!(cache.cached_line_count(DocumentId(2)), 1);
        // Switching back to DocumentId(1) keeps its cached highlight spans intact (O(1) hit).
        assert_eq!(cache.cached_line_count(DocumentId(1)), 1);
        cache.ensure_through(DocumentId(1), &rust_a, "Rust", 0);
        assert!(cache.line_spans(0).is_some());
    }

    #[test]
    fn rapid_sixty_tab_churn_and_settings_roundtrip() {
        let mut app = crate::TextCraftApp::open_with_options(crate::LaunchOptions {
            initial_files: Vec::new(),
            no_session: true,
            new_window: true,
            managed_by: None,
        });
        for _ in 0..60 {
            app.run_command(textcraft_engine::Command::NewTab);
        }
        assert_eq!(app.engine.documents().len(), 61);
        for idx in (1..61).rev() {
            app.run_command(textcraft_engine::Command::SwitchTab { index: idx });
            app.run_command(textcraft_engine::Command::CloseTab { index: idx });
        }
        assert_eq!(app.engine.documents().len(), 1);
        assert_eq!(app.split.pane_count(), 1);

        let dir = tempfile::tempdir().expect("tempdir");
        let settings_file = dir.path().join("settings.json");
        let persisted = crate::storage::PersistedSettings::from_state(
            crate::editor_view::EditorConfig { font_size: 16.0, line_height_scale: 1.65, ..Default::default() },
            String::from("Consolas"),
            String::from("Stationery Teal"),
            craft_theme::Size::Comfortable,
            crate::i18n::LanguagePref::Zh,
            Vec::new(),
        );
        crate::storage::save_persisted_settings(&settings_file, &persisted).expect("save settings");
        let loaded = crate::storage::load_persisted_settings(&settings_file);
        assert_eq!(loaded.font_family, "Consolas");
        assert_eq!(loaded.accent_preset, "Stationery Teal");
        assert_eq!(loaded.density(), craft_theme::Size::Comfortable);
        assert_eq!(loaded.language_pref(), crate::i18n::LanguagePref::Zh);
        assert!((loaded.to_editor_config().line_height_scale - 1.65).abs() < 1e-4);
    }
}
