//! Minimalist line-language Margin Table of Contents for Markdown Live WYSIWYG mode.
//!
//! Floats organically inside the natural left or right whitespace margin around the centered
//! prose column — never an independent sidebar panel — offering:
//! - Pure line-rail editorial aesthetics (hairline vertical track + accent active segment)
//! - Instant click-to-jump heading navigation with live scroll-spy highlighting
//! - Per-branch tree folding (`▾` / `▸`) for nested headings
//! - One-click collapse into a whisper-quiet horizontal line-language minimap (and expand back)
//! - One-click Left / Right margin swap (`ArrowLeftRight`) with mirrored line alignment

use std::collections::{HashMap, HashSet};

use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2};
use textcraft_engine::DocumentId;

use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

/// Extracted Markdown heading item shown in the Live WYSIWYG margin TOC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocHeading {
    /// Zero-based source line number in the document.
    pub line: usize,
    /// Markdown heading level (`1..=6`).
    pub level: u8,
    /// Plain-text heading label.
    pub title: String,
}

/// Persistent UI state for the Live WYSIWYG margin TOC.
#[derive(Clone, Debug, Default)]
pub struct LiveTocState {
    /// When `false`, floats in the left whitespace margin; when `true`, floats in the right margin.
    pub side_right: bool,
    /// When `true`, collapses into a pure horizontal line-language minimap.
    pub collapsed: bool,
    /// Per-document set of folded parent heading source lines whose deeper children are hidden.
    pub folded_lines: HashMap<DocumentId, HashSet<usize>>,
}

impl LiveTocState {
    /// Toggles fold state for heading `line` in `doc_id`.
    pub fn toggle_fold(&mut self, doc_id: DocumentId, line: usize) {
        let set = self.folded_lines.entry(doc_id).or_default();
        if !set.remove(&line) {
            let _ = set.insert(line);
        }
    }

    /// Removes per-document fold memory when a document closes.
    pub fn remove_doc(&mut self, doc_id: DocumentId) {
        let _ = self.folded_lines.remove(&doc_id);
    }
}

/// Parameters for rendering the minimalist margin TOC overlay inside Live WYSIWYG.
pub struct TocMarginParams<'a> {
    pub doc_id: DocumentId,
    pub canvas_rect: Rect,
    pub content_w: f32,
    pub headings: &'a [TocHeading],
    pub active_heading_line: Option<usize>,
    pub palette: &'a EditorPalette,
}

/// Outcome returned by [`show_live_margin_toc`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TocMarginOutcome {
    /// User clicked a heading line to scroll to.
    pub jump_to_line: Option<usize>,
    /// User toggled Left/Right margin side or Collapsed/Expanded state (for preference persistence).
    pub prefs_changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VisibleTocRow<'a> {
    heading: &'a TocHeading,
    depth: u8,
    has_children: bool,
    is_folded: bool,
}

/// Computes visible TOC rows after applying per-branch folding, and rolls up `active_line`
/// to its nearest visible folded ancestor when the active heading sits inside a folded branch.
fn compute_visible_rows<'a>(
    headings: &'a [TocHeading],
    folded: Option<&HashSet<usize>>,
    active_line: Option<usize>,
) -> (Vec<VisibleTocRow<'a>>, Option<usize>) {
    let min_level = headings.iter().map(|h| h.level).min().unwrap_or(1);
    let mut rows = Vec::with_capacity(headings.len());
    let mut skip_deeper_than: Option<u8> = None;
    let mut folded_ancestor_line: Option<usize> = None;
    let mut effective_active = active_line;

    for (idx, h) in headings.iter().enumerate() {
        if let Some(skip_lvl) = skip_deeper_than {
            if h.level > skip_lvl {
                if active_line == Some(h.line) {
                    effective_active = folded_ancestor_line;
                }
                continue;
            }
            skip_deeper_than = None;
            folded_ancestor_line = None;
        }
        let has_children = headings.get(idx + 1).is_some_and(|next| next.level > h.level);
        let is_folded = has_children && folded.is_some_and(|f| f.contains(&h.line));
        let depth = h.level.saturating_sub(min_level).min(4);
        rows.push(VisibleTocRow { heading: h, depth, has_children, is_folded });
        if is_folded {
            skip_deeper_than = Some(h.level);
            folded_ancestor_line = Some(h.line);
        }
    }
    (rows, effective_active)
}

/// Renders the line-language Margin TOC inside the whitespace beside the centered Markdown prose.
pub fn show_live_margin_toc(ui: &mut Ui, state: &mut LiveTocState, params: &TocMarginParams<'_>) -> TocMarginOutcome {
    if params.headings.is_empty() || params.canvas_rect.width() < 420.0 || params.canvas_rect.height() < 120.0 {
        return TocMarginOutcome::default();
    }

    let margin_w = ((params.canvas_rect.width() - params.content_w) * 0.5).floor();
    // Require enough margin to draw at least the ultra-slim 36px line-language minimap cleanly.
    if margin_w < 46.0 && state.collapsed {
        return TocMarginOutcome::default();
    }

    let folded_set = state.folded_lines.get(&params.doc_id);
    let (visible_rows, active_line) = compute_visible_rows(params.headings, folded_set, params.active_heading_line);
    if visible_rows.is_empty() {
        return TocMarginOutcome::default();
    }

    let mut actions = TocFrameActions::default();
    if state.collapsed {
        let rctx = CollapsedRenderCtx { params, margin_w, side_right: state.side_right, rows: &visible_rows, active_line };
        render_collapsed_lines(ui, &rctx, &mut actions);
    } else {
        let rctx = ExpandedRenderCtx { params, margin_w, side_right: state.side_right, rows: &visible_rows, active_line };
        render_expanded_rail(ui, &rctx, &mut actions);
    }

    let mut outcome = TocMarginOutcome { jump_to_line: actions.jump_to_line, prefs_changed: false };
    if let Some(line) = actions.toggle_fold_line {
        state.toggle_fold(params.doc_id, line);
    }
    if actions.toggle_side {
        state.side_right = !state.side_right;
        outcome.prefs_changed = true;
    }
    if actions.toggle_collapsed {
        state.collapsed = !state.collapsed;
        outcome.prefs_changed = true;
    }
    outcome
}

#[derive(Default)]
struct TocFrameActions {
    jump_to_line: Option<usize>,
    toggle_fold_line: Option<usize>,
    toggle_side: bool,
    toggle_collapsed: bool,
}

fn paint_micro_icon_btn(ui: &mut Ui, rect: Rect, id_salt: &str, icon: LucideIcon, tooltip: &str, palette: &EditorPalette) -> bool {
    let resp = ui.interact(rect, ui.make_persistent_id(id_salt), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
    }
    let ink = if resp.hovered() { palette.text_normal } else { palette.text_muted };
    paint_lucide_icon(ui.ctx(), ui.painter(), rect.center(), 12.0, icon, ink);
    show_codex_tooltip_placed(ui, &resp, tooltip, None, TooltipPlacement::Below, palette);
    resp.clicked()
}

struct CollapsedRenderCtx<'a> {
    params: &'a TocMarginParams<'a>,
    margin_w: f32,
    side_right: bool,
    rows: &'a [VisibleTocRow<'a>],
    active_line: Option<usize>,
}

/// Anchors the margin TOC beside the centered prose column (instead of pinning it to the outer
/// window wall on wide/ultrawide displays), clamping cleanly inside `pad_edge` on narrow windows.
fn compute_prose_anchored_x0(canvas: Rect, margin_w: f32, widget_w: f32, pad_edge: f32, max_prose_gap: f32, side_right: bool) -> f32 {
    if margin_w < widget_w + pad_edge + 12.0 {
        return if side_right { canvas.max.x - pad_edge - widget_w } else { canvas.min.x + pad_edge };
    }
    let gap = ((margin_w - widget_w) * 0.5).clamp(20.0, max_prose_gap).floor();
    if side_right {
        let content_right = canvas.max.x - margin_w;
        (content_right + gap).min(canvas.max.x - pad_edge - widget_w)
    } else {
        let content_left = canvas.min.x + margin_w;
        (content_left - gap - widget_w).max(canvas.min.x + pad_edge)
    }
}

fn render_collapsed_lines(ui: &mut Ui, rctx: &CollapsedRenderCtx<'_>, actions: &mut TocFrameActions) {
    let palette = rctx.params.palette;
    let canvas = rctx.params.canvas_rect;
    let strip_w = 42.0_f32;
    let x0 = compute_prose_anchored_x0(canvas, rctx.margin_w, strip_w, 12.0, 40.0, rctx.side_right);
    let top_y = canvas.min.y + 26.0;
    let max_h = (canvas.max.y - top_y - 24.0).max(80.0);
    let area = Rect::from_min_size(Pos2::new(x0, top_y), Vec2::new(strip_w, max_h));

    // Top ultra-quiet micro-controls: Expand + Swap Side.
    let btn_y = top_y + 10.0;
    let (expand_cx, swap_cx) = if rctx.side_right { (area.max.x - 10.0, area.max.x - 30.0) } else { (area.min.x + 10.0, area.min.x + 30.0) };
    let expand_icon = if rctx.side_right { LucideIcon::ChevronLeft } else { LucideIcon::ChevronRight };
    if paint_micro_icon_btn(
        ui,
        Rect::from_center_size(Pos2::new(expand_cx, btn_y), Vec2::splat(18.0)),
        "md_toc_expand_btn",
        expand_icon,
        tr("Expand Outline"),
        palette,
    ) {
        actions.toggle_collapsed = true;
    }
    let swap_tip = if rctx.side_right { tr("Move Outline Left") } else { tr("Move Outline Right") };
    if paint_micro_icon_btn(
        ui,
        Rect::from_center_size(Pos2::new(swap_cx, btn_y), Vec2::splat(18.0)),
        "md_toc_swap_btn",
        LucideIcon::ArrowLeftRight,
        swap_tip,
        palette,
    ) {
        actions.toggle_side = true;
    }

    let lines_rect = Rect::from_min_max(Pos2::new(area.min.x, top_y + 26.0), area.max);
    let _ = ui.scope_builder(UiBuilder::new().max_rect(lines_rect).id_salt("md_toc_collapsed_lines"), |ui| {
        ui.set_clip_rect(lines_rect);
        ScrollArea::vertical()
            .id_salt(("md_toc_lines_scroll", rctx.params.doc_id))
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for row in rctx.rows {
                    let (slot, resp) = ui.allocate_exact_size(Vec2::new(strip_w, 10.0), Sense::click());
                    let is_active = rctx.active_line == Some(row.heading.line);
                    let hovered = resp.hovered();
                    if hovered {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let bar_w = match row.depth {
                        0 => 24.0,
                        1 => 17.0,
                        2 => 12.0,
                        _ => 8.0,
                    };
                    let bar_h = if is_active || hovered { 2.5 } else { 2.0 };
                    let bx0 = if rctx.side_right { slot.max.x - 4.0 - bar_w } else { slot.min.x + 4.0 };
                    let by0 = (slot.center().y - bar_h * 0.5).round();
                    let bar_rect = Rect::from_min_size(Pos2::new(bx0, by0), Vec2::new(bar_w, bar_h));
                    let color = if is_active {
                        palette.accent_solid
                    } else if hovered {
                        palette.text_normal
                    } else if palette.is_dark {
                        Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 110)
                    } else {
                        Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 95)
                    };
                    ui.painter().rect_filled(bar_rect, CornerRadius::same(1), color);
                    show_codex_tooltip_placed(ui, &resp, &row.heading.title, None, TooltipPlacement::Below, palette);
                    if resp.clicked() {
                        actions.jump_to_line = Some(row.heading.line);
                    }
                }
            });
    });
}

struct ExpandedRenderCtx<'a> {
    params: &'a TocMarginParams<'a>,
    margin_w: f32,
    side_right: bool,
    rows: &'a [VisibleTocRow<'a>],
    active_line: Option<usize>,
}

fn render_expanded_rail(ui: &mut Ui, rctx: &ExpandedRenderCtx<'_>, actions: &mut TocFrameActions) {
    let palette = rctx.params.palette;
    let canvas = rctx.params.canvas_rect;
    let fits_in_margin = rctx.margin_w >= 164.0;
    let toc_w = if fits_in_margin { (rctx.margin_w - 38.0).clamp(136.0, 224.0).floor() } else { 196.0 };
    let pad_edge = 16.0_f32;
    let x0 = if fits_in_margin {
        compute_prose_anchored_x0(canvas, rctx.margin_w, toc_w, pad_edge, 44.0, rctx.side_right)
    } else if rctx.side_right {
        canvas.max.x - pad_edge - toc_w
    } else {
        canvas.min.x + pad_edge
    };
    let top_y = canvas.min.y + 26.0;
    let row_h = 25.0_f32;
    let header_h = 24.0_f32;
    let desired_list_h = rctx.rows.len() as f32 * (row_h + 2.0) + 6.0;
    let max_h = (canvas.max.y - top_y - 28.0).max(88.0);
    let total_h = (header_h + 6.0 + desired_list_h).min(max_h);
    let area = Rect::from_min_size(Pos2::new(x0, top_y), Vec2::new(toc_w, total_h));

    // Only float over a soft card when the window is too narrow for the margin; on normal screens
    // it lives directly on the editor whitespace with ZERO panel background or box border!
    if !fits_in_margin {
        let shadow = Color32::from_black_alpha(if palette.is_dark { 72 } else { 18 });
        paint_smooth_rounded_rect(ui.painter(), area.expand(6.0).translate(Vec2::new(0.0, 3.0)), UiRadius::CARD, shadow, Stroke::NONE);
        paint_smooth_rounded_rect(ui.painter(), area.expand(6.0), UiRadius::CARD, palette.card_bg, Stroke::new(1.0, palette.card_border));
    }

    // Quiet minimalist micro-header: muted label + Swap Side + Collapse to Lines.
    let header_rect = Rect::from_min_size(area.min, Vec2::new(toc_w, header_h));
    let header_cy = header_rect.center().y;
    let collapse_icon = if rctx.side_right { LucideIcon::ChevronRight } else { LucideIcon::ChevronLeft };
    let swap_tip = if rctx.side_right { tr("Move Outline Left") } else { tr("Move Outline Right") };

    if rctx.side_right {
        if paint_micro_icon_btn(
            ui,
            Rect::from_center_size(Pos2::new(header_rect.min.x + 10.0, header_cy), Vec2::splat(18.0)),
            "md_toc_collapse_btn",
            collapse_icon,
            tr("Collapse to Lines"),
            palette,
        ) {
            actions.toggle_collapsed = true;
        }
        if paint_micro_icon_btn(
            ui,
            Rect::from_center_size(Pos2::new(header_rect.min.x + 30.0, header_cy), Vec2::splat(18.0)),
            "md_toc_swap_btn",
            LucideIcon::ArrowLeftRight,
            swap_tip,
            palette,
        ) {
            actions.toggle_side = true;
        }
        ui.painter().text(
            Pos2::new(header_rect.max.x - 10.0, header_cy),
            Align2::RIGHT_CENTER,
            tr("Contents"),
            FontId::proportional(11.0),
            palette.text_muted,
        );
    } else {
        ui.painter().text(
            Pos2::new(header_rect.min.x + 10.0, header_cy),
            Align2::LEFT_CENTER,
            tr("Contents"),
            FontId::proportional(11.0),
            palette.text_muted,
        );
        if paint_micro_icon_btn(
            ui,
            Rect::from_center_size(Pos2::new(header_rect.max.x - 30.0, header_cy), Vec2::splat(18.0)),
            "md_toc_swap_btn",
            LucideIcon::ArrowLeftRight,
            swap_tip,
            palette,
        ) {
            actions.toggle_side = true;
        }
        if paint_micro_icon_btn(
            ui,
            Rect::from_center_size(Pos2::new(header_rect.max.x - 10.0, header_cy), Vec2::splat(18.0)),
            "md_toc_collapse_btn",
            collapse_icon,
            tr("Collapse to Lines"),
            palette,
        ) {
            actions.toggle_collapsed = true;
        }
    }

    let list_rect = Rect::from_min_max(Pos2::new(area.min.x, header_rect.max.y + 4.0), area.max);
    let rail_x = if rctx.side_right { (list_rect.max.x - 2.0).round() } else { (list_rect.min.x + 2.0).round() };
    // Continuous whisper-quiet 1px editorial rail track.
    ui.painter().line_segment(
        [Pos2::new(rail_x, list_rect.min.y + 2.0), Pos2::new(rail_x, (list_rect.max.y - 4.0).max(list_rect.min.y + 4.0))],
        Stroke::new(1.0, palette.card_divider),
    );

    let _ = ui.scope_builder(UiBuilder::new().max_rect(list_rect).id_salt("md_toc_expanded_list"), |ui| {
        ui.set_clip_rect(list_rect);
        ScrollArea::vertical()
            .id_salt(("md_toc_expanded_scroll", rctx.params.doc_id))
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for row in rctx.rows {
                    let (row_rect, row_resp) = ui.allocate_exact_size(Vec2::new(toc_w, row_h), Sense::click());
                    let is_active = rctx.active_line == Some(row.heading.line);
                    let indent = f32::from(row.depth) * 11.0;

                    let (fold_rect, text_min_x, text_max_x) = if rctx.side_right {
                        let right_inner = row_rect.max.x - 10.0 - indent;
                        let fr =
                            row.has_children.then(|| Rect::from_center_size(Pos2::new(right_inner - 7.0, row_rect.center().y), Vec2::splat(16.0)));
                        let tx1 = if row.has_children { right_inner - 17.0 } else { right_inner };
                        (fr, row_rect.min.x + 4.0, tx1.max(row_rect.min.x + 20.0))
                    } else {
                        let left_inner = row_rect.min.x + 10.0 + indent;
                        let fr =
                            row.has_children.then(|| Rect::from_center_size(Pos2::new(left_inner + 7.0, row_rect.center().y), Vec2::splat(16.0)));
                        let tx0 = if row.has_children { left_inner + 17.0 } else { left_inner };
                        (fr, tx0, (row_rect.max.x - 4.0).max(tx0 + 20.0))
                    };

                    let fold_resp = fold_rect
                        .map(|r| ui.interact(r, ui.make_persistent_id(("md_toc_fold", rctx.params.doc_id, row.heading.line)), Sense::click()));
                    let fold_hovered = fold_resp.as_ref().is_some_and(egui::Response::hovered);
                    let row_hovered = !fold_hovered && row_resp.hovered();

                    if row_hovered || fold_hovered {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }

                    if row_hovered {
                        let pill = if rctx.side_right {
                            Rect::from_min_max(Pos2::new(row_rect.min.x, row_rect.min.y + 1.0), Pos2::new(rail_x - 4.0, row_rect.max.y - 1.0))
                        } else {
                            Rect::from_min_max(Pos2::new(rail_x + 4.0, row_rect.min.y + 1.0), Pos2::new(row_rect.max.x, row_rect.max.y - 1.0))
                        };
                        paint_smooth_rounded_rect(ui.painter(), pill, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
                    }

                    if is_active {
                        let seg = Rect::from_min_max(Pos2::new(rail_x - 1.0, row_rect.min.y + 4.0), Pos2::new(rail_x + 1.0, row_rect.max.y - 4.0));
                        ui.painter().rect_filled(seg, CornerRadius::same(1), palette.accent_solid);
                    } else if row_hovered {
                        let seg = Rect::from_min_max(Pos2::new(rail_x - 0.75, row_rect.min.y + 6.0), Pos2::new(rail_x + 0.75, row_rect.max.y - 6.0));
                        ui.painter().rect_filled(seg, CornerRadius::same(1), palette.text_muted);
                    }

                    if let (Some(fr), Some(fresp)) = (fold_rect, fold_resp.as_ref()) {
                        if fold_hovered {
                            paint_smooth_rounded_rect(ui.painter(), fr, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
                        }
                        let chev = if row.is_folded { LucideIcon::ChevronRight } else { LucideIcon::ChevronDown };
                        let chev_ink = if fold_hovered || is_active { palette.text_normal } else { palette.text_muted };
                        paint_lucide_icon(ui.ctx(), ui.painter(), fr.center(), 10.5, chev, chev_ink);
                        if fresp.clicked() {
                            actions.toggle_fold_line = Some(row.heading.line);
                        }
                    }

                    let text_ink = if is_active {
                        palette.accent_text
                    } else if row_hovered {
                        palette.text_normal
                    } else {
                        palette.text_muted
                    };
                    let font_sz = if row.depth == 0 { 12.2 } else { 11.7 };
                    let text_clip = Rect::from_min_max(Pos2::new(text_min_x, row_rect.min.y), Pos2::new(text_max_x, row_rect.max.y));
                    let mut job = egui::text::LayoutJob::single_section(
                        row.heading.title.clone(),
                        egui::TextFormat::simple(FontId::proportional(font_sz), text_ink),
                    );
                    job.wrap = egui::text::TextWrapping {
                        max_width: (text_max_x - text_min_x).max(16.0),
                        max_rows: 1,
                        break_anywhere: true,
                        overflow_character: Some('…'),
                    };
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    let is_elided = galley.elided;
                    let gx = if rctx.side_right { (text_max_x - galley.size().x).max(text_min_x) } else { text_min_x };
                    let gy = (row_rect.center().y - galley.size().y * 0.5).round();
                    ui.painter().with_clip_rect(text_clip).galley(Pos2::new(gx, gy), galley, text_ink);
                    if is_elided {
                        show_codex_tooltip_placed(ui, &row_resp, &row.heading.title, None, TooltipPlacement::Below, palette);
                    }

                    if row_resp.clicked() && !fold_resp.is_some_and(|r| r.clicked()) {
                        actions.jump_to_line = Some(row.heading.line);
                    }
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_headings() -> Vec<TocHeading> {
        vec![
            TocHeading { line: 0, level: 1, title: "Intro".to_owned() },
            TocHeading { line: 5, level: 2, title: "Overview".to_owned() },
            TocHeading { line: 10, level: 3, title: "Details".to_owned() },
            TocHeading { line: 20, level: 2, title: "Performance".to_owned() },
            TocHeading { line: 30, level: 1, title: "License".to_owned() },
        ]
    }

    #[test]
    fn folding_parent_hides_deeper_children_and_rolls_up_active_heading() {
        let headings = sample_headings();
        let mut folded = HashSet::new();
        let _ = folded.insert(5); // Fold H2 "Overview" -> hides H3 "Details" (line 10), keeps H2 "Performance" (line 20).

        let (rows, active) = compute_visible_rows(&headings, Some(&folded), Some(10));
        let visible_lines: Vec<usize> = rows.iter().map(|r| r.heading.line).collect();
        assert_eq!(visible_lines, vec![0, 5, 20, 30]);
        assert_eq!(active, Some(5));
        assert!(rows[0].has_children);
        assert!(rows[1].has_children && rows[1].is_folded);
        assert!(!rows[2].has_children);
        assert!(!rows[3].has_children);
    }

    #[test]
    fn folding_top_level_hides_entire_subtree_until_next_sibling() {
        let headings = sample_headings();
        let mut state = LiveTocState::default();
        state.toggle_fold(DocumentId(1), 0);

        let (rows, active) = compute_visible_rows(&headings, state.folded_lines.get(&DocumentId(1)), Some(20));
        let visible_lines: Vec<usize> = rows.iter().map(|r| r.heading.line).collect();
        assert_eq!(visible_lines, vec![0, 30]);
        assert_eq!(active, Some(0));

        // Unfolding restores all headings cleanly.
        state.toggle_fold(DocumentId(1), 0);
        let (restored, active2) = compute_visible_rows(&headings, state.folded_lines.get(&DocumentId(1)), Some(20));
        assert_eq!(restored.len(), 5);
        assert_eq!(active2, Some(20));
    }

    #[test]
    fn toc_anchors_beside_prose_on_wide_screens_and_clamps_on_narrow() {
        // 1920px canvas with 820px centered prose -> margin_w = 550px.
        let wide = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
        let left_x = compute_prose_anchored_x0(wide, 550.0, 224.0, 16.0, 44.0, false);
        assert!((left_x - 282.0).abs() < 0.5, "left TOC should sit 44px beside prose (got {left_x})");
        let right_x = compute_prose_anchored_x0(wide, 550.0, 224.0, 16.0, 44.0, true);
        assert!((right_x - 1414.0).abs() < 0.5, "right TOC should sit 44px beside prose (got {right_x})");

        // Collapsed 42px strip also stays anchored beside prose (40px gap).
        let strip_l = compute_prose_anchored_x0(wide, 550.0, 42.0, 12.0, 40.0, false);
        assert!((strip_l - 468.0).abs() < 0.5);
        let strip_r = compute_prose_anchored_x0(wide, 550.0, 42.0, 12.0, 40.0, true);
        assert!((strip_r - 1410.0).abs() < 0.5);

        // Narrow 1280px canvas -> stays comfortably within outer 16px edge padding.
        let std_w = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0));
        let std_l = compute_prose_anchored_x0(std_w, 230.0, 192.0, 16.0, 44.0, false);
        assert!(std_l >= 16.0 && std_l + 192.0 <= 230.0 - 16.0);
    }
}
