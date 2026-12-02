//! Live WYSIWYG Slash `/` Block Command Menu (`v1.9`).
//!
//! Typing `/` at the beginning of a paragraph in Markdown Live WYSIWYG opens a compact,
//! unified floating popover allowing rapid keyboard-driven insertion of headings, semantic
//! alerts, Mermaid flowcharts, display math, tables, code cards, checklists, and images.

use egui::{Align2, Area, Color32, CornerRadius, Frame, Id, Key, Margin, Order, Pos2, Rect, Sense, Shadow, Stroke, Vec2};

use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// One block template offered inside the Markdown Slash `/` menu.
#[derive(Clone, Copy, Debug)]
pub struct SlashCommand {
    /// Short icon badge rendered in the leading 28×26 pill.
    pub badge: &'static str,
    /// Localized title key.
    pub title: &'static str,
    /// Compact subtitle hint.
    pub subtitle: &'static str,
    /// Searchable ASCII & Chinese keywords.
    pub keywords: &'static str,
    /// Markdown text inserted when chosen.
    pub snippet: &'static str,
}

/// Complete ordered catalog of Slash `/` commands aligned with TextCraft's v1.9 design spec.
pub const SLASH_COMMANDS: &[SlashCommand] = &[
    SlashCommand { badge: "H2", title: "Heading 2", subtitle: "Outline section", keywords: "h2 heading title 标题 二级标题", snippet: "## " },
    SlashCommand {
        badge: "!",
        title: "Semantic Alert Callout",
        subtitle: "NOTE / TIP / WARNING",
        keywords: "alert callout tip note warning 提示框 警告",
        snippet: "> [!TIP]\n> ",
    },
    SlashCommand {
        badge: "◇",
        title: "Mermaid Flowchart",
        subtitle: "Pure-Rust vector diagram",
        keywords: "mermaid diagram flowchart graph 图表 流程图",
        snippet: "```mermaid\nflowchart LR\n    A[Input] --> B(Engine)\n    B --> C([Output])\n```",
    },
    SlashCommand {
        badge: "Σ",
        title: "Display Math Block",
        subtitle: "Centered LaTeX $$...$$",
        keywords: "math latex formula equation 公式 数学",
        snippet: "$$\n\\alpha(\\Delta t) = 1 - e^{-24 \\Delta t}\n$$",
    },
    SlashCommand {
        badge: "⊞",
        title: "GFM Aligned Table",
        subtitle: "3×3 editable table",
        keywords: "table grid 表格",
        snippet: "| Column A | Column B | Column C |\n| :--- | :---: | ---: |\n| Item 1 | Value | 100% |",
    },
    SlashCommand {
        badge: "</>",
        title: "Fenced Code Block",
        subtitle: "Syntax highlighted + Copy",
        keywords: "code block fence rust 代码 代码块",
        snippet: "```rust\n\n```",
    },
    SlashCommand {
        badge: "☑",
        title: "Interactive Task List",
        subtitle: "Clickable checkboxes",
        keywords: "task todo checkbox checklist 任务 清单 待办",
        snippet: "- [ ] ",
    },
    SlashCommand {
        badge: "[^]",
        title: "Footnote Reference",
        subtitle: "Hoverable inline note",
        keywords: "footnote note citation 脚注 引用",
        snippet: "[^1]\n\n[^1]: ",
    },
];

/// Filters [`SLASH_COMMANDS`] by the user query typed after `/`.
#[must_use]
pub fn filter_slash_commands(query: &str) -> Vec<&'static SlashCommand> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return SLASH_COMMANDS.iter().collect();
    }
    SLASH_COMMANDS
        .iter()
        .filter(|cmd| {
            cmd.title.to_ascii_lowercase().contains(&q)
                || cmd.keywords.to_ascii_lowercase().contains(&q)
                || cmd.badge.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

/// Extracts the slash filter query if `text` is a single-line slash command prompt (`"/..."`).
#[must_use]
pub fn detect_slash_query(text: &str) -> Option<&str> {
    let trimmed = text.trim_start();
    if trimmed.contains('\n') {
        return None;
    }
    let rest = trimmed.strip_prefix('/')?;
    if rest.len() > 24 || rest.contains(' ') {
        return None;
    }
    Some(rest)
}

/// Renders the anchored Slash `/` Command Menu below `anchor_rect`.
/// Returns `Some(snippet)` when the user selects a command via click or `Enter`.
pub fn show_slash_command_menu(ctx: &egui::Context, anchor_rect: Rect, query: &str, palette: &EditorPalette) -> Option<&'static str> {
    let matches = filter_slash_commands(query);
    if matches.is_empty() {
        return None;
    }

    let sel_id = Id::NULL.with("textcraft_md_slash_sel");
    let mut sel: usize = ctx.data(|d| d.get_temp::<usize>(sel_id)).unwrap_or(0);
    if sel >= matches.len() {
        sel = 0;
    }

    let mut chosen: Option<&'static str> = None;
    ctx.input_mut(|i| {
        if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
            sel = (sel + 1) % matches.len();
        } else if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
            sel = if sel == 0 { matches.len() - 1 } else { sel - 1 };
        } else if i.consume_key(egui::Modifiers::NONE, Key::Enter) || i.consume_key(egui::Modifiers::NONE, Key::Tab) {
            chosen = Some(matches[sel].snippet);
        }
    });
    ctx.data_mut(|d| d.insert_temp(sel_id, sel));
    if chosen.is_some() {
        return chosen;
    }

    let popup_w = 336.0;
    let screen = ctx.content_rect();
    let est_h = 34.0 + (matches.len() as f32) * 38.0 + 12.0;
    let x = anchor_rect.min.x.clamp(screen.min.x + 8.0, (screen.max.x - popup_w - 8.0).max(screen.min.x + 8.0));
    let y = if anchor_rect.max.y + 6.0 + est_h <= screen.max.y - 8.0 {
        anchor_rect.max.y + 6.0
    } else {
        (anchor_rect.min.y - est_h - 6.0).max(screen.min.y + 8.0)
    };

    Area::new(Id::NULL.with("textcraft_md_slash_popover")).order(Order::Foreground).fixed_pos(Pos2::new(x, y)).show(ctx, |ui| {
        Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0, palette.card_border))
            .corner_radius(CornerRadius::same(UiRadius::CARD as u8))
            .inner_margin(Margin::symmetric(8, 8))
            .shadow(Shadow { offset: [0, 8], blur: 22, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 96 } else { 32 }) })
            .show(ui, |ui| {
                ui.set_width(popup_w - 16.0);
                ui.label(egui::RichText::new(tr("Insert Block")).font(UiType::proportional(11.0)).color(palette.gutter_text).strong());
                ui.add_space(4.0);
                for (idx, cmd) in matches.iter().enumerate() {
                    let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(popup_w - 16.0, 36.0), Sense::click());
                    let is_act = idx == sel || resp.hovered();
                    if resp.hovered() {
                        ctx.data_mut(|d| d.insert_temp(sel_id, idx));
                    }
                    if is_act {
                        paint_smooth_rounded_rect(ui.painter(), row_rect, 6.0, palette.accent_soft, Stroke::NONE);
                    }
                    let badge_rect = Rect::from_min_size(Pos2::new(row_rect.min.x + 8.0, row_rect.min.y + 5.0), Vec2::new(28.0, 26.0));
                    paint_smooth_rounded_rect(
                        ui.painter(),
                        badge_rect,
                        5.0,
                        if is_act { palette.editor_bg } else { palette.stage_bg },
                        Stroke::new(1.0, palette.card_border),
                    );
                    ui.painter().text(
                        badge_rect.center(),
                        Align2::CENTER_CENTER,
                        cmd.badge,
                        egui::FontId::monospace(10.5),
                        if is_act { palette.accent_text } else { palette.text_muted },
                    );
                    ui.painter().text(
                        Pos2::new(badge_rect.max.x + 10.0, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        tr(cmd.title),
                        UiType::proportional(12.0),
                        if is_act { palette.accent_text } else { palette.text_normal },
                    );
                    ui.painter().text(
                        Pos2::new(row_rect.max.x - 10.0, row_rect.center().y),
                        Align2::RIGHT_CENTER,
                        tr(cmd.subtitle),
                        UiType::proportional(10.5),
                        palette.gutter_text,
                    );
                    if resp.clicked() {
                        chosen = Some(cmd.snippet);
                    }
                }
            });
    });

    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_filters_slash_queries() {
        assert_eq!(detect_slash_query("/"), Some(""));
        assert_eq!(detect_slash_query("  /mer"), Some("mer"));
        assert_eq!(detect_slash_query("hello /world"), None);
        assert_eq!(detect_slash_query("/two words"), None);

        let hits = filter_slash_commands("mermaid");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].badge, "◇");

        let zh_hits = filter_slash_commands("表格");
        assert_eq!(zh_hits.len(), 1);
        assert_eq!(zh_hits[0].badge, "⊞");
    }
}
