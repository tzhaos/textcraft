//! ArtCraft-native `egui` workbench for TextCraft built directly on `craft-ui` and `craft-theme`.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod app_actions;
mod app_icon;
mod app_io;
mod app_workspace;
#[cfg(feature = "snapshot")]
pub mod automation;
pub mod command_palette;
pub mod context_menus;
pub mod diagnostics;
pub mod diff_view;
pub mod display;
pub mod dock;
pub mod dropdown;
pub mod editor_overlays;
pub mod editor_view;
pub mod fonts;
pub mod git_cache;
pub mod i18n;
pub mod icons;
pub mod live_filter;
pub mod markdown;
pub mod menu_bar;
pub mod multi_window;
pub mod notifications;
pub mod palette;
pub mod panels;
pub mod quick_switcher;
pub mod refactor_view;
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

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use craft_behavior::placement::Defaults;
use craft_theme::{ContrastChoice, ModeChoice, ThemeId};
use craft_ui::buttons::PushButtonLook;
use craft_ui::contract::MoveBandCursor;
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::runtime::frame::{FrameInput, FrameOutput};
use craft_ui::shell::AppShell;
use craft_ui::shell::app::{AppSpec, ShellApp};
use craft_ui::shell::embed::CloseDecision;
use craft_ui::tabs::DocumentTabLook;
use craft_ui::tabs::TabCloseLook;
use egui::Ui;
use textcraft_engine::macros::MacroRecorder;
use textcraft_engine::session::FileStateStore;
use textcraft_engine::shell_integration::ShellIntegrationStatus;
use textcraft_engine::{Command, DocumentId, Engine};
use textcraft_search::DirectorySearchUpdate;
use textcraft_syntax::warm_up_background;
use web_time::Instant;

use crate::app_workspace::{handle_find_replace_event, jump_to_line, show_title_bar_slot, workbench_body};
use crate::command_palette::{CommandPaletteState, show_command_palette};
use crate::context_menus::reveal_in_file_explorer;
use crate::diagnostics::{DiagnosticEntry, DiagnosticLog, LogCategory};
use crate::diff_view::DiffSession;
use crate::display::{DisplayTelemetry, UiScalePref};
use crate::editor_view::EditorConfig;
use crate::i18n::tr;
use crate::live_filter::LiveFilterState;
use crate::markdown::{MarkdownViewMode, MarkdownWorkbench};
use crate::notifications::{NotificationActionId, NotificationCenter};
use crate::palette::EditorPalette;
use crate::panels::{
    FindInFilesState, FindReplaceState, GoToLineState, SearchCompareContext, SearchStudioTab, UnsavedCloseDecision, show_find_replace_overlay,
    show_goto_line_overlay, show_unsaved_close_dialog,
};
use crate::quick_switcher::{QuickSwitchAction, QuickSwitcherState, show_quick_switcher};
use crate::settings_view::{SETTINGS_DOC_ID, SettingsSection, accent_rgb_for_preset, accent_rgba_for_preset};
use crate::shortcuts::KeymapConfig;
use crate::single_instance::SingleInstanceServer;
use crate::split::{PaneId, SplitWorkspace};
use crate::status_bar::notification_bell_rect;
use crate::storage::{
    AppPreferences, AsyncPersistenceActor, PersistedSettings, SuiteThemeBridge, default_file_state_path, default_macro_path, default_session_path,
    default_settings_path, load_persisted_settings, load_persisted_settings_with_recovery, record_recent_file,
};
use crate::updater::{AppUpdater, UpdatePrefs};
use crate::watcher::FileWatcher;
use crate::workers::BackgroundWorkers;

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
pub(crate) const MAX_UI_SEARCH_MATCHES: usize = 10_000;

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

pub(crate) enum DialogReply {
    OpenFiles(Vec<PathBuf>),
    SaveAs(PathBuf),
    ExportPdf(PathBuf),
    ExportHtml { path: PathBuf, opts: textcraft_engine::export_html::HtmlExportOptions },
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
    if native.viewport.position.is_none() {
        native.centered = true;
    }
    let startup_prefs = if launch.no_session {
        AppPreferences::default()
    } else {
        default_settings_path().as_deref().map_or_else(PersistedSettings::default, load_persisted_settings).prefs
    };
    native.wgpu_options.surface = startup_prefs.refresh_rate_mode.to_surface_config();
    clamp_wgpu_setup_device_limits(&mut native.wgpu_options.wgpu_setup);
    let display_telemetry = DisplayTelemetry::new();
    native.viewport_hooks = Some(display_telemetry.hook());
    let shared_icon = app_icon::decode_embedded_icon().map(Arc::new);
    if let Some(icon) = shared_icon.as_ref() {
        native.viewport = native.viewport.with_icon(Arc::clone(icon));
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
            app.cached_app_icon = shared_icon;
            Ok(Box::new(NativeShellDriver { app }))
        }),
    )
    .map_err(|err| err.to_string())
}

/// Dirty-tracking cache guarding one-time or change-only per-frame setup inside `ShellApp::ui`.
#[derive(Default)]
struct FrameInitCache {
    bootstrapped: bool,
    last_display_sig: Option<(UiScalePref, bool, u32)>,
    last_accent_preset: Option<String>,
    last_font_family: Option<String>,
    fonts_settled: bool,
}

/// Top-level `craft-ui` shell state for TextCraft.
pub struct TextCraftApp {
    pub(crate) env: RootEnv,
    pub(crate) suite_theme: SuiteThemeBridge,
    pub(crate) engine: Engine,
    pub(crate) editor_config: EditorConfig,
    pub(crate) split: SplitWorkspace,
    pub(crate) diff_session: Option<DiffSession>,
    pub(crate) command_palette: CommandPaletteState,
    pub(crate) find_replace: FindReplaceState,
    pub(crate) goto_line: GoToLineState,
    pub(crate) find_in_files: FindInFilesState,
    pub(crate) watcher: FileWatcher,
    pub(crate) externally_changed: HashSet<PathBuf>,
    pub(crate) session_path: Option<PathBuf>,
    pub(crate) settings_path: Option<PathBuf>,
    pub(crate) file_state_path: Option<PathBuf>,
    pub(crate) file_states: FileStateStore,
    pub(crate) file_states_dirty: bool,
    pub(crate) persistence: AsyncPersistenceActor,
    pub(crate) macro_path: Option<PathBuf>,
    pub(crate) macro_recorder: MacroRecorder,
    pub(crate) managed_by: Option<String>,
    pub(crate) status_note: String,
    pub(crate) dialog_rx: Option<Receiver<DialogReply>>,
    pub(crate) fif_rx: Option<Receiver<Result<DirectorySearchUpdate, String>>>,
    pub(crate) fif_cancel: Option<Arc<AtomicBool>>,
    pub(crate) last_session_save: Instant,
    pub(crate) last_theme_sync: Instant,
    pub(crate) session_dirty: bool,
    pub(crate) settings_dirty: bool,
    pub(crate) recent_files: Vec<PathBuf>,
    pub(crate) ipc_server: Option<SingleInstanceServer>,
    pub(crate) detached_windows: Vec<multi_window::DetachedWindow>,
    pub(crate) next_detached_id: u64,
    pub(crate) live_tab_drag: Option<multi_window::LiveTabDrag>,
    pub(crate) root_screen_rect: Option<egui::Rect>,
    pub(crate) root_tab_bar_screen_rect: Option<egui::Rect>,
    pub(crate) root_tab_screen_rects: Vec<(DocumentId, egui::Rect)>,
    pub(crate) root_primary_down: bool,
    pub(crate) root_parked_capture: bool,
    pub(crate) pending_root_geometry: Option<(egui::Pos2, egui::Vec2)>,
    pub(crate) cached_app_icon: Option<Arc<egui::IconData>>,
    pub(crate) focused_window: multi_window::WindowSlot,
    pub(crate) diagnostics: DiagnosticLog,
    pub(crate) settings_section: SettingsSection,
    pub(crate) font_family: String,
    pub(crate) accent_preset: String,
    pub(crate) prefs: AppPreferences,
    pub(crate) display: DisplayTelemetry,
    pub(crate) keymap: KeymapConfig,
    pub(crate) was_focused: bool,
    pub(crate) pending_close: Option<(PaneId, DocumentId)>,
    pub(crate) shell_status: Option<ShellIntegrationStatus>,
    pub(crate) shell_feedback: Option<String>,
    pub(crate) notifications: NotificationCenter,
    pub(crate) workers: BackgroundWorkers,
    pub(crate) updater: AppUpdater,
    pub(crate) live_filter: LiveFilterState,
    /// Lazily-allocated MarkCraft Markdown subsystem (`None` until a Markdown document is opened).
    pub(crate) markdown: Option<Box<MarkdownWorkbench>>,
    pub(crate) quick_switcher: QuickSwitcherState,
    pub(crate) mru_tabs: Vec<DocumentId>,
    pub(crate) zoom_wheel_accum: f32,
    /// User-resizable left/right split ratio for Markdown Split Preview (`0.22..=0.78`, default `0.50`).
    pub(crate) md_split_ratio: f32,
    /// Ephemeral Visual Studio 4-edge dock drag / auto-hide flyout runtime state.
    /// Dirty-check guards preventing redundant per-frame display/font/accent/warmup work.
    pub(crate) frame_init: FrameInitCache,
    /// Non-blocking v2.0 Git branch, gutter diff, and inline blame cache.
    pub(crate) git_cache: git_cache::GitWorkspaceCache,
    /// v1.9 Styled Markdown Export Studio modal state.
    pub(crate) export_studio: markdown::export_studio::MarkdownExportStudioState,
    /// v2.0 Project-Wide Multi-File Refactor & Atomic Replace Preview overlay state.
    pub(crate) refactor_preview: refactor_view::MultiFileRefactorState,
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
        let is_detached_window = options.no_session || options.new_window;
        let suite_theme = SuiteThemeBridge::open(options.no_session);
        suite_theme.apply_to_env(&mut env);

        let settings_path = if options.no_session { None } else { default_settings_path() };
        let session_path = if is_detached_window { None } else { default_session_path() };
        let file_state_path = if is_detached_window { None } else { default_file_state_path() };
        let macro_path = if is_detached_window { None } else { default_macro_path() };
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

        let ipc_server = if is_detached_window { None } else { SingleInstanceServer::start_default() };
        let initial_tabs: Vec<DocumentId> = engine.documents().iter().map(|d| d.id).collect();
        let initial_doc = engine.active_document().map_or(DocumentId(1), |d| d.id);
        let split = SplitWorkspace::new(initial_tabs, initial_doc);
        let now = Instant::now();
        let disable_auto_update = is_detached_window || options.managed_by.is_some() || !prefs.auto_check_updates;
        let md_split_ratio = f32::from(prefs.md_split_ratio_permille.clamp(220, 780)) / 1000.0;
        let mut updater = AppUpdater::new(disable_auto_update);
        updater.set_prefs(UpdatePrefs {
            max_threads: usize::from(prefs.update_download_threads),
            include_prereleases: prefs.update_include_prereleases,
            mirror_prefix: prefs.update_mirror_prefix.clone(),
        });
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
            detached_windows: Vec::new(),
            next_detached_id: 1,
            live_tab_drag: None,
            root_screen_rect: None,
            root_tab_bar_screen_rect: None,
            root_tab_screen_rects: Vec::new(),
            root_primary_down: false,
            root_parked_capture: false,
            pending_root_geometry: None,
            cached_app_icon: None,
            focused_window: multi_window::WindowSlot::Root,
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
            updater,
            live_filter: LiveFilterState::default(),
            markdown: None,
            quick_switcher: QuickSwitcherState::default(),
            mru_tabs: vec![initial_doc],
            zoom_wheel_accum: 0.0,
            md_split_ratio,
            frame_init: FrameInitCache::default(),
            git_cache: git_cache::GitWorkspaceCache::default(),
            export_studio: markdown::export_studio::MarkdownExportStudioState::default(),
            refactor_preview: refactor_view::MultiFileRefactorState::default(),
        }
    }

    pub(crate) fn show_tool_modals(&mut self, ctx: &egui::Context, palette: &EditorPalette) {
        if self.export_studio.open {
            let (doc_title, words, headings) = self.engine.active_document().map_or_else(
                || (String::from("Untitled"), 0usize, 0usize),
                |d| {
                    let s = crate::markdown::parser::compute_markdown_stats(&d.buffer.text());
                    let h = textcraft_engine::outline::extract_outline(&d.buffer, &d.syntax_name, &d.title, 200).len();
                    (d.title.clone(), s.words, h)
                },
            );
            if let Some(ev) = markdown::export_studio::show_markdown_export_studio(ctx, &mut self.export_studio, &doc_title, words, headings, palette)
            {
                match ev {
                    markdown::export_studio::ExportStudioEvent::ExportPdf => self.spawn_export_pdf_dialog(ctx),
                    markdown::export_studio::ExportStudioEvent::ExportHtml(opts) => self.spawn_export_html_dialog(ctx, opts),
                }
            }
        }
        if self.refactor_preview.open
            && let Some(refactor_view::RefactorViewEvent::FilesUpdated { paths, summary }) =
                refactor_view::show_refactor_preview_overlay(ctx, &mut self.refactor_preview, palette)
        {
            self.status_note = summary.clone();
            self.notifications.push_success(tr("Multi-File Refactor"), summary);
            for updated_path in paths {
                if let Some(idx) = self.engine.documents().iter().position(|d| d.path.as_deref() == Some(updated_path.as_path())) {
                    let enc = self.engine.documents()[idx].encoding;
                    let doc_id = self.engine.documents()[idx].id;
                    let _ = self.engine.execute(Command::SwitchTab { index: idx });
                    self.run_command(Command::ReopenWithEncoding { encoding: enc });
                    self.git_cache.invalidate(doc_id);
                }
            }
        }
    }

    pub(crate) fn sync_updater_prefs(&mut self) {
        self.updater.set_prefs(UpdatePrefs {
            max_threads: usize::from(self.prefs.update_download_threads),
            include_prereleases: self.prefs.update_include_prereleases,
            mirror_prefix: self.prefs.update_mirror_prefix.clone(),
        });
    }

    pub(crate) fn ensure_markdown_workbench(&mut self) -> &mut MarkdownWorkbench {
        let side_right = self.prefs.md_toc_side_right;
        let collapsed = self.prefs.md_toc_collapsed;
        self.markdown.get_or_insert_with(|| {
            let mut wb = MarkdownWorkbench::default();
            wb.toc.side_right = side_right;
            wb.toc.collapsed = collapsed;
            Box::new(wb)
        })
    }

    pub(crate) fn open_release_notes_tab(&mut self, version: &str, notes: &str, html_url: &str) {
        let title = format!("TextCraft {version} — Release Notes.md");
        if let Some(existing_id) = self.engine.documents().iter().find(|d| d.path.is_none() && d.title == title).map(|d| d.id) {
            self.split.open_doc_in_active_pane(existing_id, true);
            self.sync_engine_to_doc(existing_id);
            let md = self.ensure_markdown_workbench();
            md.set_mode_for(existing_id, MarkdownViewMode::Live);
            return;
        }
        let body = format!("# TextCraft {version}\n\n[{link_label}]({html_url})\n\n---\n\n{notes}\n", link_label = tr("Open Releases"));
        let doc_id = self.engine.open_virtual_document(title, &body, "Markdown", true);
        self.split.open_doc_in_active_pane(doc_id, true);
        self.sync_engine_to_doc(doc_id);
        let md = self.ensure_markdown_workbench();
        md.set_mode_for(doc_id, MarkdownViewMode::Live);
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

    /// Returns the number of active viewports (`1` in minimal single-pane mode).
    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.split.pane_count()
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

    /// Opens the two-pane Markdown Export Studio overlay for automated visual testing.
    pub fn open_export_studio_for_automation(&mut self) {
        self.export_studio.open = true;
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

    /// Switches Markdown mode (`Source`, `Split`, `Live`) during headless screenshot automation.
    pub fn set_markdown_mode_for_automation(&mut self, mode: MarkdownViewMode, focus_mode: bool) {
        if let Some(doc_id) = self.engine.active_document().map(|d| d.id) {
            let md = self.ensure_markdown_workbench();
            md.set_mode_for(doc_id, mode);
            md.focus_mode = focus_mode;
        }
    }

    /// Configures the Live WYSIWYG margin TOC position (`left`/`right`) and collapsed line-minimap state for automation.
    pub fn set_markdown_toc_for_automation(&mut self, side_right: bool, collapsed: bool) {
        self.prefs.md_toc_side_right = side_right;
        self.prefs.md_toc_collapsed = collapsed;
        let md = self.ensure_markdown_workbench();
        md.toc.side_right = side_right;
        md.toc.collapsed = collapsed;
    }

    /// Selects the active [`MarkdownStylePreset`] during headless screenshot automation.
    pub fn set_markdown_style_for_automation(&mut self, style: crate::storage::MarkdownStylePreset) {
        self.prefs.markdown_style = style;
    }

    /// Requests the active Markdown Split/Live view to scroll to `target_line` during automation.
    pub fn scroll_markdown_to_line_for_automation(&mut self, target_line: usize) {
        if let Some(doc_id) = self.engine.active_document().map(|d| d.id)
            && let Some(md) = self.markdown.as_mut()
        {
            md.scroll_to_line(doc_id, target_line);
        }
    }

    /// Pins or unpins the active document tab for automated visual QA.
    pub fn set_active_tab_pinned_for_automation(&mut self, pinned: bool) {
        if let Some(doc_id) = self.engine.active_document().map(|d| d.id) {
            self.split.set_pinned(doc_id, pinned);
        }
    }

    /// Convenience constructor opening `initial_files` with default session persistence enabled.
    #[must_use]
    pub fn open(initial_files: Vec<PathBuf>) -> Self {
        let managed_by = std::env::var(MANAGED_BY_ENV).ok().filter(|v| !v.trim().is_empty());
        Self::open_with_options(LaunchOptions { initial_files, no_session: false, new_window: false, managed_by })
    }

    pub(crate) fn window_title(&self) -> String {
        let active_doc = self.split.active_doc_id().and_then(|id| self.engine.documents().iter().find(|d| d.id == id));
        multi_window::format_window_title(active_doc.or_else(|| self.engine.active_document()))
    }

    pub(crate) fn doc_index(&self, id: DocumentId) -> Option<usize> {
        self.engine.documents().iter().position(|d| d.id == id)
    }

    pub(crate) fn run_command(&mut self, command: Command) {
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
                    self.reconcile_all_windows(active_id);
                }
                if updates_active_pane
                    && let Some(active_id) = self.engine.active_document().map(|d| d.id)
                    && (self.focused_workspace().contains_doc(active_id)
                        || (!self.detached_windows.iter().any(|w| w.split.contains_doc(active_id)) && !self.split.contains_doc(active_id)))
                {
                    self.focused_workspace_mut().open_doc_in_active_pane(active_id, true);
                }
                if is_jump_bookmark
                    && let Some(doc) = self.engine.active_document()
                    && let Ok(pos) = doc.buffer.char_to_position(doc.buffer.selections().primary().head)
                    && let Some(editor) = self.focused_workspace_mut().active_editor_mut()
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
        if self.close_root_and_promote_detached() {
            return CloseDecision::Hold;
        }
        self.flush_persistence_on_exit();
        self.updater.on_exit();
        CloseDecision::Close
    }

    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if let Some((pos, size)) = self.pending_root_geometry.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        let display_snap = self.display.update(&ctx, self.prefs.ui_scale.zoom_factor());
        let display_sig = (self.prefs.ui_scale, self.prefs.pixel_sharp_rendering, display_snap.effective_ppp.to_bits());
        if self.frame_init.last_display_sig != Some(display_sig) || display_snap.dpi_changed {
            display::apply_display_pipeline(&ctx, self.prefs.ui_scale, self.prefs.pixel_sharp_rendering, display_snap);
            self.frame_init.last_display_sig = Some(display_sig);
        }
        if self.frame_init.last_accent_preset.as_deref() != Some(self.accent_preset.as_str()) {
            crate::palette::set_ui_accent_override(&ctx, accent_rgb_for_preset(&self.accent_preset));
            self.frame_init.last_accent_preset = Some(self.accent_preset.clone());
        }
        if !self.frame_init.fonts_settled || self.frame_init.last_font_family.as_deref() != Some(self.font_family.as_str()) {
            self.frame_init.fonts_settled = fonts::ensure_os_fonts_installed(&ctx, &self.font_family);
            self.frame_init.last_font_family = Some(self.font_family.clone());
        }
        if !self.frame_init.bootstrapped {
            app_icon::ensure_window_icon_installed(&ctx);
            let warmup_ctx = ctx.clone();
            warm_up_background(move || warmup_ctx.request_repaint());
            self.frame_init.bootstrapped = true;
        }
        self.poll_ipc_requests(&ctx);
        self.poll_dialogs(&ctx);
        self.poll_workers();
        self.poll_find_in_files();
        self.poll_external_changes();
        self.handle_dropped_files(&ctx);

        let (is_focused, root_primary_down, root_vp_rect) =
            ctx.input(|i| (i.focused, i.pointer.primary_down(), i.viewport().inner_rect.or(i.viewport().outer_rect)));
        self.root_primary_down = root_primary_down;
        if !self.root_parked_capture {
            self.root_screen_rect = root_vp_rect;
        }
        if is_focused && !self.root_parked_capture {
            self.focused_window = multi_window::WindowSlot::Root;
            if let Some(root_doc) = self.split.active_doc_id()
                && root_doc != SETTINGS_DOC_ID
            {
                self.sync_engine_to_doc(root_doc);
            }
            self.handle_global_shortcuts(&ctx);
        }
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

        let shell_out = AppShell::new(WindowKey::main())
            .window_title(window_title)
            .title_bar(|_| None, show_title_bar_slot)
            .body_label("TextCraft Editor")
            .body(workbench_body)
            .show(ui, self);

        // Fuse the pure-white Active Tab seamlessly into the pure-white Menu Bar (Win11 Notepad style),
        // with smooth concave bottom-left and bottom-right inverted-fillet corners (0px seam at any DPI).
        let body_rect = shell_out.regions.body;
        if body_rect.is_positive() {
            let stage_palette = EditorPalette::resolve_from_env(&self.env, &ctx);
            paint_connected_tab_seam(
                &ui.painter_at(ctx.content_rect()),
                ctx.content_rect(),
                body_rect.min.y,
                crate::split::active_primary_tab_bridge(&ctx),
                &stage_palette,
            );
        }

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
            let compare_ctx = SearchCompareContext { active_title: &active_title, active_has_path, active_is_dirty, other_tabs: &other_tabs };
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
        self.git_cache.poll();
        self.show_tool_modals(&ctx, &palette);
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

        let status_bar_h = if status_visible {
            app_workspace::INTEGRATED_STATUS_HEIGHT + app_workspace::SHEET_MARGIN_BOTTOM
        } else {
            app_workspace::SHEET_MARGIN_BOTTOM
        };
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
                NotificationActionId::OpenUpdateLog(path) => {
                    if path.is_file() {
                        self.open_file_smart(&ctx, path.clone());
                    } else if let Some(parent) = path.parent() {
                        reveal_in_file_explorer(parent);
                    }
                }
                NotificationActionId::OpenReleaseNotes { version, notes, html_url } => {
                    self.open_release_notes_tab(version, notes, html_url);
                }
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

        self.step_and_render_detached_windows(&ctx);
    }
}

impl TextCraftApp {
    fn step_and_render_detached_windows(&mut self, ctx: &egui::Context) {
        if self.live_tab_drag.is_some_and(|d| d.capture_window == multi_window::WindowSlot::Root) {
            self.step_live_tab_drag(ctx);
        }
        self.show_detached_viewports(ctx);
        if self.live_tab_drag.is_some_and(|d| d.capture_window != multi_window::WindowSlot::Root) {
            self.step_live_tab_drag(ctx);
        }
    }

    fn show_detached_viewports(&mut self, ctx: &egui::Context) {
        if self.detached_windows.is_empty() {
            return;
        }
        let det_ids: Vec<u64> = self.detached_windows.iter().map(|w| w.id).collect();
        for det_id in det_ids {
            let Some((vp_id, builder)) = self.detached_windows.iter().find(|w| w.id == det_id).map(|win| {
                let active_doc = win.split.active_doc_id().and_then(|id| self.engine.documents().iter().find(|d| d.id == id));
                let title = multi_window::format_window_title(active_doc);
                (win.viewport_id, win.viewport_builder(title, self.cached_app_icon.clone()))
            }) else {
                continue;
            };
            ctx.show_viewport_immediate(vp_id, builder, |det_ui, _| {
                app_workspace::render_detached_window_ui(det_ui, self, det_id);
            });
        }
        let to_close: Vec<u64> = self.detached_windows.iter().filter(|w| w.close_requested).map(|w| w.id).collect();
        for det_id in to_close {
            self.close_detached_window_by_id(det_id);
        }
    }
}

const TAB_CONCAVE_FILLET_RADIUS: f32 = 7.0;
const TAB_CONCAVE_FILLET_SEGMENTS: usize = 12;

fn concave_fillet_arc_points(is_right: bool, edge_x: f32, rule_y: f32, radius: f32) -> Vec<egui::Pos2> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let cx = if is_right { edge_x + radius } else { edge_x - radius };
    let cy = rule_y - radius;
    let mut pts = Vec::with_capacity(TAB_CONCAVE_FILLET_SEGMENTS + 1);
    for i in 0..=TAB_CONCAVE_FILLET_SEGMENTS {
        let t = i as f32 / TAB_CONCAVE_FILLET_SEGMENTS as f32;
        let angle = if is_right { PI - t * FRAC_PI_2 } else { t * FRAC_PI_2 };
        pts.push(egui::Pos2::new(cx + radius * angle.cos(), cy + radius * angle.sin()));
    }
    pts
}

fn paint_concave_tab_fillet(
    painter: &egui::Painter,
    is_right: bool,
    edge_x: f32,
    rule_y: f32,
    seam_bottom_y: f32,
    radius: f32,
    palette: &EditorPalette,
) {
    if radius < 1.5 {
        return;
    }
    let arc = concave_fillet_arc_points(is_right, edge_x, rule_y, radius);
    let inner_x = if is_right { edge_x - 1.0 } else { edge_x + 1.0 };
    let outer_x = if is_right { edge_x + radius } else { edge_x - radius };

    let mut mesh = egui::epaint::Mesh::default();
    let fill = palette.card_bg;
    let uv = egui::epaint::WHITE_UV;
    mesh.vertices.push(egui::epaint::Vertex { pos: egui::Pos2::new(inner_x, seam_bottom_y), uv, color: fill });
    let mut outline = Vec::with_capacity(arc.len() + 2);
    outline.push(egui::Pos2::new(inner_x, rule_y - radius));
    outline.extend_from_slice(&arc);
    outline.push(egui::Pos2::new(outer_x, seam_bottom_y));
    for pos in &outline {
        mesh.vertices.push(egui::epaint::Vertex { pos: *pos, uv, color: fill });
    }
    for idx in 1..outline.len() {
        mesh.indices.extend_from_slice(&[0, idx as u32, (idx + 1) as u32]);
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.add(egui::Shape::line(arc, egui::Stroke::new(1.0, palette.card_border)));
}

pub(crate) fn paint_connected_tab_seam(
    painter: &egui::Painter,
    screen: egui::Rect,
    seam_y: f32,
    bridge: Option<crate::split::TopActiveTabBridge>,
    palette: &EditorPalette,
) {
    let rule_y = seam_y - 0.5;
    let seam_bottom_y = seam_y + 1.5;
    let divider_stroke = egui::Stroke::new(1.0, palette.card_border);

    let Some(bridge) = bridge else {
        painter.line_segment([egui::Pos2::new(screen.min.x, rule_y), egui::Pos2::new(screen.max.x, rule_y)], divider_stroke);
        return;
    };

    let x0 = bridge.x0.clamp(screen.min.x, screen.max.x);
    let x1 = bridge.x1.clamp(x0, screen.max.x);
    if x1 <= x0 + 4.0 {
        painter.line_segment([egui::Pos2::new(screen.min.x, rule_y), egui::Pos2::new(screen.max.x, rule_y)], divider_stroke);
        return;
    }

    let lx = x0 + 0.5;
    let rx = x1 - 0.5;
    let r_left = TAB_CONCAVE_FILLET_RADIUS.min((lx - screen.min.x).max(0.0));
    let r_right = TAB_CONCAVE_FILLET_RADIUS.min((screen.max.x - rx).max(0.0));

    if lx - r_left > screen.min.x {
        painter.line_segment([egui::Pos2::new(screen.min.x, rule_y), egui::Pos2::new(lx - r_left, rule_y)], divider_stroke);
    }
    if rx + r_right < screen.max.x {
        painter.line_segment([egui::Pos2::new(rx + r_right, rule_y), egui::Pos2::new(screen.max.x, rule_y)], divider_stroke);
    }

    let bridge_top = bridge.tab_bottom_y.min(seam_y) - 2.0;
    let center_top = bridge_top.min(rule_y - r_left.max(r_right));
    painter.rect_filled(
        egui::Rect::from_min_max(egui::Pos2::new(lx + 0.4, center_top), egui::Pos2::new(rx - 0.4, seam_bottom_y)),
        0.0,
        palette.card_bg,
    );
    if bridge_top < rule_y - r_left {
        painter.line_segment([egui::Pos2::new(lx, bridge_top), egui::Pos2::new(lx, rule_y - r_left)], divider_stroke);
    }
    if bridge_top < rule_y - r_right {
        painter.line_segment([egui::Pos2::new(rx, bridge_top), egui::Pos2::new(rx, rule_y - r_right)], divider_stroke);
    }

    paint_concave_tab_fillet(painter, false, lx, rule_y, seam_bottom_y, r_left, palette);
    paint_concave_tab_fillet(painter, true, rx, rule_y, seam_bottom_y, r_right, palette);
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
        assert_eq!(crate::app_workspace::accumulate_zoom_wheel_step(14.0, &mut accum, 1.05), None);
        assert_eq!(crate::app_workspace::accumulate_zoom_wheel_step(14.0, &mut accum, 1.05), None);
        assert_eq!(crate::app_workspace::accumulate_zoom_wheel_step(14.0, &mut accum, 1.15), Some(14.5));
        // Reversing direction clears positive residual cleanly and steps downward by 0.5 pt.
        assert_eq!(crate::app_workspace::accumulate_zoom_wheel_step(14.5, &mut accum, 0.78), Some(14.0));
        // Enforces refined 10.0..=48.0 pt typography bounds.
        let mut hi = 0.0_f32;
        assert_eq!(crate::app_workspace::accumulate_zoom_wheel_step(48.0, &mut hi, 1.4), None);
        let mut lo = 0.0_f32;
        assert_eq!(crate::app_workspace::accumulate_zoom_wheel_step(10.0, &mut lo, 0.7), None);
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
            active_mode: craft_theme::ModeChoice::Dark,
            high_contrast: false,
            active_theme_id: &theme_id,
            macro_recording: false,
            has_macro: false,
            live_filter_open: false,
            markdown_preview_open: false,
            markdown_live_open: false,
            markdown_style: crate::storage::MarkdownStylePreset::GitHub,
            rainbow_csv_enabled: true,
        };
        let menus = crate::menu_bar::build_top_menus(&snap);
        assert_eq!(menus.len(), 4);
        assert!(menus[3].items.iter().any(|row| matches!(row, crate::menu_bar::MenuRow::Submenu { children, .. } if !children.is_empty())));
    }

    #[test]
    fn concave_tab_fillets_meet_vertical_edge_and_horizontal_seam_tangently() {
        let left = super::concave_fillet_arc_points(false, 120.5, 39.5, 7.0);
        assert_eq!(left.len(), super::TAB_CONCAVE_FILLET_SEGMENTS + 1);
        assert!((left[0].x - 120.5).abs() < 1e-4 && (left[0].y - 32.5).abs() < 1e-4);
        let l_end = left[left.len() - 1];
        assert!((l_end.x - 113.5).abs() < 1e-4 && (l_end.y - 39.5).abs() < 1e-4);

        let right = super::concave_fillet_arc_points(true, 260.5, 39.5, 7.0);
        assert!((right[0].x - 260.5).abs() < 1e-4 && (right[0].y - 32.5).abs() < 1e-4);
        let r_end = right[right.len() - 1];
        assert!((r_end.x - 267.5).abs() < 1e-4 && (r_end.y - 39.5).abs() < 1e-4);
    }
}
