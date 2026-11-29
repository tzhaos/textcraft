//! First-class Settings tab (`Ctrl+,`) featuring a two-column navigation layout,
//! left-aligned labels with right-aligned native `craft-ui` controls (`Select`, `Switch`, `Button`, `Badge`).

use craft_behavior::IconId;
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{ContrastChoice, ModeChoice, Rgba, Size, ThemeId, Variant, builtins};
use craft_ui::buttons::Button;
use craft_ui::choice::Switch;
use craft_ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _, Trigger};
use craft_ui::display::{Badge, Divider, Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::menu::{Menu, MenuItem};
use egui::{Align, CornerRadius, FontId, Layout, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, Vec2};
use textcraft_engine::DocumentId;
use textcraft_engine::shell_integration::{COMMON_TEXT_EXTENSIONS, DEFAULT_CONTEXT_MENU_LABEL, ShellIntegrationStatus};

use crate::editor_view::EditorConfig;
use crate::fonts::available_mono_fonts;
use crate::palette::EditorPalette;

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

/// Reserved virtual [`DocumentId`] representing the built-in Settings tab inside any tab strip.
pub const SETTINGS_DOC_ID: DocumentId = DocumentId(u64::MAX);

const SIDEBAR_WIDTH: f32 = 196.0;
const CONTENT_MAX_WIDTH: f32 = 680.0;
const NAV_ITEM_HEIGHT: f32 = 32.0;
const NAV_ITEM_RADIUS: f32 = 5.0;

/// Top-level category displayed in the Settings left navigation sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsSection {
    /// Theme, color mode, and accessibility contrast.
    #[default]
    Appearance,
    /// Typography, indentation, wrapping, and editor indicators.
    Editor,
    /// Split panes, file tree sidebar, and large-file protection.
    Workspace,
    /// Zero-admin Windows Explorer context menu registration.
    Windows,
}

impl SettingsSection {
    const ALL: [Self; 4] = [Self::Appearance, Self::Editor, Self::Workspace, Self::Windows];

    fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::Workspace => "Workspace",
            Self::Windows => "Windows",
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance & Suite Themes",
            Self::Editor => "Editor & Typography",
            Self::Workspace => "Workspace & Performance",
            Self::Windows => "Windows Explorer Integration",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Appearance => "Changes apply immediately and synchronize across the ArtCraft Suite.",
            Self::Editor => "Configure typography, indentation, and visual editing guides.",
            Self::Workspace => "Manage split panes, workspace explorer, and large-file safeguards.",
            Self::Windows => "User-scope HKCU shell menu integration for common text formats (no admin required).",
        }
    }
}

/// Snapshot of live workbench settings displayed inside the Settings tab.
#[derive(Clone, Debug)]
pub struct SettingsSnapshot {
    /// Currently selected Settings sidebar category.
    pub active_section: SettingsSection,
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

/// Renders the two-column Settings tab view (left category rail + right setting rows) inside a pane body.
pub fn show_settings_view(ui: &mut Ui, snap: &SettingsSnapshot, palette: &EditorPalette) -> Vec<SettingsAction> {
    if ui.is_sizing_pass() {
        let _ = ui.allocate_space(ui.available_size());
        return Vec::new();
    }

    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, palette.editor_bg);

    let mut active_section = snap.active_section;

    let sidebar_w = SIDEBAR_WIDTH.min((rect.width() * 0.32).max(140.0));
    let sidebar_rect = Rect::from_min_max(rect.min, Pos2::new(rect.min.x + sidebar_w, rect.max.y));
    let content_rect = Rect::from_min_max(Pos2::new(sidebar_rect.max.x, rect.min.y), rect.max);

    // Paint recessed sidebar surface and crisp vertical separator.
    ui.painter().rect_filled(sidebar_rect, 0.0, palette.gutter_bg);
    ui.painter().line_segment(
        [Pos2::new(sidebar_rect.max.x, sidebar_rect.min.y), Pos2::new(sidebar_rect.max.x, sidebar_rect.max.y)],
        Stroke::new(1.0, palette.gutter_divider),
    );

    render_sidebar(ui, sidebar_rect, &mut active_section, palette);

    let mut actions = Vec::new();
    if active_section != snap.active_section {
        actions.push(SettingsAction::SelectSection(active_section));
    }
    let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
    ScrollArea::vertical().id_salt("textcraft_settings_tab_scroll").auto_shrink([false, false]).show(&mut content_ui, |ui| {
        ui.add_space(24.0);
        ui.horizontal(|ui| {
            let avail = ui.available_width();
            let col_w = CONTENT_MAX_WIDTH.min((avail - 56.0).max(320.0));
            let side_pad = ((avail - col_w) * 0.5).max(28.0);
            ui.add_space(side_pad);
            ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                render_section_header(ui, active_section);
                match active_section {
                    SettingsSection::Appearance => render_appearance_section(ui, snap, &mut actions),
                    SettingsSection::Editor => render_editor_section(ui, snap, &mut actions),
                    SettingsSection::Workspace => render_workspace_section(ui, snap, &mut actions),
                    SettingsSection::Windows => render_windows_section(ui, snap, &mut actions),
                }
            });
        });
        ui.add_space(28.0);
    });

    actions
}

fn render_sidebar(ui: &mut Ui, sidebar_rect: Rect, active: &mut SettingsSection, palette: &EditorPalette) {
    let inner = sidebar_rect.shrink2(Vec2::new(12.0, 18.0));
    let mut side_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    side_ui.vertical(|ui| {
        ui.add_space(2.0);
        let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
            let _ = Text::new("Settings").show(ui);
            let _ = Badge::new("Auto-Saved").variant(Variant::look(Emphasis::Soft, Tone::Neutral)).show(ui);
        });
        ui.add_space(14.0);

        for section in SettingsSection::ALL {
            let is_active = *active == section;
            let (item_rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), NAV_ITEM_HEIGHT), Sense::click());
            let hovered = resp.hovered();

            if is_active {
                ui.painter().rect_filled(item_rect, CornerRadius::same(NAV_ITEM_RADIUS as u8), palette.selection_bg);
                let accent_bar = Rect::from_min_max(
                    Pos2::new(item_rect.min.x + 1.0, item_rect.min.y + 6.0),
                    Pos2::new(item_rect.min.x + 4.0, item_rect.max.y - 6.0),
                );
                ui.painter().rect_filled(accent_bar, CornerRadius::same(2), palette.caret);
            } else if hovered {
                ui.painter().rect_filled(item_rect, CornerRadius::same(NAV_ITEM_RADIUS as u8), palette.current_line_bg);
            }

            let text_color = if is_active || hovered { palette.gutter_active_text } else { palette.gutter_text };
            ui.painter().text(
                Pos2::new(item_rect.min.x + 14.0, item_rect.center().y),
                egui::Align2::LEFT_CENTER,
                section.title(),
                FontId::proportional(13.0),
                text_color,
            );
            if resp.clicked() {
                *active = section;
            }
            ui.add_space(4.0);
        }
    });
}

fn render_section_header(ui: &mut Ui, section: SettingsSection) {
    let _ = Text::new(section.heading()).show(ui);
    ui.add_space(4.0);
    let _ = Text::new(section.subtitle()).shade(Shade::Muted).show(ui);
    ui.add_space(12.0);
    let _ = Divider::horizontal().show(ui);
    ui.add_space(6.0);
}

/// Renders one clean two-column setting row: left-aligned label + description, right-aligned control.
fn setting_row(ui: &mut Ui, title: &str, description: &str, control: impl FnOnce(&mut Ui)) {
    ui.add_space(10.0);
    let row_w = ui.available_width();
    let title_owned = title.to_owned();
    let desc_owned = description.to_owned();
    ui.allocate_ui_with_layout(Vec2::new(row_w, 0.0), Layout::left_to_right(Align::Center), |ui| {
        let label_w = (row_w * 0.56).clamp(180.0, 420.0);
        ui.allocate_ui_with_layout(Vec2::new(label_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            let _ = Text::new(title_owned).show(ui);
            ui.add_space(2.0);
            let _ = Text::new(desc_owned).shade(Shade::Muted).show(ui);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    ui.add_space(10.0);
    let _ = Divider::horizontal().show(ui);
}

fn switch_setting_row(ui: &mut Ui, id: &str, title: &'static str, description: &str, current: bool) -> Option<bool> {
    let mut next = current;
    setting_row(ui, title, description, |ui| {
        let _ = Switch::new(Bind::bound(&mut next)).id_salt(id).tooltip(title).show(ui);
    });
    (next != current).then_some(next)
}

fn dropdown_setting_row(
    ui: &mut Ui,
    menu_title: &'static str,
    title: &str,
    description: &str,
    options: &[String],
    current_idx: usize,
    room_for: &'static str,
) -> Option<usize> {
    let current_label = options.get(current_idx).cloned().unwrap_or_default();
    let mut picked = None;
    setting_row(ui, title, description, |ui| {
        let trigger = Button::new(current_label).trailing_icon(IconId::new("chevron_down")).variant(Variant::SECONDARY).room_for(room_for).show(ui);
        let _ = Menu::new(menu_title).values().opened_by(&trigger.response, Trigger::Press).show(ui, |ui, _| {
            for (idx, label) in options.iter().enumerate() {
                if MenuItem::new(label.clone()).radio_mark(idx == current_idx).show(ui).ran && idx != current_idx {
                    picked = Some(idx);
                }
            }
        });
    });
    picked
}

fn render_appearance_section(ui: &mut Ui, snap: &SettingsSnapshot, actions: &mut Vec<SettingsAction>) {
    let mode_labels = vec![String::from("System"), String::from("Light"), String::from("Dark")];
    let current_mode: usize = match snap.mode {
        ModeChoice::System => 0,
        ModeChoice::Light => 1,
        ModeChoice::Dark => 2,
    };
    if let Some(picked_mode) = dropdown_setting_row(
        ui,
        "Color Mode",
        "Color Mode",
        "Choose Light, Dark, or follow the operating system.",
        &mode_labels,
        current_mode,
        "System",
    ) {
        let mode = match picked_mode {
            1 => ModeChoice::Light,
            2 => ModeChoice::Dark,
            _ => ModeChoice::System,
        };
        actions.push(SettingsAction::SetMode(mode));
    }

    let all_themes = builtins();
    let theme_labels: Vec<String> = all_themes.iter().map(|t| t.name.clone()).collect();
    let current_theme = all_themes.iter().position(|t| t.id == snap.theme_id).unwrap_or(0);
    if let Some(picked_theme) = dropdown_setting_row(
        ui,
        "Suite Theme",
        "ArtCraft Suite Theme",
        "Shared palette synced live with other ArtCraft applications.",
        &theme_labels,
        current_theme,
        "VectorCraft Modern",
    ) {
        actions.push(SettingsAction::PickTheme(picked_theme));
    }

    let accent_labels: Vec<String> = ACCENT_PRESETS.iter().map(|(name, _)| (*name).to_owned()).collect();
    let current_accent = ACCENT_PRESETS.iter().position(|(name, _)| *name == snap.accent_preset).unwrap_or(0);
    if let Some(picked_accent) = dropdown_setting_row(
        ui,
        "Accent Color",
        "Accent Color",
        "Override the active theme's accent ramp with automatic WCAG contrast checks.",
        &accent_labels,
        current_accent,
        "Stationery Teal",
    ) {
        actions.push(SettingsAction::SetAccentPreset(ACCENT_PRESETS[picked_accent].0.to_owned()));
    }

    let density_labels = vec![String::from("Compact"), String::from("Comfortable")];
    let current_density = usize::from(snap.density == Size::Comfortable);
    if let Some(picked_density) = dropdown_setting_row(
        ui,
        "UI Density",
        "Interface Density",
        "Adjust spacing and control height across bars, menus, and panels.",
        &density_labels,
        current_density,
        "Comfortable",
    ) {
        actions.push(SettingsAction::SetDensity(if picked_density == 1 { Size::Comfortable } else { Size::Compact }));
    }

    if let Some(high) = switch_setting_row(
        ui,
        "settings_high_contrast",
        "High Contrast",
        "Increase text and border contrast for improved legibility.",
        snap.contrast == ContrastChoice::High,
    ) {
        actions.push(SettingsAction::SetHighContrast(high));
    }
}

fn render_editor_section(ui: &mut Ui, snap: &SettingsSnapshot, actions: &mut Vec<SettingsAction>) {
    let mut font_labels = vec![String::from("System Default")];
    for font in available_mono_fonts() {
        font_labels.push(font.label.clone());
    }
    let current_font_idx = font_labels.iter().position(|l| l == &snap.font_family).unwrap_or(0);
    if let Some(picked_font) = dropdown_setting_row(
        ui,
        "Font Family",
        "Editor Font Family",
        "Choose an OS-installed monospace font for the editor canvas.",
        &font_labels,
        current_font_idx,
        "JetBrains Mono",
    ) {
        actions.push(SettingsAction::SetFontFamily(font_labels[picked_font].clone()));
    }

    setting_row(ui, "Font Size", "Editor monospace typography size (9–32 pt).", |ui| {
        let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
            if Button::new("-").variant(Variant::SECONDARY).tooltip("Decrease Font Size").show(ui).clicked() {
                actions.push(SettingsAction::SetFontSize((snap.editor.font_size - 1.0).max(9.0)));
            }
            let _ = Text::new(format!("{:.0} pt", snap.editor.font_size)).sample("14 pt").show(ui);
            if Button::new("+").variant(Variant::SECONDARY).tooltip("Increase Font Size").show(ui).clicked() {
                actions.push(SettingsAction::SetFontSize((snap.editor.font_size + 1.0).min(32.0)));
            }
            if Button::new("Reset").variant(Variant::GHOST).tooltip("Reset to 14 pt").show(ui).clicked() {
                actions.push(SettingsAction::SetFontSize(14.0));
            }
        });
    });

    let lh_labels: Vec<String> = LINE_HEIGHT_PRESETS.iter().map(|(label, _)| (*label).to_owned()).collect();
    let current_lh = LINE_HEIGHT_PRESETS
        .iter()
        .enumerate()
        .min_by(|(_, (_, a)), (_, (_, b))| (a - snap.editor.line_height_scale).abs().total_cmp(&(b - snap.editor.line_height_scale).abs()))
        .map_or(1, |(idx, _)| idx);
    if let Some(picked_lh) = dropdown_setting_row(
        ui,
        "Line Height",
        "Line Height",
        "Vertical spacing multiplier between editor text lines.",
        &lh_labels,
        current_lh,
        "Standard (1.48×)",
    ) {
        actions.push(SettingsAction::SetLineHeight(LINE_HEIGHT_PRESETS[picked_lh].1));
    }

    let tab_values = [2usize, 4, 8];
    let tab_labels = vec![String::from("2 spaces"), String::from("4 spaces"), String::from("8 spaces")];
    let current_tab_idx = tab_values.iter().position(|&w| w == snap.editor.tab_width).unwrap_or(1);
    if let Some(picked) = dropdown_setting_row(
        ui,
        "Tab Width",
        "Tab Width",
        "Number of spaces displayed per indentation stop.",
        &tab_labels,
        current_tab_idx,
        "4 spaces",
    ) {
        actions.push(SettingsAction::SetTabWidth(tab_values[picked]));
    }

    if let Some(wrap) =
        switch_setting_row(ui, "settings_word_wrap", "Word Wrap", "Wrap long lines within the editor viewport width.", snap.editor.word_wrap)
    {
        actions.push(SettingsAction::SetWordWrap(wrap));
    }

    if let Some(gutter) =
        switch_setting_row(ui, "settings_line_numbers", "Line Numbers", "Show the line-number and code-folding gutter.", snap.editor.show_gutter)
    {
        actions.push(SettingsAction::SetShowGutter(gutter));
    }

    if let Some(ws) = switch_setting_row(
        ui,
        "settings_whitespace",
        "Show Whitespace",
        "Render subtle dots and arrows for spaces and tab characters.",
        snap.editor.show_whitespace,
    ) {
        actions.push(SettingsAction::SetShowWhitespace(ws));
    }

    if let Some(expand) = switch_setting_row(
        ui,
        "settings_expand_tabs",
        "Insert Spaces for Tab",
        "Insert soft spaces instead of a literal tab character when pressing Tab.",
        snap.editor.expand_tabs,
    ) {
        actions.push(SettingsAction::SetExpandTabs(expand));
    }
}

fn render_workspace_section(ui: &mut Ui, snap: &SettingsSnapshot, actions: &mut Vec<SettingsAction>) {
    if let Some(sync) = switch_setting_row(
        ui,
        "settings_sync_scroll",
        "Sync Scroll Across Split Panes",
        "Synchronize vertical scroll offsets across side-by-side panes.",
        snap.sync_scroll,
    ) {
        actions.push(SettingsAction::SetSyncScroll(sync));
    }

    if let Some(tree) = switch_setting_row(
        ui,
        "settings_file_tree",
        "Workspace File Tree",
        "Show the collapsible workspace folder explorer sidebar (Ctrl+B).",
        snap.file_tree_open,
    ) {
        actions.push(SettingsAction::SetFileTreeOpen(tree));
    }

    setting_row(
        ui,
        "Large File Protection",
        "Auto-activates above 16 MiB with zero-copy Rope streaming search and 8,192-char viewport line slicing.",
        |ui| {
            let _ = Badge::new("Automatic · 16 MiB").variant(Variant::look(Emphasis::Soft, Tone::Info)).show(ui);
        },
    );

    setting_row(
        ui,
        "Drag-to-Split Gestures",
        "Drag any tab toward a pane edge (left, right, top, or bottom) to split directly from the tab bar.",
        |ui| {
            let _ = Badge::new("Enabled").variant(Variant::look(Emphasis::Soft, Tone::Good)).show(ui);
        },
    );
}

fn render_windows_section(ui: &mut Ui, snap: &SettingsSnapshot, actions: &mut Vec<SettingsAction>) {
    let (status_badge, badge_tone) = match &snap.shell_status {
        ShellIntegrationStatus::Registered { .. } => ("Registered", Tone::Good),
        ShellIntegrationStatus::NotRegistered => ("Not Registered", Tone::Neutral),
        ShellIntegrationStatus::UnsupportedPlatform => ("Windows Only", Tone::Neutral),
    };

    setting_row(
        ui,
        "Explorer Context Menu",
        &format!("Adds \"{DEFAULT_CONTEXT_MENU_LABEL}\" under HKCU (no admin required) to Windows Explorer."),
        |ui| {
            let _ = Badge::new(status_badge).variant(Variant::look(Emphasis::Soft, badge_tone)).show(ui);
        },
    );

    if !matches!(snap.shell_status, ShellIntegrationStatus::UnsupportedPlatform) {
        let is_registered = snap.shell_status.is_registered();
        setting_row(ui, "Registration", "Register or cleanly remove only TextCraft's per-user registry keys.", |ui| {
            let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
                let register_variant = if is_registered { Variant::SECONDARY } else { Variant::PRIMARY };
                let register_label = if is_registered {
                    format!("Re-register \"{DEFAULT_CONTEXT_MENU_LABEL}\"")
                } else {
                    format!("Register \"{DEFAULT_CONTEXT_MENU_LABEL}\"")
                };
                if Button::new(register_label).variant(register_variant).show(ui).clicked() {
                    actions.push(SettingsAction::RegisterShellContextMenu);
                }
                if Button::new("Unregister").variant(Variant::GHOST).enabled(is_registered).show(ui).clicked() {
                    actions.push(SettingsAction::UnregisterShellContextMenu);
                }
            });
        });
    }

    setting_row(
        ui,
        "Scoped Text Formats",
        "Plain text, Markdown, logs, CSV/TSV, JSON, TOML, YAML, INI, XML, and common source files (binary/media files untouched).",
        |ui| {
            let _ = Badge::new(format!("{} formats", COMMON_TEXT_EXTENSIONS.len())).variant(Variant::look(Emphasis::Soft, Tone::Neutral)).show(ui);
        },
    );

    if let ShellIntegrationStatus::Registered { command } = &snap.shell_status {
        ui.add_space(10.0);
        let _ = Text::new(format!("Active command: {command}")).shade(Shade::Muted).show(ui);
    }
    if let Some(feedback) = &snap.shell_feedback {
        ui.add_space(6.0);
        let _ = Text::new(feedback.clone()).shade(Shade::Muted).show(ui);
    }
}
