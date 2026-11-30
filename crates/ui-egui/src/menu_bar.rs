//! Unified top MenuBar definition (`MenuAction`, `build_top_menus`) and rounded floating menu cards
//! backed by a single lock-safe typed overlay state (`MenuBarOverlayState`).

use std::path::PathBuf;

use craft_theme::{ModeChoice, ThemeId, builtins};
use egui::{Align2, Area, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Order, Pos2, Rect, ScrollArea, Sense, Shadow, Stroke, Ui, Vec2};
use textcraft_engine::{Command, DocumentId};

use crate::context_menus::close_context_menu;
use crate::dropdown::close_active_dropdown;
use crate::editor_view::EditorConfig;
use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::split::SplitDirection;
use crate::storage::{MarkdownStylePreset, WorkbenchTier};
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{
    UiRadius, UiType, clean_menu_label, compute_rect_popup_pos, compute_submenu_pos, paint_checkmark, paint_right_chevron, paint_smooth_rounded_rect,
    update_temp_state,
};

const ROW_HEIGHT: f32 = 31.0;
const HEADING_HEIGHT: f32 = 24.0;
const DIVIDER_HEIGHT: f32 = 9.0;
const POPUP_GAP: f32 = 4.0;
const MENUBAR_STATE_KEY: &str = "textcraft_menubar_overlay_state";

#[derive(Clone, Debug, Default)]
struct MenuBarOverlayState {
    open_idx: Option<usize>,
    opened_pass: u64,
    open_submenu: Option<usize>,
    submenu_anchor_rect: Option<Rect>,
}

fn state_id() -> Id {
    Id::NULL.with(MENUBAR_STATE_KEY)
}

/// Typed action emitted when the user activates an item in TextCraft's top MenuBar.
#[derive(Clone)]
pub enum MenuAction {
    /// Execute a core editor engine [`Command`].
    Command(Command),
    /// Open native file picker dialog.
    OpenDialog,
    /// Open native folder picker dialog (activates Workspace Mode).
    OpenFolderDialog,
    /// Open a recently accessed file path.
    OpenRecent(PathBuf),
    /// Clear the MRU recent-files list.
    ClearRecent,
    /// Save to active path, or fall back to Save As dialog when untitled.
    SaveSmart,
    /// Open native Save As file dialog.
    SaveAsDialog,
    /// Export the active document as a paginated PDF 1.7 file via `craft-pdf`.
    ExportPdfDialog,
    /// Open or focus the Settings tab (`Ctrl+,`).
    OpenSettings,
    /// Open Settings directly on the Toolbar customization section.
    OpenToolbarSettings,
    /// Switch the progressive on-demand workbench tier (`Minimal` / `Standard` / `Workspace`).
    SetWorkbenchTier(WorkbenchTier),
    /// Close the active document tab (`Ctrl+W`).
    CloseActiveTab,
    /// Open Find (or Find & Replace) floating bar.
    OpenFind { replace: bool },
    /// Open the docked Find in Files panel.
    OpenFindInFiles,
    /// Open the floating Go to Line dialog.
    OpenGoToLine,
    /// Toggle a bookmark at the active caret line.
    ToggleBookmarkAtCaret,
    /// Jump to next/previous bookmark.
    JumpBookmark { forward: bool },
    /// Toggle code folding at the active caret line.
    ToggleFoldAtCaret,
    /// Toggle line-number gutter visibility.
    ToggleGutter,
    /// Toggle visible whitespace glyphs.
    ToggleWhitespace,
    /// Toggle inserting spaces for Tab.
    ToggleExpandTabs,
    /// Toggle soft word wrapping.
    ToggleWordWrap,
    /// Toggle Live Log Tail (`Tail -f`) auto-reload and scroll-to-end on the active document.
    ToggleFollowTail,
    /// Open the fuzzy Command Palette (`Ctrl+Shift+P`).
    OpenCommandPalette,
    /// Open the fuzzy Quick Switcher across MRU tabs, recent files, and sibling files (`Ctrl+P`).
    OpenQuickSwitcher,
    /// Cycle instantaneously to the previously active MRU tab (`Ctrl+Tab`).
    CycleMruTab,
    /// Toggle the non-destructive Live Line Filter bar (`Ctrl+Alt+F`).
    ToggleLiveFilter,
    /// Toggle the lightweight Single-File Document Outline drawer (`Ctrl+Shift+O`).
    ToggleOutline,
    /// Toggle the live Markdown split preview pane (`Ctrl+Shift+V`).
    ToggleMarkdownPreview,
    /// Toggle single-canvas Markdown Live WYSIWYG mode.
    ToggleMarkdownLive,
    /// Switch the Markdown visual rendering preset (`GitHub`, `Antigravity`, `MinimalProse`).
    SetMarkdownStyle(MarkdownStylePreset),
    /// Toggle Rainbow CSV/TSV column coloring.
    ToggleRainbowCsv,
    /// Split the active pane in `SplitDirection`.
    SplitPane(SplitDirection),
    /// Toggle synchronized scrolling across split panes.
    ToggleSyncScroll,
    /// Cycle focus to the next split pane (`F6`).
    FocusNextPane,
    /// Cycle focus to the previous split pane (`Shift+F6`).
    FocusPrevPane,
    /// Close the currently focused split pane.
    CloseActivePane,
    /// Collapse all split panes back into a single pane.
    ResetSinglePane,
    /// Compare active document buffer with its saved copy on disk.
    CompareWithDisk,
    /// Compare active document with another open tab.
    CompareWithTab(DocumentId),
    /// Compare the documents shown in two split panes.
    CompareSplitPanes,
    /// Jump to next/previous diff hunk (`F7` / `Shift+F7`).
    JumpDiffHunk { forward: bool },
    /// Close the built-in diff viewer.
    CloseDiff,
    /// Increase editor font size.
    ZoomIn,
    /// Decrease editor font size.
    ZoomOut,
    /// Reset editor font size to 14pt.
    ZoomReset,
    /// Switch ArtCraft Suite appearance mode (System / Light / Dark).
    SetMode(ModeChoice),
    /// Toggle High Contrast accessibility mode.
    ToggleHighContrast,
    /// Switch active ArtCraft Suite theme by builtin index.
    PickTheme(usize),
    /// Start or stop recording a relative editing macro (`Ctrl+Shift+R`).
    ToggleMacroRecording,
    /// Replay the last recorded macro `times` times (`Ctrl+Shift+M` for 1x).
    PlayMacro { times: usize },
    /// Replay the last recorded macro until end of file.
    PlayMacroUntilEof,
    /// Open the official `craft-update` check-for-updates dialog.
    CheckForUpdates,
}

/// Read-only application snapshot used to build the top-bar menu tree cleanly without borrowing `TextCraftApp`.
pub struct MenuBarSnapshot<'a> {
    /// Active document read-only flag.
    pub read_only: bool,
    /// Active document Live Log Tail (`Tail -f`) flag.
    pub follow_tail: bool,
    /// Whether the active document is backed by a path on disk.
    pub active_has_path: bool,
    /// Other open tabs available for diff comparison.
    pub other_tabs: Vec<(DocumentId, String)>,
    /// Recently opened files MRU list.
    pub recent_files: &'a [PathBuf],
    /// Whether the diff viewer is currently active.
    pub diff_open: bool,
    /// Current editor formatting and visibility settings.
    pub editor_config: EditorConfig,
    /// Whether split view currently has more than one pane.
    pub is_split: bool,
    /// Whether split panes scroll in sync.
    pub sync_scroll: bool,
    /// Current light/dark/system mode.
    pub active_mode: ModeChoice,
    /// Whether high-contrast mode is enabled.
    pub high_contrast: bool,
    /// Currently active ArtCraft Suite theme identifier.
    pub active_theme_id: &'a ThemeId,
    /// Whether macro recording is currently active.
    pub macro_recording: bool,
    /// Whether a recorded macro is available to play back.
    pub has_macro: bool,
    /// Whether the non-destructive Live Line Filter bar is open.
    pub live_filter_open: bool,
    /// Whether the single-file Document Outline drawer is open.
    pub outline_open: bool,
    /// Whether the live Markdown split preview pane is open.
    pub markdown_preview_open: bool,
    /// Whether Markdown Live WYSIWYG mode is active.
    pub markdown_live_open: bool,
    /// Active Markdown rendering style preset (`GitHub`, `Antigravity`, `MinimalProse`).
    pub markdown_style: MarkdownStylePreset,
    /// Whether Rainbow CSV/TSV column highlighting is enabled.
    pub rainbow_csv_enabled: bool,
    /// Active progressive on-demand workbench tier (`Minimal` / `Standard` / `Workspace`).
    pub workbench_tier: WorkbenchTier,
}

/// One compact vector icon button inside a horizontal [`MenuRow::IconStrip`].
pub struct MenuIconButton<T> {
    pub icon: LucideIcon,
    pub tooltip: &'static str,
    pub enabled: bool,
    pub value: T,
}

/// One row inside a unified top-bar dropdown menu or nested submenu.
pub enum MenuRow<T> {
    /// Compact horizontal row of vector icon buttons (used at the top of hybrid context menus).
    IconStrip(Vec<MenuIconButton<T>>),
    /// Clickable menu item with optional shortcut hint, checkmark, and enabled state.
    Action { label: String, shortcut: &'static str, checked: bool, enabled: bool, value: T },
    /// Nested submenu row with hover-triggered child popup card.
    Submenu { label: String, enabled: bool, children: Vec<MenuRow<T>> },
    /// Non-interactive muted group heading.
    Heading(String),
    /// Subtle hairline divider.
    Divider,
}

impl<T> MenuRow<T> {
    /// Convenience constructor for an enabled action row.
    #[must_use]
    pub fn action(label: impl Into<String>, shortcut: &'static str, value: T) -> Self {
        Self::Action { label: clean_menu_label(&label.into()), shortcut, checked: false, enabled: true, value }
    }

    /// Convenience constructor for a checkable action row.
    #[must_use]
    pub fn check(label: impl Into<String>, shortcut: &'static str, checked: bool, value: T) -> Self {
        Self::Action { label: clean_menu_label(&label.into()), shortcut, checked, enabled: true, value }
    }

    /// Convenience constructor for a conditionally enabled action row.
    #[must_use]
    pub fn action_enabled(label: impl Into<String>, shortcut: &'static str, enabled: bool, value: T) -> Self {
        Self::Action { label: clean_menu_label(&label.into()), shortcut, checked: false, enabled, value }
    }

    /// Convenience constructor for a nested submenu row.
    #[must_use]
    pub fn submenu(label: impl Into<String>, enabled: bool, children: Vec<Self>) -> Self {
        Self::Submenu { label: clean_menu_label(&label.into()), enabled, children }
    }
}

/// One top-level menu in the unified MenuBar (`File`, `Edit`, `Search`, `View`).
pub struct TopMenu<T> {
    /// Display title (accelerator `&` stripped cleanly).
    pub title: String,
    /// Items shown inside the floating rounded menu card when open.
    pub items: Vec<MenuRow<T>>,
}

/// Static translation keys for TextCraft's four top-level MenuBar titles.
pub const TOP_MENU_TITLES: [&str; 4] = ["&File", "&Edit", "&Search", "&View"];

/// Builds only the items for the single top-level menu `idx` (`0 = File`, `1 = Edit`, `2 = Search`, `3 = View`),
/// avoiding ~80 heap allocations per frame when no dropdown menu is open.
#[must_use]
pub fn build_top_menu_items(idx: usize, snap: &MenuBarSnapshot<'_>) -> Vec<MenuRow<MenuAction>> {
    match idx {
        0 => build_file_menu_items(snap),
        1 => build_edit_menu_items(snap),
        2 => build_search_menu_items(snap),
        3 => build_view_menu_items(snap),
        _ => Vec::new(),
    }
}

/// Builds the localized TextCraft top MenuBar tree from a read-only [`MenuBarSnapshot`].
#[must_use]
pub fn build_top_menus(snap: &MenuBarSnapshot<'_>) -> Vec<TopMenu<MenuAction>> {
    TOP_MENU_TITLES.iter().enumerate().map(|(idx, &key)| TopMenu { title: tr(key).to_owned(), items: build_top_menu_items(idx, snap) }).collect()
}

fn build_file_menu_items(snap: &MenuBarSnapshot<'_>) -> Vec<MenuRow<MenuAction>> {
    let mut recent_children: Vec<MenuRow<MenuAction>> =
        snap.recent_files.iter().map(|path| MenuRow::action(path.display().to_string(), "", MenuAction::OpenRecent(path.clone()))).collect();
    if !recent_children.is_empty() {
        recent_children.push(MenuRow::Divider);
        recent_children.push(MenuRow::action(tr("Clear Recent Files"), "", MenuAction::ClearRecent));
    }
    vec![
        MenuRow::action(tr("&New Tab"), "Ctrl+N", MenuAction::Command(Command::NewTab)),
        MenuRow::action(tr("&Open…"), "Ctrl+O", MenuAction::OpenDialog),
        MenuRow::action(tr("Open Folder…"), "", MenuAction::OpenFolderDialog),
        MenuRow::submenu(tr("Recent Files"), !snap.recent_files.is_empty(), recent_children),
        MenuRow::Divider,
        MenuRow::action(tr("&Save"), "Ctrl+S", MenuAction::SaveSmart),
        MenuRow::action(tr("Save &As…"), "Ctrl+Shift+S", MenuAction::SaveAsDialog),
        MenuRow::action(tr("Save A&ll"), "", MenuAction::Command(Command::SaveAll)),
        MenuRow::action(tr("Export as PDF…"), "", MenuAction::ExportPdfDialog),
        MenuRow::Divider,
        MenuRow::action(tr("Se&ttings…"), "Ctrl+,", MenuAction::OpenSettings),
        MenuRow::action(tr("Check for Updates…"), "", MenuAction::CheckForUpdates),
        MenuRow::Divider,
        MenuRow::action(tr("&Close Tab"), "Ctrl+W", MenuAction::CloseActiveTab),
    ]
}

fn build_edit_menu_items(snap: &MenuBarSnapshot<'_>) -> Vec<MenuRow<MenuAction>> {
    vec![
        MenuRow::action(tr("&Undo"), "Ctrl+Z", MenuAction::Command(Command::Undo)),
        MenuRow::action(tr("&Redo"), "Ctrl+Y", MenuAction::Command(Command::Redo)),
        MenuRow::Divider,
        MenuRow::action(tr("&Duplicate Line / Selection"), "Ctrl+D", MenuAction::Command(Command::DuplicateLines)),
        MenuRow::action(tr("Move Line &Up"), "Alt+Up", MenuAction::Command(Command::MoveLines { up: true })),
        MenuRow::action(tr("Move Line Do&wn"), "Alt+Down", MenuAction::Command(Command::MoveLines { up: false })),
        MenuRow::action(tr("Delete &Line"), "Ctrl+Shift+K", MenuAction::Command(Command::DeleteLines)),
        MenuRow::action(tr("Toggle Line &Comment"), "Ctrl+/", MenuAction::Command(Command::ToggleLineComment)),
        MenuRow::Divider,
        MenuRow::submenu(
            tr("Line Operations"),
            true,
            vec![
                MenuRow::action(tr("Sort Lines Ascending"), "", MenuAction::Command(Command::SortLines { descending: false })),
                MenuRow::action(tr("Sort Lines Descending"), "", MenuAction::Command(Command::SortLines { descending: true })),
                MenuRow::action(tr("Sort Lines Numerically (Asc)"), "", MenuAction::Command(Command::SortLinesNumeric { descending: false })),
                MenuRow::action(tr("Sort Lines Numerically (Desc)"), "", MenuAction::Command(Command::SortLinesNumeric { descending: true })),
                MenuRow::Divider,
                MenuRow::action(tr("Remove Duplicate Lines"), "", MenuAction::Command(Command::DeduplicateLines)),
                MenuRow::action(tr("Reverse Line Order"), "", MenuAction::Command(Command::ReverseLines)),
                MenuRow::action(tr("Join Lines"), "Ctrl+J", MenuAction::Command(Command::JoinLines { separator: " ".to_owned() })),
                MenuRow::action(
                    tr("Number Lines (1. )"),
                    "",
                    MenuAction::Command(Command::NumberLines { start: 1, step: 1, pad_width: 0, separator: ". ".to_owned() }),
                ),
                MenuRow::Divider,
                MenuRow::action(tr("Trim Leading Whitespace"), "", MenuAction::Command(Command::TrimLeadingWhitespace)),
                MenuRow::action(tr("Trim Trailing Whitespace"), "", MenuAction::Command(Command::TrimTrailingWhitespace)),
                MenuRow::action(tr("Remove Empty Lines"), "", MenuAction::Command(Command::RemoveEmptyLines)),
            ],
        ),
        MenuRow::submenu(
            tr("Format & Align"),
            true,
            vec![
                MenuRow::action(tr("Format JSON (Pretty)"), "", MenuAction::Command(Command::FormatJson { pretty: true, indent: 2 })),
                MenuRow::action(tr("Minify JSON"), "", MenuAction::Command(Command::FormatJson { pretty: false, indent: 2 })),
                MenuRow::action(tr("Format XML (Pretty)"), "", MenuAction::Command(Command::FormatXml { pretty: true, indent: 2 })),
                MenuRow::action(tr("Minify XML"), "", MenuAction::Command(Command::FormatXml { pretty: false, indent: 2 })),
                MenuRow::action(tr("Format TOML (Pretty)"), "", MenuAction::Command(Command::FormatToml)),
                MenuRow::Divider,
                MenuRow::action(tr("Align by '='"), "", MenuAction::Command(Command::AlignByDelimiter { delimiter: "=".to_owned() })),
                MenuRow::action(tr("Align by ':'"), "", MenuAction::Command(Command::AlignByDelimiter { delimiter: ":".to_owned() })),
                MenuRow::action(tr("Align Columns (Comma)"), "", MenuAction::Command(Command::AlignByDelimiter { delimiter: ",".to_owned() })),
                MenuRow::action(tr("Align Columns (Tab)"), "", MenuAction::Command(Command::AlignByDelimiter { delimiter: "\t".to_owned() })),
            ],
        ),
        MenuRow::submenu(
            tr("Encode & Escape"),
            true,
            vec![
                MenuRow::action(tr("Base64 Encode"), "", MenuAction::Command(Command::Base64Transform { encode: true })),
                MenuRow::action(tr("Base64 Decode"), "", MenuAction::Command(Command::Base64Transform { encode: false })),
                MenuRow::Divider,
                MenuRow::action(tr("URL Encode"), "", MenuAction::Command(Command::UrlTransform { encode: true })),
                MenuRow::action(tr("URL Decode"), "", MenuAction::Command(Command::UrlTransform { encode: false })),
                MenuRow::Divider,
                MenuRow::action(tr("Unicode Escape (\\uXXXX)"), "", MenuAction::Command(Command::UnicodeEscape { escape: true })),
                MenuRow::action(tr("Unicode Unescape"), "", MenuAction::Command(Command::UnicodeEscape { escape: false })),
            ],
        ),
        MenuRow::submenu(
            tr("Macro"),
            true,
            vec![
                MenuRow::action(
                    if snap.macro_recording { tr("Stop Recording Macro") } else { tr("Start Recording Macro") },
                    "Ctrl+Shift+R",
                    MenuAction::ToggleMacroRecording,
                ),
                MenuRow::Divider,
                MenuRow::Action {
                    label: clean_menu_label(tr("Play Macro")),
                    shortcut: "Ctrl+Shift+M",
                    checked: false,
                    enabled: snap.has_macro && !snap.macro_recording,
                    value: MenuAction::PlayMacro { times: 1 },
                },
                MenuRow::Action {
                    label: clean_menu_label(tr("Play Macro 5 Times")),
                    shortcut: "",
                    checked: false,
                    enabled: snap.has_macro && !snap.macro_recording,
                    value: MenuAction::PlayMacro { times: 5 },
                },
                MenuRow::Action {
                    label: clean_menu_label(tr("Play Macro Until End of File")),
                    shortcut: "",
                    checked: false,
                    enabled: snap.has_macro && !snap.macro_recording,
                    value: MenuAction::PlayMacroUntilEof,
                },
            ],
        ),
        MenuRow::submenu(
            tr("Convert Case"),
            true,
            vec![
                MenuRow::action(tr("UPPERCASE"), "Ctrl+Shift+U", MenuAction::Command(Command::TransformCase { uppercase: true })),
                MenuRow::action(tr("lowercase"), "Ctrl+U", MenuAction::Command(Command::TransformCase { uppercase: false })),
            ],
        ),
        MenuRow::submenu(
            tr("Multi-Cursor"),
            true,
            vec![
                MenuRow::action(tr("Add Cursor Above"), "Ctrl+Alt+Up", MenuAction::Command(Command::AddCursorVertical { up: true })),
                MenuRow::action(tr("Add Cursor Below"), "Ctrl+Alt+Down", MenuAction::Command(Command::AddCursorVertical { up: false })),
                MenuRow::action(tr("Select Next Occurrence"), "Alt+J", MenuAction::Command(Command::SelectNextOccurrence)),
                MenuRow::action(tr("Select All Occurrences"), "Ctrl+Shift+L", MenuAction::Command(Command::SelectAllOccurrences)),
            ],
        ),
        MenuRow::Divider,
        MenuRow::check(tr("&Read-Only Mode"), "", snap.read_only, MenuAction::Command(Command::SetReadOnly { read_only: !snap.read_only })),
    ]
}

fn build_search_menu_items(snap: &MenuBarSnapshot<'_>) -> Vec<MenuRow<MenuAction>> {
    vec![
        MenuRow::action(tr("&Find…"), "Ctrl+F", MenuAction::OpenFind { replace: false }),
        MenuRow::action(tr("&Replace…"), "Ctrl+H", MenuAction::OpenFind { replace: true }),
        MenuRow::action(tr("Find in F&iles…"), "Ctrl+Shift+F", MenuAction::OpenFindInFiles),
        MenuRow::check(tr("Live Line Filter…"), "Ctrl+Alt+F", snap.live_filter_open, MenuAction::ToggleLiveFilter),
        MenuRow::Divider,
        MenuRow::action(tr("&Go to Line…"), "Ctrl+G", MenuAction::OpenGoToLine),
        MenuRow::Divider,
        MenuRow::action(tr("Toggle &Bookmark"), "Ctrl+F2", MenuAction::ToggleBookmarkAtCaret),
        MenuRow::action(tr("&Next Bookmark"), "F2", MenuAction::JumpBookmark { forward: true }),
        MenuRow::action(tr("&Previous Bookmark"), "Shift+F2", MenuAction::JumpBookmark { forward: false }),
        MenuRow::action(tr("Clear All Bookmarks"), "", MenuAction::Command(Command::ClearBookmarks)),
        MenuRow::Divider,
        MenuRow::action(
            tr("Extract Log Errors (ERROR / FATAL)"),
            "",
            MenuAction::Command(Command::ExtractMatchingLines {
                query: r"\b(ERROR|FATAL|CRITICAL|PANIC)\b".to_owned(),
                options: textcraft_search::SearchOptions { mode: textcraft_search::SearchMode::Regex, case_sensitive: false, whole_word: false },
                include_line_numbers: true,
            }),
        ),
        MenuRow::action(
            tr("Extract Log Warnings & Errors"),
            "",
            MenuAction::Command(Command::ExtractMatchingLines {
                query: r"\b(WARN|WARNING|ERROR|FATAL|CRITICAL|PANIC)\b".to_owned(),
                options: textcraft_search::SearchOptions { mode: textcraft_search::SearchMode::Regex, case_sensitive: false, whole_word: false },
                include_line_numbers: true,
            }),
        ),
    ]
}

fn build_view_menu_items(snap: &MenuBarSnapshot<'_>) -> Vec<MenuRow<MenuAction>> {
    let compare_tab_children: Vec<MenuRow<MenuAction>> =
        snap.other_tabs.iter().map(|(tab_id, tab_title)| MenuRow::action(tab_title.clone(), "", MenuAction::CompareWithTab(*tab_id))).collect();

    let mut theme_items = vec![
        MenuRow::Heading(tr("Appearance (Synced with Craft Suite)").to_owned()),
        MenuRow::check(tr("System"), "", snap.active_mode == ModeChoice::System, MenuAction::SetMode(ModeChoice::System)),
        MenuRow::check(tr("Light"), "", snap.active_mode == ModeChoice::Light, MenuAction::SetMode(ModeChoice::Light)),
        MenuRow::check(tr("Dark"), "", snap.active_mode == ModeChoice::Dark, MenuAction::SetMode(ModeChoice::Dark)),
        MenuRow::check(tr("High Contrast"), "", snap.high_contrast, MenuAction::ToggleHighContrast),
        MenuRow::Divider,
        MenuRow::Heading(tr("ArtCraft Suite Themes").to_owned()),
    ];
    for (idx, theme) in builtins().iter().enumerate() {
        theme_items.push(MenuRow::check(theme.name.clone(), "", *snap.active_theme_id == theme.id, MenuAction::PickTheme(idx)));
    }
    theme_items.push(MenuRow::Divider);
    theme_items.push(MenuRow::action(tr("Open Settings…"), "Ctrl+,", MenuAction::OpenSettings));

    let cfg = snap.editor_config;
    vec![
        MenuRow::action(tr("Command &Palette…"), "Ctrl+Shift+P", MenuAction::OpenCommandPalette),
        MenuRow::action(tr("Quick Switch File / Tab…"), "Ctrl+P", MenuAction::OpenQuickSwitcher),
        MenuRow::submenu(
            tr("Workbench Mode"),
            true,
            vec![
                MenuRow::check(
                    tr("Minimal Mode"),
                    "",
                    snap.workbench_tier == WorkbenchTier::Minimal,
                    MenuAction::SetWorkbenchTier(WorkbenchTier::Minimal),
                ),
                MenuRow::check(
                    tr("Standard Mode"),
                    "",
                    snap.workbench_tier == WorkbenchTier::Standard,
                    MenuAction::SetWorkbenchTier(WorkbenchTier::Standard),
                ),
                MenuRow::check(
                    tr("Workspace Mode"),
                    "",
                    snap.workbench_tier == WorkbenchTier::Workspace,
                    MenuAction::SetWorkbenchTier(WorkbenchTier::Workspace),
                ),
            ],
        ),
        MenuRow::action(tr("Customize Toolbar…"), "", MenuAction::OpenToolbarSettings),
        MenuRow::submenu(tr("Appearance & Theme"), true, theme_items),
        MenuRow::Divider,
        MenuRow::Action {
            label: clean_menu_label(tr("Document Outline")),
            shortcut: "Ctrl+Shift+O",
            checked: snap.outline_open,
            enabled: snap.workbench_tier != WorkbenchTier::Minimal,
            value: MenuAction::ToggleOutline,
        },
        MenuRow::Action {
            label: clean_menu_label(tr("Markdown Live Preview")),
            shortcut: if snap.workbench_tier == WorkbenchTier::Minimal { "" } else { "Ctrl+Shift+V" },
            checked: snap.markdown_preview_open,
            enabled: snap.workbench_tier != WorkbenchTier::Minimal,
            value: MenuAction::ToggleMarkdownPreview,
        },
        MenuRow::check(
            tr("Markdown Live WYSIWYG"),
            if snap.workbench_tier == WorkbenchTier::Minimal { "Ctrl+Shift+V" } else { "" },
            snap.markdown_live_open,
            MenuAction::ToggleMarkdownLive,
        ),
        MenuRow::submenu(
            tr("Markdown Style"),
            true,
            vec![
                MenuRow::check(
                    "Antigravity",
                    "",
                    snap.markdown_style == MarkdownStylePreset::Antigravity,
                    MenuAction::SetMarkdownStyle(MarkdownStylePreset::Antigravity),
                ),
                MenuRow::check(
                    "GitHub",
                    "",
                    snap.markdown_style == MarkdownStylePreset::GitHub,
                    MenuAction::SetMarkdownStyle(MarkdownStylePreset::GitHub),
                ),
                MenuRow::check(
                    tr("Minimal Prose"),
                    "",
                    snap.markdown_style == MarkdownStylePreset::MinimalProse,
                    MenuAction::SetMarkdownStyle(MarkdownStylePreset::MinimalProse),
                ),
            ],
        ),
        MenuRow::check(tr("Rainbow CSV Columns"), "", snap.rainbow_csv_enabled, MenuAction::ToggleRainbowCsv),
        MenuRow::Divider,
        MenuRow::check(tr("&Word Wrap"), "", cfg.word_wrap, MenuAction::ToggleWordWrap),
        MenuRow::check(tr("&Line Numbers"), "", cfg.show_gutter, MenuAction::ToggleGutter),
        MenuRow::check(tr("Show &Whitespace"), "", cfg.show_whitespace, MenuAction::ToggleWhitespace),
        MenuRow::check(tr("Insert &Spaces for Tab"), "", cfg.expand_tabs, MenuAction::ToggleExpandTabs),
        MenuRow::Action {
            label: clean_menu_label(tr("Follow Tail (Live Log)")),
            shortcut: "",
            checked: snap.follow_tail,
            enabled: snap.active_has_path,
            value: MenuAction::ToggleFollowTail,
        },
        MenuRow::Divider,
        MenuRow::submenu(
            tr("Split View"),
            snap.workbench_tier != WorkbenchTier::Minimal,
            vec![
                MenuRow::action(tr("Split &Right"), "Ctrl+\\", MenuAction::SplitPane(SplitDirection::Right)),
                MenuRow::action(tr("Split &Down"), "Ctrl+Shift+\\", MenuAction::SplitPane(SplitDirection::Down)),
                MenuRow::action(tr("Split &Left"), "", MenuAction::SplitPane(SplitDirection::Left)),
                MenuRow::action(tr("Split &Up"), "", MenuAction::SplitPane(SplitDirection::Up)),
                MenuRow::Divider,
                MenuRow::check(tr("Sync Scroll Across Panes"), "", snap.sync_scroll, MenuAction::ToggleSyncScroll),
                MenuRow::action_enabled(tr("Focus Next Pane"), "F6", snap.is_split, MenuAction::FocusNextPane),
                MenuRow::action_enabled(tr("Close Active Pane"), "", snap.is_split, MenuAction::CloseActivePane),
                MenuRow::action_enabled(tr("Reset to Single Pane"), "", snap.is_split, MenuAction::ResetSinglePane),
            ],
        ),
        MenuRow::submenu(
            tr("Compare (Diff)"),
            true,
            vec![
                MenuRow::action_enabled(tr("Compare with Disk (Unsaved Changes)"), "", snap.active_has_path, MenuAction::CompareWithDisk),
                MenuRow::submenu(tr("Compare with Tab"), !compare_tab_children.is_empty(), compare_tab_children),
                MenuRow::action_enabled(tr("Compare Split Panes"), "", snap.is_split, MenuAction::CompareSplitPanes),
                MenuRow::Divider,
                MenuRow::action_enabled(tr("Next Diff Hunk"), "F7", snap.diff_open, MenuAction::JumpDiffHunk { forward: true }),
                MenuRow::action_enabled(tr("Previous Diff Hunk"), "Shift+F7", snap.diff_open, MenuAction::JumpDiffHunk { forward: false }),
                MenuRow::action_enabled(tr("Close Diff View"), "Esc", snap.diff_open, MenuAction::CloseDiff),
            ],
        ),
        MenuRow::Divider,
        MenuRow::action(tr("Toggle &Fold at Caret"), "Ctrl+Shift+[", MenuAction::ToggleFoldAtCaret),
        MenuRow::action(tr("Fold All"), "", MenuAction::Command(Command::FoldAll)),
        MenuRow::action(tr("Unfold All"), "", MenuAction::Command(Command::UnfoldAll)),
        MenuRow::Divider,
        MenuRow::action(tr("Zoom &In"), "Ctrl++", MenuAction::ZoomIn),
        MenuRow::action(tr("Zoom &Out"), "Ctrl+-", MenuAction::ZoomOut),
        MenuRow::action(tr("&Reset Zoom"), "Ctrl+0", MenuAction::ZoomReset),
    ]
}

/// Renders TextCraft's unified modern rounded MenuBar centered on `bar_center_y`, invoking `build_items`
/// lazily ONLY when a dropdown menu is actually open (zero per-frame menu allocation while closed).
pub fn show_unified_menu_bar_lazy<T: Clone>(
    ui: &mut Ui,
    title_keys: &[&'static str],
    bar_center_y: f32,
    palette: &EditorPalette,
    build_items: impl FnOnce(usize) -> Vec<MenuRow<T>>,
) -> Option<T> {
    let ctx = ui.ctx().clone();
    let is_sizing = ui.is_sizing_pass();
    let current_pass = ctx.cumulative_pass_nr();
    let mut state =
        if is_sizing { MenuBarOverlayState::default() } else { ctx.data(|d| d.get_temp::<MenuBarOverlayState>(state_id())).unwrap_or_default() };
    let just_opened = current_pass <= state.opened_pass.saturating_add(1);

    let mut trigger_rects = Vec::with_capacity(title_keys.len());
    let mut bar_clicked_idx: Option<usize> = None;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let btn_h = 24.0;
        let font = UiType::proportional(UiType::BODY);
        for (idx, &title_key) in title_keys.iter().enumerate() {
            let label = clean_menu_label(tr(title_key));
            let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.clone(), font.clone(), palette.text_normal));
            let w = (galley.size().x + 20.0).max(46.0);
            let (slot_rect, _) = ui.allocate_exact_size(Vec2::new(w, btn_h), Sense::hover());
            if is_sizing {
                continue;
            }
            let rect = Rect::from_center_size(Pos2::new(slot_rect.center().x, bar_center_y.round()), Vec2::new(w, btn_h));
            let resp = ui.interact(rect, ui.make_persistent_id(("textcraft_menubar_title", idx)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.as_str()));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }

            let is_open = state.open_idx == Some(idx);
            if is_open || resp.hovered() {
                paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, palette.chrome_hover_bg, Stroke::NONE);
            }
            let text_pos = Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
            ui.painter().galley(text_pos, galley, palette.text_normal);

            if resp.clicked() {
                bar_clicked_idx = Some(idx);
            } else if resp.hovered() && state.open_idx.is_some() && !is_open {
                state.open_idx = Some(idx);
                state.opened_pass = current_pass;
                state.open_submenu = None;
                update_temp_state::<MenuBarOverlayState, ()>(&ctx, state_id(), |s| *s = state.clone());
            }
            trigger_rects.push(rect);
        }
    });

    if is_sizing {
        return None;
    }

    if let Some(clicked_idx) = bar_clicked_idx {
        close_active_dropdown(&ctx);
        close_context_menu(&ctx);
        let next = if state.open_idx == Some(clicked_idx) { None } else { Some(clicked_idx) };
        state.open_idx = next;
        state.opened_pass = current_pass;
        state.open_submenu = None;
        update_temp_state::<MenuBarOverlayState, ()>(&ctx, state_id(), |s| *s = state.clone());
    }

    let active_idx = state.open_idx?;
    let &anchor = trigger_rects.get(active_idx)?;
    let items = build_items(active_idx);

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        close_menu_bar(&ctx);
        return None;
    }

    let mut chosen: Option<T> = None;
    let mut open_submenu = state.open_submenu;
    let mut submenu_anchor: Option<(usize, Rect)> = None;

    let screen = ctx.content_rect();
    let card_w = estimate_menu_width(&ctx, &items).clamp(210.0, 320.0);
    let card_h = estimate_menu_height(&items, screen.height());
    let main_pos = compute_rect_popup_pos(anchor, Vec2::new(card_w, card_h), screen, false, false, POPUP_GAP);

    let main_params = MenuCardParams { pos: main_pos, card_w, items: &items, palette, active_submenu: open_submenu };
    let main_out = show_menu_card_inner(&ctx, ("textcraft_menubar_popup", active_idx), &main_params);
    let main_area = main_out.rect;
    if let Some(val) = main_out.chosen {
        chosen = Some(val);
    }
    if let Some(sub_hover) = main_out.hovered_submenu {
        match sub_hover {
            Some((row_idx, row_rect)) => {
                open_submenu = Some(row_idx);
                submenu_anchor = Some((row_idx, row_rect));
            }
            None => {
                open_submenu = None;
            }
        }
    }

    let mut sub_rect: Option<Rect> = None;
    let mut next_anchor_rect = state.submenu_anchor_rect;
    if let Some(sub_idx) = open_submenu
        && let Some(MenuRow::Submenu { children, enabled: true, .. }) = items.get(sub_idx)
        && let Some((_, parent_row_rect)) = submenu_anchor.or_else(|| next_anchor_rect.map(|r| (sub_idx, r)))
    {
        next_anchor_rect = Some(parent_row_rect);
        let sub_w = estimate_menu_width(&ctx, children).clamp(196.0, 320.0);
        let est_sub_h = estimate_menu_height(children, screen.height());
        let sub_pos = compute_submenu_pos(parent_row_rect, main_area, Vec2::new(sub_w, est_sub_h), screen);
        let sub_params = MenuCardParams { pos: sub_pos, card_w: sub_w, items: children, palette, active_submenu: None };
        let sub_out = show_menu_card_inner(&ctx, ("textcraft_menubar_subpopup", active_idx, sub_idx), &sub_params);
        if let Some(val) = sub_out.chosen {
            chosen = Some(val);
        }
        sub_rect = Some(sub_out.rect);
    }

    if chosen.is_some() {
        close_menu_bar(&ctx);
        return chosen;
    }

    update_temp_state::<MenuBarOverlayState, ()>(&ctx, state_id(), |s| {
        s.open_submenu = open_submenu;
        s.submenu_anchor_rect = next_anchor_rect;
    });

    if !just_opened
        && ctx.input(|i| i.pointer.any_pressed())
        && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
    {
        let in_bar = trigger_rects.iter().any(|r| r.contains(pos));
        let in_main = main_area.contains(pos);
        let in_sub = sub_rect.is_some_and(|r| r.contains(pos));
        if !in_bar && !in_main && !in_sub {
            close_menu_bar(&ctx);
        }
    }

    None
}

/// Closes any currently open top MenuBar dropdown card.
pub(crate) fn close_menu_bar(ctx: &egui::Context) {
    update_temp_state::<MenuBarOverlayState, ()>(ctx, state_id(), |s| {
        s.open_idx = None;
        s.open_submenu = None;
    });
}

pub(crate) fn menu_scroll_cap(viewport_height: f32) -> f32 {
    (viewport_height - 32.0).clamp(240.0, 640.0)
}

const ICON_STRIP_HEIGHT: f32 = 34.0;

pub(crate) fn estimate_menu_height<T>(items: &[MenuRow<T>], viewport_height: f32) -> f32 {
    let raw: f32 = items
        .iter()
        .map(|row| match row {
            MenuRow::IconStrip(_) => ICON_STRIP_HEIGHT + 1.0,
            MenuRow::Action { .. } | MenuRow::Submenu { .. } => ROW_HEIGHT + 1.0,
            MenuRow::Heading(_) => HEADING_HEIGHT + 1.0,
            MenuRow::Divider => DIVIDER_HEIGHT + 1.0,
        })
        .sum();
    raw.min(menu_scroll_cap(viewport_height)) + 14.0
}

pub(crate) fn estimate_menu_width<T>(ctx: &egui::Context, items: &[MenuRow<T>]) -> f32 {
    let font = UiType::proportional(UiType::BODY);
    let key_font = UiType::proportional(UiType::CAPTION);
    let mut max_w = 196.0f32;
    ctx.fonts_mut(|fonts| {
        for item in items {
            match item {
                MenuRow::IconStrip(btns) => {
                    max_w = max_w.max(btns.len() as f32 * 34.0 + 18.0);
                }
                MenuRow::Action { label, shortcut, .. } => {
                    let lw = fonts.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE).size().x;
                    let sw = if shortcut.is_empty() {
                        22.0
                    } else {
                        fonts.layout_no_wrap((*shortcut).to_owned(), key_font.clone(), Color32::WHITE).size().x + 28.0
                    };
                    max_w = max_w.max(lw + sw + 34.0);
                }
                MenuRow::Submenu { label, .. } => {
                    let lw = fonts.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE).size().x;
                    max_w = max_w.max(lw + 52.0);
                }
                MenuRow::Heading(title) => {
                    let hw = fonts.layout_no_wrap(title.clone(), key_font.clone(), Color32::WHITE).size().x;
                    max_w = max_w.max(hw + 30.0);
                }
                MenuRow::Divider => {}
            }
        }
    });
    max_w
}

pub(crate) struct MenuCardParams<'a, T> {
    pub(crate) pos: Pos2,
    pub(crate) card_w: f32,
    pub(crate) items: &'a [MenuRow<T>],
    pub(crate) palette: &'a EditorPalette,
    pub(crate) active_submenu: Option<usize>,
}

pub(crate) struct MenuCardOutcome<T> {
    pub(crate) rect: Rect,
    pub(crate) chosen: Option<T>,
    pub(crate) hovered_submenu: Option<Option<(usize, Rect)>>,
}

pub(crate) fn show_menu_card_inner<T: Clone>(
    ctx: &egui::Context,
    area_salt: impl std::hash::Hash + std::fmt::Debug,
    p: &MenuCardParams<'_, T>,
) -> MenuCardOutcome<T> {
    let palette = p.palette;
    let shadow_alpha = if palette.is_dark { 130 } else { 36 };
    let scroll_cap = menu_scroll_cap(ctx.content_rect().height());
    let raw_h: f32 = p
        .items
        .iter()
        .map(|row| match row {
            MenuRow::IconStrip(_) => ICON_STRIP_HEIGHT + 1.0,
            MenuRow::Action { .. } | MenuRow::Submenu { .. } => ROW_HEIGHT + 1.0,
            MenuRow::Heading(_) => HEADING_HEIGHT + 1.0,
            MenuRow::Divider => DIVIDER_HEIGHT + 1.0,
        })
        .sum();
    let needs_scroll = raw_h > scroll_cap;
    let gutter = if needs_scroll { 12.0 } else { 0.0 };
    let mut chosen: Option<T> = None;
    let mut hovered_submenu: Option<Option<(usize, Rect)>> = None;

    let area = Area::new(Id::NULL.with(area_salt)).order(Order::Tooltip).fade_in(false).fixed_pos(p.pos).show(ctx, |ui| {
        let frame = Frame::NONE
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0, palette.card_border))
            .corner_radius(CornerRadius::same(UiRadius::CARD as u8))
            .shadow(Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(shadow_alpha) })
            .inner_margin(Margin::same(6));
        frame.show(ui, |ui| {
            ui.set_width(p.card_w - 12.0);
            if needs_scroll {
                ScrollArea::vertical()
                    .id_salt(("textcraft_menu_card_scroll", p.pos.x.to_bits(), p.pos.y.to_bits()))
                    .min_scrolled_height(scroll_cap)
                    .max_height(scroll_cap)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        render_menu_card_rows(ui, p, gutter, &mut chosen, &mut hovered_submenu);
                    });
            } else {
                render_menu_card_rows(ui, p, 0.0, &mut chosen, &mut hovered_submenu);
            }
        });
    });
    ctx.move_to_top(area.response.layer_id);
    MenuCardOutcome { rect: area.response.rect, chosen, hovered_submenu }
}

fn render_menu_card_rows<T: Clone>(
    ui: &mut Ui,
    p: &MenuCardParams<'_, T>,
    gutter: f32,
    chosen: &mut Option<T>,
    hovered_submenu: &mut Option<Option<(usize, Rect)>>,
) {
    let palette = p.palette;
    ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
    let row_w = (ui.available_width() - gutter).max(140.0);
    for (row_idx, item) in p.items.iter().enumerate() {
        match item {
            MenuRow::IconStrip(btns) => {
                render_menu_icon_strip(ui, row_idx, row_w, btns, palette, chosen, hovered_submenu);
            }
            MenuRow::Heading(title) => {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, HEADING_HEIGHT), Sense::hover());
                ui.painter().text(
                    Pos2::new(rect.min.x + 10.0, rect.center().y + 1.0),
                    Align2::LEFT_CENTER,
                    title,
                    UiType::proportional(UiType::CAPTION),
                    palette.text_muted,
                );
            }
            MenuRow::Divider => {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, DIVIDER_HEIGHT), Sense::hover());
                ui.painter().line_segment(
                    [Pos2::new(rect.min.x + 8.0, rect.center().y), Pos2::new(rect.max.x - 8.0, rect.center().y)],
                    Stroke::new(1.0, palette.card_divider),
                );
            }
            MenuRow::Action { label, shortcut, checked, enabled, value } => {
                let sense = if *enabled { Sense::click() } else { Sense::hover() };
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, ROW_HEIGHT), sense);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, *enabled, *checked, label.as_str()));
                if resp.hovered() {
                    *hovered_submenu = Some(None);
                    if *enabled {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, palette.menu_hover_bg, Stroke::NONE);
                    }
                }
                let ink = if *enabled {
                    palette.text_normal
                } else {
                    Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 110)
                };
                let shortcut_ink = palette.text_muted;
                ui.painter().text(Pos2::new(rect.min.x + 10.0, rect.center().y), Align2::LEFT_CENTER, label, UiType::proportional(UiType::BODY), ink);
                if *checked {
                    paint_checkmark(ui.painter(), Pos2::new(rect.max.x - 16.0, rect.center().y), palette.accent_solid);
                } else if !shortcut.is_empty() {
                    ui.painter().text(
                        Pos2::new(rect.max.x - 10.0, rect.center().y),
                        Align2::RIGHT_CENTER,
                        *shortcut,
                        UiType::proportional(UiType::CAPTION),
                        shortcut_ink,
                    );
                }
                if *enabled && resp.clicked() {
                    *chosen = Some(value.clone());
                }
            }
            MenuRow::Submenu { label, enabled, .. } => {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, ROW_HEIGHT), Sense::hover());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, *enabled, label.as_str()));
                let active = p.active_submenu == Some(row_idx);
                if *enabled && resp.hovered() {
                    *hovered_submenu = Some(Some((row_idx, rect)));
                }
                let highlighted = *enabled && (resp.hovered() || active);
                if highlighted {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, palette.menu_hover_bg, Stroke::NONE);
                }
                let ink = if *enabled {
                    palette.text_normal
                } else {
                    Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 110)
                };
                ui.painter().text(Pos2::new(rect.min.x + 10.0, rect.center().y), Align2::LEFT_CENTER, label, UiType::proportional(UiType::BODY), ink);
                let chev_ink = if highlighted { palette.text_normal } else { palette.text_muted };
                paint_right_chevron(ui.painter(), Pos2::new(rect.max.x - 14.0, rect.center().y), chev_ink);
            }
        }
    }
}

fn render_menu_icon_strip<T: Clone>(
    ui: &mut Ui,
    row_idx: usize,
    row_w: f32,
    btns: &[MenuIconButton<T>],
    palette: &EditorPalette,
    chosen: &mut Option<T>,
    hovered_submenu: &mut Option<Option<(usize, Rect)>>,
) {
    let (strip_rect, _) = ui.allocate_exact_size(Vec2::new(row_w, ICON_STRIP_HEIGHT), Sense::hover());
    if btns.is_empty() {
        return;
    }
    let count = btns.len() as f32;
    let inner = strip_rect.shrink2(Vec2::new(4.0, 2.0));
    let cell_w = (inner.width() / count).max(24.0);
    let btn_w = (cell_w - 3.0).clamp(24.0, 34.0);
    let btn_h = (inner.height() - 2.0).clamp(24.0, 30.0);

    for (idx, btn) in btns.iter().enumerate() {
        let cx = inner.min.x + cell_w * (idx as f32 + 0.5);
        let btn_rect = Rect::from_center_size(Pos2::new(cx, inner.center().y), Vec2::new(btn_w, btn_h));
        let sense = if btn.enabled { Sense::click() } else { Sense::hover() };
        let resp = ui.interact(btn_rect, ui.make_persistent_id(("menu_icon_strip", row_idx, idx)), sense);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, btn.enabled, btn.tooltip));
        if resp.hovered() {
            *hovered_submenu = Some(None);
            if btn.enabled {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                paint_smooth_rounded_rect(ui.painter(), btn_rect, UiRadius::SM, palette.menu_hover_bg, Stroke::NONE);
            }
        }
        let ink = if !btn.enabled {
            Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 110)
        } else if resp.hovered() {
            palette.accent_text
        } else {
            palette.text_normal
        };
        paint_lucide_icon(ui.ctx(), ui.painter(), btn_rect.center(), 15.0, btn.icon, ink);
        show_codex_tooltip_placed(ui, &resp, btn.tooltip, None, TooltipPlacement::Above, palette);
        if btn.enabled && resp.clicked() {
            *chosen = Some(btn.value.clone());
        }
    }
}
