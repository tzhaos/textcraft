//! First-class Settings tab (`Ctrl+,`) featuring a modern grouped-card macOS/ArtCraft layout:
//! searchable 5-section left navigation sidebar with monochrome vector icons, bold page headings,
//! 12px grouped rounded cards, and unified 28px smooth-corner micro-controls (`NumericStepper`,
//! `SegmentedControl`, `AccentSwatchPicker`, `SoftSwitch`, and `SelectDropdown`).

use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{ContrastChoice, ModeChoice, Rgba, Size, ThemeId, Variant, builtins};
use craft_ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Badge, Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::text::TextField;
use egui::{Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, Vec2};
use textcraft_engine::DocumentId;
use textcraft_engine::shell_integration::{COMMON_TEXT_EXTENSIONS, DEFAULT_CONTEXT_MENU_LABEL, ShellIntegrationStatus};

use crate::display::{DisplaySnapshot, RefreshRateMode, UiScalePref, hairline_stroke_width, snap_to_pixel, snap_to_pixel_center};
use crate::dropdown::show_select_dropdown;
use crate::editor_view::{CursorStyle, EditorConfig};
use crate::fonts::available_mono_fonts;
use crate::i18n::{LanguagePref, tr, tr_fmt};
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::{EditorPalette, blend_rgb, contrast_ink_on};
use crate::shortcuts::{KeyBinding, KeyCode, KeymapConfig, ShortcutCategory, ShortcutId};
use crate::storage::{
    AppPreferences, DefaultEncodingPref, DefaultLineEndingPref, ExternalChangePolicy, MarkdownStylePreset, ToolbarColorScheme, ToolbarConfig,
    ToolbarPosition, ToolbarSize, ToolbarVisibility, WorkbenchTier,
};
use crate::tooltip::show_codex_tooltip;
use crate::ui_kit::{UiRadius, UiType, paint_checkmark, paint_minus_icon, paint_plus_icon, paint_reset_icon, paint_smooth_rounded_rect};
use crate::updater::CURRENT_VERSION;

/// Reserved virtual [`DocumentId`] representing the built-in Settings tab inside any tab strip.
pub const SETTINGS_DOC_ID: DocumentId = DocumentId(u64::MAX);

const SIDEBAR_WIDTH: f32 = 228.0;
const CONTENT_MAX_WIDTH: f32 = 740.0;
const NAV_ITEM_HEIGHT: f32 = 34.0;
const CARD_RADIUS: u8 = 12;
const CONTROL_HEIGHT: f32 = 28.0;
const SETTINGS_SEARCH_KEY: &str = "textcraft_settings_search_query";
const SETTINGS_RESET_ARMED_KEY: &str = "textcraft_settings_reset_armed";
const SETTINGS_RECORDING_SHORTCUT_KEY: &str = "textcraft_settings_recording_shortcut";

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

    let active_fill = if palette.is_dark {
        blend_rgb(palette.gutter_bg, palette.text_normal, 0.11)
    } else {
        blend_rgb(palette.chrome_bg, palette.text_normal, 0.08)
    };
    let hover_fill = if palette.is_dark {
        blend_rgb(palette.gutter_bg, palette.text_normal, 0.06)
    } else {
        blend_rgb(palette.chrome_bg, palette.text_normal, 0.04)
    };

    if is_active {
        paint_smooth_rounded_rect(ui.painter(), item_rect, UiRadius::CONTROL, active_fill, Stroke::NONE);
    } else if hovered {
        paint_smooth_rounded_rect(ui.painter(), item_rect, UiRadius::CONTROL, hover_fill, Stroke::NONE);
    }

    let ink = if is_active || hovered { palette.text_normal } else { palette.text_muted };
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

fn matches_filter(filter: &str, haystack: &[&str]) -> bool {
    filter.is_empty() || haystack.iter().any(|s| s.to_lowercase().contains(filter))
}

/// Renders one titled grouped rounded card (12px corners, subtle border, inset hairline dividers).
fn grouped_card(ui: &mut Ui, group_title: &str, palette: &EditorPalette, body: impl FnOnce(&mut Ui)) {
    let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
    ui.painter().text(
        Pos2::new(hdr_rect.min.x + 2.0, hdr_rect.center().y),
        Align2::LEFT_CENTER,
        group_title,
        FontId::proportional(14.0),
        palette.text_normal,
    );
    ui.add_space(6.0);

    Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.card_border))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::symmetric(18, 4))
        .show(ui, |ui| {
            ui.set_width((ui.available_width()).max(280.0));
            body(ui);
        });
    ui.add_space(22.0);
}

fn card_row_divider(ui: &mut Ui, palette: &EditorPalette) {
    let ppp = ui.ctx().pixels_per_point();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    let y = snap_to_pixel_center(rect.center().y, ppp);
    ui.painter().line_segment([Pos2::new(rect.min.x, y), Pos2::new(rect.max.x, y)], Stroke::new(hairline_stroke_width(ppp), palette.card_divider));
}

/// Renders one clean two-column setting row inside a grouped card.
fn card_setting_row(ui: &mut Ui, first: &mut bool, palette: &EditorPalette, title: &str, description: &str, control: impl FnOnce(&mut Ui)) {
    if !*first {
        card_row_divider(ui, palette);
    }
    *first = false;

    ui.add_space(12.0);
    let row_w = ui.available_width();
    let title_owned = title.to_owned();
    let desc_owned = description.to_owned();
    ui.allocate_ui_with_layout(Vec2::new(row_w, 0.0), Layout::left_to_right(Align::Center), |ui| {
        let label_w = (row_w * 0.54).clamp(180.0, 400.0);
        ui.allocate_ui_with_layout(Vec2::new(label_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(title_owned).size(13.5).color(palette.text_normal)).wrap().selectable(false));
            ui.add_space(3.0);
            ui.add(egui::Label::new(egui::RichText::new(desc_owned).size(12.5).color(palette.text_muted)).wrap().selectable(false));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    ui.add_space(12.0);
}

fn card_switch_row(
    ui: &mut Ui,
    first: &mut bool,
    palette: &EditorPalette,
    id: &str,
    title: &'static str,
    description: &str,
    current: bool,
) -> Option<bool> {
    let mut next = current;
    card_setting_row(ui, first, palette, title, description, |ui| {
        if render_soft_switch(ui, id, title, current, palette) {
            next = !current;
        }
    });
    (next != current).then_some(next)
}

/// Renders a clean macOS/ArtCraft soft-filled pill switch with a crisp white thumb and
/// unified `palette.accent_solid` active track.
fn render_soft_switch(ui: &mut Ui, id: &str, label: &str, checked: bool, palette: &EditorPalette) -> bool {
    let size = Vec2::new(38.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, checked, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let toggled = resp.clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Space) || i.key_pressed(egui::Key::Enter)));

    let t = ui.ctx().animate_bool_with_time(ui.make_persistent_id(id), checked, 0.12);
    let off_track = if palette.is_dark {
        if resp.hovered() { Color32::from_rgb(76, 82, 96) } else { Color32::from_rgb(62, 67, 78) }
    } else if resp.hovered() {
        Color32::from_rgb(188, 194, 204)
    } else {
        Color32::from_rgb(206, 211, 219)
    };
    let on_track = palette.accent_solid;
    let track_fill = blend_rgb(off_track, on_track, t);

    let painter = ui.painter();
    paint_smooth_rounded_rect(painter, rect, 11.0, track_fill, Stroke::NONE);
    if resp.has_focus() {
        paint_smooth_rounded_rect(painter, rect.expand(1.5), 12.0, Color32::TRANSPARENT, Stroke::new(1.5, palette.accent_solid));
    }

    let thumb_radius = 8.5f32;
    let min_cx = rect.min.x + 2.5 + thumb_radius;
    let max_cx = rect.max.x - 2.5 - thumb_radius;
    let center = Pos2::new(min_cx + (max_cx - min_cx) * t, rect.center().y);
    let thumb_color = blend_rgb(Color32::WHITE, palette.accent_on_solid, t);
    painter.circle_filled(center + Vec2::new(0.0, 0.8), thumb_radius, Color32::from_black_alpha(32));
    painter.circle_filled(center, thumb_radius, thumb_color);
    toggled
}

struct StepperSpec<'a> {
    id_salt: &'a str,
    label: &'a str,
    display_value: String,
    value_width: f32,
    can_dec: bool,
    can_inc: bool,
    is_modified: bool,
    dec_tooltip: &'a str,
    dec_shortcut: Option<&'a str>,
    inc_tooltip: &'a str,
    inc_shortcut: Option<&'a str>,
    reset_tooltip: &'a str,
    reset_shortcut: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepperEvent {
    Dec,
    Inc,
    Reset,
}

/// Renders a unified 28px smooth-corner capsule numeric stepper (`[ − | value | + ]`) with
/// optically centered vector glyphs, subtle hairline dividers, per-zone hover tint, and an
/// optional quiet reset icon button shown only when the value differs from default.
fn render_numeric_stepper(ui: &mut Ui, spec: &StepperSpec<'_>, palette: &EditorPalette) -> Option<StepperEvent> {
    let mut ev = None;
    let btn_w = 28.0;
    let total_w = (btn_w * 2.0 + spec.value_width).round();

    // Right-to-left layout: render the main capsule first (anchored flush right), then optional
    // reset icon cleanly to its left when modified.
    let (capsule_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, CONTROL_HEIGHT), Sense::hover());
    if !ui.is_sizing_pass() {
        let dec_rect = Rect::from_min_size(capsule_rect.min, Vec2::new(btn_w, CONTROL_HEIGHT));
        let val_rect = Rect::from_min_size(Pos2::new(dec_rect.max.x, capsule_rect.min.y), Vec2::new(spec.value_width, CONTROL_HEIGHT));
        let inc_rect = Rect::from_min_size(Pos2::new(val_rect.max.x, capsule_rect.min.y), Vec2::new(btn_w, CONTROL_HEIGHT));

        let dec_resp =
            ui.interact(dec_rect, ui.make_persistent_id((spec.id_salt, "dec")), if spec.can_dec { Sense::click() } else { Sense::hover() });
        let val_sense = if spec.is_modified { Sense::click() } else { Sense::hover() };
        let val_resp = ui.interact(val_rect, ui.make_persistent_id((spec.id_salt, "val")), val_sense);
        let inc_resp =
            ui.interact(inc_rect, ui.make_persistent_id((spec.id_salt, "inc")), if spec.can_inc { Sense::click() } else { Sense::hover() });

        dec_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, spec.can_dec, spec.dec_tooltip));
        if spec.is_modified {
            val_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {}", spec.label, spec.reset_tooltip)));
        }
        inc_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, spec.can_inc, spec.inc_tooltip));

        if (spec.can_dec && dec_resp.hovered()) || (spec.can_inc && inc_resp.hovered()) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let painter = ui.painter();
        let border_color = if dec_resp.hovered() || inc_resp.hovered() {
            blend_rgb(palette.control_border, palette.text_muted, 0.35)
        } else {
            palette.control_border
        };
        paint_smooth_rounded_rect(painter, capsule_rect, UiRadius::CONTROL, palette.control_fill, Stroke::new(1.0, border_color));

        // Subtle inset hover fill strictly inside the left or right zone.
        if spec.can_dec && dec_resp.hovered() {
            let inset = Rect::from_min_max(dec_rect.min + Vec2::splat(2.0), Pos2::new(dec_rect.max.x - 1.0, dec_rect.max.y - 2.0));
            paint_smooth_rounded_rect(painter, inset, UiRadius::SM, palette.control_hover_fill, Stroke::NONE);
        }
        if spec.can_inc && inc_resp.hovered() {
            let inset = Rect::from_min_max(Pos2::new(inc_rect.min.x + 1.0, inc_rect.min.y + 2.0), inc_rect.max - Vec2::splat(2.0));
            paint_smooth_rounded_rect(painter, inset, UiRadius::SM, palette.control_hover_fill, Stroke::NONE);
        }

        // Hairline vertical separators snapped to physical pixel centers.
        let ppp = ui.ctx().pixels_per_point();
        let sep_y0 = snap_to_pixel(capsule_rect.min.y + 6.0, ppp);
        let sep_y1 = snap_to_pixel(capsule_rect.max.y - 6.0, ppp);
        let d0x = snap_to_pixel_center(dec_rect.max.x, ppp);
        let d1x = snap_to_pixel_center(inc_rect.min.x, ppp);
        let sep_stroke = Stroke::new(hairline_stroke_width(ppp), palette.card_divider);
        painter.line_segment([Pos2::new(d0x, sep_y0), Pos2::new(d0x, sep_y1)], sep_stroke);
        painter.line_segment([Pos2::new(d1x, sep_y0), Pos2::new(d1x, sep_y1)], sep_stroke);

        // Optically centered vector minus / plus icons.
        let disabled_ink = Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 96);
        let dec_ink = if !spec.can_dec {
            disabled_ink
        } else if dec_resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        let inc_ink = if !spec.can_inc {
            disabled_ink
        } else if inc_resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        paint_minus_icon(painter, dec_rect.center(), dec_ink);
        paint_plus_icon(painter, inc_rect.center(), inc_ink);

        // Centered value readout.
        painter.text(val_rect.center(), Align2::CENTER_CENTER, &spec.display_value, UiType::proportional(UiType::BODY), palette.text_normal);

        show_codex_tooltip(ui, &dec_resp, spec.dec_tooltip, spec.dec_shortcut, palette);
        show_codex_tooltip(ui, &inc_resp, spec.inc_tooltip, spec.inc_shortcut, palette);

        if spec.can_dec && dec_resp.clicked() {
            ev = Some(StepperEvent::Dec);
        } else if spec.can_inc && inc_resp.clicked() {
            ev = Some(StepperEvent::Inc);
        } else if spec.is_modified && val_resp.double_clicked() {
            ev = Some(StepperEvent::Reset);
        }
    }

    if spec.is_modified {
        ui.add_space(6.0);
        let (reset_rect, reset_resp) = ui.allocate_exact_size(Vec2::splat(CONTROL_HEIGHT), Sense::click());
        if !ui.is_sizing_pass() {
            reset_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, spec.reset_tooltip));
            if reset_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                paint_smooth_rounded_rect(ui.painter(), reset_rect, UiRadius::CONTROL, palette.control_hover_fill, Stroke::NONE);
            }
            let icon_ink = if reset_resp.hovered() { palette.text_normal } else { palette.text_muted };
            paint_reset_icon(ui.painter(), reset_rect.center(), icon_ink);
            show_codex_tooltip(ui, &reset_resp, spec.reset_tooltip, spec.reset_shortcut, palette);
            if reset_resp.clicked() {
                ev = Some(StepperEvent::Reset);
            }
        }
    }

    ev
}

/// Renders a unified 28px smooth-corner segmented control for 2–3 mutually exclusive choices
/// with clean inner spacing between segments so hovered and active pills never touch.
fn render_segmented_control(ui: &mut Ui, id_salt: &str, labels: &[&str], current_idx: usize, palette: &EditorPalette) -> Option<usize> {
    let font = UiType::proportional(UiType::STATUS);
    let seg_widths: Vec<f32> = labels
        .iter()
        .map(|lbl| {
            let text_w = ui.fonts_mut(|f| f.layout_no_wrap((*lbl).to_owned(), font.clone(), palette.text_normal).size().x);
            (text_w + 20.0).max(46.0).round()
        })
        .collect();
    let pad = 3.0;
    let seg_gap = 4.0;
    let gaps_total = seg_gap * (labels.len().saturating_sub(1) as f32);
    let total_w: f32 = seg_widths.iter().sum::<f32>() + pad * 2.0 + gaps_total;

    let (track_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, CONTROL_HEIGHT), Sense::hover());
    if ui.is_sizing_pass() {
        return None;
    }

    let painter = ui.painter();
    paint_smooth_rounded_rect(painter, track_rect, UiRadius::CONTROL, palette.control_fill, Stroke::new(1.0, palette.control_border));

    let mut picked = None;
    let mut cur_x = track_rect.min.x + pad;
    let seg_h = CONTROL_HEIGHT - pad * 2.0;
    for (idx, (&label, &seg_w)) in labels.iter().zip(seg_widths.iter()).enumerate() {
        let seg_rect = Rect::from_min_size(Pos2::new(cur_x, track_rect.min.y + pad), Vec2::new(seg_w, seg_h));
        cur_x += seg_w + seg_gap;

        let is_selected = idx == current_idx;
        let resp = ui.interact(seg_rect, ui.make_persistent_id((id_salt, idx)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, is_selected, label));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        if is_selected {
            let active_fill = if palette.is_dark { blend_rgb(palette.card_bg, Color32::WHITE, 0.14) } else { Color32::WHITE };
            let active_stroke = Stroke::new(1.0, if palette.is_dark { palette.control_border } else { palette.card_border });
            paint_smooth_rounded_rect(painter, seg_rect, UiRadius::SM, active_fill, active_stroke);
        } else if resp.hovered() {
            paint_smooth_rounded_rect(painter, seg_rect, UiRadius::SM, palette.control_hover_fill, Stroke::NONE);
        }

        let ink = if is_selected || resp.hovered() { palette.text_normal } else { palette.text_muted };
        painter.text(seg_rect.center(), Align2::CENTER_CENTER, label, font.clone(), ink);
        if resp.clicked() && !is_selected {
            picked = Some(idx);
        }
    }

    picked
}

/// Visual role for unified 28px action buttons inside Settings cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsButtonKind {
    Primary,
    Secondary,
    Ghost,
}

/// Renders a unified 28px smooth-corner action button matching Settings' steppers, dropdowns,
/// and segmented controls (`UiRadius::CONTROL`, crisp 1px edge, optically centered CJK/Latin label).
fn render_settings_button(ui: &mut Ui, id_salt: &str, label: &str, kind: SettingsButtonKind, enabled: bool, palette: &EditorPalette) -> bool {
    let font = UiType::proportional(UiType::STATUS);
    let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), palette.text_normal).size().x);
    let btn_w = (text_w + 24.0).max(64.0).round();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(btn_w, CONTROL_HEIGHT), sense);
    if ui.is_sizing_pass() {
        return false;
    }

    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let (fill, stroke, ink) = match kind {
        SettingsButtonKind::Primary => {
            if !enabled {
                let muted = blend_rgb(palette.control_fill, palette.card_bg, 0.35);
                (muted, Stroke::new(1.0, palette.card_divider), palette.gutter_text)
            } else if pressed {
                let dark = blend_rgb(palette.accent_solid, Color32::BLACK, 0.14);
                (dark, Stroke::NONE, palette.accent_on_solid)
            } else if hovered {
                let lifted = blend_rgb(palette.accent_solid, Color32::WHITE, if palette.is_dark { 0.10 } else { 0.08 });
                (lifted, Stroke::NONE, palette.accent_on_solid)
            } else {
                (palette.accent_solid, Stroke::NONE, palette.accent_on_solid)
            }
        }
        SettingsButtonKind::Secondary => {
            if !enabled {
                (blend_rgb(palette.control_fill, palette.card_bg, 0.45), Stroke::new(1.0, palette.card_divider), palette.gutter_text)
            } else if pressed {
                (
                    blend_rgb(palette.control_hover_fill, palette.text_normal, 0.06),
                    Stroke::new(1.0, blend_rgb(palette.control_border, palette.text_muted, 0.45)),
                    palette.text_normal,
                )
            } else if hovered {
                (palette.control_hover_fill, Stroke::new(1.0, blend_rgb(palette.control_border, palette.text_muted, 0.35)), palette.text_normal)
            } else {
                (palette.control_fill, Stroke::new(1.0, palette.control_border), palette.text_normal)
            }
        }
        SettingsButtonKind::Ghost => {
            if !enabled {
                (Color32::TRANSPARENT, Stroke::new(1.0, palette.card_divider), palette.gutter_text)
            } else if pressed {
                (
                    blend_rgb(palette.control_hover_fill, palette.text_normal, 0.06),
                    Stroke::new(1.0, blend_rgb(palette.control_border, palette.text_muted, 0.35)),
                    palette.text_normal,
                )
            } else if hovered {
                (palette.control_hover_fill, Stroke::new(1.0, palette.control_border), palette.text_normal)
            } else {
                (Color32::TRANSPARENT, Stroke::new(1.0, palette.card_divider), palette.text_muted)
            }
        }
    };

    let painter = ui.painter();
    paint_smooth_rounded_rect(painter, rect, UiRadius::CONTROL, fill, stroke);
    if enabled && resp.has_focus() {
        paint_smooth_rounded_rect(painter, rect.expand(1.5), UiRadius::CONTROL + 1.0, Color32::TRANSPARENT, Stroke::new(1.5, palette.accent_solid));
    }
    let _ = id_salt;
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, ink);

    enabled && (resp.clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space))))
}

/// Renders visual circular color swatches for Accent Color presets with an active accent ring & checkmark.
fn render_accent_swatches(ui: &mut Ui, active_preset: &str, palette: &EditorPalette) -> Option<String> {
    let mut picked = None;
    let dot_size = 24.0;
    let gap = 6.0;
    let total_w = (ACCENT_PRESETS.len() as f32) * dot_size + ((ACCENT_PRESETS.len().saturating_sub(1)) as f32) * gap;
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, CONTROL_HEIGHT), Sense::hover());
    if ui.is_sizing_pass() {
        return None;
    }

    let painter = ui.painter();
    for (idx, &(name, rgb)) in ACCENT_PRESETS.iter().enumerate() {
        let cx = row_rect.min.x + dot_size * 0.5 + (idx as f32) * (dot_size + gap);
        let cy = row_rect.center().y;
        let hit_rect = Rect::from_center_size(Pos2::new(cx, cy), Vec2::splat(dot_size));
        let resp = ui.interact(hit_rect, ui.make_persistent_id(("settings_accent_swatch", idx)), Sense::click());
        let is_selected = name == active_preset || (idx == 0 && !ACCENT_PRESETS.iter().any(|(p, _)| *p == active_preset));
        let localized = tr(name);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, is_selected, localized));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let dot_color = match rgb {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => {
                if palette.is_dark {
                    Color32::from_rgb(236, 239, 244)
                } else {
                    Color32::from_rgb(28, 31, 38)
                }
            }
        };
        let r = if resp.hovered() || is_selected { 9.5 } else { 8.5 };
        if is_selected {
            painter.circle_stroke(Pos2::new(cx, cy), r + 2.5, Stroke::new(1.6, dot_color));
        }
        painter.circle_filled(Pos2::new(cx, cy), r, dot_color);
        painter.circle_stroke(Pos2::new(cx, cy), r, Stroke::new(1.0, Color32::from_black_alpha(32)));
        if is_selected {
            paint_checkmark(painter, Pos2::new(cx, cy), contrast_ink_on(dot_color));
        }

        show_codex_tooltip(ui, &resp, localized, None, palette);
        if resp.clicked() && !is_selected {
            picked = Some(name.to_owned());
        }
    }

    picked
}

struct DropdownSpec<'a> {
    menu_title: &'static str,
    title: &'a str,
    description: &'a str,
    options: &'a [String],
    current_idx: usize,
}

fn card_dropdown_row(ui: &mut Ui, first: &mut bool, palette: &EditorPalette, spec: &DropdownSpec<'_>) -> Option<usize> {
    let mut picked = None;
    let searchable = spec.options.len() > 10;
    card_setting_row(ui, first, palette, spec.title, spec.description, |ui| {
        if let Some(idx) = show_select_dropdown(ui, spec.menu_title, spec.options, spec.current_idx, palette, searchable)
            && idx != spec.current_idx
        {
            picked = Some(idx);
        }
    });
    picked
}

fn render_appearance_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    let show_theme_card =
        matches_filter(filter, &["appearance", "color mode", "dark", "light", "theme", "suite", "accent", "外观", "主题", "颜色", "强调色"]);
    if show_theme_card {
        grouped_card(ui, tr("Theme & Colors"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["color mode", "dark", "light", "system", "appearance", "颜色", "深色", "浅色"]) {
                let mode_labels = [tr("System"), tr("Light"), tr("Dark")];
                let current_mode: usize = match snap.mode {
                    ModeChoice::System => 0,
                    ModeChoice::Light => 1,
                    ModeChoice::Dark => 2,
                };
                card_setting_row(ui, &mut first, palette, tr("Color Mode"), tr("Choose Light, Dark, or follow the operating system."), |ui| {
                    if let Some(picked) = render_segmented_control(ui, "settings_color_mode", &mode_labels, current_mode, palette) {
                        let mode = match picked {
                            1 => ModeChoice::Light,
                            2 => ModeChoice::Dark,
                            _ => ModeChoice::System,
                        };
                        actions.push(SettingsAction::SetMode(mode));
                    }
                });
            }

            if matches_filter(filter, &["suite theme", "artcraft", "pro", "graphite", "solarized", "appearance", "主题", "套件"]) {
                let all_themes = builtins();
                let theme_labels: Vec<String> = all_themes.iter().map(|t| t.name.clone()).collect();
                let current_theme = all_themes.iter().position(|t| t.id == snap.theme_id).unwrap_or(0);
                if let Some(picked) = card_dropdown_row(
                    ui,
                    &mut first,
                    palette,
                    &DropdownSpec {
                        menu_title: "Suite Theme",
                        title: tr("ArtCraft Suite Theme"),
                        description: tr("Shared color palette synchronized across all ArtCraft apps."),
                        options: &theme_labels,
                        current_idx: current_theme,
                    },
                ) {
                    actions.push(SettingsAction::PickTheme(picked));
                }
            }

            if matches_filter(filter, &["accent", "color", "teal", "blue", "emerald", "appearance", "强调色", "配色"]) {
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Accent Color"),
                    tr("Unified highlight color across active tabs, switches, menus, and carets."),
                    |ui| {
                        if let Some(preset) = render_accent_swatches(ui, &snap.accent_preset, palette) {
                            actions.push(SettingsAction::SetAccentPreset(preset));
                        }
                    },
                );
            }
        });
    }

    let show_interface_card = matches_filter(
        filter,
        &[
            "language",
            "i18n",
            "english",
            "chinese",
            "中文",
            "语言",
            "density",
            "compact",
            "comfortable",
            "high contrast",
            "accessibility",
            "interface",
            "status bar",
            "密度",
            "对比度",
            "状态栏",
        ],
    );
    if show_interface_card {
        grouped_card(ui, tr("Interface & Accessibility"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["language", "i18n", "english", "chinese", "中文", "语言", "interface"]) {
                let lang_labels = vec![tr("System (Auto)").to_owned(), String::from("English"), String::from("简体中文")];
                let current_lang = match snap.language {
                    LanguagePref::System => 0,
                    LanguagePref::En => 1,
                    LanguagePref::Zh => 2,
                };
                if let Some(picked) = card_dropdown_row(
                    ui,
                    &mut first,
                    palette,
                    &DropdownSpec {
                        menu_title: "Language",
                        title: tr("Language"),
                        description: tr("Choose the display language for menus, settings, and dialogs."),
                        options: &lang_labels,
                        current_idx: current_lang,
                    },
                ) {
                    let pref = match picked {
                        1 => LanguagePref::En,
                        2 => LanguagePref::Zh,
                        _ => LanguagePref::System,
                    };
                    actions.push(SettingsAction::SetLanguage(pref));
                }
            }

            if matches_filter(filter, &["density", "compact", "comfortable", "interface", "密度", "紧凑", "舒适"]) {
                let density_labels = [tr("Compact"), tr("Comfortable")];
                let current_density = usize::from(snap.density == Size::Comfortable);
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Interface Density"),
                    tr("Adjust spacing and control heights across menus, bars, and panels."),
                    |ui| {
                        if let Some(picked) = render_segmented_control(ui, "settings_density", &density_labels, current_density, palette) {
                            actions.push(SettingsAction::SetDensity(if picked == 1 { Size::Comfortable } else { Size::Compact }));
                        }
                    },
                );
            }

            if matches_filter(filter, &["high contrast", "accessibility", "contrast", "对比度"])
                && let Some(high) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_high_contrast",
                    tr("High Contrast"),
                    tr("Boost text and border contrast for improved legibility."),
                    snap.contrast == ContrastChoice::High,
                )
            {
                actions.push(SettingsAction::SetHighContrast(high));
            }

            if matches_filter(filter, &["status bar", "footer", "interface", "状态栏", "底栏"])
                && let Some(show_bar) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_show_status_bar",
                    tr("Show Status Bar"),
                    tr("Display cursor coordinates, document stats, encoding, EOL, and language pickers at the bottom."),
                    snap.prefs.show_status_bar,
                )
            {
                actions.push(SettingsAction::SetShowStatusBar(show_bar));
            }
        });
    }

    render_display_fluidity_card(ui, snap, filter, palette, actions);
}

fn render_toolbar_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    let mut cfg = snap.prefs.toolbar;
    let mut changed = false;

    let show_layout = matches_filter(
        filter,
        &["toolbar", "floating", "docked", "position", "size", "color", "icon", "工具栏", "悬浮", "停靠", "尺寸", "位置", "配色", "图标"],
    );
    if show_layout {
        grouped_card(ui, tr("Toolbar Layout & Style"), palette, |ui| {
            let mut first = true;

            let md_style_opts = ["GitHub", "Antigravity", tr("Minimal Prose")];
            let cur_md_style = match snap.prefs.markdown_style {
                MarkdownStylePreset::GitHub => 0,
                MarkdownStylePreset::Antigravity => 1,
                MarkdownStylePreset::MinimalProse => 2,
            };
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Markdown Style"),
                tr("Choose the visual typography and card theme for Markdown Split Preview and Live WYSIWYG."),
                |ui| {
                    if let Some(picked) = render_segmented_control(ui, "settings_md_style", &md_style_opts, cur_md_style, palette) {
                        let next = match picked {
                            1 => MarkdownStylePreset::Antigravity,
                            2 => MarkdownStylePreset::MinimalProse,
                            _ => MarkdownStylePreset::GitHub,
                        };
                        actions.push(SettingsAction::SetMarkdownStyle(next));
                    }
                },
            );

            let vis_opts = [tr("Live Mode Only"), tr("Hidden")];
            let cur_vis = match cfg.visibility {
                ToolbarVisibility::LiveOnly => 0,
                ToolbarVisibility::Hidden => 1,
            };
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Toolbar Visibility"),
                tr("Show the floating toolbar only in Live WYSIWYG mode so plain-text and source editors stay unobstructed."),
                |ui| {
                    if let Some(picked) = render_segmented_control(ui, "settings_tb_vis", &vis_opts, cur_vis, palette) {
                        cfg.visibility = match picked {
                            1 => ToolbarVisibility::Hidden,
                            _ => ToolbarVisibility::LiveOnly,
                        };
                        changed = true;
                    }
                },
            );

            let pos_opts = [tr("Top"), tr("Bottom"), tr("Left"), tr("Right")];
            let cur_pos = match cfg.position {
                ToolbarPosition::FloatingTop => 0,
                ToolbarPosition::FloatingBottom => 1,
                ToolbarPosition::FloatingLeft => 2,
                ToolbarPosition::FloatingRight => 3,
            };
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Toolbar Position"),
                tr("Float over the Live WYSIWYG canvas at Top, Bottom, Left, or Right; drag its grip handle anywhere to reposition or snap."),
                |ui| {
                    // Right-to-left layout: position segmented pill flush right, optional Reset button to its left.
                    if let Some(picked) = render_segmented_control(ui, "settings_tb_pos", &pos_opts, cur_pos, palette) {
                        cfg.position = match picked {
                            0 => ToolbarPosition::FloatingTop,
                            2 => ToolbarPosition::FloatingLeft,
                            3 => ToolbarPosition::FloatingRight,
                            _ => ToolbarPosition::FloatingBottom,
                        };
                        cfg.floating_anchor = None;
                        changed = true;
                    }
                    if cfg.floating_anchor.is_some() {
                        ui.add_space(8.0);
                        if render_settings_button(ui, "settings_tb_reset_pos", tr("Reset Position"), SettingsButtonKind::Ghost, true, palette) {
                            cfg.floating_anchor = None;
                            changed = true;
                        }
                    }
                },
            );

            let size_opts = [tr("Compact"), tr("Standard"), tr("Relaxed")];
            let cur_size = match cfg.size {
                ToolbarSize::Compact => 0,
                ToolbarSize::Standard => 1,
                ToolbarSize::Relaxed => 2,
            };
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Toolbar Size"),
                tr("Fine-tune icon button footprint and stroke proportions across DPI scales."),
                |ui| {
                    if let Some(picked) = render_segmented_control(ui, "settings_tb_size", &size_opts, cur_size, palette) {
                        cfg.size = match picked {
                            0 => ToolbarSize::Compact,
                            2 => ToolbarSize::Relaxed,
                            _ => ToolbarSize::Standard,
                        };
                        changed = true;
                    }
                },
            );

            let scheme_opts = [tr("Neutral Mono"), tr("Accent Tinted"), tr("Semantic Color")];
            let cur_scheme = match cfg.color_scheme {
                ToolbarColorScheme::Monochrome => 0,
                ToolbarColorScheme::AccentTinted => 1,
                ToolbarColorScheme::SemanticColor => 2,
            };
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Icon Color Scheme"),
                tr("Choose between crisp neutral monochrome, Deep Indigo tinted chrome, or subtle semantic icon colors."),
                |ui| {
                    if let Some(picked) = render_segmented_control(ui, "settings_tb_scheme", &scheme_opts, cur_scheme, palette) {
                        cfg.color_scheme = match picked {
                            1 => ToolbarColorScheme::AccentTinted,
                            2 => ToolbarColorScheme::SemanticColor,
                            _ => ToolbarColorScheme::Monochrome,
                        };
                        changed = true;
                    }
                },
            );
        });
    }

    let show_groups = matches_filter(
        filter,
        &[
            "toolbar",
            "history",
            "heading",
            "inline",
            "insert",
            "view",
            "focus",
            "outline",
            "工具栏",
            "撤销",
            "标题",
            "样式",
            "插入",
            "视图",
            "专注",
            "大纲",
        ],
    );
    if show_groups {
        grouped_card(ui, tr("Toolbar Feature Groups"), palette, |ui| {
            let mut first = true;
            if let Some(v) = card_switch_row(
                ui,
                &mut first,
                palette,
                "settings_tb_headings",
                tr("Headings (H2, H3, Hn)"),
                tr("Quick heading level buttons and H1–H6 dropdown picker."),
                cfg.show_headings,
            ) {
                cfg.show_headings = v;
                changed = true;
            }
            if let Some(v) = card_switch_row(
                ui,
                &mut first,
                palette,
                "settings_tb_inline",
                tr("Inline Formatting"),
                tr("Bold, Italic, Strikethrough, Inline Code, and Clear Formatting buttons."),
                cfg.show_inline_style,
            ) {
                cfg.show_inline_style = v;
                changed = true;
            }
            if let Some(v) = card_switch_row(
                ui,
                &mut first,
                palette,
                "settings_tb_insert",
                tr("Block Insertion"),
                tr("Link, Table, Task List, Alert callouts, Code Block, List, and Blockquote icons."),
                cfg.show_insert_blocks,
            ) {
                cfg.show_insert_blocks = v;
                changed = true;
            }
        });
    }

    if changed {
        actions.push(SettingsAction::SetToolbarConfig(cfg));
    }
}

fn render_display_fluidity_card(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    let show_card = matches_filter(
        filter,
        &[
            "display",
            "dpi",
            "scale",
            "zoom",
            "refresh",
            "hz",
            "fps",
            "smooth",
            "scroll",
            "sharp",
            "pixel",
            "fluid",
            "appearance",
            "显示",
            "缩放",
            "刷新率",
            "流畅",
            "平滑",
            "像素",
            "锐化",
        ],
    );
    if !show_card {
        return;
    }

    grouped_card(ui, tr("Display & Fluidity"), palette, |ui| {
        let mut first = true;
        if matches_filter(filter, &["display", "dpi", "refresh", "hz", "monitor", "显示", "刷新率", "屏幕"]) {
            let pct_s = ((snap.display.effective_ppp * 100.0).round() as u32).to_string();
            let hz_s = (snap.display.refresh_hz.round() as u32).to_string();
            let res_label = snap.display.monitor_size_px.map(|[w, h]| format!("{w}×{h}"));
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Active Display"),
                tr("Automatically tracks per-monitor DPI scale and native refresh rate across screens."),
                |ui| {
                    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
                        let _ = Badge::new(tr_fmt("{pct}% DPI", &[("pct", &pct_s)])).variant(Variant::look(Emphasis::Soft, Tone::Neutral)).show(ui);
                        let _ = Badge::new(tr_fmt("{hz} Hz", &[("hz", &hz_s)])).variant(Variant::look(Emphasis::Soft, Tone::Info)).show(ui);
                        if let Some(ref res) = res_label {
                            let _ = Badge::new(res.clone()).variant(Variant::look(Emphasis::Soft, Tone::Neutral)).show(ui);
                        }
                    });
                },
            );
        }

        if matches_filter(filter, &["ui scale", "scale", "dpi", "zoom", "display", "缩放", "界面"]) {
            let scale_labels: Vec<String> = UiScalePref::ALL.iter().map(|p| tr(p.label()).to_owned()).collect();
            let current_scale = UiScalePref::ALL.iter().position(|&p| p == snap.prefs.ui_scale).unwrap_or(0);
            if let Some(picked) = card_dropdown_row(
                ui,
                &mut first,
                palette,
                &DropdownSpec {
                    menu_title: "UI Scale",
                    title: tr("UI Scale"),
                    description: tr("Adjust overall interface zoom cleanly on top of the operating system's per-monitor DPI."),
                    options: &scale_labels,
                    current_idx: current_scale,
                },
            ) && let Some(&pref) = UiScalePref::ALL.get(picked)
            {
                actions.push(SettingsAction::SetUiScale(pref));
            }
        }

        if matches_filter(filter, &["refresh", "hz", "fps", "fluid", "power", "display", "刷新率", "流畅", "省电"]) {
            let labels = [tr("Adaptive"), tr("Ultra Smooth"), tr("Power Saver")];
            let current = match snap.prefs.refresh_rate_mode {
                RefreshRateMode::Adaptive => 0,
                RefreshRateMode::UltraSmooth => 1,
                RefreshRateMode::PowerSaver => 2,
            };
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Refresh Rate Mode"),
                tr("Match native monitor refresh rate (60–240+ Hz) during motion with 0 FPS idle power savings."),
                |ui| {
                    if let Some(picked) = render_segmented_control(ui, "settings_refresh_mode", &labels, current, palette) {
                        let mode = match picked {
                            1 => RefreshRateMode::UltraSmooth,
                            2 => RefreshRateMode::PowerSaver,
                            _ => RefreshRateMode::Adaptive,
                        };
                        actions.push(SettingsAction::SetRefreshRateMode(mode));
                    }
                },
            );
        }

        if matches_filter(filter, &["smooth", "scroll", "kinetic", "fluid", "平滑", "滚动"])
            && let Some(on) = card_switch_row(
                ui,
                &mut first,
                palette,
                "settings_smooth_scrolling",
                tr("Smooth Scrolling"),
                tr("Use frame-rate-independent kinetic easing for line jumps and navigation."),
                snap.prefs.smooth_scrolling,
            )
        {
            actions.push(SettingsAction::SetSmoothScrolling(on));
        }

        if matches_filter(filter, &["pixel", "sharp", "dpi", "crisp", "hairline", "像素", "锐化", "清晰"])
            && let Some(on) = card_switch_row(
                ui,
                &mut first,
                palette,
                "settings_pixel_sharp",
                tr("Pixel-Sharp Rendering"),
                tr("Snap text baselines, carets, borders, and 1px dividers to exact physical pixels at any DPI."),
                snap.prefs.pixel_sharp_rendering,
            )
        {
            actions.push(SettingsAction::SetPixelSharpRendering(on));
        }
    });
}

fn render_editor_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    let show_typo = matches_filter(
        filter,
        &[
            "font",
            "size",
            "line height",
            "typography",
            "editor",
            "mouse",
            "wheel",
            "middle",
            "zoom",
            "resize",
            "字体",
            "字号",
            "行高",
            "排版",
            "鼠标",
            "滚轮",
            "中键",
            "缩放",
        ],
    );
    if show_typo {
        grouped_card(ui, tr("Typography"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["font family", "monospace", "cascadia", "consolas", "jetbrains", "typography", "editor", "字体"]) {
                let mut font_keys = vec![String::from("System Default")];
                let mut font_labels = vec![tr("System Default").to_owned()];
                for font in available_mono_fonts() {
                    font_keys.push(font.label.clone());
                    font_labels.push(font.label.clone());
                }
                let current_font_idx = font_keys.iter().position(|l| l == &snap.font_family).unwrap_or(0);
                if let Some(picked) = card_dropdown_row(
                    ui,
                    &mut first,
                    palette,
                    &DropdownSpec {
                        menu_title: "Font Family",
                        title: tr("Editor Font Family"),
                        description: tr("Choose an OS-installed monospace font for the editor canvas."),
                        options: &font_labels,
                        current_idx: current_font_idx,
                    },
                ) {
                    actions.push(SettingsAction::SetFontFamily(font_keys[picked].clone()));
                }
            }

            if matches_filter(filter, &["font size", "zoom", "typography", "editor", "字号", "缩放"]) {
                let size = snap.editor.font_size;
                let size_label = if (size - size.round()).abs() < 0.05 { format!("{size:.0} pt") } else { format!("{size:.1} pt") };
                card_setting_row(ui, &mut first, palette, tr("Font Size"), tr("Editor monospace typography size (10–48 pt, 0.5 pt steps)."), |ui| {
                    let spec = StepperSpec {
                        id_salt: "settings_font_size",
                        label: tr("Font Size"),
                        display_value: size_label,
                        value_width: 64.0,
                        can_dec: size > 10.0 + 0.01,
                        can_inc: size < 48.0 - 0.01,
                        is_modified: (size - 14.0).abs() > 0.01,
                        dec_tooltip: tr("Decrease Font Size"),
                        dec_shortcut: Some("Ctrl+-"),
                        inc_tooltip: tr("Increase Font Size"),
                        inc_shortcut: Some("Ctrl++"),
                        reset_tooltip: tr("Reset to 14 pt"),
                        reset_shortcut: Some("Ctrl+0"),
                    };
                    match render_numeric_stepper(ui, &spec, palette) {
                        Some(StepperEvent::Dec) => actions.push(SettingsAction::SetFontSize(((size - 0.5) * 2.0).round() / 2.0)),
                        Some(StepperEvent::Inc) => actions.push(SettingsAction::SetFontSize(((size + 0.5) * 2.0).round() / 2.0)),
                        Some(StepperEvent::Reset) => actions.push(SettingsAction::SetFontSize(14.0)),
                        None => {}
                    }
                });
            }

            if matches_filter(filter, &["line height", "spacing", "typography", "editor", "行高", "行距"]) {
                let lh = snap.editor.line_height_scale;
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Line Height"),
                    tr("Vertical spacing multiplier between editor lines (1.15×–2.20×)."),
                    |ui| {
                        let spec = StepperSpec {
                            id_salt: "settings_line_height",
                            label: tr("Line Height"),
                            display_value: format!("{lh:.2}×"),
                            value_width: 62.0,
                            can_dec: lh > 1.15 + 0.005,
                            can_inc: lh < 2.20 - 0.005,
                            is_modified: (lh - 1.48).abs() > 0.005,
                            dec_tooltip: tr("Decrease Line Height"),
                            dec_shortcut: None,
                            inc_tooltip: tr("Increase Line Height"),
                            inc_shortcut: None,
                            reset_tooltip: tr("Reset to 1.48×"),
                            reset_shortcut: None,
                        };
                        match render_numeric_stepper(ui, &spec, palette) {
                            Some(StepperEvent::Dec) => actions.push(SettingsAction::SetLineHeight(((lh - 0.05) * 100.0).round() / 100.0)),
                            Some(StepperEvent::Inc) => actions.push(SettingsAction::SetLineHeight(((lh + 0.05) * 100.0).round() / 100.0)),
                            Some(StepperEvent::Reset) => actions.push(SettingsAction::SetLineHeight(1.48)),
                            None => {}
                        }
                    },
                );
            }

            if matches_filter(filter, &["mouse", "wheel", "zoom", "resize", "ctrl", "font", "editor", "鼠标", "滚轮", "中键", "缩放", "字号"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_mouse_wheel_zoom",
                    tr("Mouse Wheel Zoom (Ctrl + Wheel)"),
                    tr("Hold Ctrl and scroll the mouse wheel over the editor to resize font size."),
                    snap.prefs.mouse_wheel_zoom,
                )
            {
                actions.push(SettingsAction::SetMouseWheelZoom(on));
            }

            if matches_filter(filter, &["middle", "click", "reset", "zoom", "mouse", "editor", "中键", "重置", "缩放", "鼠标"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_middle_click_reset_zoom",
                    tr("Middle-Click Reset Zoom (Ctrl + Middle Click)"),
                    tr("Press Ctrl + Middle Mouse Button in the editor to reset font size back to 14 pt."),
                    snap.prefs.middle_click_reset_zoom,
                )
            {
                actions.push(SettingsAction::SetMiddleClickResetZoom(on));
            }
        });
    }

    let show_guides = matches_filter(
        filter,
        &[
            "wrap",
            "line numbers",
            "relative",
            "gutter",
            "fold",
            "current line",
            "bracket",
            "indent guide",
            "whitespace",
            "ruler",
            "column",
            "scroll",
            "editor",
            "换行",
            "行号",
            "相对行号",
            "当前行",
            "括号",
            "缩进线",
            "空白",
            "标尺",
            "滚动",
        ],
    );
    if show_guides {
        grouped_card(ui, tr("Display & Guides"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["word wrap", "wrap", "editor", "换行"])
                && let Some(wrap) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_word_wrap",
                    tr("Word Wrap"),
                    tr("Wrap long lines within the editor viewport width."),
                    snap.editor.word_wrap,
                )
            {
                actions.push(SettingsAction::SetWordWrap(wrap));
            }

            if matches_filter(filter, &["line numbers", "gutter", "fold", "editor", "行号", "折叠"])
                && let Some(gutter) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_line_numbers",
                    tr("Line Numbers"),
                    tr("Show the line-number and code-folding gutter."),
                    snap.editor.show_gutter,
                )
            {
                actions.push(SettingsAction::SetShowGutter(gutter));
            }

            if matches_filter(filter, &["relative", "line numbers", "gutter", "editor", "相对行号", "行号"])
                && let Some(rel) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_relative_line_numbers",
                    tr("Relative Line Numbers"),
                    tr("Show relative distance from the active cursor line in the gutter."),
                    snap.editor.relative_line_numbers,
                )
            {
                actions.push(SettingsAction::SetRelativeLineNumbers(rel));
            }

            if matches_filter(filter, &["current line", "highlight", "active line", "editor", "当前行", "高亮"])
                && let Some(hl) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_highlight_current_line",
                    tr("Highlight Current Line"),
                    tr("Tint the background behind lines containing an active cursor."),
                    snap.editor.highlight_current_line,
                )
            {
                actions.push(SettingsAction::SetHighlightCurrentLine(hl));
            }

            if matches_filter(filter, &["bracket", "matching", "highlight", "editor", "括号", "匹配"])
                && let Some(br) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_highlight_brackets",
                    tr("Highlight Matching Brackets"),
                    tr("Outline matching parentheses, square brackets, and braces adjacent to the caret."),
                    snap.editor.highlight_matching_brackets,
                )
            {
                actions.push(SettingsAction::SetHighlightMatchingBrackets(br));
            }

            if matches_filter(filter, &["word", "occurrence", "highlight", "identifier", "editor", "相同词", "高亮"])
                && let Some(occ) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_highlight_word_occurrences",
                    tr("Highlight Word Occurrences"),
                    tr("Subtly outline other visible occurrences of the identifier under the caret or selection."),
                    snap.editor.highlight_word_occurrences,
                )
            {
                actions.push(SettingsAction::SetHighlightWordOccurrences(occ));
            }

            if matches_filter(filter, &["overview", "scrollbar", "marks", "minimap", "bookmarks", "editor", "概览", "滚动条", "标记"])
                && let Some(marks) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_show_overview_marks",
                    tr("Scrollbar Overview Marks"),
                    tr("Show bookmark, search-match, and cursor indicators along the right scrollbar edge."),
                    snap.editor.show_overview_marks,
                )
            {
                actions.push(SettingsAction::SetShowOverviewMarks(marks));
            }

            if matches_filter(filter, &["indent guide", "guides", "indent", "editor", "缩进线", "参考线"])
                && let Some(guides) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_indent_guides",
                    tr("Indent Guides"),
                    tr("Draw subtle vertical hairlines at each indentation level."),
                    snap.editor.show_indent_guides,
                )
            {
                actions.push(SettingsAction::SetShowIndentGuides(guides));
            }

            if matches_filter(filter, &["whitespace", "spaces", "tabs", "editor", "空白"]) {
                let ws_labels = [tr("Off"), tr("All")];
                let current_ws = usize::from(snap.editor.show_whitespace);
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Show Whitespace"),
                    tr("Render subtle dots and arrows for spaces and tab characters."),
                    |ui| {
                        if let Some(picked) = render_segmented_control(ui, "settings_whitespace", &ws_labels, current_ws, palette) {
                            actions.push(SettingsAction::SetShowWhitespace(picked == 1));
                        }
                    },
                );
            }

            if matches_filter(filter, &["ruler", "column", "guide", "80", "120", "editor", "标尺", "参考线"]) {
                let col = snap.editor.ruler_column;
                let display = if col == 0 { tr("Off").to_owned() } else { format!("{col} col") };
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Column Ruler"),
                    tr("Draw a vertical guideline at a fixed column width (0 = off, typical 80 / 100 / 120)."),
                    |ui| {
                        let spec = StepperSpec {
                            id_salt: "settings_ruler_column",
                            label: tr("Column Ruler"),
                            display_value: display,
                            value_width: 68.0,
                            can_dec: col > 0,
                            can_inc: col < 160,
                            is_modified: col != 0,
                            dec_tooltip: tr("Decrease Ruler Column"),
                            dec_shortcut: None,
                            inc_tooltip: tr("Increase Ruler Column"),
                            inc_shortcut: None,
                            reset_tooltip: tr("Turn Off Ruler"),
                            reset_shortcut: None,
                        };
                        match render_numeric_stepper(ui, &spec, palette) {
                            Some(StepperEvent::Dec) => {
                                let next = if col <= 60 { 0 } else { col.saturating_sub(10) };
                                actions.push(SettingsAction::SetRulerColumn(next));
                            }
                            Some(StepperEvent::Inc) => {
                                let next = if col == 0 { 80 } else { (col + 10).min(160) };
                                actions.push(SettingsAction::SetRulerColumn(next));
                            }
                            Some(StepperEvent::Reset) => actions.push(SettingsAction::SetRulerColumn(0)),
                            None => {}
                        }
                    },
                );
            }

            if matches_filter(filter, &["scroll", "past end", "last line", "editor", "滚动", "末行"])
                && let Some(past) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_scroll_past_end",
                    tr("Scroll Beyond Last Line"),
                    tr("Allow vertical scrolling comfortably past the final line of a document."),
                    snap.editor.scroll_past_end,
                )
            {
                actions.push(SettingsAction::SetScrollPastEnd(past));
            }
        });
    }

    let show_editing = matches_filter(
        filter,
        &[
            "cursor",
            "caret",
            "block",
            "underline",
            "auto indent",
            "auto close",
            "bracket",
            "quote",
            "tab",
            "spaces",
            "indent",
            "editor",
            "光标",
            "缩进",
            "闭合",
            "制表符",
            "空格",
        ],
    );
    if show_editing {
        grouped_card(ui, tr("Cursor & Editing"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["cursor", "caret", "style", "block", "underline", "line", "editor", "光标"]) {
                let styles = [tr("Line"), tr("Block"), tr("Underline")];
                let current_style = match snap.editor.cursor_style {
                    CursorStyle::Line => 0,
                    CursorStyle::Block => 1,
                    CursorStyle::Underline => 2,
                };
                card_setting_row(ui, &mut first, palette, tr("Cursor Style"), tr("Choose the caret shape drawn in the editor."), |ui| {
                    if let Some(picked) = render_segmented_control(ui, "settings_cursor_style", &styles, current_style, palette) {
                        let style = match picked {
                            1 => CursorStyle::Block,
                            2 => CursorStyle::Underline,
                            _ => CursorStyle::Line,
                        };
                        actions.push(SettingsAction::SetCursorStyle(style));
                    }
                });
            }

            if matches_filter(filter, &["cursor", "caret", "width", "thickness", "editor", "光标", "粗细"]) {
                let cw = snap.editor.cursor_width;
                card_setting_row(ui, &mut first, palette, tr("Cursor Width"), tr("Stroke thickness for Line cursor style (1–4 px)."), |ui| {
                    let spec = StepperSpec {
                        id_salt: "settings_cursor_width",
                        label: tr("Cursor Width"),
                        display_value: format!("{cw:.0} px"),
                        value_width: 56.0,
                        can_dec: cw > 1.0 + 0.01,
                        can_inc: cw < 4.0 - 0.01,
                        is_modified: (cw - 2.0).abs() > 0.01,
                        dec_tooltip: tr("Thinner Cursor"),
                        dec_shortcut: None,
                        inc_tooltip: tr("Wider Cursor"),
                        inc_shortcut: None,
                        reset_tooltip: tr("Reset to 2 px"),
                        reset_shortcut: None,
                    };
                    match render_numeric_stepper(ui, &spec, palette) {
                        Some(StepperEvent::Dec) => actions.push(SettingsAction::SetCursorWidth((cw - 1.0).max(1.0))),
                        Some(StepperEvent::Inc) => actions.push(SettingsAction::SetCursorWidth((cw + 1.0).min(4.0))),
                        Some(StepperEvent::Reset) => actions.push(SettingsAction::SetCursorWidth(2.0)),
                        None => {}
                    }
                });
            }

            if matches_filter(filter, &["auto indent", "enter", "indent", "editor", "自动缩进", "缩进"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_auto_indent",
                    tr("Auto Indent"),
                    tr("Preserve leading indentation automatically when pressing Enter."),
                    snap.editor.auto_indent,
                )
            {
                actions.push(SettingsAction::SetAutoIndent(on));
            }

            if matches_filter(filter, &["auto close", "brackets", "quotes", "pairs", "editor", "闭合", "括号", "引号"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_auto_close_brackets",
                    tr("Auto-Close Brackets & Quotes"),
                    tr("Automatically insert matching closing brackets or quotes, and wrap active selections."),
                    snap.editor.auto_close_brackets,
                )
            {
                actions.push(SettingsAction::SetAutoCloseBrackets(on));
            }

            if matches_filter(filter, &["tab width", "indent", "spaces", "editor", "制表符", "缩进"]) {
                let tab_values = [2usize, 4, 8];
                let tab_labels = ["2", "4", "8"];
                let current_tab_idx = tab_values.iter().position(|&w| w == snap.editor.tab_width).unwrap_or(1);
                card_setting_row(ui, &mut first, palette, tr("Tab Width"), tr("Number of spaces displayed per indentation stop."), |ui| {
                    if let Some(picked) = render_segmented_control(ui, "settings_tab_width", &tab_labels, current_tab_idx, palette) {
                        actions.push(SettingsAction::SetTabWidth(tab_values[picked]));
                    }
                });
            }

            if matches_filter(filter, &["insert spaces", "expand tabs", "tab", "editor", "空格", "制表符"])
                && let Some(expand) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_expand_tabs",
                    tr("Insert Spaces for Tab"),
                    tr("Insert soft spaces instead of a literal tab character when pressing Tab."),
                    snap.editor.expand_tabs,
                )
            {
                actions.push(SettingsAction::SetExpandTabs(expand));
            }
        });
    }
}

fn render_files_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    let show_defaults =
        matches_filter(filter, &["files", "new file", "eol", "line ending", "lf", "crlf", "encoding", "utf-8", "gb18030", "文件", "换行符", "编码"]);
    if show_defaults {
        grouped_card(ui, tr("New File Defaults"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["eol", "line ending", "lf", "crlf", "files", "换行符", "文件"]) {
                let labels = [tr("System"), "LF", "CRLF"];
                let current = match snap.prefs.default_line_ending {
                    DefaultLineEndingPref::System => 0,
                    DefaultLineEndingPref::Lf => 1,
                    DefaultLineEndingPref::CrLf => 2,
                };
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Default Line Ending"),
                    tr("Line ending style applied to newly created untitled documents."),
                    |ui| {
                        if let Some(picked) = render_segmented_control(ui, "settings_default_eol", &labels, current, palette) {
                            let pref = match picked {
                                1 => DefaultLineEndingPref::Lf,
                                2 => DefaultLineEndingPref::CrLf,
                                _ => DefaultLineEndingPref::System,
                            };
                            actions.push(SettingsAction::SetDefaultLineEnding(pref));
                        }
                    },
                );
            }

            if matches_filter(filter, &["encoding", "utf-8", "gb18030", "utf-16", "files", "编码", "文件"]) {
                let enc_labels: Vec<String> = DefaultEncodingPref::ALL.iter().map(|e| e.label().to_owned()).collect();
                let current_enc = DefaultEncodingPref::ALL.iter().position(|&e| e == snap.prefs.default_encoding).unwrap_or(0);
                if let Some(picked) = card_dropdown_row(
                    ui,
                    &mut first,
                    palette,
                    &DropdownSpec {
                        menu_title: "Default Encoding",
                        title: tr("Default Encoding"),
                        description: tr("Character encoding used when saving newly created documents."),
                        options: &enc_labels,
                        current_idx: current_enc,
                    },
                ) {
                    actions.push(SettingsAction::SetDefaultEncoding(DefaultEncodingPref::ALL[picked]));
                }
            }
        });
    }

    let show_save = matches_filter(filter, &["save", "trim", "trailing", "whitespace", "newline", "final", "files", "保存", "行尾", "空白", "换行"]);
    if show_save {
        grouped_card(ui, tr("Save Hygiene"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["trim", "trailing", "whitespace", "save", "files", "行尾", "空格", "保存"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_trim_on_save",
                    tr("Trim Trailing Whitespace on Save"),
                    tr("Automatically remove trailing spaces and tabs from every line before writing to disk."),
                    snap.prefs.trim_trailing_whitespace_on_save,
                )
            {
                actions.push(SettingsAction::SetTrimTrailingWhitespaceOnSave(on));
            }

            if matches_filter(filter, &["final newline", "newline", "eof", "save", "files", "末尾换行", "保存"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_final_newline_on_save",
                    tr("Ensure Final Newline on Save"),
                    tr("Guarantee non-empty files end with a trailing line ending when saved."),
                    snap.prefs.ensure_final_newline_on_save,
                )
            {
                actions.push(SettingsAction::SetEnsureFinalNewlineOnSave(on));
            }
        });
    }

    let show_session =
        matches_filter(filter, &["session", "restore", "auto save", "focus", "recent", "history", "files", "会话", "恢复", "自动保存", "最近"]);
    if show_session {
        grouped_card(ui, tr("Session & History"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["session", "restore", "startup", "files", "会话", "恢复", "启动"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_restore_session",
                    tr("Restore Previous Session on Startup"),
                    tr("Reopen previously active tabs and recover unsaved drafts on launch."),
                    snap.prefs.restore_session_on_startup,
                )
            {
                actions.push(SettingsAction::SetRestoreSessionOnStartup(on));
            }

            if matches_filter(filter, &["close", "prompt", "draft", "notepad", "unsaved", "files", "关闭", "草稿", "弹窗"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_close_keep_drafts",
                    tr("Close Without Prompt (Keep Drafts)"),
                    tr("Skip the save confirmation dialog on close and keep unsaved changes in crash-safe drafts."),
                    snap.prefs.close_without_prompt_keep_drafts,
                )
            {
                actions.push(SettingsAction::SetCloseWithoutPromptKeepDrafts(on));
            }

            if matches_filter(filter, &["auto save", "focus", "save", "files", "自动保存", "失焦"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_auto_save_focus",
                    tr("Auto-Save on Focus Loss"),
                    tr("Automatically save modified files that already exist on disk when switching away from TextCraft."),
                    snap.prefs.auto_save_on_focus_loss,
                )
            {
                actions.push(SettingsAction::SetAutoSaveOnFocusLoss(on));
            }

            if matches_filter(filter, &["recent", "history", "clear", "files", "最近", "历史", "清除"]) {
                let count_s = snap.recent_files_count.to_string();
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Recent Files History"),
                    tr("Manage the list of recently opened files shown under File -> Open Recent."),
                    |ui| {
                        if render_settings_button(
                            ui,
                            "settings_clear_recent",
                            tr("Clear Recent"),
                            SettingsButtonKind::Ghost,
                            snap.recent_files_count > 0,
                            palette,
                        ) {
                            actions.push(SettingsAction::ClearRecentFiles);
                        }
                        ui.add_space(8.0);
                        let _ = Badge::new(tr_fmt("{count} files", &[("count", &count_s)]))
                            .variant(Variant::look(Emphasis::Soft, Tone::Neutral))
                            .show(ui);
                    },
                );
            }
        });
    }
}

fn render_workspace_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    if matches_filter(filter, &["mode", "tier", "minimal", "standard", "workspace", "file tree", "极简", "标准", "工作区", "文件树", "按需"])
    {
        grouped_card(ui, tr("Workbench Mode (On-Demand Loading)"), palette, |ui| {
            let mut first = true;
            let tier_opts = [tr("Minimal"), tr("Standard"), tr("Workspace")];
            let cur_tier = match snap.prefs.workbench_tier {
                WorkbenchTier::Minimal => 0,
                WorkbenchTier::Standard => 1,
                WorkbenchTier::Workspace => 2,
            };
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Active Mode"),
                tr(
                    "Minimal keeps single-pane simplicity; Standard adds Split View & Outline; Workspace lazily loads the Folder File Tree and reclaims memory when switched off.",
                ),
                |ui| {
                    if let Some(picked) = render_segmented_control(ui, "settings_workbench_tier", &tier_opts, cur_tier, palette) {
                        let next = match picked {
                            0 => WorkbenchTier::Minimal,
                            2 => WorkbenchTier::Workspace,
                            _ => WorkbenchTier::Standard,
                        };
                        actions.push(SettingsAction::SetWorkbenchTier(next));
                    }
                },
            );
        });
    }

    if matches_filter(filter, &["sync scroll", "split", "drag", "workspace", "分屏", "同步", "拖拽", "工作区"]) {
        grouped_card(ui, tr("Split View & Navigation"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["sync scroll", "split", "workspace", "分屏", "同步"])
                && let Some(sync) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_sync_scroll",
                    tr("Sync Scroll Across Split Panes"),
                    tr("Synchronize vertical scroll offsets across side-by-side panes."),
                    snap.prefs.sync_scroll,
                )
            {
                actions.push(SettingsAction::SetSyncScroll(sync));
            }

            if matches_filter(filter, &["drag", "split", "gesture", "tab", "workspace", "拖拽", "分屏"])
                && let Some(drag) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_drag_to_split",
                    tr("Drag-to-Split Gestures"),
                    tr("Drag any tab toward a pane edge to split directly from the tab bar; drag back to merge."),
                    snap.prefs.drag_to_split,
                )
            {
                actions.push(SettingsAction::SetDragToSplit(drag));
            }
        });
    }

    if matches_filter(
        filter,
        &["large file", "performance", "threshold", "external", "reload", "watch", "workspace", "大文件", "性能", "外部", "重载"],
    ) {
        grouped_card(ui, tr("Performance & External Changes"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["large file", "performance", "threshold", "mib", "workspace", "大文件", "性能", "阈值"]) {
                let mib = snap.editor.large_file_threshold_mib;
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Large File Protection Threshold"),
                    tr("Auto-activates zero-copy streaming and syntax bypass above this file size (4–128 MiB)."),
                    |ui| {
                        let spec = StepperSpec {
                            id_salt: "settings_large_file_mib",
                            label: tr("Large File Protection Threshold"),
                            display_value: format!("{mib} MiB"),
                            value_width: 72.0,
                            can_dec: mib > 4,
                            can_inc: mib < 128,
                            is_modified: mib != 16,
                            dec_tooltip: tr("Lower Threshold"),
                            dec_shortcut: None,
                            inc_tooltip: tr("Raise Threshold"),
                            inc_shortcut: None,
                            reset_tooltip: tr("Reset to 16 MiB"),
                            reset_shortcut: None,
                        };
                        match render_numeric_stepper(ui, &spec, palette) {
                            Some(StepperEvent::Dec) => actions.push(SettingsAction::SetLargeFileThresholdMib(mib.saturating_sub(4).max(4))),
                            Some(StepperEvent::Inc) => actions.push(SettingsAction::SetLargeFileThresholdMib((mib + 4).min(128))),
                            Some(StepperEvent::Reset) => actions.push(SettingsAction::SetLargeFileThresholdMib(16)),
                            None => {}
                        }
                    },
                );
            }

            if matches_filter(filter, &["external", "reload", "watch", "disk", "workspace", "外部", "重载", "监听"]) {
                let labels = [tr("Prompt"), tr("Auto Reload"), tr("Ignore")];
                let current = match snap.prefs.external_change_policy {
                    ExternalChangePolicy::Prompt => 0,
                    ExternalChangePolicy::AutoReload => 1,
                    ExternalChangePolicy::Ignore => 2,
                };
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("External File Changes"),
                    tr("Action taken when an open file is modified outside TextCraft."),
                    |ui| {
                        if let Some(picked) = render_segmented_control(ui, "settings_external_policy", &labels, current, palette) {
                            let policy = match picked {
                                1 => ExternalChangePolicy::AutoReload,
                                2 => ExternalChangePolicy::Ignore,
                                _ => ExternalChangePolicy::Prompt,
                            };
                            actions.push(SettingsAction::SetExternalChangePolicy(policy));
                        }
                    },
                );
            }
        });
    }
}

fn render_shortcuts_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    let rec_id = egui::Id::NULL.with(SETTINGS_RECORDING_SHORTCUT_KEY);
    let mut recording = ui.ctx().data(|d| d.get_temp::<Option<ShortcutId>>(rec_id).flatten());

    if let Some(target_id) = recording {
        let mut captured: Option<KeyBinding> = None;
        let mut cancel = false;
        ui.ctx().input(|i| {
            for ev in &i.events {
                if let egui::Event::Key { key, pressed: true, modifiers, .. } = ev {
                    if *key == egui::Key::Escape {
                        cancel = true;
                        break;
                    }
                    if let Some(code) = KeyCode::from_egui(*key) {
                        let binding = KeyBinding::new(modifiers.command || modifiers.ctrl, modifiers.shift, modifiers.alt, code);
                        if binding.is_valid_global() {
                            captured = Some(binding);
                            break;
                        }
                    }
                }
            }
        });
        if let Some(binding) = captured {
            actions.push(SettingsAction::SetShortcut(target_id, binding));
            recording = None;
        } else if cancel {
            recording = None;
        }
    }

    if filter.is_empty() {
        grouped_card(ui, tr("Keyboard Shortcuts"), palette, |ui| {
            let mut first = true;
            let custom_count = snap.keymap.overrides.len();
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Keyboard Shortcuts"),
                tr("Click any shortcut pill to record a new key combination (Ctrl, Alt, or Function key required)."),
                |ui| {
                    if render_settings_button(
                        ui,
                        "settings_reset_all_shortcuts",
                        tr("Reset All Shortcuts"),
                        SettingsButtonKind::Ghost,
                        custom_count > 0,
                        palette,
                    ) {
                        actions.push(SettingsAction::ResetAllShortcuts);
                        recording = None;
                    }
                    if custom_count > 0 {
                        ui.add_space(8.0);
                        let cnt_s = custom_count.to_string();
                        let _ =
                            Badge::new(tr_fmt("{count} custom", &[("count", &cnt_s)])).variant(Variant::look(Emphasis::Soft, Tone::Info)).show(ui);
                    }
                },
            );
        });
    }

    for &category in ShortcutCategory::ALL {
        let cat_items: Vec<ShortcutId> = ShortcutId::ALL
            .iter()
            .copied()
            .filter(|&id| {
                if id.category() != category {
                    return false;
                }
                if filter.is_empty() {
                    return true;
                }
                let en = id.title();
                let loc = tr(en);
                let binding = snap.keymap.effective_binding(id).format_display();
                matches_filter(filter, &[en, loc, &binding, "shortcut", "keymap", "快捷键"])
            })
            .collect();
        if cat_items.is_empty() {
            continue;
        }
        grouped_card(ui, tr(category.label()), palette, |ui| {
            let mut first = true;
            for id in cat_items {
                render_shortcut_row(ui, &mut first, id, snap, &mut recording, palette, actions);
            }
        });
    }

    ui.ctx().data_mut(|d| d.insert_temp(rec_id, recording));
}

fn render_shortcut_row(
    ui: &mut Ui,
    first: &mut bool,
    id: ShortcutId,
    snap: &SettingsSnapshot,
    recording: &mut Option<ShortcutId>,
    palette: &EditorPalette,
    actions: &mut Vec<SettingsAction>,
) {
    let is_rec = *recording == Some(id);
    let binding = snap.keymap.effective_binding(id);
    let is_custom = snap.keymap.is_customized(id);
    let conflicts = snap.keymap.conflicts_for(id);
    let desc = if is_custom { tr("Custom") } else { tr(id.category().label()) };
    card_setting_row(ui, first, palette, tr(id.title()), desc, |ui| {
        // Right-to-left layout: keycap button flush right, optional reset & conflict badge to its left.
        let label = if is_rec { tr("Press keys…").to_owned() } else { binding.format_display() };
        let font = if is_rec { UiType::proportional(UiType::STATUS) } else { egui::FontId::monospace(12.0) };
        let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.clone(), font.clone(), palette.text_normal).size().x);
        let pill_w = (text_w + 22.0).max(86.0).round();
        let (pill_rect, pill_resp) = ui.allocate_exact_size(Vec2::new(pill_w, CONTROL_HEIGHT), Sense::click());
        if !ui.is_sizing_pass() {
            pill_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {label}", tr(id.title()))));
            if pill_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let (fill, border, ink) = if is_rec {
                (palette.accent_soft, Stroke::new(1.5, palette.accent_solid), palette.text_normal)
            } else if pill_resp.hovered() {
                (palette.control_hover_fill, Stroke::new(1.0, palette.text_muted), palette.text_normal)
            } else {
                (palette.control_fill, Stroke::new(1.0, palette.control_border), palette.text_normal)
            };
            paint_smooth_rounded_rect(ui.painter(), pill_rect, UiRadius::CONTROL, fill, border);
            ui.painter().text(pill_rect.center(), Align2::CENTER_CENTER, &label, font, ink);
            if pill_resp.clicked() {
                *recording = if is_rec { None } else { Some(id) };
            }
        }

        if is_custom {
            ui.add_space(6.0);
            let (reset_rect, reset_resp) = ui.allocate_exact_size(Vec2::splat(CONTROL_HEIGHT), Sense::click());
            if !ui.is_sizing_pass() {
                reset_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Reset to Default")));
                if reset_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    paint_smooth_rounded_rect(ui.painter(), reset_rect, UiRadius::CONTROL, palette.control_hover_fill, Stroke::NONE);
                }
                let icon_ink = if reset_resp.hovered() { palette.text_normal } else { palette.text_muted };
                paint_reset_icon(ui.painter(), reset_rect.center(), icon_ink);
                show_codex_tooltip(ui, &reset_resp, tr("Reset to Default"), None, palette);
                if reset_resp.clicked() {
                    actions.push(SettingsAction::ResetShortcut(id));
                    if is_rec {
                        *recording = None;
                    }
                }
            }
        }

        if !conflicts.is_empty() {
            ui.add_space(6.0);
            let _ = Badge::new(tr("Conflict")).variant(Variant::look(Emphasis::Soft, Tone::Warn)).show(ui);
        }
    });
}

fn render_system_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    if matches_filter(filter, &["windows", "explorer", "context menu", "hkcu", "register", "textcraft", "右键", "资源管理器", "集成", "系统"])
    {
        let (status_badge, badge_tone) = match &snap.shell_status {
            ShellIntegrationStatus::Registered { .. } => (tr("Registered"), Tone::Good),
            ShellIntegrationStatus::NotRegistered => (tr("Not Registered"), Tone::Neutral),
            ShellIntegrationStatus::UnsupportedPlatform => (tr("Windows Only"), Tone::Neutral),
        };

        grouped_card(ui, tr("Windows Explorer Context Menu"), palette, |ui| {
            let mut first = true;
            let status_desc =
                tr_fmt("Adds \"{label}\" under HKCU (no admin required) to Windows Explorer.", &[("label", DEFAULT_CONTEXT_MENU_LABEL)]);
            card_setting_row(ui, &mut first, palette, tr("Context Menu Status"), &status_desc, |ui| {
                let _ = Badge::new(status_badge).variant(Variant::look(Emphasis::Soft, badge_tone)).show(ui);
            });

            if !matches!(snap.shell_status, ShellIntegrationStatus::UnsupportedPlatform) {
                let is_registered = snap.shell_status.is_registered();
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Registration"),
                    tr("Register or cleanly remove only TextCraft's per-user registry keys."),
                    |ui| {
                        // Right-to-left layout: Unregister on far right, Register/Re-register to its left.
                        if render_settings_button(
                            ui,
                            "settings_shell_unregister",
                            tr("Unregister"),
                            SettingsButtonKind::Ghost,
                            is_registered,
                            palette,
                        ) {
                            actions.push(SettingsAction::UnregisterShellContextMenu);
                        }
                        ui.add_space(8.0);
                        let register_kind = if is_registered { SettingsButtonKind::Secondary } else { SettingsButtonKind::Primary };
                        let register_label = if is_registered {
                            tr_fmt("Re-register \"{label}\"", &[("label", DEFAULT_CONTEXT_MENU_LABEL)])
                        } else {
                            tr_fmt("Register \"{label}\"", &[("label", DEFAULT_CONTEXT_MENU_LABEL)])
                        };
                        if render_settings_button(ui, "settings_shell_register", &register_label, register_kind, true, palette) {
                            actions.push(SettingsAction::RegisterShellContextMenu);
                        }
                    },
                );
            }

            let formats_count = COMMON_TEXT_EXTENSIONS.len().to_string();
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Scoped Text Formats"),
                tr("Plain text, Markdown, logs, CSV/TSV, JSON, TOML, YAML, INI, XML, and common source files (binary/media files untouched)."),
                |ui| {
                    let _ = Badge::new(tr_fmt("{count} formats", &[("count", &formats_count)]))
                        .variant(Variant::look(Emphasis::Soft, Tone::Neutral))
                        .show(ui);
                },
            );
        });

        if let ShellIntegrationStatus::Registered { command } = &snap.shell_status {
            let _ = Text::new(tr_fmt("Active command: {cmd}", &[("cmd", command)])).shade(Shade::Muted).show(ui);
            ui.add_space(6.0);
        }
        if let Some(feedback) = &snap.shell_feedback {
            let _ = Text::new(feedback.clone()).shade(Shade::Muted).show(ui);
            ui.add_space(12.0);
        }
    }

    if matches_filter(filter, &["update", "version", "reset", "defaults", "system", "更新", "版本", "重置", "默认", "系统"]) {
        grouped_card(ui, tr("Updates & Maintenance"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["update", "version", "check", "system", "更新", "版本"]) {
                let ver_label = format!("v{CURRENT_VERSION}");
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Application Updates"),
                    tr("Checks official GitHub Releases (tzhaos/textcraft) with SHA-256 verification."),
                    |ui| {
                        if render_settings_button(
                            ui,
                            "settings_check_updates",
                            tr("Check for Updates…"),
                            SettingsButtonKind::Secondary,
                            true,
                            palette,
                        ) {
                            actions.push(SettingsAction::CheckForUpdatesNow);
                        }
                        ui.add_space(8.0);
                        let _ = Badge::new(ver_label.clone()).variant(Variant::look(Emphasis::Soft, Tone::Info)).show(ui);
                    },
                );
            }

            if matches_filter(filter, &["auto", "startup", "update", "system", "自动检查", "更新"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_auto_check_updates",
                    tr("Check for Updates on Startup"),
                    tr("Quietly check for new TextCraft releases in the background when launching."),
                    snap.prefs.auto_check_updates,
                )
            {
                actions.push(SettingsAction::SetAutoCheckUpdates(on));
            }

            if matches_filter(filter, &["reset", "defaults", "factory", "system", "重置", "恢复默认"]) {
                let armed_id = egui::Id::NULL.with(SETTINGS_RESET_ARMED_KEY);
                let mut armed = ui.ctx().data(|d| d.get_temp::<bool>(armed_id)).unwrap_or(false);
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Reset All Settings"),
                    tr("Restore typography, editor guides, file defaults, and workspace preferences to factory values."),
                    |ui| {
                        if armed {
                            if render_settings_button(ui, "settings_reset_cancel", tr("Cancel"), SettingsButtonKind::Ghost, true, palette) {
                                armed = false;
                            }
                            ui.add_space(8.0);
                            if render_settings_button(ui, "settings_reset_confirm", tr("Confirm Reset"), SettingsButtonKind::Primary, true, palette) {
                                actions.push(SettingsAction::ResetAllSettings);
                                armed = false;
                            }
                        } else if render_settings_button(
                            ui,
                            "settings_reset_defaults",
                            tr("Reset Defaults"),
                            SettingsButtonKind::Secondary,
                            true,
                            palette,
                        ) {
                            armed = true;
                        }
                    },
                );
                ui.ctx().data_mut(|d| d.insert_temp(armed_id, armed));
            }
        });
    }
}
