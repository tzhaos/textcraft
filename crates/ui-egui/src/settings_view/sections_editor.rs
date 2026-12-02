//! Settings section: Editor typography, guides, cursor geometry, indentation, and smart typing.

use egui::Ui;

use crate::editor_view::CursorStyle;
use crate::fonts::available_mono_fonts;
use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::storage::MarkdownStylePreset;

use super::controls::{
    DropdownSpec, StepperEvent, StepperSpec, card_dropdown_row, card_setting_row, card_switch_row, grouped_card, matches_filter,
    render_numeric_stepper, render_segmented_control,
};
use super::{SettingsAction, SettingsSnapshot};

pub(super) fn render_editor_cards(ui: &mut Ui, snap: &SettingsSnapshot, filter: &str, palette: &EditorPalette, actions: &mut Vec<SettingsAction>) {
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

    let show_markdown = matches_filter(
        filter,
        &["markdown", "md", "style", "github", "antigravity", "prose", "preview", "live", "wysiwyg", "渲染", "风格", "极简阅读", "即时"],
    );
    if show_markdown {
        grouped_card(ui, "Markdown", palette, |ui| {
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

            if matches_filter(filter, &["sticky", "scope", "header", "scroll", "粘性", "标题", "作用域"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_sticky_scroll",
                    tr("Sticky Scroll Headers"),
                    tr("Pin enclosing function, struct, or heading scopes to the top edge while scrolling."),
                    snap.editor.sticky_scroll,
                )
            {
                actions.push(SettingsAction::SetStickyScroll(on));
            }

            if matches_filter(filter, &["minimap", "overview", "map", "迷你地图", "缩略图"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_minimap",
                    tr("Code Minimap"),
                    tr("Show a whisper-thin right-edge code overview map with click-to-scroll."),
                    snap.editor.show_minimap,
                )
            {
                actions.push(SettingsAction::SetShowMinimap(on));
            }

            if matches_filter(filter, &["git", "gutter", "diff", "hunk", "差异", "变更"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_git_gutter",
                    tr("Git Gutter Diff"),
                    tr("Show added/modified/deleted bars in the gutter with click-to-peek and hunk revert."),
                    snap.editor.show_git_gutter,
                )
            {
                actions.push(SettingsAction::SetShowGitGutter(on));
            }

            if matches_filter(filter, &["git", "blame", "author", "commit", "提交", "作者"])
                && let Some(on) = card_switch_row(
                    ui,
                    &mut first,
                    palette,
                    "settings_git_blame",
                    tr("Git Inline Blame"),
                    tr("Display subtle ghost author and commit summary at the end of the active line."),
                    snap.editor.show_git_blame,
                )
            {
                actions.push(SettingsAction::SetShowGitBlame(on));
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
