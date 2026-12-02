//! Editor canvas overlays: Sticky Scroll scope headers, Whisper Minimap,
//! Git gutter diff bars, Inline Git Hunk Peek (`Revert` / `Copy`), and active-line ghost Blame.

use std::collections::BTreeSet;

use egui::{Align2, Area, Color32, CornerRadius, FontId, Frame, Id, Key, Margin, Order, Pos2, Rect, Sense, Shadow, Stroke, Ui, Vec2};
use textcraft_buffer::TextBuffer;
use textcraft_engine::DocumentId;
use textcraft_engine::git::{GitFileDiff, GitHunk, GitLineBlame, GitLineMark};
use textcraft_search::MatchSpan;

use crate::i18n::tr;
use crate::palette::{EditorPalette, blend_rgb};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// Width of the optional right-edge Whisper Minimap lane in logical pixels.
pub const MINIMAP_WIDTH: f32 = 86.0;
const MAX_STICKY_SCAN_LINES: usize = 240;

/// One enclosing structural scope header surfaced in the Sticky Scroll strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickyScopeLine {
    /// Zero-based line index of the scope declaration.
    pub line_idx: usize,
    /// Trimmed display text of the scope line.
    pub text: String,
    /// Leading indentation width in spaces.
    pub indent: usize,
}

fn leading_indent(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

fn looks_like_scope_header(trimmed: &str) -> bool {
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*') {
        return false;
    }
    let prefixes = [
        "pub fn ",
        "pub(crate) fn ",
        "pub(super) fn ",
        "async fn ",
        "pub async fn ",
        "fn ",
        "impl ",
        "impl<",
        "pub struct ",
        "struct ",
        "pub enum ",
        "enum ",
        "pub trait ",
        "trait ",
        "pub mod ",
        "mod ",
        "class ",
        "def ",
        "async def ",
        "function ",
        "export function ",
        "export class ",
        "interface ",
        "namespace ",
        "# ",
        "## ",
        "### ",
    ];
    if prefixes.iter().any(|p| trimmed.starts_with(p)) {
        return true;
    }
    trimmed.starts_with('[') && trimmed.ends_with(']') && !trimmed.contains(' ')
}

/// Computes up to `max_scopes` strictly-enclosing structural scope lines above `top_visible_line`.
#[must_use]
pub fn compute_sticky_scopes(buffer: &TextBuffer, top_visible_line: usize, max_scopes: usize) -> Vec<StickyScopeLine> {
    if top_visible_line == 0 || max_scopes == 0 {
        return Vec::new();
    }
    let total = buffer.len_lines();
    if top_visible_line >= total {
        return Vec::new();
    }

    // Determine indentation floor at or near the top visible line.
    let mut current_indent = usize::MAX;
    for probe in top_visible_line..total.min(top_visible_line + 8) {
        if let Some(line) = buffer.line_without_eol(probe) {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                current_indent = leading_indent(&line);
                break;
            }
        }
    }
    if current_indent == usize::MAX {
        return Vec::new();
    }

    let mut found: Vec<StickyScopeLine> = Vec::new();
    let scan_start = top_visible_line.saturating_sub(MAX_STICKY_SCAN_LINES);
    let mut min_indent = current_indent;

    for l in (scan_start..top_visible_line).rev() {
        let Some(line) = buffer.line_without_eol(l) else { continue };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = leading_indent(&line);
        // Markdown headings use `#` depth rather than whitespace indent.
        let is_md_heading = trimmed.starts_with('#');
        if (indent < min_indent || (is_md_heading && found.is_empty())) && looks_like_scope_header(trimmed) {
            let display: String = trimmed.chars().take(120).collect();
            found.push(StickyScopeLine { line_idx: l, text: display, indent });
            min_indent = indent;
            if found.len() >= max_scopes || indent == 0 && !is_md_heading {
                break;
            }
        } else if indent < min_indent {
            min_indent = indent;
            if indent == 0 && trimmed == "}" {
                break;
            }
        }
    }

    found.reverse();
    found
}

/// Renders the frozen Sticky Scroll scope header at the top of the editor viewport.
/// Returns `Some(line_idx)` when the user clicks a scope header to jump to its definition.
pub fn show_sticky_scroll_header(
    ui: &mut Ui,
    viewport_rect: Rect,
    gutter_width: f32,
    scopes: &[StickyScopeLine],
    font_id: &FontId,
    palette: &EditorPalette,
) -> Option<usize> {
    if scopes.is_empty() || viewport_rect.height() < 120.0 {
        return None;
    }
    let row_h = 22.0;
    let total_h = (scopes.len() as f32) * row_h + 4.0;
    let header_rect = Rect::from_min_size(viewport_rect.min, Vec2::new(viewport_rect.width(), total_h));
    let painter = ui.painter_at(viewport_rect);

    let bg = if palette.is_dark { palette.card_bg } else { blend_rgb(palette.editor_bg, palette.stage_bg, 0.35) };
    painter.rect_filled(header_rect, 0.0, bg);
    // Subtle bottom hairline + soft elevation veil
    painter.line_segment(
        [Pos2::new(header_rect.min.x, header_rect.max.y - 0.5), Pos2::new(header_rect.max.x, header_rect.max.y - 0.5)],
        Stroke::new(1.0, palette.card_border),
    );
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(header_rect.min.x, header_rect.max.y), Vec2::new(header_rect.width(), 4.0)),
        0.0,
        Color32::from_black_alpha(if palette.is_dark { 36 } else { 10 }),
    );

    let mut jump_line = None;
    for (idx, scope) in scopes.iter().enumerate() {
        let ry = header_rect.min.y + 2.0 + (idx as f32) * row_h;
        let row_rect = Rect::from_min_size(Pos2::new(header_rect.min.x, ry), Vec2::new(header_rect.width(), row_h));
        let resp = ui.interact(row_rect, ui.make_persistent_id(("sticky_scope_row", scope.line_idx)), Sense::click());
        if resp.hovered() {
            painter.rect_filled(row_rect, 0.0, palette.hover_bg);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if gutter_width > 24.0 {
            painter.text(
                Pos2::new(header_rect.min.x + gutter_width - 18.0, row_rect.center().y),
                Align2::RIGHT_CENTER,
                (scope.line_idx + 1).to_string(),
                FontId::monospace((font_id.size - 2.0).max(10.0)),
                palette.gutter_text,
            );
        }
        let text_x = header_rect.min.x + gutter_width + 8.0 + (idx as f32) * 12.0;
        let ink = if idx + 1 == scopes.len() { palette.accent_text } else { palette.text_normal };
        painter.text(
            Pos2::new(text_x, row_rect.center().y),
            Align2::LEFT_CENTER,
            &scope.text,
            FontId::monospace((font_id.size - 1.5).max(10.5)),
            ink,
        );
        if resp.clicked() {
            jump_line = Some(scope.line_idx);
        }
    }
    jump_line
}

/// Paints crisp 3px rounded Git gutter bars along the right edge of the line-number gutter.
/// Returns `Some((hunk_index, anchor_pos))` if the user clicks a Git bar to open Inline Hunk Peek.
pub fn paint_git_gutter_bars(
    ui: &mut Ui,
    gutter_rect: Rect,
    rows: &[(usize, f32, f32)],
    git_diff: &GitFileDiff,
    palette: &EditorPalette,
) -> Option<(usize, Pos2)> {
    if git_diff.marks.is_empty() {
        return None;
    }
    let painter = ui.painter_at(gutter_rect.intersect(ui.clip_rect()));
    let mut clicked_hunk: Option<(usize, Pos2)> = None;

    for &(line_idx, line_y, line_h) in rows {
        let Some(&mark) = git_diff.marks.get(&line_idx) else { continue };
        let bar_rect = match mark {
            GitLineMark::Added | GitLineMark::Modified => {
                Rect::from_min_max(Pos2::new(gutter_rect.max.x - 4.0, line_y + 1.0), Pos2::new(gutter_rect.max.x - 1.0, line_y + line_h - 1.0))
            }
            GitLineMark::DeletedBefore => {
                Rect::from_min_max(Pos2::new(gutter_rect.max.x - 5.0, line_y - 2.0), Pos2::new(gutter_rect.max.x - 1.0, line_y + 4.0))
            }
        };
        let color = match mark {
            GitLineMark::Added => palette.diff_add_fg,
            GitLineMark::Modified => palette.accent_solid,
            GitLineMark::DeletedBefore => palette.diff_del_fg,
        };
        painter.rect_filled(bar_rect, CornerRadius::same(1), color);

        let hit_rect = Rect::from_min_max(Pos2::new(gutter_rect.max.x - 10.0, line_y), Pos2::new(gutter_rect.max.x + 2.0, line_y + line_h));
        let resp = ui.interact(hit_rect, ui.make_persistent_id(("git_gutter_bar", line_idx)), Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked()
            && let Some((hunk_idx, _)) = git_diff.hunk_at_line(line_idx)
        {
            clicked_hunk = Some((hunk_idx, Pos2::new(gutter_rect.max.x + 12.0, line_y + line_h + 4.0)));
        }
    }
    clicked_hunk
}

/// Paints subtle muted end-of-line Git blame on the active caret line.
pub fn paint_ghost_blame(painter: &egui::Painter, x: f32, mid_y: f32, blame: &GitLineBlame, font_size: f32, palette: &EditorPalette) {
    let text = blame.format_inline();
    let ink = Color32::from_rgba_unmultiplied(palette.gutter_text.r(), palette.gutter_text.g(), palette.gutter_text.b(), 178);
    painter.text(Pos2::new(x + 28.0, mid_y), Align2::LEFT_CENTER, text, UiType::proportional((font_size - 2.5).max(10.5)), ink);
}

/// User action emitted by the Inline Git Hunk Peek popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitPeekAction {
    RevertHunk(usize),
    CopyOriginal(String),
    Close,
}

/// Renders the floating Inline Git Hunk Peek card matching FigCraft `F4 [v2.0]`.
pub fn show_git_hunk_peek(
    ctx: &egui::Context,
    anchor: Pos2,
    hunk_idx: usize,
    total_hunks: usize,
    hunk: &GitHunk,
    palette: &EditorPalette,
) -> Option<GitPeekAction> {
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return Some(GitPeekAction::Close);
    }

    let screen = ctx.content_rect();
    let card_w = 640.0_f32.min((screen.width() - 48.0).max(320.0));
    let x = anchor.x.clamp(screen.min.x + 12.0, (screen.max.x - card_w - 12.0).max(screen.min.x + 12.0));
    let y = anchor.y.clamp(screen.min.y + 48.0, (screen.max.y - 240.0).max(screen.min.y + 48.0));

    let mut action: Option<GitPeekAction> = None;
    Area::new(Id::NULL.with("textcraft_git_hunk_peek")).order(Order::Foreground).fixed_pos(Pos2::new(x, y)).show(ctx, |ui| {
        Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.25, palette.accent_solid))
            .corner_radius(CornerRadius::same(UiRadius::CARD as u8))
            .inner_margin(Margin::ZERO)
            .shadow(Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 104 } else { 36 }) })
            .show(ui, |ui| {
                ui.set_width(card_w);
                // Header bar
                Frame::new()
                    .fill(palette.stage_bg)
                    .corner_radius(CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 })
                    .inner_margin(Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.set_width(card_w - 24.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{} ({} / {})", tr("Git Change Peek · HEAD vs Working"), hunk_idx + 1, total_hunks))
                                    .font(UiType::proportional(11.5))
                                    .color(palette.text_normal)
                                    .strong(),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if small_pill_btn(ui, "×", palette.hover_bg, palette.text_muted, 24.0) {
                                    action = Some(GitPeekAction::Close);
                                }
                                ui.add_space(4.0);
                                if small_pill_btn(ui, tr("Copy Original"), palette.editor_bg, palette.text_muted, 76.0) {
                                    action = Some(GitPeekAction::CopyOriginal(hunk.old_lines.join("\n")));
                                }
                                ui.add_space(4.0);
                                if small_pill_btn(ui, tr("Revert Hunk"), palette.diff_del_bg, palette.diff_del_fg, 78.0) {
                                    action = Some(GitPeekAction::RevertHunk(hunk_idx));
                                }
                            });
                        });
                    });

                // Diff lines body (capped cleanly at 10 lines per side)
                Frame::new().inner_margin(Margin::symmetric(0, 6)).show(ui, |ui| {
                    for old_ln in hunk.old_lines.iter().take(8) {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(card_w, 22.0), Sense::hover());
                        ui.painter().rect_filled(r, 0.0, palette.diff_del_bg);
                        ui.painter().text(
                            Pos2::new(r.min.x + 12.0, r.center().y),
                            Align2::LEFT_CENTER,
                            format!("-  {old_ln}"),
                            FontId::monospace(12.0),
                            palette.diff_del_fg,
                        );
                    }
                    for new_ln in hunk.new_lines.iter().take(8) {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(card_w, 22.0), Sense::hover());
                        ui.painter().rect_filled(r, 0.0, palette.diff_add_bg);
                        ui.painter().text(
                            Pos2::new(r.min.x + 12.0, r.center().y),
                            Align2::LEFT_CENTER,
                            format!("+  {new_ln}"),
                            FontId::monospace(12.0),
                            palette.diff_add_fg,
                        );
                    }
                });
            });
    });

    action
}

fn small_pill_btn(ui: &mut Ui, label: &str, fill: Color32, ink: Color32, width: f32) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click());
    paint_smooth_rounded_rect(ui.painter(), r, 4.0, fill, Stroke::NONE);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, label, UiType::proportional(10.5), ink);
    resp.clicked()
}

/// Inputs for rendering the optional right-edge Whisper Minimap (`F5 [v2.0]`).
pub struct MinimapInput<'a> {
    pub doc_id: DocumentId,
    pub buffer: &'a TextBuffer,
    pub total_lines: usize,
    pub top_visible_line: usize,
    pub visible_rows: usize,
    pub bookmarks: &'a BTreeSet<usize>,
    pub search_matches: &'a [MatchSpan],
    pub git_diff: Option<&'a GitFileDiff>,
    pub palette: &'a EditorPalette,
}

/// Paints a whisper-thin right-edge Code Minimap with Git/search/bookmark bars and click-to-scrub.
/// Returns `Some(target_line)` when the user clicks or drags on the minimap.
pub fn show_whisper_minimap(ui: &mut Ui, strip_rect: Rect, input: &MinimapInput<'_>) -> Option<usize> {
    if strip_rect.height() < 60.0 || input.total_lines == 0 {
        return None;
    }
    let painter = ui.painter_at(strip_rect);
    painter.rect_filled(strip_rect, 0.0, input.palette.gutter_bg);
    painter.line_segment(
        [Pos2::new(strip_rect.min.x + 0.5, strip_rect.min.y), Pos2::new(strip_rect.min.x + 0.5, strip_rect.max.y)],
        Stroke::new(1.0, input.palette.gutter_divider),
    );

    let max_samples = ((strip_rect.height() - 16.0) / 4.5).floor().clamp(1.0, 180.0) as usize;
    let total = input.total_lines.max(1);
    let step = (total as f32 / max_samples as f32).max(1.0);
    let inner_w = (strip_rect.width() - 20.0).max(20.0);

    for s_idx in 0..max_samples {
        let line_idx = ((s_idx as f32) * step).floor() as usize;
        if line_idx >= total {
            break;
        }
        let y = strip_rect.min.y + 8.0 + (s_idx as f32) * 4.5;
        if y + 2.5 > strip_rect.max.y - 6.0 {
            break;
        }
        let Some(raw_line) = input.buffer.line_without_eol(line_idx) else { continue };
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent_px = (leading_indent(&raw_line) as f32 * 1.1).min(inner_w * 0.45);
        let len_px = ((trimmed.chars().count() as f32) * 0.72).clamp(6.0, (inner_w - indent_px).max(6.0));
        let col = if input.git_diff.is_some_and(|g| matches!(g.marks.get(&line_idx), Some(GitLineMark::Added))) {
            input.palette.diff_add_fg
        } else if input.git_diff.is_some_and(|g| matches!(g.marks.get(&line_idx), Some(GitLineMark::Modified))) {
            input.palette.accent_solid
        } else if input.bookmarks.contains(&line_idx) {
            input.palette.accent_text
        } else {
            Color32::from_rgba_unmultiplied(input.palette.gutter_text.r(), input.palette.gutter_text.g(), input.palette.gutter_text.b(), 120)
        };
        painter.rect_filled(Rect::from_min_size(Pos2::new(strip_rect.min.x + 10.0 + indent_px, y), Vec2::new(len_px, 2.2)), 1.0, col);
    }

    // Search match amber ticks on far right edge of minimap
    for m in input.search_matches.iter().take(400) {
        if let Ok(ch) = input.buffer.byte_to_char(m.start)
            && let Ok(line) = input.buffer.char_to_line(ch)
        {
            let frac = (line as f32 / total as f32).clamp(0.0, 1.0);
            let y = strip_rect.min.y + 8.0 + frac * (strip_rect.height() - 16.0);
            painter.rect_filled(Rect::from_min_size(Pos2::new(strip_rect.max.x - 6.0, y), Vec2::new(4.0, 2.0)), 1.0, input.palette.warn_fg);
        }
    }

    // Translucent Deep Indigo viewport lens rectangle
    let usable_h = (strip_rect.height() - 16.0).max(16.0);
    let top_frac = (input.top_visible_line as f32 / total as f32).clamp(0.0, 1.0);
    let vis_frac = (input.visible_rows as f32 / total as f32).clamp(0.05, 1.0);
    let lens_y = strip_rect.min.y + 8.0 + top_frac * usable_h;
    let lens_h = (vis_frac * usable_h).clamp(24.0, usable_h);
    let lens_rect = Rect::from_min_size(
        Pos2::new(strip_rect.min.x + 2.0, lens_y.min(strip_rect.max.y - 8.0 - lens_h).max(strip_rect.min.y + 8.0)),
        Vec2::new(strip_rect.width() - 4.0, lens_h),
    );
    let lens_fill =
        Color32::from_rgba_unmultiplied(input.palette.accent_solid.r(), input.palette.accent_solid.g(), input.palette.accent_solid.b(), 26);
    let lens_stroke =
        Color32::from_rgba_unmultiplied(input.palette.accent_solid.r(), input.palette.accent_solid.g(), input.palette.accent_solid.b(), 88);
    painter.rect(lens_rect, CornerRadius::same(3), lens_fill, Stroke::new(1.0, lens_stroke), egui::StrokeKind::Inside);

    let resp = ui.interact(strip_rect, ui.make_persistent_id(("whisper_minimap", input.doc_id)), Sense::click_and_drag());
    if (resp.clicked() || resp.dragged())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let frac = ((pos.y - (strip_rect.min.y + 8.0)) / usable_h).clamp(0.0, 1.0);
        return Some(((frac * total as f32).round() as usize).min(total.saturating_sub(1)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_nested_sticky_scroll_scopes() {
        let src =
            "impl SplitTabStrip {\n    pub fn render_tab_bar(&mut self) {\n        let a = 1;\n        let b = 2;\n        let c = 3;\n    }\n}\n";
        let buf = TextBuffer::from_text(src);
        let scopes = compute_sticky_scopes(&buf, 4, 2);
        assert_eq!(scopes.len(), 2);
        assert_eq!(scopes[0].line_idx, 0);
        assert!(scopes[0].text.starts_with("impl SplitTabStrip"));
        assert_eq!(scopes[1].line_idx, 1);
        assert!(scopes[1].text.starts_with("pub fn render_tab_bar"));
    }
}
