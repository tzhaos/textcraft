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
pub mod display;
pub mod dock;
pub mod dropdown;
pub mod editor_view;
pub mod fonts;
pub mod i18n;
pub mod icons;
pub mod live_filter;
pub mod markdown;
pub mod menu_bar;
pub mod notifications;
pub mod outline_view;
pub mod palette;
pub mod panels;
pub mod quick_switcher;
pub mod settings_view;
pub mod shortcuts;
pub mod single_instance;
pub mod split;
pub mod status_bar;
pub mod storage;
pub mod toolbar;
pub mod tooltip;
pub mod ui_kit;
pub mod updater;
pub mod watcher;
pub mod workers;
pub mod workspace_tree;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use craft_behavior::placement::Defaults;
use craft_theme::{ContrastChoice, ModeChoice, ThemeDef, ThemeId, Variant, builtins};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::{Button, PushButtonLook};
use craft_ui::contract::{BodyCx, MoveBandCursor, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::runtime::frame::{FrameInput, FrameOutput};
use craft_ui::shell::app::{AppSpec, ShellApp};
use craft_ui::shell::embed::CloseDecision;
use craft_ui::shell::{AppShell, TitleBar};
use craft_ui::tabs::DocumentTabLook;
use craft_ui::tabs::TabCloseLook;
use egui::{Key, Ui};
use textcraft_buffer::{Position, Selection, SelectionSet};
use textcraft_encoding::{TextEncoding, read_file_auto};
use textcraft_engine::macros::MacroRecorder;
use textcraft_engine::session::FileStateStore;
use textcraft_engine::shell_integration::{
    DEFAULT_CONTEXT_MENU_LABEL, ShellIntegrationStatus, install_windows_context_menu, query_shell_integration_status, resolve_gui_executable,
    uninstall_windows_context_menu,
};
use textcraft_engine::{Command, DocumentId, Engine};
use textcraft_search::{
    DirectorySearchOptions, DirectorySearchUpdate, find_all, find_streaming_lines, is_single_line_query, parse_glob_patterns,
    search_directory_parallel,
};
use textcraft_syntax::warm_up_background;
use web_time::Instant;

use crate::command_palette::{CommandPaletteState, PaletteCommand, show_command_palette};
use crate::context_menus::{EditorContextAction, TabBarContextAction, TabContextAction, reveal_in_file_explorer};
use crate::diagnostics::{DiagnosticEntry, DiagnosticLog, LogCategory};
use crate::diff_view::{DiffSession, DiffUiEvent, show_diff_viewer};
use crate::display::DisplayTelemetry;
use crate::dock::{
    DockAction, DockPanelContainerSpec, DockRuntimeState, compute_dock_rects, render_dock_rails, reveal_panel, show_auto_hide_flyout,
    show_bookmarks_panel_body, show_dock_edge_splitter, show_dock_panel_container, show_dock_search_panel_body, show_floating_dock_windows,
    toggle_panel, update_and_paint_dock_drag,
};
use crate::editor_view::{EditorAction, EditorConfig};
use crate::i18n::{tr, tr_fmt};
use crate::live_filter::{LiveFilterEvent, LiveFilterState, show_live_filter_bar};
use crate::markdown::parser::toggle_task_checkbox_in_line;
use crate::markdown::{MarkdownFormatAction, MarkdownViewMode, MarkdownWorkbench, MarkdownWorkbenchEvent, apply_format_to_selection};
use crate::menu_bar::{MenuAction, MenuBarSnapshot, build_top_menus, show_unified_menu_bar};
use crate::notifications::{NotificationActionId, NotificationCenter};
use crate::outline_view::{OutlinePanelEvent, OutlinePanelState, show_outline_panel_body};
use crate::palette::EditorPalette;
use crate::panels::{
    FindInFilesEvent, FindInFilesState, FindReplaceEvent, FindReplaceState, GoToLineState, SearchCompareContext, SearchStudioTab,
    UnsavedCloseDecision, apply_preserve_case, show_find_replace_overlay, show_goto_line_overlay, show_unsaved_close_dialog,
};
use crate::quick_switcher::{QuickSwitchAction, QuickSwitcherState, show_quick_switcher};
use crate::settings_view::{
    SETTINGS_DOC_ID, SettingsAction, SettingsSection, SettingsSnapshot, accent_rgb_for_preset, accent_rgba_for_preset, is_recording_shortcut,
};
use crate::shortcuts::{KeymapConfig, ShortcutContext};
use crate::single_instance::SingleInstanceServer;
use crate::split::{
    PaneId, SplitDirection, SplitRenderContext, SplitUiEvent, SplitWorkspace, TAB_BAR_HEIGHT, show_active_editor_body_only, show_active_tab_bar_only,
    show_split_workspace,
};
use crate::status_bar::{StatusBarEvent, StatusBarSnapshot, notification_bell_rect, show_status_bar};
use crate::storage::{
    AppPreferences, AsyncPersistenceActor, DockEdge, DockPanelId, DockPanelMode, ExternalChangePolicy, PersistedSettings, SuiteThemeBridge,
    ToolbarConfig, WorkbenchTier, default_file_state_path, default_macro_path, default_session_path, default_settings_path, load_persisted_settings,
    load_persisted_settings_with_recovery, record_recent_file,
};
use crate::toolbar::{
    ToolbarEvent, ToolbarStateSnapshot, WorkbenchViewControlEvent, WorkbenchViewControlsSnapshot, should_show_toolbar, show_floating_toolbar,
    show_titlebar_workbench_controls,
};
use crate::updater::AppUpdater;
use crate::watcher::FileWatcher;
use crate::workers::{ASYNC_DIFF_THRESHOLD_BYTES, ASYNC_OPEN_THRESHOLD_BYTES, ASYNC_SEARCH_THRESHOLD_BYTES, AsyncSearchRequest, BackgroundWorkers};
use crate::workspace_tree::{WorkspaceTreeEvent, WorkspaceTreeState, show_workspace_tree_body};

/// Default reverse-DNS bundle identifier for TextCraft (Community Craft App convention).
pub const APP_ID: &str = "io.github.tzhaos.textcraft";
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
    OpenFolder(PathBuf),
    SaveAs(PathBuf),
    ExportPdf(PathBuf),
    PickSearchFolder(PathBuf),
    CompareWithFile(PathBuf),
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

/// Clamps requested `wgpu::Limits` against the limits actually supported by an adapter.
///
/// `egui-wgpu` defaults to requesting `wgpu::Limits::default()` (`max_color_attachments = 8`,
/// `max_storage_buffers_per_shader_stage = 8`, `max_storage_textures_per_shader_stage = 4`),
/// even though `egui` only needs one color attachment and no storage bindings. On Vulkan drivers
/// that report a low `maxFragmentCombinedOutputResources` (such as Lisuan 7G100, where `wgpu-hal`
/// caps those limits to `2 / 3 / 3`), requesting unclamped defaults fails `request_device`.
fn clamp_wgpu_limits(requested: eframe::wgpu::Limits, supported: &eframe::wgpu::Limits) -> eframe::wgpu::Limits {
    requested.or_worse_values_from(supported)
}

/// Wraps `WgpuSetup::CreateNew::device_descriptor` so requested device limits never exceed the
/// selected adapter's reported limits.
fn clamp_wgpu_setup_device_limits(wgpu_setup: &mut eframe::egui_wgpu::WgpuSetup) {
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(create_new) = wgpu_setup {
        let base_descriptor = Arc::clone(&create_new.device_descriptor);
        create_new.device_descriptor = Arc::new(move |adapter| {
            let mut desc = base_descriptor(adapter);
            let supported = adapter.limits();
            desc.required_limits = clamp_wgpu_limits(desc.required_limits, &supported);
            desc
        });
    }
}

/// Launches the TextCraft native desktop window with the embedded 256×256 Notebook+Pencil icon
/// attached directly to `eframe::NativeOptions::viewport` so Windows sets both `ICON_BIG`
/// (Taskbar / Alt+Tab) and `ICON_SMALL` (title bar) at window creation time.
pub fn run_native_app(launch: LaunchOptions) -> Result<(), String> {
    let spec = app_spec();
    let mut native = craft_ui::shell::app::native_options(&spec);
    let startup_prefs = if launch.no_session {
        AppPreferences::default()
    } else {
        default_settings_path().as_deref().map_or_else(PersistedSettings::default, load_persisted_settings).prefs
    };
    native.wgpu_options.surface = startup_prefs.refresh_rate_mode.to_surface_config();
    clamp_wgpu_setup_device_limits(&mut native.wgpu_options.wgpu_setup);
    let display_telemetry = DisplayTelemetry::new();
    native.viewport_hooks = Some(display_telemetry.hook());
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
            let mut app = TextCraftApp::open_with_options(launch);
            app.display = display_telemetry;
            Ok(Box::new(NativeShellDriver { app }))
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
    find_replace: FindReplaceState,
    goto_line: GoToLineState,
    find_in_files: FindInFilesState,
    watcher: FileWatcher,
    externally_changed: HashSet<PathBuf>,
    session_path: Option<PathBuf>,
    settings_path: Option<PathBuf>,
    file_state_path: Option<PathBuf>,
    file_states: FileStateStore,
    file_states_dirty: bool,
    persistence: AsyncPersistenceActor,
    macro_path: Option<PathBuf>,
    macro_recorder: MacroRecorder,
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
    prefs: AppPreferences,
    display: DisplayTelemetry,
    keymap: KeymapConfig,
    was_focused: bool,
    pending_close: Option<(PaneId, DocumentId)>,
    shell_status: Option<ShellIntegrationStatus>,
    shell_feedback: Option<String>,
    notifications: NotificationCenter,
    workers: BackgroundWorkers,
    updater: AppUpdater,
    live_filter: LiveFilterState,
    /// Lazily-allocated Single-File Document Outline (`None` in `Minimal` tier or when closed).
    outline: Option<Box<OutlinePanelState>>,
    /// Lazily-allocated MarkCraft Markdown subsystem (`None` until a Markdown document is opened).
    markdown: Option<Box<MarkdownWorkbench>>,
    /// Lazily-allocated single-level Workspace File Tree (`None` unless in `Workspace` tier).
    workspace_tree: Option<Box<WorkspaceTreeState>>,
    quick_switcher: QuickSwitcherState,
    mru_tabs: Vec<DocumentId>,
    zoom_wheel_accum: f32,
    /// User-resizable left/right split ratio for Markdown Split Preview (`0.22..=0.78`, default `0.50`).
    md_split_ratio: f32,
    /// Ephemeral Visual Studio 4-edge dock drag / auto-hide flyout runtime state.
    dock_runtime: DockRuntimeState,
}

impl TextCraftApp {
    /// Creates a new TextCraft shell with full session recovery, Suite Theme sync and file watching.
    #[must_use]
    pub fn open_with_options(options: LaunchOptions) -> Self {
        let mut env = RootEnv::default();
        env.sizes = crate::storage::textcraft_app_sizes();
        env.values.set(MoveBandCursor::Arrow);
        env.values.set(DocumentTabLook::Semibold);
        env.values.set(TabCloseLook::Glyph);
        env.values.set(PushButtonLook::Filled);
        let suite_theme = SuiteThemeBridge::open(options.no_session);
        suite_theme.apply_to_env(&mut env);

        let settings_path = if options.no_session { None } else { default_settings_path() };
        let session_path = if options.no_session { None } else { default_session_path() };
        let file_state_path = if options.no_session { None } else { default_file_state_path() };
        let macro_path = if options.no_session { None } else { default_macro_path() };
        let mut macro_recorder = MacroRecorder::default();
        if let Some(ref p) = macro_path {
            macro_recorder.load_last_macro(p);
        }
        let (persisted, settings_recovered) =
            settings_path.as_deref().map_or_else(|| (PersistedSettings::default(), false), load_persisted_settings_with_recovery);
        let file_state_outcome = file_state_path.as_deref().map_or_else(
            || textcraft_engine::session::LoadOutcome { value: FileStateStore::default(), recovered_from_backup: false },
            FileStateStore::load_or_default,
        );
        let file_states = file_state_outcome.value;
        let mut notifications = NotificationCenter::default();
        if settings_recovered || file_state_outcome.recovered_from_backup {
            notifications.push_warning(
                tr("Recovered configuration from backup"),
                tr("A damaged config file was quarantined and automatically restored from its .bak backup."),
            );
        }
        crate::i18n::set_language_pref(persisted.language_pref());
        let editor_config = persisted.to_editor_config();
        env.density = persisted.density();
        let mut prefs = persisted.prefs;
        prefs.dock.ensure_all_panels();
        let keymap = persisted.keymap.clone();
        let font_family = persisted.font_family.clone();
        let accent_preset = persisted.accent_preset.clone();
        env = env.accent(accent_rgba_for_preset(&accent_preset));
        let mut recent_files = persisted.recent_files;

        let mut find_replace = FindReplaceState::default();
        let mut engine = if prefs.restore_session_on_startup {
            match session_path.as_deref().and_then(|p| Engine::load_session_with_histories(p).ok()) {
                Some((restored, search_hist, replace_hist)) => {
                    find_replace.history = search_hist;
                    find_replace.replace_history = replace_hist;
                    restored
                }
                None => Engine::new(),
            }
        } else {
            Engine::new()
        };
        if engine.documents().len() == 1 && engine.documents().first().is_some_and(|d| d.path.is_none() && d.buffer.is_empty()) {
            let _ = engine.execute(Command::ConvertLineEnding { line_ending: prefs.default_line_ending.resolve() });
            let _ = engine.execute(Command::SetEncoding { encoding: prefs.default_encoding.resolve() });
        }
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
        let mut split = SplitWorkspace::new(initial_tabs, initial_doc);
        split.sync_scroll = prefs.sync_scroll;
        split.drag_to_split = prefs.drag_to_split;
        let now = Instant::now();
        let disable_auto_update = options.no_session || options.managed_by.is_some() || !prefs.auto_check_updates;
        let workspace_tree = if prefs.workbench_tier == WorkbenchTier::Workspace {
            let mut tree = Box::new(WorkspaceTreeState::default());
            if let Some(root) = prefs.last_workspace_root.clone().filter(|p| p.is_dir()) {
                tree.set_root(root);
            }
            Some(tree)
        } else {
            None
        };
        Self {
            env,
            suite_theme,
            engine,
            editor_config,
            split,
            diff_session: None,
            command_palette: CommandPaletteState::default(),
            find_replace,
            goto_line: GoToLineState::default(),
            find_in_files: FindInFilesState::default(),
            watcher,
            externally_changed: HashSet::new(),
            session_path,
            settings_path,
            file_state_path,
            file_states,
            file_states_dirty: false,
            persistence: AsyncPersistenceActor::new(),
            macro_path,
            macro_recorder,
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
            prefs,
            display: DisplayTelemetry::new(),
            keymap,
            was_focused: true,
            pending_close: None,
            shell_status: None,
            shell_feedback: None,
            notifications,
            workers: BackgroundWorkers::default(),
            updater: AppUpdater::new(disable_auto_update),
            live_filter: LiveFilterState::default(),
            outline: None,
            markdown: None,
            workspace_tree,
            quick_switcher: QuickSwitcherState::default(),
            mru_tabs: vec![initial_doc],
            zoom_wheel_accum: 0.0,
            md_split_ratio: 0.50,
            dock_runtime: DockRuntimeState::default(),
        }
    }

    fn is_dock_panel_visible(&self, panel: DockPanelId) -> bool {
        if self.prefs.workbench_tier == WorkbenchTier::Minimal {
            return false;
        }
        let Some(st) = self.prefs.dock.panels.iter().find(|p| p.id == panel) else {
            return false;
        };
        match st.mode {
            DockPanelMode::Floating => st.float_open,
            DockPanelMode::AutoHide => self.dock_runtime.flyout == Some((st.edge, panel)),
            DockPanelMode::Docked => self.prefs.dock.active_on(st.edge) == Some(panel),
        }
    }

    fn active_markdown_mode(&self) -> MarkdownViewMode {
        if self.split.active_doc_id() == Some(SETTINGS_DOC_ID) {
            return MarkdownViewMode::Source;
        }
        let Some(doc) = self.engine.active_document() else {
            return MarkdownViewMode::Source;
        };
        self.markdown.as_deref().map_or(MarkdownViewMode::Source, |m| m.mode_for(doc.id))
    }

    fn active_has_markdown_controls(&self) -> bool {
        if self.split.active_doc_id() == Some(SETTINGS_DOC_ID) {
            return false;
        }
        let Some(doc) = self.engine.active_document() else {
            return false;
        };
        self.markdown.as_deref().map_or_else(|| MarkdownWorkbench::is_markdown_doc(doc), |m| m.has_controls_for(doc))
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

    /// Opens the centered Search Studio on Find/Replace with `query` for automated testing.
    pub fn open_find_for_automation(&mut self, query: &str, show_replace: bool) {
        self.find_replace.open_tab(if show_replace { SearchStudioTab::Replace } else { SearchStudioTab::Find });
        self.find_replace.query = query.to_owned();
        self.recompute_search_matches();
        self.diagnostics.record(LogCategory::UiAction, "find.open", format!("query={query:?} matches={}", self.find_replace.matches.len()));
    }

    /// Opens the centered Search Studio on an arbitrary tab for automated visual testing.
    pub fn open_find_tab_for_automation(&mut self, tab: SearchStudioTab, query: &str) {
        self.find_replace.open_tab(tab);
        self.find_replace.query = query.to_owned();
        self.recompute_search_matches();
    }

    /// Mutable access to the unified [`NotificationCenter`] for automated visual testing.
    pub fn notifications_mut_for_automation(&mut self) -> &mut NotificationCenter {
        &mut self.notifications
    }

    /// Closes the Find/Replace bar for automated testing.
    pub fn close_find_for_automation(&mut self) {
        self.find_replace.open = false;
        self.find_replace.matches.clear();
        self.find_replace.active_match = None;
        self.diagnostics.record(LogCategory::UiAction, "find.close", "closed");
    }

    /// Toggles Markdown Split Preview and Single-File Outline panes during headless screenshot automation.
    pub fn set_preview_and_outline_for_automation(&mut self, preview: bool, outline: bool) {
        if let Some(doc_id) = self.engine.active_document().map(|d| d.id) {
            if preview {
                let md = self.markdown.get_or_insert_with(|| Box::new(MarkdownWorkbench::default()));
                md.set_mode_for(doc_id, MarkdownViewMode::Split);
            } else if let Some(md) = self.markdown.as_mut() {
                md.set_mode_for(doc_id, MarkdownViewMode::Source);
            }
        }
        if outline {
            reveal_panel(&mut self.prefs.dock, &mut self.dock_runtime, DockPanelId::Outline);
        } else if self.is_dock_panel_visible(DockPanelId::Outline) {
            toggle_panel(&mut self.prefs.dock, &mut self.dock_runtime, DockPanelId::Outline);
        }
    }

    /// Switches Markdown mode (`Source`, `Split`, `Live`) during headless screenshot automation.
    pub fn set_markdown_mode_for_automation(&mut self, mode: MarkdownViewMode, focus_mode: bool) {
        if let Some(doc_id) = self.engine.active_document().map(|d| d.id) {
            let md = self.markdown.get_or_insert_with(|| Box::new(MarkdownWorkbench::default()));
            md.set_mode_for(doc_id, mode);
            md.focus_mode = focus_mode;
        }
    }

    /// Switches the progressive on-demand workbench tier during headless screenshot automation.
    pub fn set_workbench_tier_for_automation(&mut self, tier: WorkbenchTier) {
        self.set_workbench_tier(tier);
    }

    /// Opens a Workspace File Tree root directory during headless screenshot automation.
    pub fn set_workspace_root_for_automation(&mut self, root: PathBuf) {
        self.set_workbench_tier(WorkbenchTier::Workspace);
        let tree = self.workspace_tree.get_or_insert_with(|| Box::new(WorkspaceTreeState::default()));
        tree.set_root(root);
    }

    /// Applies a custom [`ToolbarConfig`] during headless screenshot automation.
    pub fn set_toolbar_config_for_automation(&mut self, cfg: ToolbarConfig) {
        self.prefs.toolbar = cfg;
    }

    /// Switches the progressive on-demand workbench tier, lazily allocating or dropping subsystems.
    pub fn set_workbench_tier(&mut self, tier: WorkbenchTier) {
        self.prefs.workbench_tier = tier;
        self.settings_dirty = true;
        match tier {
            WorkbenchTier::Minimal => {
                self.workspace_tree = None;
                self.outline = None;
                if self.split.is_split()
                    && let Some(active_id) = self.engine.active_document().map(|d| d.id)
                {
                    let all_ids: Vec<DocumentId> = self.engine.documents().iter().map(|d| d.id).collect();
                    self.split.reset_single(&all_ids, active_id);
                }
            }
            WorkbenchTier::Standard => {
                self.workspace_tree = None;
            }
            WorkbenchTier::Workspace => {
                let tree = self.workspace_tree.get_or_insert_with(|| Box::new(WorkspaceTreeState::default()));
                if tree.root.is_none() {
                    let seed = self.prefs.last_workspace_root.clone().filter(|p| p.is_dir()).or_else(|| {
                        self.engine.active_document().and_then(|d| d.path.as_deref()).and_then(std::path::Path::parent).map(PathBuf::from)
                    });
                    if let Some(dir) = seed {
                        tree.set_root(dir);
                    }
                }
                reveal_panel(&mut self.prefs.dock, &mut self.dock_runtime, DockPanelId::Explorer);
            }
        }
        self.status_note.clear();
        self.diagnostics.record(LogCategory::UiAction, "workbench.tier", format!("{tier:?}"));
    }

    fn toggle_outline(&mut self) {
        if self.prefs.workbench_tier == WorkbenchTier::Minimal {
            self.status_note = tr("Switch to Standard or Workspace mode for Document Outline").to_owned();
            return;
        }
        toggle_panel(&mut self.prefs.dock, &mut self.dock_runtime, DockPanelId::Outline);
        self.settings_dirty = true;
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
        let is_new_tab = matches!(command, Command::NewTab);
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
                | Command::EditSelectionsPerCursor { .. }
                | Command::DeleteSelections { .. }
                | Command::Undo
                | Command::Redo
                | Command::ReplaceAll { .. }
                | Command::DuplicateLines
                | Command::DeleteLines
                | Command::MoveLines { .. }
                | Command::SortLines { .. }
                | Command::SortLinesNumeric { .. }
                | Command::DeduplicateLines
                | Command::ReverseLines
                | Command::JoinLines { .. }
                | Command::NumberLines { .. }
                | Command::TrimLeadingWhitespace
                | Command::TrimTrailingWhitespace
                | Command::RemoveEmptyLines
                | Command::FormatJson { .. }
                | Command::FormatXml { .. }
                | Command::FormatToml
                | Command::Base64Transform { .. }
                | Command::UrlTransform { .. }
                | Command::UnicodeEscape { .. }
                | Command::AlignByDelimiter { .. }
                | Command::ToggleLineComment
                | Command::TransformCase { .. }
                | Command::FilterLines { .. }
                | Command::ConvertLineEnding { .. }
                | Command::ReopenWithEncoding { .. }
        );
        if is_save {
            self.apply_save_hygiene(matches!(command, Command::SaveAll));
        }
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
                    | Command::SortLinesNumeric { .. }
                    | Command::DeduplicateLines
                    | Command::ReverseLines
                    | Command::JoinLines { .. }
                    | Command::NumberLines { .. }
                    | Command::TrimLeadingWhitespace
                    | Command::TrimTrailingWhitespace
                    | Command::RemoveEmptyLines
                    | Command::FormatJson { .. }
                    | Command::FormatXml { .. }
                    | Command::FormatToml
                    | Command::Base64Transform { .. }
                    | Command::UrlTransform { .. }
                    | Command::UnicodeEscape { .. }
                    | Command::AlignByDelimiter { .. }
                    | Command::SetFollowTail { .. }
            );

        let cmd_desc = format!("{command:?}");
        if self.macro_recorder.is_recording() {
            self.macro_recorder.record_command(&command, self.engine.active_document());
        }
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
                if is_new_tab {
                    let _ = self.engine.execute(Command::ConvertLineEnding { line_ending: self.prefs.default_line_ending.resolve() });
                    let _ = self.engine.execute(Command::SetEncoding { encoding: self.prefs.default_encoding.resolve() });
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
                    let canon = std::fs::canonicalize(&path).unwrap_or(path);
                    if is_save {
                        let _ = self.externally_changed.remove(&canon);
                        if let Some(active_id) = self.engine.active_document().map(|d| d.id)
                            && let Some((key, entry)) = self.engine.capture_file_state(active_id)
                        {
                            self.file_states.record(key, entry);
                            self.file_states_dirty = true;
                        }
                    } else if let Some(active_id) = self.engine.active_document().map(|d| d.id)
                        && let Some(saved) = self.file_states.get(&canon.display().to_string()).cloned()
                    {
                        self.engine.apply_file_state(active_id, &saved);
                    }
                }
            }
            Err(err) => {
                let err_msg = err.to_string();
                self.diagnostics.record(LogCategory::Error, "engine.err", format!("{cmd_desc} -> {err_msg}"));
                self.status_note = err_msg.clone();
                self.notifications.push_error(tr("Operation failed"), err_msg);
            }
        }
        if self.find_replace.open && (mutates_text || updates_active_pane) {
            self.recompute_search_matches();
        }
    }

    fn apply_save_hygiene(&mut self, all_tabs: bool) {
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

    fn persist_state_now(&mut self) {
        self.persist_state_async();
    }

    fn persist_state_async(&mut self) {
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

    fn flush_persistence_on_exit(&mut self) {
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

    fn active_caret_line(&self) -> usize {
        self.engine.active_document().and_then(|d| d.buffer.char_to_line(d.buffer.selections().primary().head).ok()).unwrap_or(0)
    }

    fn poll_external_changes(&mut self) {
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

    fn jump_to_match(&mut self, forward: bool) {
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

    fn spawn_open_folder_dialog(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.dialog_rx = Some(rx);
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(dir) = rfd::FileDialog::new().set_title("Open Workspace Folder").pick_folder() {
                let _ = tx.send(DialogReply::OpenFolder(dir));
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

    fn spawn_export_pdf_dialog(&mut self, ctx: &egui::Context) {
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

    fn spawn_compare_file_dialog(&mut self, ctx: &egui::Context) {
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

    fn poll_dialogs(&mut self, ctx: &egui::Context) {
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
            Ok(DialogReply::OpenFolder(dir)) => {
                self.dialog_rx = None;
                self.prefs.last_workspace_root = Some(dir.clone());
                self.set_workbench_tier(WorkbenchTier::Workspace);
                let tree = self.workspace_tree.get_or_insert_with(|| Box::new(WorkspaceTreeState::default()));
                tree.set_root(dir);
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

    fn open_file_smart(&mut self, ctx: &egui::Context, path: PathBuf) {
        let is_large = std::fs::metadata(&path).is_ok_and(|m| m.len() >= ASYNC_OPEN_THRESHOLD_BYTES);
        if is_large {
            self.workers.spawn_open_file(ctx, path, &mut self.notifications);
        } else {
            self.run_command(Command::OpenFile { path });
        }
    }

    fn poll_workers(&mut self) {
        let events = self.workers.poll(&mut self.notifications);
        if let Some(note) = events.status_note {
            self.status_note = note;
        }
        for loaded in events.loaded_files {
            let path = loaded.path.clone();
            let id = self.engine.open_preloaded_document(loaded.path, loaded.buffer, loaded.encoding, loaded.is_binary);
            let valid_ids: Vec<DocumentId> = self.engine.documents().iter().map(|d| d.id).collect();
            self.split.reconcile_documents(&valid_ids, id);
            self.split.open_doc_in_active_pane(id, true);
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

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for path in dropped {
            self.open_file_smart(ctx, path);
        }
    }

    fn handle_global_shortcuts(&mut self, ctx: &egui::Context) {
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

    fn handle_mouse_wheel_zoom(&mut self, ctx: &egui::Context) {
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
                    let next = if md.mode_for(doc_id) == MarkdownViewMode::Split { MarkdownViewMode::Source } else { MarkdownViewMode::Split };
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

    fn toggle_macro_recording(&mut self) {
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

    fn play_macro(&mut self, times: usize) {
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

    fn play_macro_until_eof(&mut self) {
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

    fn split_pane_in_direction(&mut self, pane: PaneId, dir: SplitDirection) {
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

    fn record_mru_doc(&mut self, doc_id: DocumentId) {
        self.mru_tabs.retain(|&id| id != doc_id);
        self.mru_tabs.insert(0, doc_id);
        let valid: HashSet<DocumentId> = self.engine.documents().iter().map(|d| d.id).collect();
        self.mru_tabs.retain(|id| valid.contains(id));
    }

    fn cycle_mru_tab(&mut self) {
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

    fn sync_engine_to_doc(&mut self, doc_id: DocumentId) {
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

    fn compare_active_with_file(&mut self, ctx: &egui::Context, other_path: &std::path::Path) {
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

    fn execute_palette_command(&mut self, ctx: &egui::Context, cmd: PaletteCommand) {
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

    fn open_find_with_selection(&mut self, replace: bool) {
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
            SettingsAction::CheckForUpdatesNow => self.updater.check_now_interactive(ctx, &mut self.notifications),
            SettingsAction::ResetAllSettings => {
                let defaults = PersistedSettings::default();
                let default_density = defaults.density();
                self.editor_config = defaults.to_editor_config();
                self.editor_config.font_revision = self.editor_config.font_revision.wrapping_add(1);
                self.prefs = defaults.prefs;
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

    fn register_windows_context_menu(&mut self) {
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

    fn unregister_windows_context_menu(&mut self) {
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

    fn request_close_tab(&mut self, pane: PaneId, doc_id: DocumentId) {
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

    fn force_close_tab(&mut self, pane: PaneId, doc_id: DocumentId) {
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

fn show_title_bar_slot(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let ctx = ui.ctx().clone();
    let mut chosen_action: Option<MenuAction> = None;

    let managed_by = app.managed_by.clone();
    let palette = EditorPalette::resolve_from_ui(ui);
    let active_doc = app.engine.active_document();
    let active_doc_id = active_doc.map(|d| d.id);
    let other_tabs: Vec<(DocumentId, String)> =
        app.engine.documents().iter().filter(|d| Some(d.id) != active_doc_id).map(|d| (d.id, d.title.clone())).collect();
    let is_settings = app.split.active_doc_id() == Some(SETTINGS_DOC_ID);
    let active_md_mode = app.active_markdown_mode();
    let show_md_modes = app.active_has_markdown_controls();
    let outline_visible = app.is_dock_panel_visible(DockPanelId::Outline);
    let workbench_controls = (!is_settings && app.diff_session.is_none()).then_some(WorkbenchViewControlsSnapshot {
        show_md_modes,
        md_mode: active_md_mode,
        focus_mode: app.markdown.as_deref().is_some_and(|m| m.focus_mode),
        show_outline_btn: app.prefs.workbench_tier != WorkbenchTier::Minimal,
        outline_open: outline_visible,
    });
    let mut view_ctrl_event: Option<WorkbenchViewControlEvent> = None;

    let menus = build_top_menus(&MenuBarSnapshot {
        read_only: active_doc.is_some_and(|d| d.read_only),
        follow_tail: active_doc.is_some_and(|d| d.follow_tail),
        active_has_path: active_doc.is_some_and(|d| d.path.is_some()),
        other_tabs,
        recent_files: &app.recent_files,
        diff_open: app.diff_session.is_some(),
        editor_config: app.editor_config,
        is_split: app.split.is_split(),
        sync_scroll: app.split.sync_scroll,
        active_mode: app.env.mode,
        high_contrast: app.env.contrast == ContrastChoice::High,
        active_theme_id: app.env.theme_id(),
        macro_recording: app.macro_recorder.is_recording(),
        has_macro: app.macro_recorder.has_macro(),
        live_filter_open: app.live_filter.open,
        outline_open: outline_visible,
        markdown_preview_open: active_md_mode == MarkdownViewMode::Split,
        markdown_live_open: active_md_mode == MarkdownViewMode::Live,
        markdown_style: app.prefs.markdown_style,
        rainbow_csv_enabled: app.prefs.rainbow_csv_enabled,
        workbench_tier: app.prefs.workbench_tier,
    });
    // TitleBar spans `title_slot_rect` (34px) with a 1px bottom divider; centering on its
    // exact midpoint guarantees equal top & bottom outer spacing (4px top / 4px bottom).
    let title_slot_rect = ui.available_rect_before_wrap();
    let bar_center_y = title_slot_rect.center().y;

    let out = TitleBar::new().show_fitted(
        ui,
        |ui, _| {
            if let Some(action) = show_unified_menu_bar(ui, &menus, bar_center_y, &palette) {
                chosen_action = Some(action);
            }
        },
        |ui, _| {
            if let Some(manager) = &managed_by {
                let _ = Text::new(tr_fmt("Managed by {manager}", &[("manager", manager)])).shade(Shade::Faint).show(ui);
            }
            if let Some(ctrl) = workbench_controls
                && let Some(ev) = show_titlebar_workbench_controls(ui, bar_center_y, &ctrl, &palette)
            {
                view_ctrl_event = Some(ev);
            }
        },
    );

    if let Some(action) = chosen_action {
        app.apply_menu_action(&ctx, action);
    }
    if let Some(ev) = view_ctrl_event {
        handle_workbench_view_control(app, ev);
    }
    if out.close_requested {
        app.persist_state_now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn show_status_slot(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let sel = doc.buffer.selections().primary();
    let palette = EditorPalette::resolve_from_ui(ui);
    let snap = StatusBarSnapshot {
        caret: doc.buffer.char_to_position(sel.head).unwrap_or_default(),
        cursor_count: doc.buffer.selections().len(),
        selection_len: sel.len(),
        lines: doc.buffer.len_lines(),
        chars: doc.buffer.len_chars(),
        encoding: doc.encoding,
        line_ending: doc.buffer.line_ending(),
        language: &doc.syntax_name,
        has_path: doc.path.is_some(),
        read_only: doc.read_only,
        follow_tail: doc.follow_tail,
        large_file: app.editor_config.is_large_file_bytes(doc.buffer.len_bytes()),
        word_wrap: app.editor_config.word_wrap,
        zoom_pct: ((app.editor_config.font_size / 14.0) * 100.0).round() as u32,
        bookmark_count: doc.bookmarks.len(),
        macro_recording: app.macro_recorder.is_recording(),
        status_note: &app.status_note,
        unread_notifications: app.notifications.unread_count(),
        notification_drawer_open: app.notifications.is_drawer_open(),
        active_task_progress: app.notifications.active_progress(),
        workbench_tier: app.prefs.workbench_tier,
    };

    if let Some(event) = show_status_bar(ui, &snap, &palette) {
        match event {
            StatusBarEvent::RunCommand(cmd) => app.run_command(cmd),
            StatusBarEvent::ToggleWordWrap => {
                app.editor_config.word_wrap = !app.editor_config.word_wrap;
                app.settings_dirty = true;
                app.diagnostics.record(LogCategory::UiAction, "view.word_wrap", format!("word_wrap={}", app.editor_config.word_wrap));
            }
            StatusBarEvent::ToggleFollowTail => {
                let ctx = ui.ctx().clone();
                app.apply_menu_action(&ctx, MenuAction::ToggleFollowTail);
            }
            StatusBarEvent::ToggleNotificationCenter => {
                app.notifications.toggle_drawer();
            }
            StatusBarEvent::SetWorkbenchTier(tier) => {
                app.set_workbench_tier(tier);
            }
        }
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
        if let Some(ev) = show_diff_viewer(ui, session, app.editor_config.font_size, &palette) {
            match ev {
                DiffUiEvent::Close => {
                    app.diff_session = None;
                    app.status_note = String::from("Closed diff viewer");
                }
                DiffUiEvent::CopyPatch(patch) => {
                    ui.ctx().copy_text(patch);
                    app.status_note = tr("Copied unified patch to clipboard").to_owned();
                    app.notifications.push_success(tr("Copied patch"), tr("Unified diff patch copied to clipboard."));
                }
                DiffUiEvent::ApplyMergedRight(merged) => {
                    app.run_command(Command::ReplaceAllText { text: merged });
                    app.notifications.push_success(tr("Merged hunk"), tr("Applied diff hunk to active document (Ctrl+Z to undo)."));
                }
            }
        }
        return;
    }

    show_external_change_banner(ui, app);

    let egui_ctx = ui.ctx().clone();
    let active_has_md = app.active_has_markdown_controls();
    let any_md_doc = app
        .engine
        .documents()
        .iter()
        .any(|d| app.markdown.as_deref().map_or_else(|| MarkdownWorkbench::is_markdown_doc(d), |m| m.has_controls_for(d)));

    // On-demand lazy activation & automatic reclamation: zero Markdown RAM when no `.md` tabs exist.
    if !any_md_doc {
        if let Some(mut md) = app.markdown.take() {
            md.evict_caches();
        }
    } else if active_has_md && let Some(doc) = app.engine.active_document() {
        let md = app.markdown.get_or_insert_with(|| Box::new(MarkdownWorkbench::default()));
        md.ensure_synced(&egui_ctx, doc);
    }

    if let Some(doc) = app.engine.active_document() {
        let doc_id = doc.id;
        let total_lines = doc.buffer.len_lines();
        app.live_filter.sync_for_document(doc_id, &doc.buffer);
        if let Some(ev) = show_live_filter_bar(ui, &mut app.live_filter, total_lines, &palette) {
            match ev {
                LiveFilterEvent::ExtractToNewTab => {
                    let query = app.live_filter.query.clone();
                    let options = app.live_filter.search_options();
                    app.run_command(Command::ExtractMatchingLines { query, options, include_line_numbers: true });
                }
                LiveFilterEvent::Close => {
                    app.live_filter.open = false;
                }
            }
        }
    }

    let search_doc_id = app.engine.active_document().map(|d| d.id);
    if app.split.doc_view_count(SETTINGS_DOC_ID) > 0 && app.shell_status.is_none() {
        app.shell_status = Some(query_shell_integration_status());
    }
    let shell_status = app.shell_status.clone().unwrap_or(ShellIntegrationStatus::NotRegistered);
    let events = render_workspace_with_side_panes(ui, app, &palette, search_doc_id, shell_status);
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
                app.request_close_tab(pane, doc_id);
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
            SplitUiEvent::Toolbar(ev) => handle_toolbar_event(app, &egui_ctx, ev),
        }
    }
}

fn apply_editor_action(app: &mut TextCraftApp, ctx: &egui::Context, action: EditorAction) {
    match action {
        EditorAction::ReplaceRange { start, end, text } => app.run_command(Command::ReplaceRange { start, end, text }),
        EditorAction::EditSelections(text) => app.run_command(Command::EditSelections { text }),
        EditorAction::EditSelectionsPerCursor(texts) => app.run_command(Command::EditSelectionsPerCursor { texts }),
        EditorAction::DeleteSelections { backward } => app.run_command(Command::DeleteSelections { backward }),
        EditorAction::IndentLines { outdent } => {
            app.run_command(Command::IndentLines { tab_width: app.editor_config.tab_width, expand_tabs: app.editor_config.expand_tabs, outdent })
        }
        EditorAction::SetSelection(selection) => {
            let cmd = Command::SetSelection { selection };
            if app.macro_recorder.is_recording() {
                app.macro_recorder.record_command(&cmd, app.engine.active_document());
            }
            let _ = app.engine.execute(cmd);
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
        TabBarContextAction::CloseAllTabs => apply_tab_context_action(app, ctx, TabContextAction::CloseAll),
    }
}

fn handle_toolbar_event(app: &mut TextCraftApp, ctx: &egui::Context, ev: ToolbarEvent) {
    match ev {
        ToolbarEvent::MarkdownFormat(act) => app.apply_markdown_format(act),
        ToolbarEvent::MoveToolbar { position, floating_anchor } => {
            app.prefs.toolbar.position = position;
            app.prefs.toolbar.floating_anchor = floating_anchor;
            app.settings_dirty = true;
            ctx.request_repaint();
        }
    }
}

fn handle_workbench_view_control(app: &mut TextCraftApp, ev: WorkbenchViewControlEvent) {
    match ev {
        WorkbenchViewControlEvent::SetMarkdownMode(mode) => {
            if let Some(doc_id) = app.engine.active_document().map(|d| d.id) {
                let md = app.markdown.get_or_insert_with(|| Box::new(MarkdownWorkbench::default()));
                md.set_mode_for(doc_id, mode);
            }
        }
        WorkbenchViewControlEvent::ToggleFocusMode => {
            if let Some(md) = app.markdown.as_mut() {
                md.focus_mode = !md.focus_mode;
            }
        }
        WorkbenchViewControlEvent::ToggleOutline => app.toggle_outline(),
    }
}

#[derive(Clone, Copy, Debug)]
enum VerticalSplitterEvent {
    Drag(f32),
    Reset,
}

/// Interactive vertical column splitter: crisp 1px hairline at rest, 2px accent bar on hover/drag,
/// generous 8px hit target, horizontal resize cursor, and double-click to reset width/ratio.
fn show_vertical_splitter(ui: &mut Ui, id_salt: &str, x: f32, top_y: f32, bottom_y: f32, palette: &EditorPalette) -> Option<VerticalSplitterEvent> {
    let hit = egui::Rect::from_min_max(egui::pos2(x - 4.0, top_y), egui::pos2(x + 4.0, bottom_y));
    let resp = ui.interact(hit, ui.make_persistent_id(id_salt), egui::Sense::click_and_drag());
    let active = resp.hovered() || resp.dragged();
    if active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let stroke = if active { egui::Stroke::new(2.0, palette.accent_solid) } else { egui::Stroke::new(1.0, palette.gutter_divider) };
    ui.painter().line_segment([egui::pos2(x, top_y), egui::pos2(x, bottom_y)], stroke);
    if resp.double_clicked() {
        return Some(VerticalSplitterEvent::Reset);
    }
    if resp.dragged() {
        let dx = resp.drag_delta().x;
        if dx.abs() > 0.01 {
            return Some(VerticalSplitterEvent::Drag(dx));
        }
    }
    None
}

fn render_live_wysiwyg_body(
    ui: &mut Ui,
    body_rect: egui::Rect,
    app: &mut TextCraftApp,
    toolbar_snap: Option<ToolbarStateSnapshot>,
    palette: &EditorPalette,
    events: &mut Vec<SplitUiEvent>,
    md_events: &mut Vec<MarkdownWorkbenchEvent>,
) {
    let toolbar_dock = toolbar_snap.and_then(|s| s.config.floating_anchor.is_none().then_some(s.config.position));
    let md_style = app.prefs.markdown_style;
    if let Some(doc) = app.engine.active_document()
        && let Some(md) = app.markdown.as_mut()
    {
        let evs = ui
            .scope_builder(egui::UiBuilder::new().max_rect(body_rect).id_salt("textcraft_markdown_live_pane"), |ui| {
                ui.set_clip_rect(body_rect);
                md.show_live_wysiwyg(ui, doc, app.editor_config.font_size, md_style, toolbar_dock, palette)
            })
            .inner;
        md_events.extend(evs);
    }
    if let Some(tb_snap) = toolbar_snap
        && let Some(ev) = show_floating_toolbar(ui, body_rect, &tb_snap, palette)
    {
        events.push(SplitUiEvent::Toolbar(ev));
    }
}

fn render_dock_panel_body(
    ui: &mut Ui,
    panel: DockPanelId,
    app: &mut TextCraftApp,
    palette: &EditorPalette,
    tree_event: &mut Option<WorkspaceTreeEvent>,
    dock_actions: &mut Vec<DockAction>,
) {
    match panel {
        DockPanelId::Explorer => {
            let active_path = app.engine.active_document().and_then(|d| d.path.clone());
            let tree = app.workspace_tree.get_or_insert_with(|| Box::new(WorkspaceTreeState::default()));
            if tree.root.is_none()
                && let Some(seed) = app
                    .prefs
                    .last_workspace_root
                    .clone()
                    .filter(|p| p.is_dir())
                    .or_else(|| active_path.as_deref().and_then(std::path::Path::parent).map(PathBuf::from))
            {
                tree.set_root(seed);
            }
            if let Some(ev) = show_workspace_tree_body(ui, tree, active_path.as_deref(), palette) {
                *tree_event = Some(ev);
            }
        }
        DockPanelId::Outline => {
            if let Some(doc) = app.engine.active_document() {
                let outline = app.outline.get_or_insert_with(|| Box::new(OutlinePanelState::default()));
                outline.open = true;
                let active_line = doc.buffer.char_to_position(doc.buffer.selections().primary().head).map_or(0, |p| p.line);
                if let Some(OutlinePanelEvent::JumpToLine(line)) = show_outline_panel_body(ui, outline, doc, active_line, palette) {
                    dock_actions.push(DockAction::JumpToLine(line));
                }
            }
        }
        DockPanelId::Bookmarks => {
            if let Some(doc) = app.engine.active_document()
                && let Some(act) = show_bookmarks_panel_body(ui, doc, palette)
            {
                dock_actions.push(act);
            }
        }
        DockPanelId::Search => {
            if app.find_in_files.directory.trim().is_empty()
                && let Some(dir) = app
                    .workspace_tree
                    .as_deref()
                    .and_then(|t| t.root.clone())
                    .or_else(|| app.engine.active_document().and_then(|d| d.path.as_deref()).and_then(std::path::Path::parent).map(PathBuf::from))
            {
                app.find_in_files.directory = dir.display().to_string();
            }
            if let Some(act) = show_dock_search_panel_body(ui, &mut app.find_in_files, palette) {
                dock_actions.push(act);
            }
        }
    }
}

fn render_workspace_with_side_panes(
    ui: &mut Ui,
    app: &mut TextCraftApp,
    palette: &EditorPalette,
    search_doc_id: Option<DocumentId>,
    shell_status: ShellIntegrationStatus,
) -> Vec<SplitUiEvent> {
    let egui_ctx = ui.ctx().clone();
    let mut md_events: Vec<MarkdownWorkbenchEvent> = Vec::new();
    let mut tree_event: Option<WorkspaceTreeEvent> = None;
    let mut dock_actions: Vec<DockAction> = Vec::new();
    let total_rect = ui.available_rect_before_wrap();
    if ui.is_sizing_pass() {
        let _ = ui.allocate_rect(total_rect, egui::Sense::hover());
        return Vec::new();
    }

    let is_settings = app.split.active_doc_id() == Some(SETTINGS_DOC_ID);
    let active_read_only = app.engine.active_document().is_some_and(|d| d.read_only);
    let md_mode = app.active_markdown_mode();
    let md_style = app.prefs.markdown_style;
    let show_live = md_mode == MarkdownViewMode::Live && !is_settings;
    let show_split_preview = md_mode == MarkdownViewMode::Split && !is_settings;

    let toolbar_snap = (show_live && !active_read_only && should_show_toolbar(app.prefs.toolbar, show_live))
        .then_some(ToolbarStateSnapshot { config: app.prefs.toolbar });

    let rails_visible = app.prefs.workbench_tier != WorkbenchTier::Minimal;
    let mut dock_layout = app.prefs.dock.clone();
    let mut dock_runtime = std::mem::take(&mut app.dock_runtime);
    let mut dock_dirty = false;

    let dock_rects = compute_dock_rects(total_rect, &dock_layout, rails_visible);
    if rails_visible && render_dock_rails(ui, &dock_rects, &mut dock_layout, &mut dock_runtime, palette) {
        dock_dirty = true;
    }

    let center_rect = dock_rects.center_rect;
    let center_w = center_rect.width().max(1.0);
    let live_filter = search_doc_id.and_then(|id| app.live_filter.active_lines_for(id).map(|lines| (id, lines)));
    let split_ctx = SplitRenderContext {
        documents: app.engine.documents(),
        palette,
        config: app.editor_config,
        search_matches: &app.find_replace.matches,
        active_match: app.find_replace.active_match,
        search_doc_id,
        live_filter,
        rainbow_csv_enabled: app.prefs.rainbow_csv_enabled,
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
            prefs: app.prefs.clone(),
            display: app.display.snapshot(),
            keymap: app.keymap.clone(),
            recent_files_count: app.recent_files.len(),
            shell_status,
            shell_feedback: app.shell_feedback.clone(),
        },
    };

    let mut md_split_ev: Option<VerticalSplitterEvent> = None;
    let mut events = if show_live {
        let tab_rect = egui::Rect::from_min_size(center_rect.min, egui::Vec2::new(center_rect.width(), TAB_BAR_HEIGHT.min(center_rect.height())));
        show_active_tab_bar_only(ui, tab_rect, &mut app.split, &split_ctx)
    } else if show_split_preview && !app.split.is_split() {
        let tab_rect = egui::Rect::from_min_size(center_rect.min, egui::Vec2::new(center_rect.width(), TAB_BAR_HEIGHT.min(center_rect.height())));
        let mut evs = show_active_tab_bar_only(ui, tab_rect, &mut app.split, &split_ctx);
        let body_rect =
            egui::Rect::from_min_max(egui::pos2(center_rect.min.x, (center_rect.min.y + TAB_BAR_HEIGHT).min(center_rect.max.y)), center_rect.max);
        let left_w = (body_rect.width() * app.md_split_ratio.clamp(0.22, 0.78)).round().clamp(160.0, (body_rect.width() - 180.0).max(160.0));
        let left_rect = egui::Rect::from_min_size(body_rect.min, egui::Vec2::new(left_w, body_rect.height()));
        let preview_rect = egui::Rect::from_min_max(egui::pos2(left_rect.max.x, body_rect.min.y), body_rect.max);

        evs.extend(show_active_editor_body_only(ui, left_rect, &mut app.split, &split_ctx));
        if let Some(doc) = app.engine.active_document()
            && let Some(md) = app.markdown.as_mut()
        {
            let prev_evs = ui
                .scope_builder(egui::UiBuilder::new().max_rect(preview_rect).id_salt("textcraft_markdown_preview_pane"), |ui| {
                    ui.set_clip_rect(preview_rect);
                    md.show_split_preview(ui, doc, app.editor_config.font_size, md_style, palette)
                })
                .inner;
            md_events.extend(prev_evs);
        }
        md_split_ev = show_vertical_splitter(ui, "textcraft_md_split_divider", left_rect.max.x, body_rect.min.y, body_rect.max.y, palette);
        evs
    } else if show_split_preview {
        let left_w = (center_rect.width() * app.md_split_ratio.clamp(0.22, 0.78)).round().clamp(180.0, (center_rect.width() - 200.0).max(180.0));
        let left_rect = egui::Rect::from_min_size(center_rect.min, egui::Vec2::new(left_w, center_rect.height()));
        let preview_rect = egui::Rect::from_min_max(egui::pos2(left_rect.max.x, center_rect.min.y), center_rect.max);
        let evs = ui
            .scope_builder(egui::UiBuilder::new().max_rect(left_rect).id_salt("textcraft_main_split_pane"), |ui| {
                ui.set_clip_rect(left_rect);
                show_split_workspace(ui, &mut app.split, &split_ctx)
            })
            .inner;
        if let Some(doc) = app.engine.active_document()
            && let Some(md) = app.markdown.as_mut()
        {
            let prev_evs = ui
                .scope_builder(egui::UiBuilder::new().max_rect(preview_rect).id_salt("textcraft_markdown_preview_pane"), |ui| {
                    ui.set_clip_rect(preview_rect);
                    md.show_split_preview(ui, doc, app.editor_config.font_size, md_style, palette)
                })
                .inner;
            md_events.extend(prev_evs);
        }
        md_split_ev = show_vertical_splitter(ui, "textcraft_md_split_divider", left_rect.max.x, center_rect.min.y, center_rect.max.y, palette);
        evs
    } else {
        ui.scope_builder(egui::UiBuilder::new().max_rect(center_rect).id_salt("textcraft_main_split_pane"), |ui| {
            ui.set_clip_rect(center_rect);
            show_split_workspace(ui, &mut app.split, &split_ctx)
        })
        .inner
    };

    if let Some(ev) = md_split_ev {
        match ev {
            VerticalSplitterEvent::Drag(dx) => {
                app.md_split_ratio = (app.md_split_ratio + dx / center_w).clamp(0.22, 0.78);
            }
            VerticalSplitterEvent::Reset => app.md_split_ratio = 0.50,
        }
    }

    if show_live {
        let body_rect =
            egui::Rect::from_min_max(egui::pos2(center_rect.min.x, (center_rect.min.y + TAB_BAR_HEIGHT).min(center_rect.max.y)), center_rect.max);
        render_live_wysiwyg_body(ui, body_rect, app, toolbar_snap, palette, &mut events, &mut md_events);
    }

    // Render pinned Visual Studio docked panels on Left, Right, Top, and Bottom + interactive splitters.
    for (edge, maybe_panel) in [
        (DockEdge::Left, dock_rects.left_panel),
        (DockEdge::Right, dock_rects.right_panel),
        (DockEdge::Top, dock_rects.top_panel),
        (DockEdge::Bottom, dock_rects.bottom_panel),
    ] {
        if let Some((panel_rect, panel_id)) = maybe_panel {
            if show_dock_panel_container(
                ui,
                DockPanelContainerSpec { rect: panel_rect, edge: Some(edge), active_panel: panel_id },
                &mut dock_layout,
                &mut dock_runtime,
                palette,
                |ui, _| render_dock_panel_body(ui, panel_id, app, palette, &mut tree_event, &mut dock_actions),
            ) {
                dock_dirty = true;
            }
            if show_dock_edge_splitter(ui, edge, panel_rect, &mut dock_layout, palette) {
                dock_dirty = true;
            }
        }
    }

    // Render Auto-Hide overlay flyout and Floating tool windows, plus Visual Studio 4-edge drag guides.
    if rails_visible {
        if show_auto_hide_flyout(&egui_ctx, &dock_rects, &mut dock_layout, &mut dock_runtime, palette, |ui, panel_id, _| {
            render_dock_panel_body(ui, panel_id, app, palette, &mut tree_event, &mut dock_actions);
        }) {
            dock_dirty = true;
        }
        if show_floating_dock_windows(&egui_ctx, total_rect, &mut dock_layout, &mut dock_runtime, palette, |ui, panel_id, _| {
            render_dock_panel_body(ui, panel_id, app, palette, &mut tree_event, &mut dock_actions);
        }) {
            dock_dirty = true;
        }
        if update_and_paint_dock_drag(&egui_ctx, total_rect, &mut dock_layout, &mut dock_runtime, palette) {
            dock_dirty = true;
        }
    }

    app.dock_runtime = dock_runtime;
    if dock_dirty {
        app.prefs.dock = dock_layout;
        app.settings_dirty = true;
    }

    let _ = ui.allocate_rect(total_rect, egui::Sense::hover());
    if let Some(ev) = tree_event {
        handle_workspace_tree_event(app, &egui_ctx, ev);
    }
    for ev in md_events {
        handle_markdown_event(app, &egui_ctx, ev);
    }
    for act in dock_actions {
        match act {
            DockAction::LayoutChanged => app.settings_dirty = true,
            DockAction::JumpToLine(line) => jump_to_line(app, line),
            DockAction::ClearAllBookmarks => app.run_command(Command::ClearBookmarks),
            DockAction::ToggleBookmarkAtCaret => app.apply_menu_action(&egui_ctx, MenuAction::ToggleBookmarkAtCaret),
            DockAction::FindInFiles(ev) => handle_find_in_files_event(app, &egui_ctx, ev),
            DockAction::OpenFileAtLine { path, line } => {
                app.open_file_smart(&egui_ctx, path);
                jump_to_line(app, line);
            }
        }
    }
    events
}

const MIN_FONT_SIZE: f32 = 10.0;
const MAX_FONT_SIZE: f32 = 48.0;
const DEFAULT_FONT_SIZE: f32 = 14.0;
const FONT_ZOOM_STEP: f32 = 0.5;
/// Accumulated `ln(zoom_delta)` threshold matching one discrete mouse wheel detent (`0.5 pt`).
const ZOOM_WHEEL_NOTCH_LN: f32 = 0.22;

/// Smoothly accumulates `egui`'s per-frame `zoom_delta()` (which is animated across multiple frames
/// per wheel tick) and emits clean `0.5 pt` steps strictly within `10.0..=48.0 pt`.
fn accumulate_zoom_wheel_step(current_pt: f32, accum: &mut f32, zoom_delta: f32) -> Option<f32> {
    if !zoom_delta.is_finite() || (zoom_delta - 1.0).abs() <= 1e-4 {
        *accum *= 0.5;
        if accum.abs() < 0.01 {
            *accum = 0.0;
        }
        return None;
    }
    let ln_delta = zoom_delta.max(0.01).ln();
    if *accum != 0.0 && accum.signum() != ln_delta.signum() {
        *accum = 0.0;
    }
    *accum += ln_delta;
    if accum.abs() < ZOOM_WHEEL_NOTCH_LN {
        return None;
    }
    let raw_steps = (*accum / ZOOM_WHEEL_NOTCH_LN).trunc();
    let clamped_steps = raw_steps.clamp(-2.0, 2.0);
    *accum -= clamped_steps * ZOOM_WHEEL_NOTCH_LN;
    let next = (((current_pt + clamped_steps * FONT_ZOOM_STEP) * 2.0).round() / 2.0).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
    ((next - current_pt).abs() > 0.01).then_some(next)
}

fn handle_workspace_tree_event(app: &mut TextCraftApp, ctx: &egui::Context, event: WorkspaceTreeEvent) {
    match event {
        WorkspaceTreeEvent::OpenFile(path) => {
            let target_canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if let Some(existing_id) = app
                .engine
                .documents()
                .iter()
                .find(|d| d.path.as_ref().is_some_and(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()) == target_canon))
                .map(|d| d.id)
            {
                app.split.open_doc_in_active_pane(existing_id, true);
                app.sync_engine_to_doc(existing_id);
            } else {
                app.open_file_smart(ctx, path);
            }
        }
        WorkspaceTreeEvent::PickRootFolder => app.spawn_open_folder_dialog(ctx),
        WorkspaceTreeEvent::Refresh => {
            if let Some(tree) = app.workspace_tree.as_mut() {
                tree.refresh_expanded();
            }
        }
    }
}

impl TextCraftApp {
    fn apply_markdown_format(&mut self, action: MarkdownFormatAction) {
        let live_event = if let Some(doc) = self.engine.active_document()
            && let Some(md) = self.markdown.as_mut()
            && md.mode_for(doc.id) == MarkdownViewMode::Live
        {
            md.apply_live_format(doc, action)
        } else {
            None
        };
        if let Some(ev) = live_event {
            apply_markdown_buffer_event(self, ev);
            return;
        }
        let Some(doc) = self.engine.active_document() else {
            return;
        };
        let sel = doc.buffer.selections().primary();
        let selected = if sel.is_empty() { String::new() } else { doc.buffer.slice(sel.start(), sel.end()).unwrap_or_default() };
        let replacement = apply_format_to_selection(action, &selected);
        self.run_command(Command::EditSelections { text: replacement });
    }
}

fn apply_markdown_buffer_event(app: &mut TextCraftApp, event: MarkdownWorkbenchEvent) {
    match event {
        MarkdownWorkbenchEvent::ToggleCheckbox { line } => {
            if let Some(doc) = app.engine.active_document()
                && let Some(raw_line) = doc.buffer.line_without_eol(line)
                && let Some(updated) = toggle_task_checkbox_in_line(&raw_line)
                && let Ok(start) = doc.buffer.line_to_char(line)
            {
                let end = start + raw_line.chars().count();
                app.run_command(Command::ReplaceRange { start, end, text: updated });
            }
        }
        MarkdownWorkbenchEvent::ReplaceLineRange { start_line, end_line, new_text } => {
            if let Some(doc) = app.engine.active_document() {
                let total_lines = doc.buffer.len_lines().max(1);
                let clamped_start = start_line.min(total_lines.saturating_sub(1));
                if let Ok(start) = doc.buffer.line_to_char(clamped_start) {
                    let clamped_end_line = end_line.min(total_lines.saturating_sub(1));
                    let end_line_start = doc.buffer.line_to_char(clamped_end_line).unwrap_or(start);
                    let end_line_len = doc.buffer.line_len_chars_without_eol(clamped_end_line).unwrap_or(0);
                    let end = end_line_start.saturating_add(end_line_len).min(doc.buffer.len_chars());
                    let eol = doc.buffer.line_ending().as_str();
                    let normalized = if eol == "\n" { new_text } else { new_text.replace('\n', eol) };
                    app.run_command(Command::ReplaceRange { start, end, text: normalized });
                }
            }
        }
        MarkdownWorkbenchEvent::DeleteLineRange { start_line, end_line } => {
            if let Some(doc) = app.engine.active_document() {
                let total_lines = doc.buffer.len_lines();
                if total_lines > 0 && start_line < total_lines {
                    let clamped_end = end_line.min(total_lines.saturating_sub(1));
                    let mut start = doc.buffer.line_to_char(start_line).unwrap_or(0);
                    let end = if clamped_end + 1 < total_lines {
                        doc.buffer.line_to_char(clamped_end + 1).unwrap_or(doc.buffer.len_chars())
                    } else {
                        if start_line > 0 {
                            let prev_end = doc.buffer.line_to_char(start_line - 1).unwrap_or(0)
                                + doc.buffer.line_len_chars_without_eol(start_line - 1).unwrap_or(0);
                            start = prev_end.min(start);
                        }
                        doc.buffer.len_chars()
                    };
                    if start < end {
                        app.run_command(Command::ReplaceRange { start, end, text: String::new() });
                    }
                }
            }
        }
        MarkdownWorkbenchEvent::AppendBlankParagraph => {
            if let Some(doc) = app.engine.active_document() {
                let len = doc.buffer.len_chars();
                let eol = doc.buffer.line_ending().as_str();
                let prefix = if len == 0 { "" } else { eol };
                let insertion = format!("{prefix}{eol}");
                app.run_command(Command::InsertText { char_idx: len, text: insertion });
            }
        }
        _ => {}
    }
}

fn handle_markdown_event(app: &mut TextCraftApp, ctx: &egui::Context, event: MarkdownWorkbenchEvent) {
    match event {
        ev @ (MarkdownWorkbenchEvent::ToggleCheckbox { .. }
        | MarkdownWorkbenchEvent::ReplaceLineRange { .. }
        | MarkdownWorkbenchEvent::DeleteLineRange { .. }
        | MarkdownWorkbenchEvent::AppendBlankParagraph) => apply_markdown_buffer_event(app, ev),
        MarkdownWorkbenchEvent::Format(action) => app.apply_markdown_format(action),
        MarkdownWorkbenchEvent::OpenLink(url) => {
            if url.starts_with("http://") || url.starts_with("https://") {
                ctx.open_url(egui::OpenUrl::new_tab(url));
            } else if let Some(base) = app.engine.active_document().and_then(|d| d.path.as_deref()).and_then(std::path::Path::parent) {
                let target = base.join(&url);
                if target.is_file() {
                    app.open_file_smart(ctx, target);
                }
            }
        }
        MarkdownWorkbenchEvent::ToggleOutline => {
            app.toggle_outline();
        }
        MarkdownWorkbenchEvent::CopiedCode => {
            app.status_note = tr("Copied code block").to_owned();
        }
    }
}

fn jump_to_line(app: &mut TextCraftApp, target_line: usize) {
    if let Some(doc) = app.engine.active_document() {
        if let Some(md) = app.markdown.as_mut()
            && md.mode_for(doc.id) == MarkdownViewMode::Live
        {
            md.focus_line(doc, target_line);
        }
        if let Ok(offset) = doc.buffer.position_to_char(Position::new(target_line, 0)) {
            if let Some(editor) = app.split.active_editor_mut() {
                editor.pending_scroll_line = Some(target_line);
            }
            let _ = app.engine.execute(Command::SetSelection { selection: Selection::caret(offset) });
        }
    }
}

fn handle_find_replace_event(app: &mut TextCraftApp, ctx: &egui::Context, event: FindReplaceEvent) {
    match event {
        FindReplaceEvent::Recompute => {
            if let Some(doc) = app.engine.active_document()
                && doc.buffer.len_bytes() >= ASYNC_SEARCH_THRESHOLD_BYTES
                && !app.find_replace.query.is_empty()
            {
                let req = AsyncSearchRequest {
                    doc_id: doc.id,
                    revision: doc.buffer.revision(),
                    rope: doc.buffer.clone_rope(),
                    query: app.find_replace.query.clone(),
                    options: app.find_replace.options.clone(),
                    max_matches: MAX_UI_SEARCH_MATCHES,
                    selection_scope: if app.find_replace.in_selection { app.find_replace.selection_scope } else { None },
                };
                app.workers.spawn_search(ctx, req);
            } else {
                app.recompute_search_matches();
            }
        }
        FindReplaceEvent::Next => {
            app.find_replace.record_history();
            app.jump_to_match(true);
        }
        FindReplaceEvent::Prev => {
            app.find_replace.record_history();
            app.jump_to_match(false);
        }
        FindReplaceEvent::SelectAllMatches => select_all_matches_as_cursors(app),
        FindReplaceEvent::CopyAllMatches => copy_all_search_matches(app, ctx),
        FindReplaceEvent::ReplaceOne => {
            app.find_replace.record_history();
            app.replace_current_match();
        }
        FindReplaceEvent::ReplaceAll => replace_all_in_active_doc(app),
        FindReplaceEvent::ReplaceAllInOpenTabs => replace_all_in_open_tabs(app),
        FindReplaceEvent::BookmarkAll => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::BookmarkAllMatches { query, options });
        }
        FindReplaceEvent::ClearBookmarks => app.run_command(Command::ClearBookmarks),
        FindReplaceEvent::ExtractLines => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            let include_line_numbers = app.find_replace.extract_include_line_numbers;
            app.run_command(Command::ExtractMatchingLines { query, options, include_line_numbers });
        }
        FindReplaceEvent::CopyMatchingLines => copy_matching_lines(app, ctx),
        FindReplaceEvent::FilterKeepMatching => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::FilterLines { query, options, keep_matching: true });
        }
        FindReplaceEvent::FilterDeleteMatching => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::FilterLines { query, options, keep_matching: false });
        }
        FindReplaceEvent::CompareWithDisk => {
            app.find_replace.open = false;
            app.compare_active_with_disk();
        }
        FindReplaceEvent::CompareWithTab(other_id) => {
            app.find_replace.open = false;
            app.compare_active_with_tab(other_id);
        }
        FindReplaceEvent::CompareSplitPanes => {
            app.find_replace.open = false;
            app.compare_split_panes();
        }
        FindReplaceEvent::CompareWithFileDialog => {
            app.find_replace.open = false;
            app.spawn_compare_file_dialog(ctx);
        }
        FindReplaceEvent::InFiles(ev) => handle_find_in_files_event(app, ctx, ev),
        FindReplaceEvent::Close => {
            app.find_replace.open = false;
            app.find_replace.matches.clear();
            app.find_replace.active_match = None;
        }
    }
}

fn select_all_matches_as_cursors(app: &mut TextCraftApp) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let mut sels = Vec::with_capacity(app.find_replace.matches.len().min(2000));
    for span in app.find_replace.matches.iter().take(2000) {
        if let (Ok(sc), Ok(ec)) = (doc.buffer.byte_to_char(span.start), doc.buffer.byte_to_char(span.end)) {
            sels.push(Selection::new(sc, ec));
        }
    }
    if !sels.is_empty() {
        let count_s = sels.len().to_string();
        let selections = SelectionSet::from_selections(sels, 0);
        app.run_command(Command::SetSelections { selections });
        let msg = tr_fmt("Selected {count} match(es) as cursors", &[("count", &count_s)]);
        app.status_note = msg.clone();
        app.notifications.push_info(tr("Multi-cursor selection"), msg);
    }
}

fn copy_all_search_matches(app: &mut TextCraftApp, ctx: &egui::Context) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let mut out = Vec::with_capacity(app.find_replace.matches.len());
    for span in &app.find_replace.matches {
        if let (Ok(sc), Ok(ec)) = (doc.buffer.byte_to_char(span.start), doc.buffer.byte_to_char(span.end))
            && let Ok(s) = doc.buffer.slice(sc, ec)
        {
            out.push(s);
        }
    }
    if !out.is_empty() {
        let count_s = out.len().to_string();
        ctx.copy_text(out.join("\n"));
        let msg = tr_fmt("Copied {count} match(es) to clipboard", &[("count", &count_s)]);
        app.status_note = msg.clone();
        app.notifications.push_success(tr("Copied matches"), msg);
    }
}

fn copy_matching_lines(app: &mut TextCraftApp, ctx: &egui::Context) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let mut seen_lines = std::collections::BTreeSet::new();
    for span in &app.find_replace.matches {
        if let Ok(sc) = doc.buffer.byte_to_char(span.start)
            && let Ok(line_idx) = doc.buffer.char_to_line(sc)
        {
            seen_lines.insert(line_idx);
        }
    }
    let mut lines_out = Vec::with_capacity(seen_lines.len());
    for line_idx in seen_lines {
        if let Ok(line_start) = doc.buffer.line_to_char(line_idx)
            && let Some(line_len) = doc.buffer.line_len_chars_without_eol(line_idx)
            && let Ok(line_text) = doc.buffer.slice(line_start, line_start + line_len)
        {
            if app.find_replace.extract_include_line_numbers {
                lines_out.push(format!("{}: {line_text}", line_idx + 1));
            } else {
                lines_out.push(line_text);
            }
        }
    }
    if !lines_out.is_empty() {
        let count_s = lines_out.len().to_string();
        ctx.copy_text(lines_out.join("\n"));
        let msg = tr_fmt("Copied {count} matching line(s) to clipboard", &[("count", &count_s)]);
        app.status_note = msg.clone();
        app.notifications.push_success(tr("Copied matching lines"), msg);
    }
}

fn replace_with_preserve_case(
    haystack: &str,
    query: &str,
    replacement: &str,
    options: &textcraft_search::SearchOptions,
) -> Result<(String, usize), String> {
    let matches = find_all(haystack, query, options).map_err(|e| e.to_string())?;
    if matches.is_empty() {
        return Ok((haystack.to_owned(), 0));
    }
    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    for span in &matches {
        if span.start >= cursor && span.end <= haystack.len() {
            out.push_str(&haystack[cursor..span.start]);
            out.push_str(&apply_preserve_case(&haystack[span.start..span.end], replacement));
            cursor = span.end;
        }
    }
    out.push_str(&haystack[cursor..]);
    Ok((out, matches.len()))
}

fn replace_all_in_active_doc(app: &mut TextCraftApp) {
    app.find_replace.record_history();
    let query = app.find_replace.query.clone();
    let replacement = app.find_replace.replacement.clone();
    let options = app.find_replace.options.clone();
    let preserve = app.find_replace.preserve_case;

    if app.find_replace.in_selection
        && let Some((sb, eb)) = app.find_replace.selection_scope
        && let Some(doc) = app.engine.active_document()
        && let (Ok(sc), Ok(ec)) = (doc.buffer.byte_to_char(sb), doc.buffer.byte_to_char(eb))
        && let Ok(slice) = doc.buffer.slice(sc, ec)
    {
        let result = if preserve {
            replace_with_preserve_case(&slice, &query, &replacement, &options)
        } else {
            textcraft_search::replace_all(&slice, &query, &replacement, &options).map(|r| (r.text, r.replacements)).map_err(|e| e.to_string())
        };
        if let Ok((new_text, count)) = result
            && count > 0
        {
            app.run_command(Command::ReplaceRange { start: sc, end: ec, text: new_text });
            let cnt_s = count.to_string();
            app.status_note = tr_fmt("Replaced {count} match(es) in selection", &[("count", &cnt_s)]);
        }
        return;
    }

    if preserve {
        let Some(doc) = app.engine.active_document() else {
            return;
        };
        let len_chars = doc.buffer.len_chars();
        let text = doc.buffer.text();
        if let Ok((new_text, count)) = replace_with_preserve_case(&text, &query, &replacement, &options)
            && count > 0
        {
            app.run_command(Command::ReplaceRange { start: 0, end: len_chars, text: new_text });
            let cnt_s = count.to_string();
            app.status_note = tr_fmt("Replaced {count} match(es)", &[("count", &cnt_s)]);
        }
    } else {
        app.run_command(Command::ReplaceAll { query, replacement, options });
    }
}

fn replace_all_in_open_tabs(app: &mut TextCraftApp) {
    app.find_replace.record_history();
    let query = app.find_replace.query.clone();
    let replacement = app.find_replace.replacement.clone();
    let options = app.find_replace.options.clone();
    let preserve = app.find_replace.preserve_case;
    let prev_idx = app.engine.active_index();
    let total_tabs = app.engine.documents().len();
    let mut total_replacements = 0usize;
    let mut touched_tabs = 0usize;

    for idx in 0..total_tabs {
        if app.engine.documents().get(idx).is_none_or(|d| d.read_only) {
            continue;
        }
        let _ = app.engine.execute(Command::SwitchTab { index: idx });
        let Some(doc) = app.engine.active_document() else {
            continue;
        };
        if preserve {
            let len_chars = doc.buffer.len_chars();
            let text = doc.buffer.text();
            if let Ok((new_text, count)) = replace_with_preserve_case(&text, &query, &replacement, &options)
                && count > 0
            {
                let _ = app.engine.execute(Command::ReplaceRange { start: 0, end: len_chars, text: new_text });
                total_replacements += count;
                touched_tabs += 1;
            }
        } else if let Ok(outcome) =
            app.engine.execute(Command::ReplaceAll { query: query.clone(), replacement: replacement.clone(), options: options.clone() })
            && let Some(count) = outcome.replacements
            && count > 0
        {
            total_replacements += count;
            touched_tabs += 1;
        }
    }
    if let Some(prev) = prev_idx {
        let _ = app.engine.execute(Command::SwitchTab { index: prev });
    }
    if total_replacements > 0 {
        app.session_dirty = true;
        app.recompute_search_matches();
        let rep_s = total_replacements.to_string();
        let tab_s = touched_tabs.to_string();
        let msg = tr_fmt("Replaced {count} match(es) across {tabs} open tab(s)", &[("count", &rep_s), ("tabs", &tab_s)]);
        app.status_note = msg.clone();
        app.notifications.push_success(tr("Replace in all tabs"), msg);
    } else {
        app.notifications.push_info(tr("Replace in all tabs"), tr("No matching occurrences found across open tabs."));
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
        if (self.session_dirty || self.settings_dirty || self.file_states_dirty)
            && now.saturating_duration_since(self.last_session_save) >= AUTOSAVE_INTERVAL
        {
            self.persist_state_async();
        }
        let next_interval = if self.engine.documents().iter().any(|d| d.follow_tail) { Duration::from_millis(400) } else { THEME_SYNC_INTERVAL };
        Some(now + next_interval)
    }

    fn close_requested(&mut self) -> CloseDecision {
        self.flush_persistence_on_exit();
        self.updater.on_exit();
        CloseDecision::Close
    }

    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let display_snap = self.display.update(&ctx, self.prefs.ui_scale.zoom_factor());
        display::apply_display_pipeline(&ctx, self.prefs.ui_scale, self.prefs.pixel_sharp_rendering, display_snap);
        crate::palette::set_ui_accent_override(&ctx, accent_rgb_for_preset(&self.accent_preset));
        app_icon::ensure_window_icon_installed(&ctx);
        fonts::ensure_os_fonts_installed(&ctx, &self.font_family);
        let warmup_ctx = ctx.clone();
        warm_up_background(move || warmup_ctx.request_repaint());
        self.poll_ipc_requests(&ctx);
        self.poll_dialogs(&ctx);
        self.poll_workers();
        self.poll_find_in_files();
        self.poll_external_changes();
        self.handle_dropped_files(&ctx);
        self.handle_global_shortcuts(&ctx);

        let is_focused = ctx.input(|i| i.focused);
        if self.prefs.auto_save_on_focus_loss
            && self.was_focused
            && !is_focused
            && self.engine.documents().iter().any(|d| d.is_dirty() && d.path.is_some() && !d.read_only)
        {
            self.run_command(Command::SaveAll);
        }
        self.was_focused = is_focused;

        let window_title = self.window_title();
        let status_visible = self.prefs.show_status_bar;

        let _ = AppShell::new(WindowKey::main())
            .window_title(window_title)
            .title_bar(|_| None, show_title_bar_slot)
            .status(status_visible, |_| None, show_status_slot)
            .body_label("TextCraft Editor")
            .body(workbench_body)
            .show(ui, self);

        let palette = EditorPalette::resolve_from_ui(ui);
        if self.find_replace.open {
            let active_doc = self.engine.active_document();
            let active_id = active_doc.map(|d| d.id);
            let active_title = active_doc.map_or("Untitled", |d| d.title.as_str()).to_owned();
            let active_has_path = active_doc.is_some_and(|d| d.path.is_some());
            let active_is_dirty = active_doc.is_some_and(textcraft_engine::Document::is_dirty);
            let read_only = active_doc.is_some_and(|d| d.read_only);
            let other_tabs: Vec<(DocumentId, String)> =
                self.engine.documents().iter().filter(|d| Some(d.id) != active_id).map(|d| (d.id, d.title.clone())).collect();
            let compare_ctx = SearchCompareContext {
                active_title: &active_title,
                active_has_path,
                active_is_dirty,
                other_tabs: &other_tabs,
                is_split: self.split.is_split(),
            };
            if let Some(ev) = show_find_replace_overlay(&ctx, &mut self.find_replace, &mut self.find_in_files, &compare_ctx, read_only, &palette) {
                handle_find_replace_event(self, &ctx, ev);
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
        if self.quick_switcher.open
            && let Some(action) =
                show_quick_switcher(&ctx, &mut self.quick_switcher, self.engine.documents(), &self.mru_tabs, &self.recent_files, &palette)
        {
            match action {
                QuickSwitchAction::SelectTab(doc_id) => {
                    self.split.open_doc_in_active_pane(doc_id, true);
                    self.sync_engine_to_doc(doc_id);
                }
                QuickSwitchAction::OpenPath(path) => {
                    self.open_file_smart(&ctx, path);
                }
            }
        }
        if let Some((pane, doc_id)) = self.pending_close {
            let title = self.engine.documents().iter().find(|d| d.id == doc_id).map_or_else(|| String::from("Untitled"), |d| d.title.clone());
            if let Some(decision) = show_unsaved_close_dialog(&ctx, &title, &palette) {
                self.pending_close = None;
                match decision {
                    UnsavedCloseDecision::Save => {
                        self.sync_engine_to_doc(doc_id);
                        if self.engine.active_document().is_some_and(|d| d.path.is_some()) {
                            self.run_command(Command::Save { path_override: None });
                            self.force_close_tab(pane, doc_id);
                        } else {
                            self.spawn_save_as_dialog(&ctx);
                        }
                    }
                    UnsavedCloseDecision::Discard => self.force_close_tab(pane, doc_id),
                    UnsavedCloseDecision::Cancel => {}
                }
            }
        }

        let has_dirty_docs = self.engine.documents().iter().any(textcraft_engine::Document::is_dirty);
        let can_save_all_dirty = has_dirty_docs && self.engine.documents().iter().filter(|d| d.is_dirty()).all(|d| d.path.is_some());
        self.updater.tick(&ctx, has_dirty_docs, &mut self.notifications);

        let status_bar_h = if status_visible { 32.0 } else { 0.0 };
        let screen = ctx.content_rect();
        let fallback_anchor =
            egui::Rect::from_min_size(egui::Pos2::new(screen.max.x - 36.0, screen.max.y - status_bar_h), egui::Vec2::new(26.0, 24.0));
        let bell_anchor = notification_bell_rect(&ctx).unwrap_or(fallback_anchor);

        let notif_action = self
            .notifications
            .show_center_drawer(&ctx, bell_anchor, &palette)
            .or_else(|| self.notifications.show_toasts(&ctx, &palette, status_bar_h));
        if let Some(action) = notif_action {
            match &action {
                NotificationActionId::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url.clone())),
                NotificationActionId::RevealPath(path) => reveal_in_file_explorer(path),
                NotificationActionId::CancelBackgroundTask => self.workers.cancel_open(),
                _ => {
                    let outcome = self.updater.handle_action(&ctx, &action, has_dirty_docs, can_save_all_dirty, &mut self.notifications);
                    if outcome.request_save_all {
                        self.run_command(Command::SaveAll);
                    }
                    if outcome.request_close {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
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
        let custom_prefs = crate::storage::AppPreferences {
            show_status_bar: false,
            trim_trailing_whitespace_on_save: true,
            ensure_final_newline_on_save: true,
            auto_save_on_focus_loss: true,
            drag_to_split: false,
            external_change_policy: crate::storage::ExternalChangePolicy::AutoReload,
            ..Default::default()
        };
        let persisted = crate::storage::PersistedSettings::from_state(
            crate::editor_view::EditorConfig {
                font_size: 16.0,
                line_height_scale: 1.65,
                relative_line_numbers: true,
                ruler_column: 100,
                cursor_style: crate::editor_view::CursorStyle::Block,
                large_file_threshold_mib: 32,
                ..Default::default()
            },
            custom_prefs.clone(),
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
        let cfg = loaded.to_editor_config();
        assert!((cfg.line_height_scale - 1.65).abs() < 1e-4);
        assert!(cfg.relative_line_numbers);
        assert_eq!(cfg.ruler_column, 100);
        assert_eq!(cfg.cursor_style, crate::editor_view::CursorStyle::Block);
        assert_eq!(cfg.large_file_threshold_mib, 32);
        assert_eq!(loaded.prefs, custom_prefs);
    }

    #[test]
    fn clamp_wgpu_limits_fits_constrained_vulkan_adapters() {
        let requested = eframe::wgpu::Limits { max_texture_dimension_2d: 8192, ..eframe::wgpu::Limits::default() };
        let lisuan_like = eframe::wgpu::Limits {
            max_color_attachments: 2,
            max_storage_textures_per_shader_stage: 3,
            max_storage_buffers_per_shader_stage: 3,
            max_color_attachment_bytes_per_sample: 32,
            ..eframe::wgpu::Limits::default()
        };
        assert!(!requested.check_limits(&lisuan_like));

        let clamped = super::clamp_wgpu_limits(requested.clone(), &lisuan_like);
        assert!(clamped.check_limits(&lisuan_like));
        assert_eq!(clamped.max_color_attachments, 2);
        assert_eq!(clamped.max_storage_textures_per_shader_stage, 3);
        assert_eq!(clamped.max_storage_buffers_per_shader_stage, 3);

        // Compliant adapters keep the full requested limits unchanged.
        let compliant = eframe::wgpu::Limits { max_texture_dimension_2d: 16384, ..eframe::wgpu::Limits::default() };
        assert_eq!(super::clamp_wgpu_limits(requested.clone(), &compliant), requested);
    }

    #[test]
    fn ctrl_wheel_zoom_accumulates_smooth_frames_into_fine_half_pt_steps() {
        let mut accum = 0.0_f32;
        // Multiple tiny smooth-scroll frames accumulate into a single 0.5 pt step (never jumping 1pt per frame).
        assert_eq!(super::accumulate_zoom_wheel_step(14.0, &mut accum, 1.05), None);
        assert_eq!(super::accumulate_zoom_wheel_step(14.0, &mut accum, 1.05), None);
        assert_eq!(super::accumulate_zoom_wheel_step(14.0, &mut accum, 1.15), Some(14.5));
        // Reversing direction clears positive residual cleanly and steps downward by 0.5 pt.
        assert_eq!(super::accumulate_zoom_wheel_step(14.5, &mut accum, 0.78), Some(14.0));
        // Enforces refined 10.0..=48.0 pt typography bounds.
        let mut hi = 0.0_f32;
        assert_eq!(super::accumulate_zoom_wheel_step(48.0, &mut hi, 1.4), None);
        let mut lo = 0.0_f32;
        assert_eq!(super::accumulate_zoom_wheel_step(10.0, &mut lo, 0.7), None);
    }

    #[test]
    fn top_menu_bar_folds_theme_into_view_submenu() {
        let theme_id = craft_theme::ThemeId::suite_default();
        let snap = crate::menu_bar::MenuBarSnapshot {
            read_only: false,
            follow_tail: false,
            active_has_path: false,
            other_tabs: Vec::new(),
            recent_files: &[],
            diff_open: false,
            editor_config: crate::editor_view::EditorConfig::default(),
            is_split: false,
            sync_scroll: false,
            active_mode: craft_theme::ModeChoice::Dark,
            high_contrast: false,
            active_theme_id: &theme_id,
            macro_recording: false,
            has_macro: false,
            live_filter_open: false,
            outline_open: false,
            markdown_preview_open: false,
            markdown_live_open: false,
            markdown_style: crate::storage::MarkdownStylePreset::GitHub,
            rainbow_csv_enabled: true,
            workbench_tier: crate::storage::WorkbenchTier::Standard,
        };
        let menus = crate::menu_bar::build_top_menus(&snap);
        assert_eq!(menus.len(), 4);
        assert!(menus[3].items.iter().any(|row| matches!(row, crate::menu_bar::MenuRow::Submenu { children, .. } if !children.is_empty())));
    }
}
