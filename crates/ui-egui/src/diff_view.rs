//! Built-in virtual-scrolled Side-by-Side and Unified Diff Viewer with inline character highlights
//! and hunk-to-hunk navigation (`F7` / `Shift+F7`).

use craft_theme::Variant;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::Button;
use craft_ui::contract::{Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Badge, Divider, Elide, Shade, Text};
use craft_ui::layout_components::Row;
use egui::text::LayoutJob;
use egui::{Align2, Color32, CursorIcon, FontId, Pos2, Rect, ScrollArea, Sense, Stroke, TextFormat, Ui, Vec2};
use textcraft_search::{DiffLine, DiffTag, InlineSegment, SideBySideDiff, diff_texts, side_by_side_diff};

use crate::i18n::{tr, tr_fmt};
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

/// Presentation mode of the built-in diff viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffViewMode {
    /// Synchronized two-column comparison with inline character highlights.
    #[default]
    SideBySide,
    /// Single-column unified patch view with dual line-number gutters.
    Unified,
}

/// Active diff comparison session owned by the workbench.
#[derive(Clone, Debug)]
pub struct DiffSession {
    /// Title of the left (original) text source.
    pub left_title: String,
    /// Title of the right (modified) text source.
    pub right_title: String,
    /// Raw left text (kept so Swap can recompute cleanly).
    pub left_text: String,
    /// Raw right text (kept so Swap can recompute cleanly).
    pub right_text: String,
    /// Active layout mode.
    pub mode: DiffViewMode,
    /// Precomputed side-by-side aligned rows and hunk indices.
    pub side_by_side: SideBySideDiff,
    /// Precomputed unified diff lines.
    pub unified: Vec<DiffLine>,
    /// Unified row indices where each change hunk begins.
    pub unified_hunk_rows: Vec<usize>,
    /// Currently focused hunk index (`0..hunk_count`).
    pub current_hunk: Option<usize>,
    /// Pending display row to scroll into view on the next frame.
    pub pending_scroll_row: Option<usize>,
    /// Ignore leading/trailing/repeated whitespace differences when comparing lines.
    pub ignore_whitespace: bool,
    /// Ignore ASCII/Unicode case differences when comparing lines.
    pub ignore_case: bool,
}

impl DiffSession {
    /// Creates a new diff session comparing `left_text` against `right_text`.
    #[must_use]
    pub fn new(left_title: String, left_text: String, right_title: String, right_text: String) -> Self {
        Self::with_options(left_title, left_text, right_title, right_text, false, false)
    }

    /// Creates a new diff session with explicit whitespace and case normalization options.
    #[must_use]
    pub fn with_options(
        left_title: String,
        left_text: String,
        right_title: String,
        right_text: String,
        ignore_whitespace: bool,
        ignore_case: bool,
    ) -> Self {
        let norm_left = normalize_for_diff(&left_text, ignore_whitespace, ignore_case);
        let norm_right = normalize_for_diff(&right_text, ignore_whitespace, ignore_case);
        let side_by_side = side_by_side_diff(&norm_left, &norm_right);
        let linear = diff_texts(&norm_left, &norm_right);
        let mut unified_hunk_rows = Vec::new();
        let mut in_hunk = false;
        for (idx, line) in linear.lines.iter().enumerate() {
            if line.tag == DiffTag::Equal {
                in_hunk = false;
            } else if !in_hunk {
                unified_hunk_rows.push(idx);
                in_hunk = true;
            }
        }
        let current_hunk = if side_by_side.hunk_rows.is_empty() { None } else { Some(0) };
        let pending_scroll_row = side_by_side.hunk_rows.first().copied();
        Self {
            left_title,
            right_title,
            left_text,
            right_text,
            mode: DiffViewMode::SideBySide,
            side_by_side,
            unified: linear.lines,
            unified_hunk_rows,
            current_hunk,
            pending_scroll_row,
            ignore_whitespace,
            ignore_case,
        }
    }

    /// Recomputes the comparison with the current `ignore_whitespace` / `ignore_case` flags.
    pub fn recompute(&mut self) {
        let mode = self.mode;
        let iw = self.ignore_whitespace;
        let ic = self.ignore_case;
        *self = Self::with_options(self.left_title.clone(), self.left_text.clone(), self.right_title.clone(), self.right_text.clone(), iw, ic);
        self.mode = mode;
    }

    /// Swaps the left and right sources and recomputes the comparison.
    pub fn swap(&mut self) {
        let mode = self.mode;
        let iw = self.ignore_whitespace;
        let ic = self.ignore_case;
        *self = Self::with_options(self.right_title.clone(), self.right_text.clone(), self.left_title.clone(), self.left_text.clone(), iw, ic);
        self.mode = mode;
    }

    /// Generates a standard unified `.patch` representation of the current diff.
    #[must_use]
    pub fn format_unified_patch(&self) -> String {
        let mut out = format!("--- {}\n+++ {}\n", self.left_title, self.right_title);
        for line in &self.unified {
            let prefix = match line.tag {
                DiffTag::Equal => ' ',
                DiffTag::Delete => '-',
                DiffTag::Insert => '+',
            };
            out.push(prefix);
            out.push_str(&line.text);
            if !line.text.ends_with('\n') {
                out.push('\n');
            }
        }
        out
    }

    /// Applies the currently focused hunk from Left -> Right (`left_to_right = true`) or Right -> Left,
    /// returning the updated right-hand text so the caller can commit it cleanly with Undo support.
    pub fn apply_current_hunk(&mut self, left_to_right: bool) -> Option<String> {
        let hunk_idx = self.current_hunk?;
        let start_row = *self.side_by_side.hunk_rows.get(hunk_idx)?;
        let rows = &self.side_by_side.rows;
        let is_change = |r: &textcraft_search::SideBySideRow| r.left_tag != Some(DiffTag::Equal) || r.right_tag != Some(DiffTag::Equal);
        let join_segs = |segs: &[InlineSegment]| -> String { segs.iter().map(|s| s.text.as_str()).collect() };
        let mut end_row = start_row;
        while end_row < rows.len() && is_change(&rows[end_row]) {
            end_row += 1;
        }
        let mut new_right_lines: Vec<String> = Vec::with_capacity(rows.len());
        let mut new_left_lines: Vec<String> = Vec::with_capacity(rows.len());
        for (idx, row) in rows.iter().enumerate() {
            let in_target = idx >= start_row && idx < end_row;
            if in_target && left_to_right {
                if row.left_line.is_some() {
                    let t = join_segs(&row.left_segments);
                    new_left_lines.push(t.clone());
                    new_right_lines.push(t);
                }
            } else if in_target && !left_to_right {
                if row.right_line.is_some() {
                    let t = join_segs(&row.right_segments);
                    new_left_lines.push(t.clone());
                    new_right_lines.push(t);
                }
            } else {
                if row.left_line.is_some() {
                    new_left_lines.push(join_segs(&row.left_segments));
                }
                if row.right_line.is_some() {
                    new_right_lines.push(join_segs(&row.right_segments));
                }
            }
        }
        let merged_left = new_left_lines.join("\n");
        let merged_right = new_right_lines.join("\n");
        self.left_text = merged_left;
        self.right_text = merged_right.clone();
        self.recompute();
        Some(merged_right)
    }

    /// Number of distinct change hunks in this comparison.
    #[must_use]
    pub fn hunk_count(&self) -> usize {
        self.active_hunk_rows().len()
    }

    /// Steps focus to the next (`forward = true`) or previous hunk and scrolls it into view.
    pub fn jump_hunk(&mut self, forward: bool) {
        let count = self.active_hunk_rows().len();
        if count == 0 {
            self.current_hunk = None;
            return;
        }
        let next = match self.current_hunk {
            Some(i) if forward => (i + 1) % count,
            Some(i) => (i + count - 1) % count,
            None => 0,
        };
        let target_row = self.active_hunk_rows().get(next).copied();
        self.current_hunk = Some(next);
        self.pending_scroll_row = target_row;
    }

    fn active_hunk_rows(&self) -> &[usize] {
        match self.mode {
            DiffViewMode::SideBySide => &self.side_by_side.hunk_rows,
            DiffViewMode::Unified => &self.unified_hunk_rows,
        }
    }
}

/// Actions emitted by [`show_diff_viewer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffUiEvent {
    /// Close the diff viewer and return to normal editor panes.
    Close,
    /// Copy standard unified `.patch` text to clipboard.
    CopyPatch(String),
    /// Apply merged right-hand buffer text back to the active document (undoable).
    ApplyMergedRight(String),
}

fn normalize_for_diff(text: &str, ignore_ws: bool, ignore_case: bool) -> String {
    if !ignore_ws && !ignore_case {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    for line in text.split('\n') {
        let stripped = line.strip_suffix('\r').unwrap_or(line);
        let ws_norm = if ignore_ws { stripped.split_whitespace().collect::<Vec<_>>().join(" ") } else { stripped.to_owned() };
        if ignore_case {
            out.push_str(&ws_norm.to_lowercase());
        } else {
            out.push_str(&ws_norm);
        }
        out.push('\n');
    }
    if !text.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    out
}

/// Renders the full Diff toolbar + virtual-scrolled Side-by-Side or Unified comparison view.
pub fn show_diff_viewer(ui: &mut Ui, session: &mut DiffSession, font_size: f32, palette: &EditorPalette) -> Option<DiffUiEvent> {
    if ui.is_sizing_pass() {
        let _ = ui.allocate_space(ui.available_size());
        return None;
    }

    let mut close_clicked = false;
    let mut swap_clicked = false;
    let mut copy_patch_clicked = false;
    let mut merge_dir: Option<bool> = None;
    let mut toggle_ws = false;
    let mut toggle_case = false;
    let mut jump_dir: Option<bool> = None;
    let mut next_mode: Option<DiffViewMode> = None;

    let hunk_total = session.hunk_count();
    let hunk_label = match session.current_hunk {
        Some(idx) if hunk_total > 0 => {
            let cur = (idx + 1).to_string();
            let total = hunk_total.to_string();
            tr_fmt("Hunk {cur} / {total}", &[("cur", &cur), ("total", &total)])
        }
        _ => tr("Identical").to_owned(),
    };
    let ins_label = format!("+{}", session.side_by_side.insertions);
    let del_label = format!("-{}", session.side_by_side.deletions);
    let title_label = format!("{}  vs  {}", session.left_title, session.right_title);

    let _ = Bar::new("Diff Toolbar", BarKind::Options).show(ui, |ui, _| {
        let _ = Badge::new(tr("Diff")).show(ui);
        let _ = Text::new(title_label.clone()).elide(Elide::Middle).show(ui);
        let _ = Divider::vertical().show(ui);
        let _ = Text::new(ins_label.clone()).show(ui);
        let _ = Text::new(del_label.clone()).shade(Shade::Muted).show(ui);
        let _ = Divider::vertical().show(ui);

        if diff_icon_btn(ui, "diff_sbs", LucideIcon::Columns2, tr("Side-by-Side"), None, session.mode == DiffViewMode::SideBySide, palette) {
            next_mode = Some(DiffViewMode::SideBySide);
        }
        if diff_icon_btn(ui, "diff_uni", LucideIcon::List, tr("Unified"), None, session.mode == DiffViewMode::Unified, palette) {
            next_mode = Some(DiffViewMode::Unified);
        }

        let _ = Divider::vertical().show(ui);
        let _ = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            if diff_icon_btn(ui, "diff_prev", LucideIcon::ChevronUp, tr("Previous Hunk"), Some("Shift+F7"), false, palette) {
                jump_dir = Some(false);
            }
            let _ = Text::new(hunk_label.clone()).shade(Shade::Muted).show(ui);
            if diff_icon_btn(ui, "diff_next", LucideIcon::ChevronDown, tr("Next Hunk"), Some("F7"), false, palette) {
                jump_dir = Some(true);
            }
        });

        let _ = Divider::vertical().show(ui);
        let ws_var = if session.ignore_whitespace { Variant::PRIMARY } else { Variant::GHOST };
        if Button::new(tr("Ignore Space")).variant(ws_var).show(ui).clicked() {
            toggle_ws = true;
        }
        let case_var = if session.ignore_case { Variant::PRIMARY } else { Variant::GHOST };
        if Button::new(tr("Ignore Case")).variant(case_var).show(ui).clicked() {
            toggle_case = true;
        }
        if hunk_total > 0 && Button::new(tr("Use Left")).variant(Variant::GHOST).show(ui).clicked() {
            merge_dir = Some(true);
        }
        if diff_icon_btn(ui, "diff_copy_patch", LucideIcon::Copy, tr("Copy Patch"), None, false, palette) {
            copy_patch_clicked = true;
        }
        if diff_icon_btn(ui, "diff_swap", LucideIcon::ArrowLeftRight, tr("Swap Left and Right"), None, false, palette) {
            swap_clicked = true;
        }
        if diff_icon_btn(ui, "diff_close", LucideIcon::X, tr("Close Diff View"), Some("Esc"), false, palette) {
            close_clicked = true;
        }
    });

    if toggle_ws {
        session.ignore_whitespace = !session.ignore_whitespace;
        session.recompute();
    }
    if toggle_case {
        session.ignore_case = !session.ignore_case;
        session.recompute();
    }
    if let Some(left_to_right) = merge_dir
        && let Some(merged) = session.apply_current_hunk(left_to_right)
    {
        return Some(DiffUiEvent::ApplyMergedRight(merged));
    }
    if copy_patch_clicked {
        return Some(DiffUiEvent::CopyPatch(session.format_unified_patch()));
    }

    if let Some(mode) = next_mode
        && session.mode != mode
    {
        session.mode = mode;
        if let Some(hunk) = session.current_hunk {
            session.pending_scroll_row = session.active_hunk_rows().get(hunk).copied();
        }
    }
    if swap_clicked {
        session.swap();
    }
    if let Some(forward) = jump_dir {
        session.jump_hunk(forward);
    }
    if close_clicked {
        return Some(DiffUiEvent::Close);
    }

    match session.mode {
        DiffViewMode::SideBySide => show_side_by_side_canvas(ui, session, font_size, palette),
        DiffViewMode::Unified => show_unified_canvas(ui, session, font_size, palette),
    }

    None
}

fn diff_icon_btn(ui: &mut Ui, id_salt: &str, icon: LucideIcon, tooltip: &str, shortcut: Option<&str>, active: bool, palette: &EditorPalette) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(26.0, 24.0), Sense::hover());
    let resp = ui.interact(rect, ui.make_persistent_id(id_salt), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, tooltip));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if active {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.accent_soft, Stroke::NONE);
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.chrome_hover_bg, Stroke::NONE);
    }
    let ink = if active {
        palette.accent_text
    } else if resp.hovered() {
        palette.text_normal
    } else {
        palette.text_muted
    };
    paint_lucide_icon(ui.ctx(), ui.painter(), rect.center(), 14.0, icon, ink);
    show_codex_tooltip_placed(ui, &resp, tooltip, shortcut, TooltipPlacement::Below, palette);
    resp.clicked()
}

fn show_side_by_side_canvas(ui: &mut Ui, session: &mut DiffSession, font_size: f32, palette: &EditorPalette) {
    let font_id = FontId::monospace(font_size);
    let row_height = (font_size * 1.48).round().max(16.0);
    let total_rows = session.side_by_side.rows.len().max(1);
    let digit_width = ui.fonts_mut(|f| f.glyph_width(&font_id, '0')).max(7.0);
    let gutter_w = (4.0 * digit_width + 16.0).round();

    let available = ui.available_size();
    let active_hunk_row = session.current_hunk.and_then(|h| session.side_by_side.hunk_rows.get(h).copied());

    let mut scroll = ScrollArea::vertical().id_salt("textcraft_diff_sbs_scroll").auto_shrink([false, false]);
    if let Some(target_row) = session.pending_scroll_row.take() {
        scroll = scroll.vertical_scroll_offset((target_row.saturating_sub(3) as f32) * row_height);
    }

    scroll.show_viewport(ui, |ui, viewport| {
        let content_h = (total_rows as f32 * row_height).max(available.y);
        let content_w = available.x.max(viewport.width());
        let (canvas_rect, _) = ui.allocate_exact_size(Vec2::new(content_w, content_h), Sense::hover());
        let painter = ui.painter_at(canvas_rect.intersect(ui.clip_rect()));
        painter.rect_filled(canvas_rect, 0.0, palette.editor_bg);

        let mid_x = (canvas_rect.min.x + canvas_rect.width() * 0.5).round();
        let left_gutter = Rect::from_min_max(canvas_rect.min, Pos2::new(canvas_rect.min.x + gutter_w, canvas_rect.max.y));
        let right_gutter = Rect::from_min_max(Pos2::new(mid_x + 1.0, canvas_rect.min.y), Pos2::new(mid_x + 1.0 + gutter_w, canvas_rect.max.y));
        painter.rect_filled(left_gutter, 0.0, palette.gutter_bg);
        painter.rect_filled(right_gutter, 0.0, palette.gutter_bg);

        let first = ((viewport.min.y / row_height).floor().max(0.0) as usize).min(total_rows.saturating_sub(1));
        let last = (((viewport.max.y / row_height).ceil().max(0.0) as usize) + 1).min(total_rows.saturating_sub(1));

        for row_idx in first..=last {
            let Some(row) = session.side_by_side.rows.get(row_idx) else {
                continue;
            };
            let y = canvas_rect.min.y + row_idx as f32 * row_height;
            let left_cell = Rect::from_min_max(Pos2::new(canvas_rect.min.x + gutter_w, y), Pos2::new(mid_x, y + row_height));
            let right_cell = Rect::from_min_max(Pos2::new(mid_x + 1.0 + gutter_w, y), Pos2::new(canvas_rect.max.x, y + row_height));

            paint_sbs_cell(ui, &painter, left_cell, row.left_tag, &row.left_segments, &font_id, palette);
            paint_sbs_cell(ui, &painter, right_cell, row.right_tag, &row.right_segments, &font_id, palette);

            let mid_y = y + row_height * 0.5;
            if let Some(ln) = row.left_line {
                painter.text(Pos2::new(left_gutter.max.x - 6.0, mid_y), Align2::RIGHT_CENTER, ln.to_string(), font_id.clone(), palette.gutter_text);
            }
            if let Some(ln) = row.right_line {
                painter.text(Pos2::new(right_gutter.max.x - 6.0, mid_y), Align2::RIGHT_CENTER, ln.to_string(), font_id.clone(), palette.gutter_text);
            }

            if active_hunk_row == Some(row_idx) {
                painter.rect_filled(Rect::from_min_size(Pos2::new(canvas_rect.min.x, y), Vec2::new(3.0, row_height)), 0.0, palette.caret);
            }
        }

        painter.line_segment(
            [Pos2::new(left_gutter.max.x, canvas_rect.min.y), Pos2::new(left_gutter.max.x, canvas_rect.max.y)],
            Stroke::new(1.0, palette.gutter_divider),
        );
        painter.line_segment([Pos2::new(mid_x, canvas_rect.min.y), Pos2::new(mid_x, canvas_rect.max.y)], Stroke::new(1.0, palette.border));
        painter.line_segment(
            [Pos2::new(right_gutter.max.x, canvas_rect.min.y), Pos2::new(right_gutter.max.x, canvas_rect.max.y)],
            Stroke::new(1.0, palette.gutter_divider),
        );
    });
}

fn paint_sbs_cell(
    ui: &Ui,
    painter: &egui::Painter,
    cell: Rect,
    tag: Option<DiffTag>,
    segments: &[InlineSegment],
    font_id: &FontId,
    palette: &EditorPalette,
) {
    let (row_bg, emph_bg) = match tag {
        Some(DiffTag::Delete) => (Some(palette.diff_del_bg), palette.diff_del_emphasis),
        Some(DiffTag::Insert) => (Some(palette.diff_add_bg), palette.diff_add_emphasis),
        Some(DiffTag::Equal) => (None, Color32::TRANSPARENT),
        None => (Some(palette.gutter_bg), Color32::TRANSPARENT),
    };
    if let Some(bg) = row_bg {
        painter.rect_filled(cell, 0.0, bg);
    }
    if segments.is_empty() {
        return;
    }

    let mut job = LayoutJob::default();
    for seg in segments {
        let mut fmt = TextFormat::simple(font_id.clone(), palette.text_normal);
        if seg.emphasized {
            fmt.background = emph_bg;
        }
        job.append(&seg.text, 0.0, fmt);
    }
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let text_y = cell.min.y + ((cell.height() - galley.size().y) * 0.5).max(0.0);
    let cell_painter = painter.with_clip_rect(cell);
    cell_painter.galley(Pos2::new(cell.min.x + 8.0, text_y), galley, palette.text_normal);
}

fn show_unified_canvas(ui: &mut Ui, session: &mut DiffSession, font_size: f32, palette: &EditorPalette) {
    let font_id = FontId::monospace(font_size);
    let row_height = (font_size * 1.48).round().max(16.0);
    let total_rows = session.unified.len().max(1);
    let digit_width = ui.fonts_mut(|f| f.glyph_width(&font_id, '0')).max(7.0);
    let num_col_w = (4.0 * digit_width + 10.0).round();
    let gutter_w = num_col_w * 2.0 + 18.0;

    let available = ui.available_size();
    let active_hunk_row = session.current_hunk.and_then(|h| session.unified_hunk_rows.get(h).copied());

    let mut scroll = ScrollArea::both().id_salt("textcraft_diff_unified_scroll").auto_shrink([false, false]);
    if let Some(target_row) = session.pending_scroll_row.take() {
        scroll = scroll.vertical_scroll_offset((target_row.saturating_sub(3) as f32) * row_height);
    }

    scroll.show_viewport(ui, |ui, viewport| {
        let content_h = (total_rows as f32 * row_height).max(available.y);
        let content_w = available.x.max(viewport.width()).max(1200.0);
        let (canvas_rect, _) = ui.allocate_exact_size(Vec2::new(content_w, content_h), Sense::hover());
        let painter = ui.painter_at(canvas_rect.intersect(ui.clip_rect()));
        painter.rect_filled(canvas_rect, 0.0, palette.editor_bg);

        let gutter_rect = Rect::from_min_max(
            Pos2::new(canvas_rect.min.x + viewport.min.x, canvas_rect.min.y),
            Pos2::new(canvas_rect.min.x + viewport.min.x + gutter_w, canvas_rect.max.y),
        );
        painter.rect_filled(gutter_rect, 0.0, palette.gutter_bg);

        let first = ((viewport.min.y / row_height).floor().max(0.0) as usize).min(total_rows.saturating_sub(1));
        let last = (((viewport.max.y / row_height).ceil().max(0.0) as usize) + 1).min(total_rows.saturating_sub(1));

        for row_idx in first..=last {
            let Some(line) = session.unified.get(row_idx) else {
                continue;
            };
            let y = canvas_rect.min.y + row_idx as f32 * row_height;
            let row_rect = Rect::from_min_max(Pos2::new(canvas_rect.min.x + gutter_w, y), Pos2::new(canvas_rect.max.x, y + row_height));
            let (bg, prefix, prefix_color) = match line.tag {
                DiffTag::Delete => (Some(palette.diff_del_bg), "-", palette.diff_del_fg),
                DiffTag::Insert => (Some(palette.diff_add_bg), "+", palette.diff_add_fg),
                DiffTag::Equal => (None, " ", palette.gutter_text),
            };
            if let Some(fill) = bg {
                painter.rect_filled(row_rect, 0.0, fill);
            }

            let mid_y = y + row_height * 0.5;
            if let Some(old_ln) = line.old_line {
                painter.text(
                    Pos2::new(gutter_rect.min.x + num_col_w - 4.0, mid_y),
                    Align2::RIGHT_CENTER,
                    old_ln.to_string(),
                    font_id.clone(),
                    palette.gutter_text,
                );
            }
            if let Some(new_ln) = line.new_line {
                painter.text(
                    Pos2::new(gutter_rect.min.x + num_col_w * 2.0 - 4.0, mid_y),
                    Align2::RIGHT_CENTER,
                    new_ln.to_string(),
                    font_id.clone(),
                    palette.gutter_text,
                );
            }
            painter.text(Pos2::new(gutter_rect.max.x - 10.0, mid_y), Align2::CENTER_CENTER, prefix, font_id.clone(), prefix_color);

            let galley = ui.fonts_mut(|f| f.layout_no_wrap(line.text.clone(), font_id.clone(), palette.text_normal));
            let text_y = y + ((row_height - galley.size().y) * 0.5).max(0.0);
            painter.galley(Pos2::new(canvas_rect.min.x + gutter_w + 8.0, text_y), galley, palette.text_normal);

            if active_hunk_row == Some(row_idx) {
                painter.rect_filled(Rect::from_min_size(Pos2::new(gutter_rect.min.x, y), Vec2::new(3.0, row_height)), 0.0, palette.caret);
            }
        }

        painter.line_segment(
            [Pos2::new(gutter_rect.max.x, canvas_rect.min.y), Pos2::new(gutter_rect.max.x, canvas_rect.max.y)],
            Stroke::new(1.0, palette.gutter_divider),
        );
    });
}
