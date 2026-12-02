//! First-class Settings tab (`Ctrl+,`) featuring a modern white floating-island top-tab layout:
//! sticky top header with compact search pill + horizontal floating pill-tab switcher,
//! 12px elevated grouped cards, and unified 28px smooth-corner micro-controls (`NumericStepper`,
//! `SegmentedControl`, `AccentSwatchPicker`, `SoftSwitch`, and `SelectDropdown`).

mod controls;
mod sections_appearance;
mod sections_editor;
mod sections_system;

use self::sections_appearance::render_appearance_cards;
use self::sections_editor::render_editor_cards;
use self::sections_system::{render_files_cards, render_shortcuts_cards, render_system_cards};

use craft_theme::{ContrastChoice, ModeChoice, Rgba, Size, ThemeId};
use egui::{Align, Align2, Color32, CursorIcon, FontId, Layout, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, Vec2};
use textcraft_engine::DocumentId;
use textcraft_engine::shell_integration::ShellIntegrationStatus;

use crate::display::{DisplaySnapshot, RefreshRateMode, UiScalePref, snap_to_pixel};
use crate::editor_view::{CursorStyle, EditorConfig};
use crate::i18n::{LanguagePref, tr};
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::shortcuts::{KeyBinding, KeymapConfig, ShortcutId};
use crate::storage::{AppPreferences, DefaultEncodingPref, DefaultLineEndingPref, ExternalChangePolicy, MarkdownStylePreset};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// Reserved virtual [`DocumentId`] representing the built-in Settings tab inside any tab strip.
pub const SETTINGS_DOC_ID: DocumentId = DocumentId(u64::MAX);

const CONTENT_MAX_WIDTH: f32 = 780.0;
const SIDEBAR_NAV_ROW_HEIGHT: f32 = 36.0;
pub(super) const CARD_RADIUS: u8 = 12;
pub(super) const CONTROL_HEIGHT: f32 = 28.0;
const SETTINGS_SEARCH_KEY: &str = "textcraft_settings_search_query";
pub(super) const SETTINGS_RESET_ARMED_KEY: &str = "textcraft_settings_reset_armed";
pub(super) const SETTINGS_RECORDING_SHORTCUT_KEY: &str = "textcraft_settings_recording_shortcut";

/// Ordered top-tab categories shown in the Settings header bar.
const ALL_SECTIONS: [SettingsSection; 5] =
    [SettingsSection::Appearance, SettingsSection::Editor, SettingsSection::Files, SettingsSection::Shortcuts, SettingsSection::System];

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

/// Top-level category displayed in the Settings top pill-tab bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsSection {
    /// Theme, color mode, accent color, density, contrast, and status bar.
    #[default]
    Appearance,
    /// Typography, Markdown rendering style, guides, cursor geometry, indentation, and smart typing.
    Editor,
    /// New file defaults, save hygiene, session recovery, large-file threshold, and external changes.
    Files,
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
            Self::Files => tr("Files & Saving"),
            Self::Shortcuts => tr("Shortcuts"),
            Self::System => tr("System & Updates"),
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Appearance => tr("Theme, accent color, interface density, and high-DPI display tuning."),
            Self::Editor => tr("Typography, Markdown live style, Git overlays, Sticky Scroll, and editing ergonomics."),
            Self::Files => tr("Default encoding, line endings, save hygiene, session recovery, and large-file protection."),
            Self::Shortcuts => tr("Click any shortcut pill to record a new keybinding with live conflict detection."),
            Self::System => tr("Windows Explorer integration, multi-threaded updates, and workspace reset."),
        }
    }
}

/// Snapshot of live workbench settings displayed inside the Settings tab.
#[derive(Clone, Debug)]
pub struct SettingsSnapshot {
    /// Currently selected Settings top-tab category.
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
    SetShowGitGutter(bool),
    SetShowGitBlame(bool),
    SetStickyScroll(bool),
    SetShowMinimap(bool),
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
    SetLargeFileThresholdMib(usize),
    SetExternalChangePolicy(ExternalChangePolicy),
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

/// Renders the FigCraft-aligned left-sidebar Settings Center over the cool-slate stage backdrop.
pub fn show_settings_view(ui: &mut Ui, snap: &SettingsSnapshot, palette: &EditorPalette) -> Vec<SettingsAction> {
    if ui.is_sizing_pass() {
        let _ = ui.allocate_space(ui.available_size());
        return Vec::new();
    }

    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, palette.stage_bg);

    let search_id = egui::Id::NULL.with(SETTINGS_SEARCH_KEY);
    let mut query = ui.ctx().data(|d| d.get_temp::<String>(search_id)).unwrap_or_default();
    let mut active_section = snap.active_section;

    // Left vertical navigation sidebar (224px on desktop, gracefully scales down to 168px on narrow windows).
    let sidebar_w = if rect.width() >= 760.0 { 224.0 } else { (rect.width() * 0.28).clamp(156.0, 204.0) };
    let sidebar_rect = Rect::from_min_max(rect.min, Pos2::new((rect.min.x + sidebar_w).min(rect.max.x), rect.max.y));
    ui.painter().rect_filled(sidebar_rect, 0.0, palette.card_bg);
    ui.painter().line_segment(
        [Pos2::new(sidebar_rect.max.x - 0.5, sidebar_rect.min.y), Pos2::new(sidebar_rect.max.x - 0.5, sidebar_rect.max.y)],
        Stroke::new(1.0, palette.card_divider),
    );

    let search_active = !query.trim().is_empty();
    let mut nav_ui = ui.new_child(egui::UiBuilder::new().max_rect(sidebar_rect.shrink2(Vec2::new(14.0, 18.0))));
    nav_ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let nav_w = ui.available_width().max(120.0);

        // Compact search pill anchored at the top of the left sidebar.
        let (pill_rect, _) = ui.allocate_exact_size(Vec2::new(nav_w, 30.0), Sense::hover());
        render_search_pill_in_rect(ui, pill_rect, &mut query, palette);
        ui.add_space(10.0);

        let nav_font = UiType::proportional(13.5);
        for section in ALL_SECTIONS {
            render_sidebar_nav_item(ui, section, nav_w, &mut active_section, search_active, &nav_font, palette);
        }
    });

    ui.ctx().data_mut(|d| d.insert_temp(search_id, query.clone()));

    let mut actions = Vec::new();
    if active_section != snap.active_section {
        actions.push(SettingsAction::SelectSection(active_section));
    }

    // Right spacious scrollable settings canvas over calm cool-slate `stage_bg`.
    let filter = query.trim().to_lowercase();
    let content_rect = Rect::from_min_max(Pos2::new(sidebar_rect.max.x, rect.min.y), rect.max);
    let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
    ScrollArea::vertical().id_salt("textcraft_settings_tab_scroll").auto_shrink([false, false]).show(&mut content_ui, |ui| {
        ui.add_space(28.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let avail = ui.available_width();
            let scroll_col_w = CONTENT_MAX_WIDTH.min((avail - 64.0).max(260.0));
            let scroll_pad = ((avail - scroll_col_w) * 0.42).clamp(24.0, 56.0);
            ui.add_space(scroll_pad);
            ui.allocate_ui_with_layout(Vec2::new(scroll_col_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                if !filter.is_empty() {
                    render_section_header(ui, tr("Search Results"), "", palette);
                    render_appearance_cards(ui, snap, &filter, palette, &mut actions);
                    render_editor_cards(ui, snap, &filter, palette, &mut actions);
                    render_files_cards(ui, snap, &filter, palette, &mut actions);
                    render_shortcuts_cards(ui, snap, &filter, palette, &mut actions);
                    render_system_cards(ui, snap, &filter, palette, &mut actions);
                } else {
                    render_section_header(ui, active_section.title(), active_section.subtitle(), palette);
                    match active_section {
                        SettingsSection::Appearance => render_appearance_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Editor => render_editor_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Files => render_files_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Shortcuts => render_shortcuts_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::System => render_system_cards(ui, snap, "", palette, &mut actions),
                    }
                }
            });
        });
        ui.add_space(40.0);
    });

    actions
}

fn render_search_pill_in_rect(ui: &mut Ui, pill_rect: Rect, query: &mut String, palette: &EditorPalette) {
    let input_id = ui.make_persistent_id("settings_search_input");
    let focused = ui.ctx().memory(|m| m.has_focus(input_id));
    let stroke = if focused { Stroke::new(1.25, palette.accent_solid) } else { Stroke::new(1.0, palette.control_border) };
    paint_smooth_rounded_rect(ui.painter(), pill_rect, UiRadius::CONTROL, palette.control_fill, stroke);
    paint_lucide_icon(ui.ctx(), ui.painter(), Pos2::new(pill_rect.min.x + 13.0, pill_rect.center().y), 13.0, LucideIcon::Search, palette.text_muted);

    let clear_reserve = if query.is_empty() { 8.0 } else { 26.0 };
    let edit_rect = Rect::from_min_max(
        Pos2::new(pill_rect.min.x + 25.0, pill_rect.min.y + 4.0),
        Pos2::new((pill_rect.max.x - clear_reserve).max(pill_rect.min.x + 34.0), pill_rect.max.y - 4.0),
    );
    let _ = ui.scope_builder(egui::UiBuilder::new().max_rect(edit_rect), |ui| {
        ui.add(
            egui::TextEdit::singleline(query)
                .id(input_id)
                .frame(egui::Frame::NONE)
                .desired_width(edit_rect.width())
                .font(UiType::proportional(UiType::STATUS))
                .hint_text(egui::RichText::new(tr("Search settings…")).color(palette.gutter_text)),
        );
    });

    if !query.is_empty() {
        let clear_rect = Rect::from_center_size(Pos2::new(pill_rect.max.x - 14.0, pill_rect.center().y), Vec2::splat(18.0));
        let resp = ui.interact(clear_rect, ui.make_persistent_id("settings_search_clear"), Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            paint_smooth_rounded_rect(ui.painter(), clear_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
        }
        paint_lucide_icon(ui.ctx(), ui.painter(), clear_rect.center(), 11.5, LucideIcon::X, palette.text_muted);
        if resp.clicked() {
            query.clear();
        }
    }
}

fn render_sidebar_nav_item(
    ui: &mut Ui,
    section: SettingsSection,
    width: f32,
    active: &mut SettingsSection,
    search_active: bool,
    font: &FontId,
    palette: &EditorPalette,
) {
    let is_active = !search_active && *active == section;
    let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(width, SIDEBAR_NAV_ROW_HEIGHT), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, is_active, section.title()));
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    if is_active {
        paint_smooth_rounded_rect(ui.painter(), row_rect, UiRadius::CONTROL, palette.accent_soft, Stroke::NONE);
        // Signature FigCraft 3px rounded Indigo active indicator rail on the left edge.
        let rail = Rect::from_min_size(Pos2::new(row_rect.min.x + 2.0, row_rect.center().y - 9.0), Vec2::new(3.0, 18.0));
        ui.painter().rect_filled(rail, egui::CornerRadius::same(2), palette.accent_solid);
    } else if hovered {
        paint_smooth_rounded_rect(ui.painter(), row_rect, UiRadius::CONTROL, palette.card_row_hover_bg, Stroke::NONE);
    }

    let ink = if is_active {
        palette.accent_text
    } else if hovered {
        palette.text_normal
    } else {
        palette.text_muted
    };

    let ppp = ui.ctx().pixels_per_point();
    let icon_cx = snap_to_pixel(row_rect.min.x + 20.0, ppp);
    let icon_cy = snap_to_pixel(row_rect.center().y, ppp);
    paint_nav_icon(ui.ctx(), ui.painter(), Pos2::new(icon_cx, icon_cy), section, ink);
    ui.painter().text(Pos2::new(row_rect.min.x + 36.0, row_rect.center().y), Align2::LEFT_CENTER, section.title(), font.clone(), ink);

    if resp.clicked() {
        *active = section;
    }
}

/// Paints crisp Lucide monochrome icons inside the Settings left navigation sidebar.
fn paint_nav_icon(ctx: &egui::Context, painter: &egui::Painter, c: Pos2, section: SettingsSection, color: Color32) {
    let icon = match section {
        SettingsSection::Appearance => LucideIcon::Sun,
        SettingsSection::Editor => LucideIcon::CodeXml,
        SettingsSection::Files => LucideIcon::FileText,
        SettingsSection::Shortcuts => LucideIcon::Keyboard,
        SettingsSection::System => LucideIcon::Settings,
    };
    paint_lucide_icon(ctx, painter, c, 14.5, icon, color);
}

fn render_section_header(ui: &mut Ui, title: &str, subtitle: &str, palette: &EditorPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
    ui.painter().text(Pos2::new(rect.min.x, rect.center().y), Align2::LEFT_CENTER, title, FontId::proportional(21.0), palette.text_normal);
    if !subtitle.is_empty() {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(subtitle).font(UiType::proportional(12.5)).color(palette.text_muted));
    }
    ui.add_space(18.0);
}
