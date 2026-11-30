//! Built-in dockable tool window bodies (Bookmarks and Find in Files).

use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Key, Layout, Margin, Pos2, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui,
    Vec2,
};
use textcraft_engine::Document;

use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::panels::{FindInFilesEvent, FindInFilesState};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

use super::DockAction;

/// Renders the built-in Bookmarks tool window body inside any dock edge or floating window.
pub fn show_bookmarks_panel_body(ui: &mut Ui, doc: &Document, palette: &EditorPalette) -> Option<DockAction> {
    let mut action = None;
    let mut lines: Vec<usize> = doc.bookmarks.iter().copied().collect();
    lines.sort_unstable();

    Frame::NONE.inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.horizontal(|ui| {
            let toggle_resp = ui.add(
                egui::Button::new(RichText::new(tr("Toggle Here")).size(11.5).color(palette.text_normal))
                    .fill(palette.control_fill)
                    .stroke(Stroke::new(1.0, palette.control_border))
                    .corner_radius(CornerRadius::same(UiRadius::SM as u8))
                    .min_size(Vec2::new(0.0, 24.0)),
            );
            if toggle_resp.clicked() {
                action = Some(DockAction::ToggleBookmarkAtCaret);
            }
            if !lines.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clear_resp = ui.add(
                        egui::Button::new(RichText::new(tr("Clear")).size(11.5).color(palette.text_muted))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(0.0, 24.0)),
                    );
                    if clear_resp.clicked() {
                        action = Some(DockAction::ClearAllBookmarks);
                    }
                });
            }
        });
    });

    if lines.is_empty() {
        Frame::NONE.inner_margin(Margin::symmetric(12, 16)).show(ui, |ui| {
            ui.label(RichText::new(tr("No bookmarks in this document. Press Ctrl+F2 to add one.")).size(12.0).color(palette.text_muted));
        });
        return action;
    }

    ScrollArea::vertical().id_salt(("textcraft_dock_bookmarks_scroll", doc.id)).auto_shrink([false, false]).show(ui, |ui| {
        Frame::NONE.inner_margin(Margin::symmetric(6, 2)).show(ui, |ui| {
            for line in lines {
                let preview = doc.buffer.line_without_eol(line).unwrap_or_default();
                let trimmed = preview.trim();
                let display = if trimmed.is_empty() { tr("(blank line)") } else { trimmed };
                let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    paint_smooth_rounded_rect(ui.painter(), row_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
                }
                let ln_label = format!("L{}", line + 1);
                ui.painter().text(
                    Pos2::new(row_rect.min.x + 8.0, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    ln_label,
                    FontId::monospace(11.0),
                    palette.accent_text,
                );
                let clipped: String = display.chars().take(48).collect();
                ui.painter().text(
                    Pos2::new(row_rect.min.x + 48.0, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    clipped,
                    FontId::proportional(12.0),
                    palette.text_normal,
                );
                if resp.clicked() {
                    action = Some(DockAction::JumpToLine(line));
                }
            }
        });
    });
    action
}

/// Renders the built-in Search (Find in Files) tool window body inside any dock edge or floating window.
pub fn show_dock_search_panel_body(ui: &mut Ui, fif: &mut FindInFilesState, palette: &EditorPalette) -> Option<DockAction> {
    let mut action = None;
    Frame::NONE.inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let q_resp = ui.add(TextEdit::singleline(&mut fif.query).desired_width(ui.available_width()).hint_text(tr("Search in folder…")));
            let dir_resp = ui.add(TextEdit::singleline(&mut fif.directory).desired_width(ui.available_width()).hint_text(tr("Folder path…")));
            ui.horizontal(|ui| {
                let run_label = if fif.searching { tr("Cancel") } else { tr("Search") };
                let run_btn = ui.add(
                    egui::Button::new(RichText::new(run_label).size(11.5).color(palette.accent_on_solid))
                        .fill(palette.accent_solid)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(UiRadius::SM as u8))
                        .min_size(Vec2::new(64.0, 24.0)),
                );
                if run_btn.clicked() || ((q_resp.lost_focus() || dir_resp.lost_focus()) && ui.ctx().input(|i| i.key_pressed(Key::Enter))) {
                    action = Some(DockAction::FindInFiles(if fif.searching { FindInFilesEvent::CancelSearch } else { FindInFilesEvent::RunSearch }));
                }
                if !fif.matches.is_empty() {
                    ui.label(RichText::new(format!("{} matches", fif.matches.len())).size(11.0).color(palette.text_muted));
                }
            });
            if let Some(err) = &fif.error {
                ui.label(RichText::new(err).size(11.0).color(palette.diff_del_fg));
            }
        });
    });

    ScrollArea::vertical().id_salt("textcraft_dock_search_scroll").auto_shrink([false, false]).show(ui, |ui| {
        Frame::NONE.inner_margin(Margin::symmetric(6, 2)).show(ui, |ui| {
            for m in fif.matches.iter().take(300) {
                let file_name = m.path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    paint_smooth_rounded_rect(ui.painter(), row_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
                }
                let loc = format!("{file_name}:{}", m.line_number);
                let snippet: String = m.line_text.trim().chars().take(40).collect();
                ui.painter().text(
                    Pos2::new(row_rect.min.x + 6.0, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("{loc}  {snippet}"),
                    FontId::proportional(11.5),
                    palette.text_normal,
                );
                if resp.clicked() {
                    action = Some(DockAction::OpenFileAtLine { path: m.path.clone(), line: m.line_number.saturating_sub(1) });
                }
            }
        });
    });
    action
}
