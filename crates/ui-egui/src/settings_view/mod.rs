//! First-class Settings tab (`Ctrl+,`) featuring a modern grouped-card macOS/ArtCraft layout:
//! searchable 5-section left navigation sidebar with monochrome vector icons, bold page headings,
//! 12px grouped rounded cards, and unified 28px smooth-corner micro-controls (`NumericStepper`,
//! `SegmentedControl`, `AccentSwatchPicker`, `SoftSwitch`, and `SelectDropdown`).

mod controls;
mod sections_appearance;
mod sections_editor;
mod sections_system;

use self::sections_appearance::{render_appearance_cards, render_toolbar_cards};
use self::sections_editor::render_editor_cards;
use self::sections_system::{render_files_cards, render_shortcuts_cards, render_system_cards, render_workspace_cards};

use craft_theme::{ContrastChoice, ModeChoice, Rgba, Size, ThemeId};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::text::TextField;
use egui::{Align, Align2, Color32, CursorIcon, FontId, Layout, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, Vec2};
use textcraft_engine::DocumentId;
use textcraft_engine::shell_integration::ShellIntegrationStatus;

use crate::display::{DisplaySnapshot, RefreshRateMode, UiScalePref, hairline_stroke_width, snap_to_pixel, snap_to_pixel_center};
use crate::editor_view::{CursorStyle, EditorConfig};
use crate::i18n::{LanguagePref, tr};
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::{EditorPalette, blend_rgb};
use crate::shortcuts::{KeyBinding, KeymapConfig, ShortcutId};
use crate::storage::{
    AppPreferences, DefaultEncodingPref, DefaultLineEndingPref, ExternalChangePolicy, MarkdownStylePreset, ToolbarConfig, WorkbenchTier,
};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// Reserved virtual [`DocumentId`] representing the built-in Settings tab inside any tab strip.
pub const SETTINGS_DOC_ID: DocumentId = DocumentId(u64::MAX);

const SIDEBAR_WIDTH: f32 = 228.0;
const CONTENT_MAX_WIDTH: f32 = 740.0;
const NAV_ITEM_HEIGHT: f32 = 34.0;
pub(super) const CARD_RADIUS: u8 = 12;
pub(super) const CONTROL_HEIGHT: f32 = 28.0;
const SETTINGS_SEARCH_KEY: &str = "textcraft_settings_search_query";
pub(super) const SETTINGS_RESET_ARMED_KEY: &str = "textcraft_settings_reset_armed";
pub(super) const SETTINGS_RECORDING_SHORTCUT_KEY: &str = "textcraft_settings_recording_shortcut";

/// Returns `true` when the Settings -> Shortcuts editor is actively recording a keybinding,
/// so the global shortcut handler yields the pressed key combo to the recorder.
#[must_use]
pub fn is_recording_shortcut(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Option<ShortcutId>>(egui::Id::NULL.with(SETTINGS_RECORDING_SHORTCUT_KEY)).flatten()).is_some()
}

/// Curated restrained accent presets: default `Deep Indigo` (`#2B458F`),
/// followed by monochrome and low-saturation architectural tones.
pub const ACCENT_PRESETS: &[(&str, Option<[u8; 3]>)] = &[
    ("Deep Indigo", Some([0x2B, 0x45, 0x8F])),
    ("Monochrome", None),
    ("Slate", Some([0x4B, 0x55, 0x63])),
    ("Stationery Teal", Some([0x0F, 0x76, 0x6E])),
    ("Sage", Some([0x2D, 0x7A, 0x56])),
    ("Terracotta", Some([0xC2, 0x59, 0x2B])),
    ("Rose", Some([0xB8, 0x3B, 0x5E])),
];

/// Resolves an accent preset label into an optional raw sRGB override (`None` = Monochrome).
#[must_use]
pub fn accent_rgb_for_preset(name: &str) -> Option<[u8; 3]> {
    if name == "Indigo" {
        return Some([0x2B, 0x45, 0x8F]);
    }
    ACCENT_PRESETS.iter().find(|(label, _)| *label == name).and_then(|(_, rgb)| *rgb)
}

/// Resolves an accent preset label into an optional `craft_theme::Rgba` seed.
#[must_use]
pub fn accent_rgba_for_preset(name: &str) -> Option<Rgba> {
    accent_rgb_for_preset(name).map(|[r, g, b]| Rgba::rgb(r, g, b))
}

/// Top-level category displayed in the Settings left navigation sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsSection {
    /// Theme, color mode, accent color, density, contrast, and status bar.
    #[default]
    Appearance,
    /// Typography, guides, cursor geometry, indentation, and smart typing.
    Editor,
    /// Customizable floating/docked icon toolbar visibility, sizing, placement, colors, and groups.
    Toolbar,
    /// New file defaults, save hygiene, session recovery, and recent history.
    Files,
    /// Split panes, drag-to-split gestures, large-file threshold, and external reload policy.
    Workspace,
    /// Interactive customizable keyboard shortcut bindings with conflict detection.
    Shortcuts,
    /// Windows Explorer integration, in-app updates, and full reset.
    System,
}

impl SettingsSection {
    fn title(self) -> &'static str {
        match self {
            Self::Appearance => tr("Appearance"),
            Self::Editor => tr("Editor"),
            Self::Toolbar => tr("Toolbar"),
            Self::Files => tr("Files & Saving"),
            Self::Workspace => tr("Workspace"),
            Self::Shortcuts => tr("Shortcuts"),
            Self::System => tr("System & Updates"),
        }
    }
}

/// Snapshot of live workbench settings displayed inside the Settings tab.
#[derive(Clone, Debug)]
pub struct SettingsSnapshot {
    /// Currently selected Settings sidebar category.
    pub active_section: SettingsSection,
    /// Active UI language preference (`System` / `En` / `Zh`).
    pub language: LanguagePref,
    /// Active ArtCraft suite theme ID.
    pub theme_id: ThemeId,
    /// Active appearance mode (`System` / `Light` / `Dark`).
    pub mode: ModeChoice,
    /// Active contrast mode (`Standard` / `High`).
    pub contrast: ContrastChoice,
    /// Active accent color override preset name (`"Theme Default"` or preset label).
    pub accent_preset: String,
    /// Active UI density preset (`Compact` / `Comfortable`).
    pub density: Size,
    /// Selected OS monospace font family label (`"System Default"` or installed font label).
    pub font_family: String,
    /// Editor visual, typography, cursor, and editing settings.
    pub editor: EditorConfig,
    /// Non-canvas application behavior preferences.
    pub prefs: AppPreferences,
    /// Live display DPI and refresh-rate telemetry for the hosting monitor.
    pub display: DisplaySnapshot,
    /// Active customizable keyboard shortcuts table.
    pub keymap: KeymapConfig,
    /// Number of entries currently stored in recent-files history.
    pub recent_files_count: usize,
    /// Current Windows Explorer right-click menu registration state.
    pub shell_status: ShellIntegrationStatus,
    /// Optional status feedback from the last register/unregister action.
    pub shell_feedback: Option<String>,
}

/// Immediate setting mutation emitted by [`show_settings_view`].
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsAction {
    SelectSection(SettingsSection),
    SetLanguage(LanguagePref),
    SetMode(ModeChoice),
    SetHighContrast(bool),
    PickTheme(usize),
    SetAccentPreset(String),
    SetDensity(Size),
    SetShowStatusBar(bool),
    SetUiScale(UiScalePref),
    SetRefreshRateMode(RefreshRateMode),
    SetSmoothScrolling(bool),
    SetPixelSharpRendering(bool),
    SetFontFamily(String),
    SetFontSize(f32),
    SetLineHeight(f32),
    SetMouseWheelZoom(bool),
    SetMiddleClickResetZoom(bool),
    SetWordWrap(bool),
    SetShowGutter(bool),
    SetRelativeLineNumbers(bool),
    SetHighlightCurrentLine(bool),
    SetHighlightMatchingBrackets(bool),
    SetHighlightWordOccurrences(bool),
    SetShowOverviewMarks(bool),
    SetShowIndentGuides(bool),
    SetShowWhitespace(bool),
    SetRulerColumn(usize),
    SetScrollPastEnd(bool),
    SetCursorStyle(CursorStyle),
    SetCursorWidth(f32),
    SetAutoIndent(bool),
    SetAutoCloseBrackets(bool),
    SetExpandTabs(bool),
    SetTabWidth(usize),
    SetDefaultLineEnding(DefaultLineEndingPref),
    SetDefaultEncoding(DefaultEncodingPref),
    SetTrimTrailingWhitespaceOnSave(bool),
    SetEnsureFinalNewlineOnSave(bool),
    SetRestoreSessionOnStartup(bool),
    SetCloseWithoutPromptKeepDrafts(bool),
    SetAutoSaveOnFocusLoss(bool),
    ClearRecentFiles,
    SetSyncScroll(bool),
    SetDragToSplit(bool),
    SetLargeFileThresholdMib(usize),
    SetExternalChangePolicy(ExternalChangePolicy),
    SetWorkbenchTier(WorkbenchTier),
    SetToolbarConfig(ToolbarConfig),
    SetMarkdownStyle(MarkdownStylePreset),
    SetShortcut(ShortcutId, KeyBinding),
    ResetShortcut(ShortcutId),
    ResetAllShortcuts,
    RegisterShellContextMenu,
    UnregisterShellContextMenu,
    SetAutoCheckUpdates(bool),
    SetUpdateDownloadThreads(u8),
    SetUpdateIncludePrereleases(bool),
    SetUpdateMirrorPrefix(String),
    CheckForUpdatesNow,
    ResetAllSettings,
}

/// Renders the grouped-card two-column Settings tab inside a pane body rect.
pub fn show_settings_view(ui: &mut Ui, snap: &SettingsSnapshot, palette: &EditorPalette) -> Vec<SettingsAction> {
    if ui.is_sizing_pass() {
        let _ = ui.allocate_space(ui.available_size());
        return Vec::new();
    }

    let rect = ui.available_rect_before_wrap();
    let page_bg = if palette.is_dark { palette.editor_bg } else { blend_rgb(palette.editor_bg, palette.chrome_bg, 0.35) };
    let sidebar_bg = if palette.is_dark { palette.gutter_bg } else { blend_rgb(palette.chrome_bg, palette.editor_bg, 0.45) };
    ui.painter().rect_filled(rect, 0.0, page_bg);

    let search_id = egui::Id::NULL.with(SETTINGS_SEARCH_KEY);
    let mut query = ui.ctx().data(|d| d.get_temp::<String>(search_id)).unwrap_or_default();
    let mut active_section = snap.active_section;

    let sidebar_w = SIDEBAR_WIDTH.min((rect.width() * 0.30).max(176.0));
    let sidebar_rect = Rect::from_min_max(rect.min, Pos2::new(rect.min.x + sidebar_w, rect.max.y));
    let content_rect = Rect::from_min_max(Pos2::new(sidebar_rect.max.x, rect.min.y), rect.max);

    let ppp = ui.ctx().pixels_per_point();
    let div_x = snap_to_pixel_center(sidebar_rect.max.x, ppp);
    ui.painter().rect_filled(sidebar_rect, 0.0, sidebar_bg);
    ui.painter().line_segment(
        [Pos2::new(div_x, sidebar_rect.min.y), Pos2::new(div_x, sidebar_rect.max.y)],
        Stroke::new(hairline_stroke_width(ppp), palette.gutter_divider),
    );

    render_sidebar(ui, sidebar_rect, &mut active_section, &mut query, palette);
    ui.ctx().data_mut(|d| d.insert_temp(search_id, query.clone()));

    let mut actions = Vec::new();
    if active_section != snap.active_section {
        actions.push(SettingsAction::SelectSection(active_section));
    }

    let filter = query.trim().to_lowercase();
    let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
    ScrollArea::vertical().id_salt("textcraft_settings_tab_scroll").auto_shrink([false, false]).show(&mut content_ui, |ui| {
        ui.add_space(28.0);
        ui.horizontal(|ui| {
            let avail = ui.available_width();
            let col_w = CONTENT_MAX_WIDTH.min((avail - 64.0).max(340.0));
            let side_pad = ((avail - col_w) * 0.5).max(32.0);
            ui.add_space(side_pad);
            ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                if !filter.is_empty() {
                    render_page_title(ui, tr("Search Results"), palette);
                    render_appearance_cards(ui, snap, &filter, palette, &mut actions);
                    render_editor_cards(ui, snap, &filter, palette, &mut actions);
                    render_toolbar_cards(ui, snap, &filter, palette, &mut actions);
                    render_files_cards(ui, snap, &filter, palette, &mut actions);
                    render_workspace_cards(ui, snap, &filter, palette, &mut actions);
                    render_shortcuts_cards(ui, snap, &filter, palette, &mut actions);
                    render_system_cards(ui, snap, &filter, palette, &mut actions);
                } else {
                    render_page_title(ui, active_section.title(), palette);
                    match active_section {
                        SettingsSection::Appearance => render_appearance_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Editor => render_editor_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Toolbar => render_toolbar_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Files => render_files_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Workspace => render_workspace_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Shortcuts => render_shortcuts_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::System => render_system_cards(ui, snap, "", palette, &mut actions),
                    }
                }
            });
        });
        ui.add_space(36.0);
    });

    actions
}

const SIDEBAR_INSET_X: f32 = 10.0;
const NAV_ICON_BOX: f32 = 12.0;

fn render_sidebar(ui: &mut Ui, sidebar_rect: Rect, active: &mut SettingsSection, query: &mut String, palette: &EditorPalette) {
    let inner = sidebar_rect.shrink2(Vec2::new(14.0, 18.0));
    let mut side_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    side_ui.vertical(|ui| {
        let (title_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
        ui.painter().text(
            Pos2::new(title_rect.min.x + SIDEBAR_INSET_X, title_rect.center().y),
            Align2::LEFT_CENTER,
            tr("Settings"),
            UiType::proportional(UiType::SIDEBAR_TITLE),
            palette.text_normal,
        );
        ui.add_space(10.0);

        let _ =
            TextField::search("Search settings", Bind::bound(query)).id_salt("settings_search_input").placeholder(tr("Search settings…")).show(ui);
        ui.add_space(16.0);

        render_nav_group_label(ui, tr("General"), palette);
        render_nav_item(ui, SettingsSection::Appearance, active, palette);
        render_nav_item(ui, SettingsSection::Editor, active, palette);
        render_nav_item(ui, SettingsSection::Toolbar, active, palette);
        render_nav_item(ui, SettingsSection::Files, active, palette);
        render_nav_item(ui, SettingsSection::Workspace, active, palette);
        render_nav_item(ui, SettingsSection::Shortcuts, active, palette);

        ui.add_space(14.0);
        render_nav_group_label(ui, tr("Integration"), palette);
        render_nav_item(ui, SettingsSection::System, active, palette);
    });
}

fn render_nav_group_label(ui: &mut Ui, label: &str, palette: &EditorPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    ui.painter().text(
        Pos2::new(rect.min.x + SIDEBAR_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        palette.gutter_text,
    );
    ui.add_space(2.0);
}

fn render_nav_item(ui: &mut Ui, section: SettingsSection, active: &mut SettingsSection, palette: &EditorPalette) {
    let is_active = *active == section;
    let (item_rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), NAV_ITEM_HEIGHT), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, is_active, section.title()));
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let hover_fill = if palette.is_dark {
        blend_rgb(palette.gutter_bg, palette.text_normal, 0.06)
    } else {
        blend_rgb(palette.chrome_bg, palette.text_normal, 0.04)
    };

    if is_active {
        let active_border = egui::Color32::from_rgba_unmultiplied(
            palette.accent_solid.r(),
            palette.accent_solid.g(),
            palette.accent_solid.b(),
            if palette.is_dark { 84 } else { 62 },
        );
        paint_smooth_rounded_rect(ui.painter(), item_rect, UiRadius::CONTROL, palette.accent_soft, Stroke::new(1.0, active_border));
    } else if hovered {
        paint_smooth_rounded_rect(ui.painter(), item_rect, UiRadius::CONTROL, hover_fill, Stroke::NONE);
    }

    let ink = if is_active {
        palette.accent_text
    } else if hovered {
        palette.text_normal
    } else {
        palette.text_muted
    };
    // Lock every sidebar icon to the exact same 12x12 pixel-snapped optical column aligned with group headings.
    let ppp = ui.ctx().pixels_per_point();
    let icon_cx = snap_to_pixel(item_rect.min.x + SIDEBAR_INSET_X + NAV_ICON_BOX * 0.5, ppp);
    let icon_cy = snap_to_pixel(item_rect.center().y, ppp);
    paint_nav_icon(ui.ctx(), ui.painter(), Pos2::new(icon_cx, icon_cy), section, ink);
    ui.painter().text(
        Pos2::new(item_rect.min.x + SIDEBAR_INSET_X + NAV_ICON_BOX + 10.0, item_rect.center().y),
        Align2::LEFT_CENTER,
        section.title(),
        FontId::proportional(13.5),
        ink,
    );
    if resp.clicked() {
        *active = section;
    }
    ui.add_space(3.0);
}

/// Paints crisp Lucide 24×24 monochrome icons locked to the Settings sidebar icon column.
fn paint_nav_icon(ctx: &egui::Context, painter: &egui::Painter, c: Pos2, section: SettingsSection, color: Color32) {
    let icon = match section {
        SettingsSection::Appearance => LucideIcon::Sun,
        SettingsSection::Editor => LucideIcon::CodeXml,
        SettingsSection::Toolbar => LucideIcon::SlidersHorizontal,
        SettingsSection::Files => LucideIcon::FileText,
        SettingsSection::Workspace => LucideIcon::LayoutPanelLeft,
        SettingsSection::Shortcuts => LucideIcon::Keyboard,
        SettingsSection::System => LucideIcon::Settings,
    };
    paint_lucide_icon(ctx, painter, c, 14.5, icon, color);
}

fn render_page_title(ui: &mut Ui, title: &str, palette: &EditorPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
    ui.painter().text(Pos2::new(rect.min.x, rect.center().y), Align2::LEFT_CENTER, title, FontId::proportional(24.0), palette.text_normal);
    ui.add_space(18.0);
}
