//! Lightweight collapsible Single-File Document Outline drawer (`Ctrl+Shift+O`).
//!
//! Displays navigable structure for the active file (Markdown headings, JSON keys, TOML/INI
//! sections, `.log` errors/fatals, and code symbols) without adding a heavy IDE workspace tree.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::text::TextField;
use egui::{Align, Color32, FontId, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, Vec2};
use textcraft_engine::outline::{OutlineItem, OutlineKind, extract_outline};
use textcraft_engine::{Document, DocumentId};

use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

const MAX_OUTLINE_ITEMS: usize = 500;

/// Persistent state for the single-file Document Outline side panel.
#[derive(Default)]
pub struct OutlinePanelState {
    /// Whether the Outline drawer is currently visible.
    pub open: bool,
    /// Optional live substring filter inside the outline drawer.
    pub filter: String,
    cached_key: Option<(DocumentId, u64, String)>,
    items: Vec<OutlineItem>,
}

impl OutlinePanelState {
    /// Populates the outline cache directly from an already-parsed Markdown AST (avoiding a
    /// redundant rope scan whenever `MarkdownWorkbench` has synced this document revision).
    pub fn sync_from_markdown_headings(&mut self, doc: &Document, headings: &[(usize, u8, String)]) {
        let key = (doc.id, doc.buffer.revision(), doc.syntax_name.clone());
        if self.cached_key.as_ref() == Some(&key) {
            return;
        }
        self.items = headings
            .iter()
            .take(MAX_OUTLINE_ITEMS)
            .map(|(line, level, label)| OutlineItem { line: *line, depth: level.saturating_sub(1), kind: OutlineKind::Heading, label: label.clone() })
            .collect();
        self.cached_key = Some(key);
    }
}

/// Interaction emitted by [`show_outline_panel`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlinePanelEvent {
    /// Jump smoothly to zero-based `line` in the active document.
    JumpToLine(usize),
    /// Close the outline drawer.
    Close,
}

/// Renders the lightweight single-file Outline panel (including its standalone header).
pub fn show_outline_panel(
    ui: &mut Ui,
    state: &mut OutlinePanelState,
    doc: &Document,
    active_line: usize,
    palette: &EditorPalette,
) -> Option<OutlinePanelEvent> {
    let mut event = None;
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, palette.gutter_bg);

    // Header strip (32px, pixel-aligned with TAB_BAR_HEIGHT).
    let header_h = 32.0;
    let (header_rect, _) = ui.allocate_exact_size(Vec2::new(rect.width(), header_h), Sense::hover());
    ui.painter().rect_filled(header_rect, 0.0, palette.chrome_bg);
    ui.painter().line_segment(
        [egui::pos2(header_rect.min.x, header_rect.max.y), egui::pos2(header_rect.max.x, header_rect.max.y)],
        Stroke::new(1.0, palette.gutter_divider),
    );
    let inner_header = header_rect.shrink2(Vec2::new(10.0, 3.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner_header), |ui| {
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new(tr("Outline")).size(12.0).strong().color(palette.text_normal));
            ui.label(RichText::new(format!("({})", state.items.len())).size(11.0).color(palette.text_muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close_resp = ui.add(
                    egui::Button::new(RichText::new("×").size(14.0).color(palette.text_muted))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(22.0, 22.0)),
                );
                if close_resp.clicked() {
                    event = Some(OutlinePanelEvent::Close);
                }
            });
        });
    });

    if let Some(ev) = show_outline_panel_body(ui, state, doc, active_line, palette) {
        event = Some(ev);
    }
    event
}

/// Renders ONLY the filter bar and scrollable outline rows (used inside the Visual Studio dock container).
pub fn show_outline_panel_body(
    ui: &mut Ui,
    state: &mut OutlinePanelState,
    doc: &Document,
    active_line: usize,
    palette: &EditorPalette,
) -> Option<OutlinePanelEvent> {
    let key = (doc.id, doc.buffer.revision(), doc.syntax_name.clone());
    if state.cached_key.as_ref() != Some(&key) {
        state.items = extract_outline(&doc.buffer, &doc.syntax_name, &doc.title, MAX_OUTLINE_ITEMS);
        state.cached_key = Some(key);
    }
    let mut event = None;

    // Instant filter field.
    Frame::NONE.inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
        let _ = TextField::search("Outline Filter", Bind::bound(&mut state.filter)).placeholder(tr("Filter outline…")).width_chars(24).show(ui);
    });

    let needle = state.filter.trim().to_ascii_lowercase();
    let active_item_idx = state.items.iter().rposition(|item| item.line <= active_line);

    ScrollArea::vertical().id_salt(("textcraft_outline_scroll", doc.id)).auto_shrink([false, false]).show(ui, |ui| {
        Frame::NONE.inner_margin(Margin::symmetric(6, 2)).show(ui, |ui| {
            let mut shown = 0usize;
            for (idx, item) in state.items.iter().enumerate() {
                if !needle.is_empty() && !item.label.to_ascii_lowercase().contains(&needle) {
                    continue;
                }
                shown += 1;
                let is_current = active_item_idx == Some(idx);
                let row_h = 24.0;
                let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
                if is_current || resp.hovered() {
                    let fill = if is_current { palette.accent_soft } else { palette.card_row_hover_bg };
                    paint_smooth_rounded_rect(ui.painter(), row_rect, UiRadius::SM, fill, Stroke::NONE);
                }
                let indent_px = f32::from(item.depth) * 10.0;
                let badge_color = match item.kind {
                    OutlineKind::LogAlert => palette.diff_del_fg,
                    OutlineKind::Heading | OutlineKind::Section => palette.accent_text,
                    _ => palette.text_muted,
                };
                let inner = row_rect.shrink2(Vec2::new(6.0, 0.0));
                let badge_x = inner.min.x + indent_px;
                let mid_y = row_rect.center().y;
                ui.painter().text(egui::pos2(badge_x, mid_y), egui::Align2::LEFT_CENTER, item.kind.badge(), FontId::monospace(10.5), badge_color);
                let line_str = (item.line + 1).to_string();
                let line_w = (line_str.len() as f32 * 6.5) + 4.0;
                ui.painter().text(egui::pos2(inner.max.x, mid_y), egui::Align2::RIGHT_CENTER, line_str, FontId::monospace(10.5), palette.text_muted);
                let label_left = badge_x + 22.0;
                let label_clip = egui::Rect::from_min_max(
                    egui::pos2(label_left, row_rect.min.y),
                    egui::pos2((inner.max.x - line_w - 4.0).max(label_left), row_rect.max.y),
                );
                let label_color = if is_current { palette.accent_text } else { palette.text_normal };
                ui.painter_at(label_clip).text(
                    egui::pos2(label_left, mid_y),
                    egui::Align2::LEFT_CENTER,
                    &item.label,
                    FontId::proportional(12.0),
                    label_color,
                );
                if resp.clicked() {
                    event = Some(OutlinePanelEvent::JumpToLine(item.line));
                }
            }
            if shown == 0 {
                ui.add_space(12.0);
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new(tr("No outline items found.")).size(12.0).color(palette.text_muted));
                });
            }
        });
    });

    event
}
