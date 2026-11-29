//! Built-in virtual-scrolled Side-by-Side and Unified Diff Viewer with inline character highlights
//! and hunk-to-hunk navigation (`F7` / `Shift+F7`).

use craft_theme::Variant;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::Button;
use craft_ui::contract::{Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Badge, Divider, Elide, Shade, Text};
use craft_ui::layout_components::Row;
use egui::text::LayoutJob;
use egui::{Align2, Color32, FontId, Pos2, Rect, ScrollArea, Sense, Stroke, TextFormat, Ui, Vec2};
use textcraft_search::{DiffLine, DiffTag, InlineSegment, SideBySideDiff, diff_texts, side_by_side_diff};

use crate::i18n::{tr, tr_fmt};
use crate::palette::EditorPalette;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};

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
}

impl DiffSession {
    /// Creates a new diff session comparing `left_text` against `right_text`.
    #[must_use]
    pub fn new(left_title: String, left_text: String, right_title: String, right_text: String) -> Self {
        let side_by_side = side_by_side_diff(&left_text, &right_text);
        let linear = diff_texts(&left_text, &right_text);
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
        }
    }

    /// Swaps the left and right sources and recomputes the comparison.
    pub fn swap(&mut self) {
        let mode = self.mode;
        *self = Self::new(self.right_title.clone(), self.right_text.clone(), self.left_title.clone(), self.left_text.clone());
        self.mode = mode;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffUiEvent {
    /// Close the diff viewer and return to normal editor panes.
    Close,
}

/// Renders the full Diff toolbar + virtual-scrolled Side-by-Side or Unified comparison view.
pub fn show_diff_viewer(ui: &mut Ui, session: &mut DiffSession, font_size: f32, palette: &EditorPalette) -> Option<DiffUiEvent> {
    if ui.is_sizing_pass() {
        let _ = ui.allocate_space(ui.available_size());
        return None;
    }

    let mut close_clicked = false;
    let mut swap_clicked = false;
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

        let sbs_variant = if session.mode == DiffViewMode::SideBySide { Variant::PRIMARY } else { Variant::GHOST };
        if Button::new(tr("Side-by-Side")).variant(sbs_variant).show(ui).clicked() {
            next_mode = Some(DiffViewMode::SideBySide);
        }
        let uni_variant = if session.mode == DiffViewMode::Unified { Variant::PRIMARY } else { Variant::GHOST };
        if Button::new(tr("Unified")).variant(uni_variant).show(ui).clicked() {
            next_mode = Some(DiffViewMode::Unified);
        }

        let _ = Divider::vertical().show(ui);
        let _ = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            let prev_btn = Button::new(tr("Prev")).variant(Variant::GHOST).show(ui);
            show_codex_tooltip_placed(ui, &prev_btn.response, tr("Previous Hunk"), Some("Shift+F7"), TooltipPlacement::Below, palette);
            if prev_btn.clicked() {
                jump_dir = Some(false);
            }
            let _ = Text::new(hunk_label.clone()).shade(Shade::Muted).show(ui);
            let next_btn = Button::new(tr("Next")).variant(Variant::GHOST).show(ui);
            show_codex_tooltip_placed(ui, &next_btn.response, tr("Next Hunk"), Some("F7"), TooltipPlacement::Below, palette);
            if next_btn.clicked() {
                jump_dir = Some(true);
            }
        });

        let _ = Divider::vertical().show(ui);
        let swap_btn = Button::new(tr("Swap")).variant(Variant::GHOST).show(ui);
        show_codex_tooltip_placed(ui, &swap_btn.response, tr("Swap Left and Right"), None, TooltipPlacement::Below, palette);
        if swap_btn.clicked() {
            swap_clicked = true;
        }
        let close_btn = Button::new(tr("Close")).variant(Variant::GHOST).show(ui);
        show_codex_tooltip_placed(ui, &close_btn.response, tr("Close Diff View"), Some("Esc"), TooltipPlacement::Below, palette);
        if close_btn.clicked() {
            close_clicked = true;
        }
    });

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
