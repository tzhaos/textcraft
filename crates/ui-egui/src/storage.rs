//! Suite theme synchronization (`craft-theme-store`), settings and session paths.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread;

use craft_theme::{
    AppDefaults, AppSizes, ColorToken, ComponentSet, ContrastChoice, ModeChoice, ShapeSeed, Size, ThemeDef, ThemeId, ThemePair, builtins,
};
use craft_theme_store::{SelectionChange, Store, StoreOptions, SuiteDir};
use craft_ui::runtime::env::RootEnv;
use serde::{Deserialize, Serialize};
use textcraft_buffer::LineEnding;
use textcraft_encoding::TextEncoding;
use textcraft_engine::session::{FileStateStore, PreparedSessionWrite, atomic_write_with_backup, load_with_backup_recovery};

use crate::display::{RefreshRateMode, UiScalePref};
use crate::editor_view::{CursorStyle, EditorConfig};
use crate::i18n::LanguagePref;
use crate::shortcuts::KeymapConfig;

const SETTINGS_TOML_FILE: &str = "settings.toml";
const LEGACY_SETTINGS_JSON_FILE: &str = "settings.json";
const SESSION_FILE: &str = "session.json";
const FILE_STATE_FILE: &str = "file_state.json";
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
/// Maximum number of recently opened/saved files retained in settings.
pub const MAX_RECENT_FILES: usize = 15;

/// Default line ending style for newly created untitled documents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DefaultLineEndingPref {
    /// Follow the host operating system (`CRLF` on Windows, `LF` on Unix/macOS).
    #[default]
    System,
    /// Unix line feed (`\n`).
    Lf,
    /// Windows carriage-return + line feed (`\r\n`).
    CrLf,
}

impl DefaultLineEndingPref {
    /// Resolves this preference into a concrete [`LineEnding`].
    #[must_use]
    pub const fn resolve(self) -> LineEnding {
        match self {
            Self::System => {
                #[cfg(windows)]
                {
                    LineEnding::CrLf
                }
                #[cfg(not(windows))]
                {
                    LineEnding::Lf
                }
            }
            Self::Lf => LineEnding::Lf,
            Self::CrLf => LineEnding::CrLf,
        }
    }
}

/// Default text encoding for newly created untitled documents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DefaultEncodingPref {
    #[default]
    Utf8,
    Utf8Bom,
    Gb18030,
    Utf16Le,
}

impl DefaultEncodingPref {
    /// All selectable default encodings in Settings dropdown order.
    pub const ALL: &'static [Self] = &[Self::Utf8, Self::Utf8Bom, Self::Gb18030, Self::Utf16Le];

    /// Resolves this preference into a concrete [`TextEncoding`].
    #[must_use]
    pub const fn resolve(self) -> TextEncoding {
        match self {
            Self::Utf8 => TextEncoding::Utf8,
            Self::Utf8Bom => TextEncoding::Utf8Bom,
            Self::Gb18030 => TextEncoding::Gb18030,
            Self::Utf16Le => TextEncoding::Utf16Le,
        }
    }

    /// Display label matching [`TextEncoding::label`].
    #[must_use]
    pub const fn label(self) -> &'static str {
        self.resolve().label()
    }
}

/// How TextCraft responds when an open file is modified externally on disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalChangePolicy {
    /// Show a non-blocking banner offering Reload or Keep Current.
    #[default]
    Prompt,
    /// Automatically reload unmodified buffers from disk; still prompt for dirty buffers.
    AutoReload,
    /// Ignore external disk change notifications.
    Ignore,
}

/// Non-canvas application behavior preferences persisted in `settings.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppPreferences {
    /// Show the bottom status bar.
    pub show_status_bar: bool,
    /// Default line ending for newly created tabs.
    pub default_line_ending: DefaultLineEndingPref,
    /// Default text encoding for newly created tabs.
    pub default_encoding: DefaultEncodingPref,
    /// Strip trailing spaces/tabs from every line right before saving.
    pub trim_trailing_whitespace_on_save: bool,
    /// Ensure non-empty files end with a trailing newline before saving.
    pub ensure_final_newline_on_save: bool,
    /// Restore previously open tabs & unsaved drafts on startup.
    pub restore_session_on_startup: bool,
    /// When enabled (Notepad++ style), closing a dirty tab or window keeps its unsaved draft
    /// silently in session recovery without showing a Save confirmation prompt.
    pub close_without_prompt_keep_drafts: bool,
    /// Automatically save modified files that already have an on-disk path when the window loses focus.
    pub auto_save_on_focus_loss: bool,
    /// Enable synchronized vertical scrolling across split panes.
    pub sync_scroll: bool,
    /// Allow dragging a tab toward a pane edge to split the workspace.
    pub drag_to_split: bool,
    /// How to handle external on-disk edits to open files.
    pub external_change_policy: ExternalChangePolicy,
    /// Automatically check GitHub Releases for updates in the background on startup.
    pub auto_check_updates: bool,
    /// UI scaling override layered cleanly on top of the OS per-monitor DPI.
    pub ui_scale: UiScalePref,
    /// Adaptive presentation & animation pacing profile (`Adaptive`, `UltraSmooth`, `PowerSaver`).
    pub refresh_rate_mode: RefreshRateMode,
    /// Enable frame-rate-independent smooth kinetic scrolling and line-jump easing.
    pub smooth_scrolling: bool,
    /// Snap text rows, carets, borders, and 1px hairlines to the physical pixel grid at every DPI.
    pub pixel_sharp_rendering: bool,
    /// Allow `Ctrl + Mouse Wheel` to resize the editor font size.
    pub mouse_wheel_zoom: bool,
    /// Allow `Ctrl + Middle Click` inside the editor to reset font size to 14 pt.
    pub middle_click_reset_zoom: bool,
    /// Automatically colorize columns in `.csv` and `.tsv` files using 7 theme-harmonious hues.
    pub rainbow_csv_enabled: bool,
    /// Active progressive capability tier (`Minimal`, `Standard`, or `Workspace`).
    pub workbench_tier: WorkbenchTier,
    /// Last opened folder root in `Workspace` mode (re-used lazily only when in `Workspace` tier).
    pub last_workspace_root: Option<PathBuf>,
    /// Customizable floating/docked icon toolbar preferences.
    pub toolbar: ToolbarConfig,
    /// Visual typography & card rendering preset for Markdown Preview / Live WYSIWYG.
    pub markdown_style: MarkdownStylePreset,
    /// Persisted Markdown Split Preview left-pane ratio in permille (`220..=780`, default `500` = 50/50).
    pub md_split_ratio_permille: u16,
    /// Whether the Live WYSIWYG margin outline sits on the right margin (`false` = left margin).
    pub md_toc_side_right: bool,
    /// Whether the Live WYSIWYG margin outline is collapsed into minimal horizontal lines.
    pub md_toc_collapsed: bool,
    /// Visual Studio-style 4-edge dockable, auto-hide, and floating tool-window layout.
    pub dock: DockLayoutConfig,
    /// Maximum parallel HTTP Range download threads for in-app updates (`1..=8`, default `6`).
    pub update_download_threads: u8,
    /// Whether in-app update checks include GitHub pre-release / release-candidate builds.
    pub update_include_prereleases: bool,
    /// Optional HTTPS download mirror prefix (e.g. `https://gh-proxy.com/`) with SHA-256 verification and automatic direct fallback.
    pub update_mirror_prefix: String,
}

/// Visual rendering style preset for Markdown Preview and Live WYSIWYG.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkdownStylePreset {
    /// Clean, airy editorial aesthetic inspired by Antigravity (default): frameless left-bar alerts,
    /// borderless-column tables, icon-only code cards, frameless display math, and understated typography.
    #[default]
    Antigravity,
    /// GitHub-style documentation rendering (H1/H2 rules, full grid tables, tinted callouts, blue links).
    GitHub,
    /// Minimal distraction-free prose writing aesthetic with understated borders and generous rhythm.
    MinimalProse,
}

/// Built-in dockable tool windows participating in the 4-edge Visual Studio docking system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DockPanelId {
    /// Workspace file browser tree.
    Explorer,
    /// Workspace & document search results panel.
    Search,
    /// Single-file Document Outline (headings / symbols).
    Outline,
    /// Active document Bookmarks navigator.
    Bookmarks,
}

impl DockPanelId {
    /// Complete panel list in canonical default order.
    pub const ALL: &'static [Self] = &[Self::Explorer, Self::Search, Self::Outline, Self::Bookmarks];
}

/// Which workspace edge hosts a docked or auto-hidden tool window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DockEdge {
    Left,
    Right,
    Top,
    Bottom,
}

impl DockEdge {
    /// All four dockable workspace edges.
    pub const ALL: &'static [Self] = &[Self::Left, Self::Right, Self::Top, Self::Bottom];

    /// Returns `true` for Left / Right vertical sidebars.
    #[must_use]
    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/// Visual Studio-style tool window presentation mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockPanelMode {
    /// Pinned open in its dock edge, pushing the editor with a draggable splitter.
    #[default]
    Docked,
    /// Collapsed onto its edge rail; clicking its tab opens an overlay flyout without pushing editor text.
    AutoHide,
    /// Detached draggable & resizable floating tool window over the workspace.
    Floating,
}

/// Persisted placement & sizing state for one dockable tool window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockPanelState {
    pub id: DockPanelId,
    pub edge: DockEdge,
    pub order: u8,
    pub mode: DockPanelMode,
    /// For `Floating` mode: whether the floating window is currently open.
    pub float_open: bool,
    /// Screen-relative floating window rect `[x, y, w, h]` in logical points.
    pub float_rect: [i16; 4],
}

impl Default for DockPanelState {
    fn default() -> Self {
        Self {
            id: DockPanelId::Outline,
            edge: DockEdge::Right,
            order: 0,
            mode: DockPanelMode::Docked,
            float_open: false,
            float_rect: [160, 120, 320, 420],
        }
    }
}

/// Persisted Visual Studio-grade 4-edge docking, auto-hide, and floating layout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockLayoutConfig {
    /// Placement metadata for every dockable tool window.
    pub panels: Vec<DockPanelState>,
    /// Currently expanded docked panel on the Left edge (`None` = collapsed to vertical rail).
    pub active_left: Option<DockPanelId>,
    /// Currently expanded docked panel on the Right edge (`None` = collapsed to vertical rail).
    pub active_right: Option<DockPanelId>,
    /// Currently expanded docked panel on the Top edge (`None` = collapsed to top bar).
    pub active_top: Option<DockPanelId>,
    /// Currently expanded docked panel on the Bottom edge (`None` = collapsed to bottom bar).
    pub active_bottom: Option<DockPanelId>,
    /// Width of the docked Left panel body in logical points.
    pub left_width: u16,
    /// Width of the docked Right panel body in logical points.
    pub right_width: u16,
    /// Height of the docked Top panel body in logical points.
    pub top_height: u16,
    /// Height of the docked Bottom panel body in logical points.
    pub bottom_height: u16,
}

impl Default for DockLayoutConfig {
    fn default() -> Self {
        Self {
            panels: vec![
                DockPanelState {
                    id: DockPanelId::Explorer,
                    edge: DockEdge::Left,
                    order: 0,
                    mode: DockPanelMode::Docked,
                    float_open: false,
                    float_rect: [120, 110, 300, 440],
                },
                DockPanelState {
                    id: DockPanelId::Search,
                    edge: DockEdge::Left,
                    order: 1,
                    mode: DockPanelMode::Docked,
                    float_open: false,
                    float_rect: [150, 140, 340, 420],
                },
                DockPanelState {
                    id: DockPanelId::Outline,
                    edge: DockEdge::Right,
                    order: 0,
                    mode: DockPanelMode::Docked,
                    float_open: false,
                    float_rect: [520, 110, 300, 440],
                },
                DockPanelState {
                    id: DockPanelId::Bookmarks,
                    edge: DockEdge::Right,
                    order: 1,
                    mode: DockPanelMode::Docked,
                    float_open: false,
                    float_rect: [550, 140, 300, 380],
                },
            ],
            active_left: None,
            active_right: None,
            active_top: None,
            active_bottom: None,
            left_width: 244,
            right_width: 248,
            top_height: 180,
            bottom_height: 196,
        }
    }
}

impl DockLayoutConfig {
    /// Ensures all built-in panels exist in `self.panels` (forward-compatible with older `settings.toml`).
    pub fn ensure_all_panels(&mut self) {
        let defaults = Self::default();
        for def in defaults.panels {
            if !self.panels.iter().any(|p| p.id == def.id) {
                self.panels.push(def);
            }
        }
    }

    /// Returns the currently expanded docked panel on `edge`, if any.
    #[must_use]
    pub const fn active_on(&self, edge: DockEdge) -> Option<DockPanelId> {
        match edge {
            DockEdge::Left => self.active_left,
            DockEdge::Right => self.active_right,
            DockEdge::Top => self.active_top,
            DockEdge::Bottom => self.active_bottom,
        }
    }

    /// Mutable slot for the expanded docked panel on `edge`.
    pub fn active_on_mut(&mut self, edge: DockEdge) -> &mut Option<DockPanelId> {
        match edge {
            DockEdge::Left => &mut self.active_left,
            DockEdge::Right => &mut self.active_right,
            DockEdge::Top => &mut self.active_top,
            DockEdge::Bottom => &mut self.active_bottom,
        }
    }

    /// Current pixel extent (`width` for Left/Right, `height` for Top/Bottom) of `edge`.
    #[must_use]
    pub const fn extent_of(&self, edge: DockEdge) -> f32 {
        match edge {
            DockEdge::Left => self.left_width as f32,
            DockEdge::Right => self.right_width as f32,
            DockEdge::Top => self.top_height as f32,
            DockEdge::Bottom => self.bottom_height as f32,
        }
    }

    /// Sets the clamped pixel extent of `edge`.
    pub fn set_extent_of(&mut self, edge: DockEdge, value: f32) {
        match edge {
            DockEdge::Left => self.left_width = value.clamp(160.0, 440.0).round() as u16,
            DockEdge::Right => self.right_width = value.clamp(160.0, 440.0).round() as u16,
            DockEdge::Top => self.top_height = value.clamp(110.0, 360.0).round() as u16,
            DockEdge::Bottom => self.bottom_height = value.clamp(110.0, 360.0).round() as u16,
        }
    }
}

/// Progressive on-demand capability tier controlling loaded subsystems and UI density.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkbenchTier {
    /// Distraction-free single-pane reading, writing, and core tools (0 Outline / 0 Workspace Tree RAM).
    Minimal,
    /// Full power-user text & Markdown workbench (Split View, Outline, Diff, Live Filter, 0 Workspace Tree RAM).
    #[default]
    Standard,
    /// Project / folder workbench lazily mounting the single-level Workspace File Tree on the left.
    Workspace,
}

/// When the customizable floating toolbar is displayed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolbarVisibility {
    /// Show only in Markdown Live WYSIWYG mode, keeping source & plain-text editors unobstructed.
    #[default]
    #[serde(alias = "MarkdownOnly", alias = "Always")]
    LiveOnly,
    /// Hide the floating toolbar completely.
    Hidden,
}

/// Button and icon sizing preset for the customizable toolbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolbarSize {
    Compact,
    #[default]
    Standard,
    Relaxed,
}

impl ToolbarSize {
    /// Logical square button dimension in points.
    #[must_use]
    pub const fn button_px(self) -> f32 {
        match self {
            Self::Compact => 25.0,
            Self::Standard => 29.0,
            Self::Relaxed => 33.0,
        }
    }

    /// Vector icon optical size in points (tuned for Lucide's 24×24 viewBox grid).
    #[must_use]
    pub const fn icon_px(self) -> f32 {
        match self {
            Self::Compact => 14.5,
            Self::Standard => 16.0,
            Self::Relaxed => 17.5,
        }
    }
}

/// Placement mode of the customizable floating toolbar inside the Live WYSIWYG canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolbarPosition {
    /// Horizontal rounded floating pill anchored near the top of the Live WYSIWYG canvas.
    #[serde(alias = "DockedTop")]
    FloatingTop,
    /// Horizontal rounded floating pill anchored near the bottom of the Live WYSIWYG canvas.
    FloatingBottom,
    /// Vertical rounded floating pill anchored along the left edge of the Live WYSIWYG canvas.
    #[default]
    FloatingLeft,
    /// Vertical rounded floating pill anchored along the right edge of the Live WYSIWYG canvas.
    FloatingRight,
}

impl ToolbarPosition {
    /// Returns `true` for vertical side-docked toolbar orientations (`FloatingLeft` / `FloatingRight`).
    #[must_use]
    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::FloatingLeft | Self::FloatingRight)
    }
}

/// Color styling scheme for toolbar icons and active states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolbarColorScheme {
    /// Restrained neutral monochrome icons with Deep Indigo active highlights.
    #[default]
    Monochrome,
    /// Subtle Deep Indigo tinted accent surface & icons.
    AccentTinted,
    /// Low-saturation semantic color hints per functional group (headings, code, alerts, tasks).
    SemanticColor,
}

/// Granular user-customizable settings for the modern icon toolbar (persisted in `settings.toml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolbarConfig {
    pub visibility: ToolbarVisibility,
    pub size: ToolbarSize,
    pub position: ToolbarPosition,
    /// Optional user-dragged normalized anchor (`0..=1000` permille of canvas `[x, y]`).
    /// `None` keeps the toolbar magnetically snapped to `position` (Top, Bottom, Left, or Right).
    pub floating_anchor: Option<[u16; 2]>,
    pub color_scheme: ToolbarColorScheme,
    pub show_history: bool,
    pub show_headings: bool,
    pub show_inline_style: bool,
    pub show_insert_blocks: bool,
    pub show_view_modes: bool,
    pub show_focus_outline: bool,
}

impl Default for ToolbarConfig {
    fn default() -> Self {
        Self {
            visibility: ToolbarVisibility::LiveOnly,
            size: ToolbarSize::Standard,
            position: ToolbarPosition::FloatingLeft,
            floating_anchor: None,
            color_scheme: ToolbarColorScheme::Monochrome,
            show_history: true,
            show_headings: true,
            show_inline_style: true,
            show_insert_blocks: true,
            show_view_modes: true,
            show_focus_outline: true,
        }
    }
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            show_status_bar: true,
            default_line_ending: DefaultLineEndingPref::System,
            default_encoding: DefaultEncodingPref::Utf8,
            trim_trailing_whitespace_on_save: false,
            ensure_final_newline_on_save: false,
            restore_session_on_startup: true,
            close_without_prompt_keep_drafts: false,
            auto_save_on_focus_loss: false,
            sync_scroll: false,
            drag_to_split: true,
            external_change_policy: ExternalChangePolicy::Prompt,
            auto_check_updates: true,
            ui_scale: UiScalePref::Auto,
            refresh_rate_mode: RefreshRateMode::Adaptive,
            smooth_scrolling: true,
            pixel_sharp_rendering: true,
            mouse_wheel_zoom: true,
            middle_click_reset_zoom: true,
            rainbow_csv_enabled: true,
            workbench_tier: WorkbenchTier::Standard,
            last_workspace_root: None,
            toolbar: ToolbarConfig::default(),
            markdown_style: MarkdownStylePreset::Antigravity,
            md_split_ratio_permille: 500,
            md_toc_side_right: false,
            md_toc_collapsed: false,
            dock: DockLayoutConfig::default(),
            update_download_threads: 6,
            update_include_prereleases: false,
            update_mirror_prefix: String::new(),
        }
    }
}

/// Serializable subset of [`EditorConfig`], [`AppPreferences`], typography/theme customization, and recent-files MRU history.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedSettings {
    /// Monospace font size in points.
    pub font_size: f32,
    /// Selected OS monospace font family (`"System Default"` or installed font label).
    pub font_family: String,
    /// Line-height multiplier relative to `font_size`.
    pub line_height_scale: f32,
    /// Optional accent color preset name (`"Theme Default"` keeps the active Suite Theme accent).
    pub accent_preset: String,
    /// UI density preset (`"Compact"` or `"Comfortable"`).
    pub ui_density: String,
    /// UI display language preference (`"system"`, `"en"`, or `"zh"`).
    pub language: String,
    /// Show space and tab markers.
    pub show_whitespace: bool,
    /// Show line-number gutter.
    pub show_gutter: bool,
    /// Display relative line numbers in the gutter.
    pub relative_line_numbers: bool,
    /// Highlight the active cursor line background.
    pub highlight_current_line: bool,
    /// Highlight matching brackets adjacent to the caret.
    pub highlight_matching_brackets: bool,
    /// Highlight other occurrences of the word under the caret or selection.
    pub highlight_word_occurrences: bool,
    /// Render subtle overview marks (bookmarks, search matches, caret) on the scrollbar track.
    pub show_overview_marks: bool,
    /// Render pure-Rust Git gutter diff bars & click-to-peek hunks (`v2.0`).
    pub show_git_gutter: bool,
    /// Render subtle ghost end-of-line Git blame on the active caret line (`v2.0`).
    pub show_git_blame: bool,
    /// Freeze up to 2 enclosing structural scope headers at the top of the editor viewport (`v2.0`).
    pub sticky_scroll: bool,
    /// Show the whisper-thin right-edge Code Minimap (`v2.0`).
    pub show_minimap: bool,
    /// Render vertical indentation guide hairlines.
    pub show_indent_guides: bool,
    /// Optional vertical column ruler (`0` disables).
    pub ruler_column: usize,
    /// Allow scrolling comfortably beyond the last line.
    pub scroll_past_end: bool,
    /// Caret rendering geometry.
    pub cursor_style: CursorStyle,
    /// Caret width in pixels when `cursor_style == CursorStyle::Line`.
    pub cursor_width: f32,
    /// Auto-inherit leading indentation on `Enter`.
    pub auto_indent: bool,
    /// Auto-close matching brackets and quotes.
    pub auto_close_brackets: bool,
    /// Wrap long lines to the editor viewport width.
    pub word_wrap: bool,
    /// Soft-tab width.
    pub tab_width: usize,
    /// Insert spaces on Tab.
    pub expand_tabs: bool,
    /// Large file protection threshold in MiB (`4..=128`).
    pub large_file_threshold_mib: usize,
    /// Non-canvas application behavior preferences.
    pub prefs: AppPreferences,
    /// User-customized global keyboard shortcut overrides.
    pub keymap: KeymapConfig,
    /// Most-recently-used file paths (newest first).
    pub recent_files: Vec<PathBuf>,
}

impl Default for PersistedSettings {
    fn default() -> Self {
        Self {
            font_size: 14.0,
            font_family: String::from("System Default"),
            line_height_scale: 1.48,
            accent_preset: String::from("Deep Indigo"),
            ui_density: String::from("Compact"),
            language: String::from("system"),
            show_whitespace: false,
            show_gutter: true,
            relative_line_numbers: false,
            highlight_current_line: true,
            highlight_matching_brackets: true,
            highlight_word_occurrences: true,
            show_overview_marks: true,
            show_git_gutter: true,
            show_git_blame: false,
            sticky_scroll: true,
            show_minimap: false,
            show_indent_guides: true,
            ruler_column: 0,
            scroll_past_end: true,
            cursor_style: CursorStyle::Line,
            cursor_width: 2.0,
            auto_indent: true,
            auto_close_brackets: true,
            word_wrap: false,
            tab_width: 4,
            expand_tabs: true,
            large_file_threshold_mib: 16,
            prefs: AppPreferences::default(),
            keymap: KeymapConfig::default(),
            recent_files: Vec::new(),
        }
    }
}

impl PersistedSettings {
    /// Combines editor config, app preferences, customization tokens, and recent files into a serializable settings struct.
    #[must_use]
    pub fn from_state(
        c: EditorConfig,
        prefs: AppPreferences,
        font_family: String,
        accent_preset: String,
        ui_density: Size,
        language: LanguagePref,
        recent_files: Vec<PathBuf>,
    ) -> Self {
        Self {
            font_size: c.font_size,
            font_family,
            line_height_scale: c.line_height_scale,
            accent_preset,
            ui_density: match ui_density {
                Size::Compact => String::from("Compact"),
                Size::Comfortable => String::from("Comfortable"),
            },
            language: language.as_code().to_owned(),
            show_whitespace: c.show_whitespace,
            show_gutter: c.show_gutter,
            relative_line_numbers: c.relative_line_numbers,
            highlight_current_line: c.highlight_current_line,
            highlight_matching_brackets: c.highlight_matching_brackets,
            highlight_word_occurrences: c.highlight_word_occurrences,
            show_overview_marks: c.show_overview_marks,
            show_git_gutter: c.show_git_gutter,
            show_git_blame: c.show_git_blame,
            sticky_scroll: c.sticky_scroll,
            show_minimap: c.show_minimap,
            show_indent_guides: c.show_indent_guides,
            ruler_column: c.ruler_column,
            scroll_past_end: c.scroll_past_end,
            cursor_style: c.cursor_style,
            cursor_width: c.cursor_width,
            auto_indent: c.auto_indent,
            auto_close_brackets: c.auto_close_brackets,
            word_wrap: c.word_wrap,
            tab_width: c.tab_width,
            expand_tabs: c.expand_tabs,
            large_file_threshold_mib: c.large_file_threshold_mib.clamp(4, 128),
            prefs,
            keymap: KeymapConfig::default(),
            recent_files,
        }
    }

    /// Attaches a custom [`KeymapConfig`] to this serialized settings snapshot.
    #[must_use]
    pub fn with_keymap(mut self, keymap: KeymapConfig) -> Self {
        self.keymap = keymap;
        self
    }

    /// Converts persisted fields into a sanitized [`EditorConfig`].
    #[must_use]
    pub fn to_editor_config(&self) -> EditorConfig {
        EditorConfig {
            font_size: self.font_size.clamp(10.0, 48.0),
            line_height_scale: self.line_height_scale.clamp(1.15, 2.2),
            font_revision: 0,
            show_whitespace: self.show_whitespace,
            show_gutter: self.show_gutter,
            relative_line_numbers: self.relative_line_numbers,
            highlight_current_line: self.highlight_current_line,
            highlight_matching_brackets: self.highlight_matching_brackets,
            highlight_word_occurrences: self.highlight_word_occurrences,
            show_overview_marks: self.show_overview_marks,
            show_git_gutter: self.show_git_gutter,
            show_git_blame: self.show_git_blame,
            sticky_scroll: self.sticky_scroll,
            show_minimap: self.show_minimap,
            show_indent_guides: self.show_indent_guides,
            ruler_column: if self.ruler_column == 0 { 0 } else { self.ruler_column.clamp(40, 200) },
            scroll_past_end: self.scroll_past_end,
            cursor_style: self.cursor_style,
            cursor_width: self.cursor_width.clamp(1.0, 4.0),
            auto_indent: self.auto_indent,
            auto_close_brackets: self.auto_close_brackets,
            word_wrap: self.word_wrap,
            tab_width: self.tab_width.clamp(1, 16),
            expand_tabs: self.expand_tabs,
            large_file_threshold_mib: self.large_file_threshold_mib.clamp(4, 128),
            smooth_scrolling: self.prefs.smooth_scrolling,
            pixel_sharp_rendering: self.prefs.pixel_sharp_rendering,
            refresh_rate_mode: self.prefs.refresh_rate_mode,
        }
    }

    /// Resolves persisted UI density string into [`craft_theme::Size`].
    #[must_use]
    pub fn density(&self) -> Size {
        if self.ui_density.eq_ignore_ascii_case("comfortable") { Size::Comfortable } else { Size::Compact }
    }

    /// Resolves persisted UI language string into [`LanguagePref`].
    #[must_use]
    pub fn language_pref(&self) -> LanguagePref {
        LanguagePref::from_code(&self.language)
    }
}

/// Resolves TextCraft's per-user configuration directory (`<config_dir>/TextCraft`).
#[must_use]
pub fn app_config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|base| base.join("TextCraft"))
}

/// Returns the default path for TextCraft's crash-recovery session skeleton (`session.json`).
#[must_use]
pub fn default_session_path() -> Option<PathBuf> {
    app_config_dir().map(|dir| dir.join(SESSION_FILE))
}

/// Returns the default path for TextCraft's human-readable TOML settings file (`settings.toml`).
#[must_use]
pub fn default_settings_path() -> Option<PathBuf> {
    app_config_dir().map(|dir| dir.join(SETTINGS_TOML_FILE))
}

/// Returns the default path for TextCraft's bounded LRU per-file state store (`file_state.json`).
#[must_use]
pub fn default_file_state_path() -> Option<PathBuf> {
    app_config_dir().map(|dir| dir.join(FILE_STATE_FILE))
}

/// Returns the default path for TextCraft's persisted last recorded macro.
#[must_use]
pub fn default_macro_path() -> Option<PathBuf> {
    app_config_dir().map(|dir| dir.join("last_macro.json"))
}

/// Loads persisted settings (`settings.toml`, transparently migrating legacy `settings.json`,
/// with automatic `.bak` self-healing recovery) and returns `(settings, recovered_from_backup)`.
#[must_use]
pub fn load_persisted_settings_with_recovery(path: &Path) -> (PersistedSettings, bool) {
    let parse_any = |bytes: &[u8]| -> Result<PersistedSettings, String> {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        if let Ok(parsed) = toml::from_str::<PersistedSettings>(text) {
            return Ok(parsed);
        }
        serde_json::from_slice::<PersistedSettings>(bytes).map_err(|e| e.to_string())
    };

    if let Some(outcome) = load_with_backup_recovery(path, MAX_SETTINGS_BYTES, parse_any) {
        return (outcome.value, outcome.recovered_from_backup);
    }

    // Transparent one-time migration from legacy `settings.json` when `settings.toml` does not exist yet.
    if path.extension().and_then(|e| e.to_str()) == Some("toml")
        && let Some(parent) = path.parent()
    {
        let legacy = parent.join(LEGACY_SETTINGS_JSON_FILE);
        if let Some(outcome) = load_with_backup_recovery(&legacy, MAX_SETTINGS_BYTES, |bytes| {
            serde_json::from_slice::<PersistedSettings>(bytes).map_err(|e| e.to_string())
        }) {
            let _ = save_persisted_settings(path, &outcome.value);
            return (outcome.value, outcome.recovered_from_backup);
        }
    }

    (PersistedSettings::default(), false)
}

/// Loads persisted settings if present and valid, falling back to defaults.
#[must_use]
pub fn load_persisted_settings(path: &Path) -> PersistedSettings {
    load_persisted_settings_with_recovery(path).0
}

/// Atomically persists settings (`TOML` for `.toml` paths, `JSON` for `.json` paths) with `.bak` rotation.
pub fn save_persisted_settings(path: &Path, persisted: &PersistedSettings) -> std::io::Result<()> {
    let bytes = if path.extension().and_then(|e| e.to_str()) == Some("json") {
        serde_json::to_vec_pretty(persisted).map_err(std::io::Error::other)?
    } else {
        toml::to_string_pretty(persisted).map_err(std::io::Error::other)?.into_bytes()
    };
    atomic_write_with_backup(path, &bytes)
}

enum PersistCommand {
    Settings { path: PathBuf, snapshot: Box<PersistedSettings> },
    Session { path: PathBuf, prepared: Box<PreparedSessionWrite> },
    FileStates { path: PathBuf, store: Box<FileStateStore> },
    Flush(Sender<()>),
}

/// Dedicated background write-coalescing persistence actor.
///
/// Keeps all TOML/JSON serialization, `.bak` rotation, and streaming `drafts/*.draft` writes
/// completely off the UI thread so 15-second crash-recovery snapshots cost `< 0.2 ms` on the UI thread.
pub struct AsyncPersistenceActor {
    tx: Option<Sender<PersistCommand>>,
}

impl Default for AsyncPersistenceActor {
    fn default() -> Self {
        Self::new()
    }
}

impl AsyncPersistenceActor {
    /// Spawns the background write-coalescing persistence thread.
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<PersistCommand>();
        let spawned = thread::Builder::new().name(String::from("textcraft-persist")).spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut latest_settings: Option<(PathBuf, Box<PersistedSettings>)> = None;
                let mut latest_session: Option<(PathBuf, Box<PreparedSessionWrite>)> = None;
                let mut latest_states: Option<(PathBuf, Box<FileStateStore>)> = None;
                let mut flush_waiters: Vec<Sender<()>> = Vec::new();

                let mut absorb = |cmd: PersistCommand| match cmd {
                    PersistCommand::Settings { path, snapshot } => latest_settings = Some((path, snapshot)),
                    PersistCommand::Session { path, prepared } => latest_session = Some((path, prepared)),
                    PersistCommand::FileStates { path, store } => latest_states = Some((path, store)),
                    PersistCommand::Flush(ack) => flush_waiters.push(ack),
                };

                absorb(first);
                while let Ok(next) = rx.try_recv() {
                    absorb(next);
                }

                if let Some((path, snapshot)) = latest_settings {
                    let _ = save_persisted_settings(&path, &snapshot);
                }
                if let Some((path, prepared)) = latest_session {
                    let _ = prepared.write_to_disk(&path);
                }
                if let Some((path, store)) = latest_states {
                    let _ = store.save_atomic(&path);
                }
                for ack in flush_waiters {
                    let _ = ack.send(());
                }
            }
        });
        Self { tx: spawned.ok().map(|_| tx) }
    }

    /// Enqueues a non-blocking settings write (coalesced with any newer settings updates).
    pub fn enqueue_settings(&self, path: PathBuf, snapshot: PersistedSettings) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(PersistCommand::Settings { path, snapshot: Box::new(snapshot) });
        } else {
            let _ = save_persisted_settings(&path, &snapshot);
        }
    }

    /// Enqueues a non-blocking v2 session + streaming `.draft` write (coalesced cleanly).
    pub fn enqueue_session(&self, path: PathBuf, prepared: PreparedSessionWrite) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(PersistCommand::Session { path, prepared: Box::new(prepared) });
        } else {
            let _ = prepared.write_to_disk(&path);
        }
    }

    /// Enqueues a non-blocking `file_state.json` write.
    pub fn enqueue_file_states(&self, path: PathBuf, store: FileStateStore) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(PersistCommand::FileStates { path, store: Box::new(store) });
        } else {
            let _ = store.save_atomic(&path);
        }
    }

    /// Blocks briefly until all previously enqueued writes have durably committed (called on exit).
    pub fn flush_blocking(&self) {
        if let Some(tx) = &self.tx {
            let (ack_tx, ack_rx) = mpsc::channel();
            if tx.send(PersistCommand::Flush(ack_tx)).is_ok() {
                let _ = ack_rx.recv_timeout(std::time::Duration::from_secs(3));
            }
        }
    }
}

/// Pushes `path` to the front of `recent` (deduplicated, bounded to [`MAX_RECENT_FILES`]).
pub fn record_recent_file(recent: &mut Vec<PathBuf>, path: PathBuf) {
    recent.retain(|p| p != &path);
    recent.insert(0, path);
    recent.truncate(MAX_RECENT_FILES);
}

const TEXTCRAFT_SIZES_JSON: &[u8] = br#"{
    "all": {
        "radius.button": 8.0,
        "radius.control": 8.0,
        "radius.pill": 7.0,
        "radius.surface": 10.0,
        "size.bar.title": 34.0,
        "size.bar.tab": 32.0,
        "size.bar.status": 32.0,
        "size.button": 26.0,
        "size.row.text": 20.0,
        "space.pad.chip": 3.0,
        "space.pad.control": 10.0,
        "space.gap.section": 12.0,
        "typography.caption.size": 12.0,
        "typography.caption.line_height": 17.0,
        "typography.label.size": 13.0,
        "typography.label.line_height": 18.0,
        "typography.body.size": 13.5,
        "typography.body.line_height": 20.0,
        "typography.body_strong.size": 13.5,
        "typography.body_strong.line_height": 20.0,
        "typography.title.size": 16.0,
        "typography.title.line_height": 22.0,
        "typography.heading.size": 22.0,
        "typography.heading.line_height": 30.0
    }
}"#;

/// TextCraft size overrides: generous 8px rounded-rectangle geometry and horizontal breathing room
/// across buttons, dropdowns, chips, and controls, plus a roomy 30px status bar.
#[must_use]
pub fn textcraft_app_sizes() -> Arc<AppSizes> {
    Arc::new(AppSizes::parse_or_default(TEXTCRAFT_SIZES_JSON))
}

/// Applies `theme_id` (or `theme_def`) onto `env` while normalizing button corners to TextCraft's
/// uniform 8px rounded-rectangle shape so every button, menu title, and control shares one geometry.
fn apply_rounded_theme(env: &mut RootEnv, theme_id: &ThemeId) {
    let all = builtins();
    let base = all.iter().find(|t| t.id == *theme_id).or_else(|| all.iter().find(|t| t.id.as_str() == "craft.pro")).unwrap_or(&all[0]);
    let mut customized = base.clone();
    let mut shape = customized.shape.unwrap_or(ShapeSeed {
        radius: None,
        radius_offset: None,
        button_radius: None,
        edge: None,
        knob: None,
        wells: None,
        grip: None,
        locator: None,
    });
    shape.button_radius = Some(8.0);
    customized.shape = Some(shape);
    for pins in [&mut customized.pins.light, &mut customized.pins.dark] {
        pins.refs.insert(ColorToken::LineOutline, ColorToken::LineBorder);
        pins.refs.insert(ColorToken::LineControlEdge, ColorToken::LineBorder);
        pins.refs.insert(ColorToken::LineKnobEdge, ColorToken::LineBorder);
    }
    *env = env.clone().library_theme(Arc::new(customized));
}

/// Bridges TextCraft's [`RootEnv`] with ArtCraft's shared `ArtCraft/themes/selection.json`.
pub struct SuiteThemeBridge {
    store: Store,
    defaults: AppDefaults,
    last_revision: u64,
}

impl SuiteThemeBridge {
    /// Opens the shared ArtCraft suite theme store (or an in-memory fallback when isolated).
    #[must_use]
    pub fn open(isolated: bool) -> Self {
        let dir = if isolated { SuiteDir::memory() } else { SuiteDir::resolve(false) };
        let mut store = Store::open(&dir, StoreOptions::new(format!("textcraft {}", env!("CARGO_PKG_VERSION"))));
        let _ = store.load_selection();
        let default_theme = ThemeId::parse("craft.pro").unwrap_or_else(|_| ThemeId::suite_default());
        let defaults = AppDefaults {
            theme: ThemePair::same(default_theme),
            mode: ModeChoice::Dark,
            size: Size::Compact,
            sizes: Default::default(),
            set: ComponentSet::Productivity,
        };
        let last_revision = store.accepted().revision;
        Self { store, defaults, last_revision }
    }

    /// Applies the currently accepted suite selection onto `env`.
    pub fn apply_to_env(&self, env: &mut RootEnv) {
        let shown = self.store.accepted().suite.with_defaults(&self.defaults);
        env.mode = shown.mode;
        env.contrast = shown.contrast;
        env.density = shown.size;
        let theme_id = match shown.mode {
            ModeChoice::Light => shown.theme.light,
            ModeChoice::Dark | ModeChoice::System => shown.theme.dark,
        };
        apply_rounded_theme(env, &theme_id);
    }

    /// Checks `selection.json` for changes made by other Craft apps; applies them if revision advanced.
    pub fn sync_from_suite(&mut self, env: &mut RootEnv) -> bool {
        let _ = self.store.load_selection();
        let rev = self.store.accepted().revision;
        if rev != self.last_revision {
            self.last_revision = rev;
            self.apply_to_env(env);
            true
        } else {
            false
        }
    }

    /// Publishes a user theme choice to the shared suite store.
    pub fn pick_theme(&mut self, theme: &ThemeDef, env: &mut RootEnv) {
        apply_rounded_theme(env, &theme.id);
        let base = self.store.accepted().clone();
        if let Ok(accepted) = self.store.update(&base, SelectionChange::pick_theme(theme)) {
            self.last_revision = accepted.revision;
        }
    }

    /// Publishes a light/dark/system mode choice to the shared suite store.
    pub fn set_mode(&mut self, mode: ModeChoice, env: &mut RootEnv) {
        env.mode = mode;
        let base = self.store.accepted().clone();
        if let Ok(accepted) = self.store.update(&base, SelectionChange::mode(mode)) {
            self.last_revision = accepted.revision;
        }
    }

    /// Publishes a standard/high contrast choice to the shared suite store.
    pub fn set_contrast(&mut self, contrast: ContrastChoice, env: &mut RootEnv) {
        env.contrast = contrast;
        let base = self.store.accepted().clone();
        if let Ok(accepted) = self.store.update(&base, SelectionChange::contrast(contrast)) {
            self.last_revision = accepted.revision;
        }
    }
}

#[cfg(test)]
mod tests {
    use craft_theme::AppSizes;

    use super::TEXTCRAFT_SIZES_JSON;

    #[test]
    fn textcraft_app_sizes_json_is_valid() {
        let parsed = AppSizes::parse(TEXTCRAFT_SIZES_JSON);
        assert!(parsed.is_ok(), "invalid TextCraft AppSizes JSON: {parsed:?}");
    }
}
