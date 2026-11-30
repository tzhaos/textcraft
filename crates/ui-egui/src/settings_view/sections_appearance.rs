//! Settings sections: Appearance, Toolbar customization, and Display & Fluidity.

use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{ContrastChoice, ModeChoice, Size, Variant, builtins};
use craft_ui::contract::{Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Badge;
use craft_ui::layout_components::Row;
use egui::Ui;

use crate::display::{RefreshRateMode, UiScalePref};
use crate::i18n::{LanguagePref, tr, tr_fmt};
use crate::palette::EditorPalette;
use crate::storage::{MarkdownStylePreset, ToolbarColorScheme, ToolbarPosition, ToolbarSize, ToolbarVisibility};

use super::controls::{
    DropdownSpec, SettingsButtonKind, card_dropdown_row, card_setting_row, card_switch_row, grouped_card, matches_filter, render_accent_swatches,
    render_segmented_control, render_settings_button,
};
use super::{SettingsAction, SettingsSnapshot};

pub(super) fn render_appearance_cards(
    ui: &mut Ui,
    snap: &SettingsSnapshot,
    filter: &str,
    palette: &EditorPalette,
    actions: &mut Vec<SettingsAction>,
) {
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

pub(super) fn render_toolbar_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
    let mut cfg = snap.prefs.toolbar;
    let mut changed = false;

    let show_layout = matches_filter(
        filter,
        &["toolbar", "floating", "docked", "position", "size", "color", "icon", "工具栏", "悬浮", "停靠", "尺寸", "位置", "配色", "图标"],
    );
    if show_layout {
        grouped_card(ui, tr("Toolbar Layout & Style"), palette, |ui| {
            let mut first = true;

            let md_style_opts = ["Antigravity", "GitHub", tr("Minimal Prose")];
            let cur_md_style = match snap.prefs.markdown_style {
                MarkdownStylePreset::Antigravity => 0,
                MarkdownStylePreset::GitHub => 1,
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
                            1 => MarkdownStylePreset::GitHub,
                            2 => MarkdownStylePreset::MinimalProse,
                            _ => MarkdownStylePreset::Antigravity,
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
