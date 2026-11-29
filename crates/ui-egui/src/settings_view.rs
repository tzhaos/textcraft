//! First-class Settings tab (`Ctrl+,`) featuring a modern grouped-card macOS/ChatGPT-style layout:
//! searchable left navigation sidebar with monochrome icons, bold page headings, and 12px grouped
//! rounded cards with left-aligned labels and right-aligned native `craft-ui` controls.

use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{ContrastChoice, ModeChoice, Rgba, Size, ThemeId, Variant, builtins};
use craft_ui::buttons::{Button, FILLED};
use craft_ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Badge, Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::text::TextField;
use egui::{Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, Vec2};
use textcraft_engine::DocumentId;
use textcraft_engine::shell_integration::{COMMON_TEXT_EXTENSIONS, DEFAULT_CONTEXT_MENU_LABEL, ShellIntegrationStatus};

use crate::dropdown::show_select_dropdown;
use crate::editor_view::EditorConfig;
use crate::fonts::available_mono_fonts;
use crate::i18n::{LanguagePref, tr, tr_fmt};
use crate::palette::EditorPalette;
use crate::tooltip::show_codex_tooltip;

/// Reserved virtual [`DocumentId`] representing the built-in Settings tab inside any tab strip.
pub const SETTINGS_DOC_ID: DocumentId = DocumentId(u64::MAX);

const SIDEBAR_WIDTH: f32 = 228.0;
const CONTENT_MAX_WIDTH: f32 = 720.0;
const NAV_ITEM_HEIGHT: f32 = 34.0;
const NAV_ITEM_RADIUS: u8 = 8;
const CARD_RADIUS: u8 = 12;
const SETTINGS_SEARCH_KEY: &str = "textcraft_settings_search_query";

/// Curated WCAG-checked accent color overrides applied cleanly via `RootEnv::accent` (`ThemeDef::with_accent`).
pub const ACCENT_PRESETS: &[(&str, Option<[u8; 3]>)] = &[
    ("Theme Default", None),
    ("ArtCraft Blue", Some([0x2B, 0x70, 0xE4])),
    ("Stationery Teal", Some([0x0E, 0x8A, 0x8A])),
    ("Emerald", Some([0x1F, 0x9D, 0x55])),
    ("Persimmon", Some([0xE8, 0x62, 0x1A])),
    ("Violet", Some([0x7C, 0x5C, 0xFF])),
    ("Crimson", Some([0xD9, 0x3B, 0x4E])),
];

/// Line-height multipliers selectable in Editor settings.
pub const LINE_HEIGHT_PRESETS: &[(&str, f32)] =
    &[("Compact (1.25×)", 1.25), ("Standard (1.48×)", 1.48), ("Relaxed (1.65×)", 1.65), ("Spacious (1.85×)", 1.85)];

/// Resolves an accent preset label into an optional `craft_theme::Rgba` seed.
#[must_use]
pub fn accent_rgba_for_preset(name: &str) -> Option<Rgba> {
    ACCENT_PRESETS.iter().find(|(label, _)| *label == name).and_then(|(_, rgb)| rgb.map(|[r, g, b]| Rgba::rgb(r, g, b)))
}

/// Top-level category displayed in the Settings left navigation sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsSection {
    /// Theme, color mode, accent color, density, and contrast.
    #[default]
    Appearance,
    /// Typography, font family, line height, indentation, and editor guides.
    Editor,
    /// Split panes, file tree sidebar, and large-file protection.
    Workspace,
    /// Zero-admin Windows Explorer context menu registration.
    Windows,
}

impl SettingsSection {
    fn title(self) -> &'static str {
        match self {
            Self::Appearance => tr("Appearance"),
            Self::Editor => tr("Editor"),
            Self::Workspace => tr("Workspace"),
            Self::Windows => tr("Windows"),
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
    /// Editor visual and indentation settings.
    pub editor: EditorConfig,
    /// Whether synchronized scrolling across split panes is enabled.
    pub sync_scroll: bool,
    /// Whether the left Workspace File Tree sidebar is visible.
    pub file_tree_open: bool,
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
    SetFontFamily(String),
    SetFontSize(f32),
    SetLineHeight(f32),
    SetWordWrap(bool),
    SetShowGutter(bool),
    SetShowWhitespace(bool),
    SetExpandTabs(bool),
    SetTabWidth(usize),
    SetSyncScroll(bool),
    SetFileTreeOpen(bool),
    RegisterShellContextMenu,
    UnregisterShellContextMenu,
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

    let sidebar_w = SIDEBAR_WIDTH.min((rect.width() * 0.30).max(168.0));
    let sidebar_rect = Rect::from_min_max(rect.min, Pos2::new(rect.min.x + sidebar_w, rect.max.y));
    let content_rect = Rect::from_min_max(Pos2::new(sidebar_rect.max.x, rect.min.y), rect.max);

    ui.painter().rect_filled(sidebar_rect, 0.0, sidebar_bg);
    ui.painter().line_segment(
        [Pos2::new(sidebar_rect.max.x, sidebar_rect.min.y), Pos2::new(sidebar_rect.max.x, sidebar_rect.max.y)],
        Stroke::new(1.0, palette.gutter_divider),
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
            let col_w = CONTENT_MAX_WIDTH.min((avail - 64.0).max(320.0));
            let side_pad = ((avail - col_w) * 0.5).max(32.0);
            ui.add_space(side_pad);
            ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                if !filter.is_empty() {
                    render_page_title(ui, tr("Search Results"), palette);
                    render_appearance_cards(ui, snap, &filter, palette, &mut actions);
                    render_editor_cards(ui, snap, &filter, palette, &mut actions);
                    render_workspace_cards(ui, snap, &filter, palette, &mut actions);
                    render_windows_cards(ui, snap, &filter, palette, &mut actions);
                } else {
                    render_page_title(ui, active_section.title(), palette);
                    match active_section {
                        SettingsSection::Appearance => render_appearance_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Editor => render_editor_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Workspace => render_workspace_cards(ui, snap, "", palette, &mut actions),
                        SettingsSection::Windows => render_windows_cards(ui, snap, "", palette, &mut actions),
                    }
                }
            });
        });
        ui.add_space(36.0);
    });

    actions
}

fn blend_rgb(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| -> u8 { (f32::from(x) * (1.0 - t) + f32::from(y) * t).round().clamp(0.0, 255.0) as u8 };
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

fn render_sidebar(ui: &mut Ui, sidebar_rect: Rect, active: &mut SettingsSection, query: &mut String, palette: &EditorPalette) {
    let inner = sidebar_rect.shrink2(Vec2::new(14.0, 18.0));
    let mut side_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    side_ui.vertical(|ui| {
        let (title_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
        ui.painter().text(
            Pos2::new(title_rect.min.x + 6.0, title_rect.center().y),
            egui::Align2::LEFT_CENTER,
            tr("Settings"),
            FontId::proportional(17.0),
            palette.text_normal,
        );
        ui.add_space(10.0);

        let _ =
            TextField::search("Search settings", Bind::bound(query)).id_salt("settings_search_input").placeholder(tr("Search settings…")).show(ui);
        ui.add_space(16.0);

        render_nav_group_label(ui, tr("General"), palette);
        render_nav_item(ui, SettingsSection::Appearance, active, palette);
        render_nav_item(ui, SettingsSection::Editor, active, palette);
        render_nav_item(ui, SettingsSection::Workspace, active, palette);

        ui.add_space(14.0);
        render_nav_group_label(ui, tr("Integration"), palette);
        render_nav_item(ui, SettingsSection::Windows, active, palette);
    });
}

fn render_nav_group_label(ui: &mut Ui, label: &str, palette: &EditorPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    ui.painter().text(
        Pos2::new(rect.min.x + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        palette.gutter_text,
    );
    ui.add_space(2.0);
}

fn render_nav_item(ui: &mut Ui, section: SettingsSection, active: &mut SettingsSection, palette: &EditorPalette) {
    let is_active = *active == section;
    let (item_rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), NAV_ITEM_HEIGHT), Sense::click());
    let hovered = resp.hovered();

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
        ui.painter().rect_filled(item_rect, CornerRadius::same(NAV_ITEM_RADIUS), active_fill);
    } else if hovered {
        ui.painter().rect_filled(item_rect, CornerRadius::same(NAV_ITEM_RADIUS), hover_fill);
    }

    let ink = if is_active || hovered { palette.text_normal } else { palette.text_muted };
    paint_nav_icon(ui.painter(), Pos2::new(item_rect.min.x + 17.0, item_rect.center().y), section, ink);
    ui.painter().text(
        Pos2::new(item_rect.min.x + 34.0, item_rect.center().y),
        egui::Align2::LEFT_CENTER,
        section.title(),
        FontId::proportional(13.5),
        ink,
    );
    if resp.clicked() {
        *active = section;
    }
    ui.add_space(3.0);
}

/// Draws a crisp 14px vector monochrome icon for each sidebar category (zero font-glyph dependency).
fn paint_nav_icon(painter: &egui::Painter, c: Pos2, section: SettingsSection, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    match section {
        SettingsSection::Appearance => {
            painter.circle_stroke(c, 3.6, stroke);
            for (dx, dy) in [(0.0, -6.2), (0.0, 6.2), (-6.2, 0.0), (6.2, 0.0), (-4.4, -4.4), (4.4, -4.4), (-4.4, 4.4), (4.4, 4.4)] {
                let p0 = Pos2::new(c.x + dx * 0.78, c.y + dy * 0.78);
                let p1 = Pos2::new(c.x + dx, c.y + dy);
                painter.line_segment([p0, p1], stroke);
            }
        }
        SettingsSection::Editor => {
            let r = Rect::from_center_size(c, Vec2::new(12.0, 12.0));
            painter.rect_stroke(r, CornerRadius::same(2), stroke, egui::StrokeKind::Inside);
            painter.line_segment([Pos2::new(r.min.x + 2.5, c.y - 2.2), Pos2::new(r.max.x - 2.5, c.y - 2.2)], stroke);
            painter.line_segment([Pos2::new(r.min.x + 2.5, c.y + 0.5), Pos2::new(r.max.x - 3.5, c.y + 0.5)], stroke);
            painter.line_segment([Pos2::new(r.min.x + 2.5, c.y + 3.2), Pos2::new(r.max.x - 5.0, c.y + 3.2)], stroke);
        }
        SettingsSection::Workspace => {
            let r = Rect::from_center_size(c, Vec2::new(12.5, 11.5));
            painter.rect_stroke(r, CornerRadius::same(2), stroke, egui::StrokeKind::Inside);
            painter.line_segment([Pos2::new(c.x - 1.5, r.min.y), Pos2::new(c.x - 1.5, r.max.y)], stroke);
        }
        SettingsSection::Windows => {
            for (ox, oy) in [(-3.2, -3.2), (3.2, -3.2), (-3.2, 3.2), (3.2, 3.2)] {
                let sq = Rect::from_center_size(Pos2::new(c.x + ox, c.y + oy), Vec2::splat(4.8));
                painter.rect_stroke(sq, CornerRadius::same(1), stroke, egui::StrokeKind::Inside);
            }
        }
    }
}

fn render_page_title(ui: &mut Ui, title: &str, palette: &EditorPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
    ui.painter().text(Pos2::new(rect.min.x, rect.center().y), egui::Align2::LEFT_CENTER, title, FontId::proportional(24.0), palette.text_normal);
    ui.add_space(18.0);
}

fn matches_filter(filter: &str, haystack: &[&str]) -> bool {
    filter.is_empty() || haystack.iter().any(|s| s.to_ascii_lowercase().contains(filter))
}

/// Renders one titled grouped rounded card (12px corners, subtle border, inset hairline dividers).
fn grouped_card(ui: &mut Ui, group_title: &str, palette: &EditorPalette, body: impl FnOnce(&mut Ui)) {
    let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
    ui.painter().text(
        Pos2::new(hdr_rect.min.x + 2.0, hdr_rect.center().y),
        egui::Align2::LEFT_CENTER,
        group_title,
        FontId::proportional(14.0),
        palette.text_normal,
    );
    ui.add_space(6.0);

    let card_fill = if palette.is_dark { palette.raised_bg } else { Color32::WHITE };
    let card_border = if palette.is_dark {
        blend_rgb(palette.raised_bg, palette.text_normal, 0.12)
    } else {
        blend_rgb(palette.chrome_bg, palette.text_normal, 0.11)
    };

    Frame::new()
        .fill(card_fill)
        .stroke(Stroke::new(1.0, card_border))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::symmetric(18, 4))
        .show(ui, |ui| {
            ui.set_width((ui.available_width()).max(260.0));
            body(ui);
        });
    ui.add_space(22.0);
}

fn card_row_divider(ui: &mut Ui, palette: &EditorPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    let line_color =
        if palette.is_dark { blend_rgb(palette.raised_bg, palette.text_normal, 0.08) } else { blend_rgb(Color32::WHITE, palette.text_normal, 0.08) };
    ui.painter().line_segment([Pos2::new(rect.min.x, rect.center().y), Pos2::new(rect.max.x, rect.center().y)], Stroke::new(1.0, line_color));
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
        let label_w = (row_w * 0.58).clamp(180.0, 420.0);
        ui.allocate_ui_with_layout(Vec2::new(label_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(title_owned).size(13.5).color(palette.text_normal)).wrap());
            ui.add_space(3.0);
            ui.add(egui::Label::new(egui::RichText::new(desc_owned).size(12.5).color(palette.text_muted)).wrap());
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

/// Renders a clean macOS/ChatGPT-style soft-filled pill switch with a crisp white thumb and
/// zero harsh dark borders.
fn render_soft_switch(ui: &mut Ui, id: &str, label: &str, checked: bool, palette: &EditorPalette) -> bool {
    let size = Vec2::new(38.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, checked, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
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
    let on_track = palette.caret;
    let track_fill = blend_rgb(off_track, on_track, t);
    let radius = CornerRadius::same(11);

    let painter = ui.painter();
    painter.rect_filled(rect, radius, track_fill);
    if resp.has_focus() {
        painter.rect_stroke(rect.expand(1.5), CornerRadius::same(12), Stroke::new(1.5, palette.caret), egui::StrokeKind::Outside);
    }

    let thumb_radius = 8.5f32;
    let min_cx = rect.min.x + 2.5 + thumb_radius;
    let max_cx = rect.max.x - 2.5 - thumb_radius;
    let center = Pos2::new(min_cx + (max_cx - min_cx) * t, rect.center().y);
    painter.circle_filled(center + Vec2::new(0.0, 0.8), thumb_radius, Color32::from_black_alpha(38));
    painter.circle_filled(center, thumb_radius, Color32::WHITE);
    toggled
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
                let mode_labels = vec![tr("System").to_owned(), tr("Light").to_owned(), tr("Dark").to_owned()];
                let current_mode: usize = match snap.mode {
                    ModeChoice::System => 0,
                    ModeChoice::Light => 1,
                    ModeChoice::Dark => 2,
                };
                if let Some(picked) = card_dropdown_row(
                    ui,
                    &mut first,
                    palette,
                    &DropdownSpec {
                        menu_title: "Color Mode",
                        title: tr("Color Mode"),
                        description: tr("Choose Light, Dark, or follow the operating system."),
                        options: &mode_labels,
                        current_idx: current_mode,
                    },
                ) {
                    let mode = match picked {
                        1 => ModeChoice::Light,
                        2 => ModeChoice::Dark,
                        _ => ModeChoice::System,
                    };
                    actions.push(SettingsAction::SetMode(mode));
                }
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
                let accent_labels: Vec<String> = ACCENT_PRESETS.iter().map(|(name, _)| tr(name).to_owned()).collect();
                let current_accent = ACCENT_PRESETS.iter().position(|(name, _)| *name == snap.accent_preset).unwrap_or(0);
                if let Some(picked) = card_dropdown_row(
                    ui,
                    &mut first,
                    palette,
                    &DropdownSpec {
                        menu_title: "Accent Color",
                        title: tr("Accent Color"),
                        description: tr("Override the theme accent ramp with automatic WCAG contrast checks."),
                        options: &accent_labels,
                        current_idx: current_accent,
                    },
                ) {
                    actions.push(SettingsAction::SetAccentPreset(ACCENT_PRESETS[picked].0.to_owned()));
                }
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
            "密度",
            "对比度",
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
                let density_labels = vec![tr("Compact").to_owned(), tr("Comfortable").to_owned()];
                let current_density = usize::from(snap.density == Size::Comfortable);
                if let Some(picked) = card_dropdown_row(
                    ui,
                    &mut first,
                    palette,
                    &DropdownSpec {
                        menu_title: "Interface Density",
                        title: tr("Interface Density"),
                        description: tr("Adjust spacing and control heights across menus, bars, and panels."),
                        options: &density_labels,
                        current_idx: current_density,
                    },
                ) {
                    actions.push(SettingsAction::SetDensity(if picked == 1 { Size::Comfortable } else { Size::Compact }));
                }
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
        });
    }
}

fn render_editor_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    let show_typo = matches_filter(filter, &["font", "size", "line height", "typography", "editor", "字体", "字号", "行高", "排版"]);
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
                card_setting_row(ui, &mut first, palette, tr("Font Size"), tr("Editor monospace typography size (9–32 pt)."), |ui| {
                    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
                        let dec_btn = Button::new("-").variant(FILLED).show(ui);
                        show_codex_tooltip(ui, &dec_btn.response, tr("Decrease Font Size"), Some("Ctrl+-"), palette);
                        if dec_btn.clicked() {
                            actions.push(SettingsAction::SetFontSize((snap.editor.font_size - 1.0).max(9.0)));
                        }
                        let _ = Text::new(format!("{:.0} pt", snap.editor.font_size)).sample("14 pt").show(ui);
                        let inc_btn = Button::new("+").variant(FILLED).show(ui);
                        show_codex_tooltip(ui, &inc_btn.response, tr("Increase Font Size"), Some("Ctrl++"), palette);
                        if inc_btn.clicked() {
                            actions.push(SettingsAction::SetFontSize((snap.editor.font_size + 1.0).min(32.0)));
                        }
                        let reset_btn = Button::new(tr("Reset")).variant(Variant::GHOST).show(ui);
                        show_codex_tooltip(ui, &reset_btn.response, tr("Reset to 14 pt"), Some("Ctrl+0"), palette);
                        if reset_btn.clicked() {
                            actions.push(SettingsAction::SetFontSize(14.0));
                        }
                    });
                });
            }

            if matches_filter(filter, &["line height", "spacing", "typography", "editor", "行高", "行距"]) {
                let lh_labels: Vec<String> = LINE_HEIGHT_PRESETS.iter().map(|(label, _)| tr(label).to_owned()).collect();
                let current_lh = LINE_HEIGHT_PRESETS
                    .iter()
                    .enumerate()
                    .min_by(|(_, (_, a)), (_, (_, b))| {
                        (a - snap.editor.line_height_scale).abs().total_cmp(&(b - snap.editor.line_height_scale).abs())
                    })
                    .map_or(1, |(idx, _)| idx);
                if let Some(picked) = card_dropdown_row(
                    ui,
                    &mut first,
                    palette,
                    &DropdownSpec {
                        menu_title: "Line Height",
                        title: tr("Line Height"),
                        description: tr("Vertical spacing multiplier between editor lines."),
                        options: &lh_labels,
                        current_idx: current_lh,
                    },
                ) {
                    actions.push(SettingsAction::SetLineHeight(LINE_HEIGHT_PRESETS[picked].1));
                }
            }
        });
    }

    let show_editing =
        matches_filter(filter, &["tab", "wrap", "line numbers", "gutter", "whitespace", "spaces", "editor", "制表符", "换行", "行号", "空白"]);
    if show_editing {
        grouped_card(ui, tr("Formatting & Guides"), palette, |ui| {
            let mut first = true;
            if matches_filter(filter, &["tab width", "indent", "spaces", "editor", "制表符", "缩进"]) {
                let tab_values = [2usize, 4, 8];
                let tab_labels = vec![tr("2 spaces").to_owned(), tr("4 spaces").to_owned(), tr("8 spaces").to_owned()];
                let current_tab_idx = tab_values.iter().position(|&w| w == snap.editor.tab_width).unwrap_or(1);
                if let Some(picked) = card_dropdown_row(
                    ui,
                    &mut first,
                    palette,
                    &DropdownSpec {
                        menu_title: "Tab Width",
                        title: tr("Tab Width"),
                        description: tr("Number of spaces displayed per indentation stop."),
                        options: &tab_labels,
                        current_idx: current_tab_idx,
                    },
                ) {
                    actions.push(SettingsAction::SetTabWidth(tab_values[picked]));
                }
            }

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

            if matches_filter(filter, &["whitespace", "spaces", "tabs", "editor", "空白"])
                && let Some(ws) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_whitespace",
                    tr("Show Whitespace"),
                    tr("Render subtle dots and arrows for spaces and tab characters."),
                    snap.editor.show_whitespace,
                )
            {
                actions.push(SettingsAction::SetShowWhitespace(ws));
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

fn render_workspace_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    if matches_filter(filter, &["sync scroll", "split", "file tree", "workspace", "sidebar", "分屏", "同步", "文件树", "工作区"]) {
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
                    snap.sync_scroll,
                )
            {
                actions.push(SettingsAction::SetSyncScroll(sync));
            }

            if matches_filter(filter, &["file tree", "explorer", "sidebar", "workspace", "文件树", "资源管理器"])
                && let Some(tree) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_file_tree",
                    tr("Workspace File Tree"),
                    tr("Show the collapsible workspace folder explorer sidebar (Ctrl+B)."),
                    snap.file_tree_open,
                )
            {
                actions.push(SettingsAction::SetFileTreeOpen(tree));
            }
        });
    }

    if matches_filter(filter, &["large file", "performance", "drag", "split", "workspace", "大文件", "性能", "拖拽"]) {
        grouped_card(ui, tr("Performance Safeguards"), palette, |ui| {
            let mut first = true;
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Large File Protection"),
                tr("Auto-activates above 16 MiB with zero-copy Rope streaming search and 8,192-char line slicing."),
                |ui| {
                    let _ = Badge::new(tr("Automatic · 16 MiB")).variant(Variant::look(Emphasis::Soft, Tone::Info)).show(ui);
                },
            );
            card_setting_row(
                ui,
                &mut first,
                palette,
                tr("Drag-to-Split Gestures"),
                tr("Drag any tab toward a pane edge to split directly from the tab bar; drag back to merge."),
                |ui| {
                    let _ = Badge::new(tr("Enabled")).variant(Variant::look(Emphasis::Soft, Tone::Good)).show(ui);
                },
            );
        });
    }
}

fn render_windows_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    if !matches_filter(filter, &["windows", "explorer", "context menu", "hkcu", "register", "textcraft", "右键", "资源管理器", "集成"]) {
        return;
    }

    let (status_badge, badge_tone) = match &snap.shell_status {
        ShellIntegrationStatus::Registered { .. } => (tr("Registered"), Tone::Good),
        ShellIntegrationStatus::NotRegistered => (tr("Not Registered"), Tone::Neutral),
        ShellIntegrationStatus::UnsupportedPlatform => (tr("Windows Only"), Tone::Neutral),
    };

    grouped_card(ui, tr("Windows Explorer Context Menu"), palette, |ui| {
        let mut first = true;
        let status_desc = tr_fmt("Adds \"{label}\" under HKCU (no admin required) to Windows Explorer.", &[("label", DEFAULT_CONTEXT_MENU_LABEL)]);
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
                    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
                        let register_variant = if is_registered { FILLED } else { Variant::PRIMARY };
                        let register_label = if is_registered {
                            tr_fmt("Re-register \"{label}\"", &[("label", DEFAULT_CONTEXT_MENU_LABEL)])
                        } else {
                            tr_fmt("Register \"{label}\"", &[("label", DEFAULT_CONTEXT_MENU_LABEL)])
                        };
                        if Button::new(register_label).variant(register_variant).show(ui).clicked() {
                            actions.push(SettingsAction::RegisterShellContextMenu);
                        }
                        if Button::new(tr("Unregister")).variant(Variant::GHOST).enabled(is_registered).show(ui).clicked() {
                            actions.push(SettingsAction::UnregisterShellContextMenu);
                        }
                    });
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
    }
    if let Some(feedback) = &snap.shell_feedback {
        ui.add_space(4.0);
        let _ = Text::new(feedback.clone()).shade(Shade::Muted).show(ui);
    }
}
