//! Settings sections: Files & Saving, Workspace, Keyboard Shortcuts, and System & Updates.

use craft_theme::Variant;
use craft_theme::variant::{Emphasis, Tone};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{Badge, Shade, Text};
use egui::{Align2, CursorIcon, Sense, Stroke, Ui, Vec2};
use textcraft_engine::shell_integration::{COMMON_TEXT_EXTENSIONS, DEFAULT_CONTEXT_MENU_LABEL, ShellIntegrationStatus};

use crate::i18n::{tr, tr_fmt};
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::shortcuts::{KeyBinding, KeyCode, ShortcutCategory, ShortcutId};
use crate::storage::{DefaultEncodingPref, DefaultLineEndingPref, ExternalChangePolicy, WorkbenchTier};
use crate::tooltip::show_codex_tooltip;
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};
use crate::updater::CURRENT_VERSION;

use super::controls::{
    DropdownSpec, SettingsButtonKind, StepperEvent, StepperSpec, card_dropdown_row, card_setting_row, card_switch_row, grouped_card, matches_filter,
    render_numeric_stepper, render_segmented_control, render_settings_button,
};
use super::{CONTROL_HEIGHT, SETTINGS_RECORDING_SHORTCUT_KEY, SETTINGS_RESET_ARMED_KEY, SettingsAction, SettingsSnapshot};

pub(super) fn render_files_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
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

pub(super) fn render_workspace_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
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

pub(super) fn render_shortcuts_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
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
                paint_lucide_icon(ui.ctx(), ui.painter(), reset_rect.center(), 13.0, LucideIcon::RotateCcw, icon_ink);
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

pub(super) fn render_system_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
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

    if matches_filter(
        filter,
        &[
            "update",
            "version",
            "reset",
            "defaults",
            "system",
            "thread",
            "parallel",
            "prerelease",
            "beta",
            "mirror",
            "proxy",
            "cdn",
            "更新",
            "版本",
            "重置",
            "默认",
            "系统",
            "线程",
            "并发",
            "抢先",
            "镜像",
            "加速",
            "代理",
        ],
    ) {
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

            if matches_filter(filter, &["thread", "parallel", "download", "speed", "update", "system", "线程", "并发", "下载", "速度", "更新"])
            {
                let thread_labels = ["1", "4", "6"];
                let cur_idx = match snap.prefs.update_download_threads {
                    0..=1 => 0,
                    2..=4 => 1,
                    _ => 2,
                };
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Download Concurrency"),
                    tr("Parallel HTTP Range connections used when downloading release packages."),
                    |ui| {
                        if let Some(picked) = render_segmented_control(ui, "settings_update_threads", &thread_labels, cur_idx, palette) {
                            let threads = match picked {
                                0 => 1,
                                1 => 4,
                                _ => 6,
                            };
                            actions.push(SettingsAction::SetUpdateDownloadThreads(threads));
                        }
                    },
                );
            }

            if matches_filter(filter, &["prerelease", "beta", "rc", "channel", "update", "system", "抢先", "测试版", "预览版", "更新"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_update_prereleases",
                    tr("Include Pre-release Builds"),
                    tr("Offer release candidates and pre-release versions alongside stable GitHub Releases."),
                    snap.prefs.update_include_prereleases,
                )
            {
                actions.push(SettingsAction::SetUpdateIncludePrereleases(on));
            }

            if matches_filter(filter, &["mirror", "proxy", "cdn", "china", "download", "update", "system", "镜像", "加速", "代理", "更新"]) {
                card_setting_row(
                    ui,
                    &mut first,
                    palette,
                    tr("Download Mirror (HTTPS)"),
                    tr(
                        "Optional HTTPS prefix prepended to GitHub download URLs. SHA-256 verification and automatic direct fallback always remain enforced.",
                    ),
                    |ui| {
                        let mut mirror = snap.prefs.update_mirror_prefix.clone();
                        if !mirror.is_empty()
                            && render_settings_button(ui, "settings_clear_mirror", tr("Clear"), SettingsButtonKind::Ghost, true, palette)
                        {
                            actions.push(SettingsAction::SetUpdateMirrorPrefix(String::new()));
                        }
                        ui.add_space(6.0);
                        let resp = ui.add_sized(
                            Vec2::new(210.0, CONTROL_HEIGHT),
                            egui::TextEdit::singleline(&mut mirror).hint_text("https://...").font(UiType::proportional(12.0)),
                        );
                        if resp.changed() {
                            actions.push(SettingsAction::SetUpdateMirrorPrefix(mirror));
                        }
                    },
                );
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
