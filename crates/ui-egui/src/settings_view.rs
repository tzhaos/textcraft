//! First-class Settings tab (`Ctrl+,`) for configuring TextCraft appearance, editor behavior,
//! and workspace preferences using authentic `craft-ui` controls.

use craft_theme::{ContrastChoice, ModeChoice, ThemeId, Variant, builtins};
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Badge, Divider, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use egui::{ScrollArea, Ui};
use textcraft_engine::DocumentId;
use textcraft_engine::shell_integration::{COMMON_TEXT_EXTENSIONS, DEFAULT_CONTEXT_MENU_LABEL, ShellIntegrationStatus};

use crate::editor_view::EditorConfig;
use crate::palette::EditorPalette;

/// Reserved virtual [`DocumentId`] representing the built-in Settings tab inside any tab strip.
pub const SETTINGS_DOC_ID: DocumentId = DocumentId(u64::MAX);

/// Snapshot of live workbench settings displayed inside the Settings tab.
#[derive(Clone, Debug)]
pub struct SettingsSnapshot {
    /// Active ArtCraft suite theme ID.
    pub theme_id: ThemeId,
    /// Active appearance mode (`System` / `Light` / `Dark`).
    pub mode: ModeChoice,
    /// Active contrast mode (`Standard` / `High`).
    pub contrast: ContrastChoice,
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SettingsAction {
    SetMode(ModeChoice),
    SetHighContrast(bool),
    PickTheme(usize),
    SetFontSize(f32),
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

/// Renders the scrollable Settings tab view inside a pane body rect.
pub fn show_settings_view(ui: &mut Ui, snap: &SettingsSnapshot, palette: &EditorPalette) -> Vec<SettingsAction> {
    if ui.is_sizing_pass() {
        let _ = ui.allocate_space(ui.available_size());
        return Vec::new();
    }

    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, palette.editor_bg);

    let mut actions = Vec::new();
    ScrollArea::vertical().id_salt("textcraft_settings_tab_scroll").auto_shrink([false, false]).show(ui, |ui| {
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            let max_w = 760.0f32;
            let side_pad = ((ui.available_width() - max_w) * 0.5).max(24.0);
            ui.add_space(side_pad);
            ui.vertical(|ui| {
                ui.set_max_width(max_w.min((ui.available_width() - 24.0).max(320.0)));
                render_settings_sections(ui, snap, &mut actions);
            });
        });
        ui.add_space(28.0);
    });
    actions
}

fn render_settings_sections(ui: &mut Ui, snap: &SettingsSnapshot, actions: &mut Vec<SettingsAction>) {
    let _ = Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
        let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
            let _ = Text::new("TextCraft Settings").show(ui);
            let _ = Badge::new("Auto-Saved").show(ui);
        });
        let _ = Text::new("Changes apply immediately and sync with the ArtCraft Suite.").shade(Shade::Muted).show(ui);
        let _ = Divider::horizontal().show(ui);

        render_appearance_section(ui, snap, actions);
        let _ = Divider::horizontal().show(ui);
        render_editor_section(ui, snap, actions);
        let _ = Divider::horizontal().show(ui);
        render_workspace_section(ui, snap, actions);
        let _ = Divider::horizontal().show(ui);
        render_shell_integration_section(ui, snap, actions);
    });
}

fn render_appearance_section(ui: &mut Ui, snap: &SettingsSnapshot, actions: &mut Vec<SettingsAction>) {
    let _ = Text::new("Appearance & ArtCraft Suite Themes").show(ui);
    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
        let _ = Text::new("Color Mode").shade(Shade::Muted).show(ui);
        for (label, mode) in [("System", ModeChoice::System), ("Light", ModeChoice::Light), ("Dark", ModeChoice::Dark)] {
            let variant = if snap.mode == mode { Variant::PRIMARY } else { Variant::GHOST };
            if Button::new(label).variant(variant).show(ui).clicked() && snap.mode != mode {
                actions.push(SettingsAction::SetMode(mode));
            }
        }
        let _ = Divider::vertical().show(ui);
        let mut hc = snap.contrast == ContrastChoice::High;
        let _ = ToggleButton::new("High Contrast", Bind::bound(&mut hc)).show(ui);
        if hc != (snap.contrast == ContrastChoice::High) {
            actions.push(SettingsAction::SetHighContrast(hc));
        }
    });

    let _ = Text::new("Suite Theme").shade(Shade::Muted).show(ui);
    ui.horizontal_wrapped(|ui| {
        for (idx, theme) in builtins().iter().enumerate() {
            let active = snap.theme_id == theme.id;
            let variant = if active { Variant::PRIMARY } else { Variant::GHOST };
            if Button::new(theme.name.clone()).variant(variant).show(ui).clicked() && !active {
                actions.push(SettingsAction::PickTheme(idx));
            }
        }
    });
}

fn render_editor_section(ui: &mut Ui, snap: &SettingsSnapshot, actions: &mut Vec<SettingsAction>) {
    let _ = Text::new("Editor & Typography").show(ui);
    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
        let _ = Text::new("Font Size").shade(Shade::Muted).show(ui);
        if Button::new("-").variant(Variant::GHOST).tooltip("Decrease Font Size").show(ui).clicked() {
            actions.push(SettingsAction::SetFontSize((snap.editor.font_size - 1.0).max(9.0)));
        }
        let _ = Text::new(format!("{:.0} pt", snap.editor.font_size)).show(ui);
        if Button::new("+").variant(Variant::GHOST).tooltip("Increase Font Size").show(ui).clicked() {
            actions.push(SettingsAction::SetFontSize((snap.editor.font_size + 1.0).min(32.0)));
        }
        if Button::new("Reset").variant(Variant::GHOST).show(ui).clicked() {
            actions.push(SettingsAction::SetFontSize(14.0));
        }
    });

    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
        let _ = Text::new("Tab Width").shade(Shade::Muted).show(ui);
        for width in [2usize, 4, 8] {
            let variant = if snap.editor.tab_width == width { Variant::PRIMARY } else { Variant::GHOST };
            if Button::new(format!("{width} spaces")).variant(variant).show(ui).clicked() && snap.editor.tab_width != width {
                actions.push(SettingsAction::SetTabWidth(width));
            }
        }
    });

    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
        let mut wrap = snap.editor.word_wrap;
        let _ = ToggleButton::new("Word Wrap", Bind::bound(&mut wrap)).show(ui);
        if wrap != snap.editor.word_wrap {
            actions.push(SettingsAction::SetWordWrap(wrap));
        }

        let mut gutter = snap.editor.show_gutter;
        let _ = ToggleButton::new("Line Numbers", Bind::bound(&mut gutter)).show(ui);
        if gutter != snap.editor.show_gutter {
            actions.push(SettingsAction::SetShowGutter(gutter));
        }

        let mut ws = snap.editor.show_whitespace;
        let _ = ToggleButton::new("Show Whitespace", Bind::bound(&mut ws)).show(ui);
        if ws != snap.editor.show_whitespace {
            actions.push(SettingsAction::SetShowWhitespace(ws));
        }

        let mut expand = snap.editor.expand_tabs;
        let _ = ToggleButton::new("Spaces for Tab", Bind::bound(&mut expand)).show(ui);
        if expand != snap.editor.expand_tabs {
            actions.push(SettingsAction::SetExpandTabs(expand));
        }
    });
}

fn render_workspace_section(ui: &mut Ui, snap: &SettingsSnapshot, actions: &mut Vec<SettingsAction>) {
    let _ = Text::new("Workspace, Split View & Performance").show(ui);
    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
        let mut sync_scroll = snap.sync_scroll;
        let _ = ToggleButton::new("Sync Scroll Across Split Panes", Bind::bound(&mut sync_scroll)).show(ui);
        if sync_scroll != snap.sync_scroll {
            actions.push(SettingsAction::SetSyncScroll(sync_scroll));
        }

        let mut tree = snap.file_tree_open;
        let _ = ToggleButton::new("Workspace File Tree (Ctrl+B)", Bind::bound(&mut tree)).show(ui);
        if tree != snap.file_tree_open {
            actions.push(SettingsAction::SetFileTreeOpen(tree));
        }
    });

    let _ = Text::new("Large File Protection Mode activates automatically above 16 MiB (zero-copy Rope streaming search & 8,192-char line slicing).")
        .shade(Shade::Muted)
        .show(ui);
    let _ = Text::new("Tip: Drag any tab toward a pane's left, right, top, or bottom edge to split directly from the tab bar.")
        .shade(Shade::Muted)
        .show(ui);
}

fn render_shell_integration_section(ui: &mut Ui, snap: &SettingsSnapshot, actions: &mut Vec<SettingsAction>) {
    let status_badge = match &snap.shell_status {
        ShellIntegrationStatus::Registered { .. } => "Registered",
        ShellIntegrationStatus::NotRegistered => "Not Registered",
        ShellIntegrationStatus::UnsupportedPlatform => "Windows Only",
    };

    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
        let _ = Text::new("Windows Explorer Context Menu").show(ui);
        let _ = Badge::new(status_badge).show(ui);
    });

    let _ = Text::new(format!(
        "Registers \"{DEFAULT_CONTEXT_MENU_LABEL}\" under HKCU (no admin required) for {} common text formats (.txt, .md, .log, .json, .toml, .yaml, .rs, .py, etc.) without touching binary or media files.",
        COMMON_TEXT_EXTENSIONS.len()
    ))
    .shade(Shade::Muted)
    .show(ui);

    if !matches!(snap.shell_status, ShellIntegrationStatus::UnsupportedPlatform) {
        let is_registered = snap.shell_status.is_registered();
        let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
            let register_variant = if is_registered { Variant::GHOST } else { Variant::PRIMARY };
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
    }

    if let ShellIntegrationStatus::Registered { command } = &snap.shell_status {
        let _ = Text::new(format!("Active command: {command}")).shade(Shade::Muted).show(ui);
    }
    if let Some(feedback) = &snap.shell_feedback {
        let _ = Text::new(feedback.clone()).shade(Shade::Muted).show(ui);
    }
}
