//! Floating VS Code-style Find/Replace & Go-to-Line overlays and docked Find-in-Files bottom panel
//! built on authentic `craft-ui` components.

use std::path::PathBuf;

use craft_behavior::IconId;
use craft_theme::{Variant, variant::Tone};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Bind, Gap, Pad, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Elide, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::HAlign;
use craft_ui::text::TextField;
use egui::{
    Align, Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Key, Layout, Margin, Order, Pos2, Rect, ScrollArea, Sense, Shadow, Stroke,
    StrokeKind, Ui, Vec2,
};
use textcraft_search::{DirectorySearchSummary, FileMatch, MatchSpan, SearchMode, SearchOptions};

use crate::dropdown::{DropdownConfig, DropdownEntry, PopupPlacement, RowHighlight, is_dropdown_open, show_dropdown_popup, toggle_dropdown};
use crate::i18n::{tr, tr_fmt};
use crate::palette::EditorPalette;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

/// State for the floating Find & Replace overlay.
#[derive(Default)]
pub struct FindReplaceState {
    /// Whether the Find overlay is visible.
    pub open: bool,
    /// Whether the Replace row is expanded.
    pub show_replace: bool,
    /// Current search query.
    pub query: String,
    /// Replacement text.
    pub replacement: String,
    /// Matching options (Literal / Extended / Regex, Case, Whole Word).
    pub options: SearchOptions,
    /// Cached match byte spans for the active document.
    pub matches: Vec<MatchSpan>,
    /// Whether match collection stopped early at the UI highlight cap.
    pub truncated: bool,
    /// Index of the focused match inside `matches`.
    pub active_match: Option<usize>,
    /// Last pattern compile error, if any.
    pub error: Option<String>,
    /// Request keyboard focus on the query field next frame.
    pub focus_query: bool,
    /// Recent search queries recalled via Up/Down arrow keys (newest first, capped at 20).
    pub history: Vec<String>,
    /// Current navigation index into `history`.
    pub history_cursor: Option<usize>,
    /// Restrict Find & Replace strictly to `selection_scope` byte range when enabled.
    pub in_selection: bool,
    /// Active byte range `(start_byte, end_byte)` when `in_selection` is enabled.
    pub selection_scope: Option<(usize, usize)>,
}

impl FindReplaceState {
    /// Pushes the active non-empty query to the front of `history` (deduplicated, max 20).
    pub fn record_history(&mut self) {
        let q = self.query.trim();
        if q.is_empty() {
            return;
        }
        let owned = self.query.clone();
        self.history.retain(|h| h != &owned);
        self.history.insert(0, owned);
        self.history.truncate(20);
        self.history_cursor = None;
    }
}

/// Decision returned by [`show_unsaved_close_dialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnsavedCloseDecision {
    Save,
    Discard,
    Cancel,
}

/// Renders a crisp modal confirmation card before closing a document with unsaved edits.
pub fn show_unsaved_close_dialog(ctx: &egui::Context, doc_title: &str, palette: &EditorPalette) -> Option<UnsavedCloseDecision> {
    let mut decision = None;
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        return Some(UnsavedCloseDecision::Cancel);
    }

    let screen = ctx.content_rect();
    let scrim_layer = egui::LayerId::new(Order::Foreground, egui::Id::NULL.with("textcraft_unsaved_scrim"));
    ctx.layer_painter(scrim_layer).rect_filled(screen, 0.0, Color32::from_black_alpha(if palette.is_dark { 130 } else { 64 }));

    let card_w = 400.0f32.min((screen.width() - 32.0).max(280.0));
    let shadow_alpha = if palette.is_dark { 160 } else { 52 };
    let area = Area::new(egui::Id::NULL.with("textcraft_unsaved_close_dialog"))
        .order(Order::Tooltip)
        .fade_in(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            let frame = Frame::NONE
                .fill(palette.card_bg)
                .stroke(Stroke::new(1.0, palette.card_border))
                .corner_radius(CornerRadius::same(UiRadius::CARD as u8))
                .shadow(Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(shadow_alpha) })
                .inner_margin(Margin::symmetric(20, 18));
            frame.show(ui, |ui| {
                ui.set_width(card_w - 40.0);
                ui.add(
                    egui::Label::new(egui::RichText::new(tr("Save changes before closing?")).size(15.5).strong().color(palette.text_normal))
                        .wrap()
                        .selectable(false),
                );
                ui.add_space(6.0);
                let detail = tr_fmt("\"{name}\" has unsaved changes. Your edits will be lost if you close without saving.", &[("name", doc_title)]);
                ui.add(egui::Label::new(egui::RichText::new(detail).size(13.0).color(palette.text_muted)).wrap().selectable(false));
                ui.add_space(16.0);

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if Button::new(tr("Save")).variant(Variant::PRIMARY).show(ui).clicked() {
                        decision = Some(UnsavedCloseDecision::Save);
                    }
                    if Button::new(tr("Don't Save")).show(ui).clicked() {
                        decision = Some(UnsavedCloseDecision::Discard);
                    }
                    if Button::new(tr("Cancel")).variant(Variant::GHOST).show(ui).clicked() {
                        decision = Some(UnsavedCloseDecision::Cancel);
                    }
                });
            });
        });
    ctx.move_to_top(area.response.layer_id);
    decision
}

/// Events emitted by [`show_find_replace_overlay`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindReplaceEvent {
    /// Query or options changed; recompute matches.
    Recompute,
    /// Jump to next match.
    Next,
    /// Jump to previous match.
    Prev,
    /// Replace the currently selected match.
    ReplaceOne,
    /// Replace every match in the document.
    ReplaceAll,
    /// Bookmark every line matching the current query.
    BookmarkAll,
    /// Extract all matching lines into a new tab.
    ExtractLines,
    /// Keep only matching lines in the active document (undoable).
    FilterKeepMatching,
    /// Close the overlay.
    Close,
}

const FIND_ACTIONS_MENU_ID: &str = "textcraft_find_line_actions";

#[derive(Clone, Copy)]
enum FindGlyph {
    ChevronRight,
    ChevronDown,
    ArrowUp,
    ArrowDown,
    LineActions,
    Close,
    ReplaceOne,
    ReplaceAll,
}

/// Renders the VS Code-style floating, draggable Find & Replace card anchored to the top-right
/// of the editor viewport (zero layout shift on the editor canvas), using crisp monochrome vector
/// icon buttons and inline search-option toggles inside the Find input box.
pub fn show_find_replace_overlay(
    ctx: &egui::Context,
    state: &mut FindReplaceState,
    read_only: bool,
    palette: &EditorPalette,
) -> Option<FindReplaceEvent> {
    if !state.open {
        return None;
    }
    let mut event = None;
    let screen = ctx.content_rect();
    let card_w = 496.0f32.min((screen.width() - 32.0).max(360.0));
    let default_pos = Pos2::new((screen.max.x - card_w - 20.0).max(screen.min.x + 12.0), screen.min.y + 72.0);
    let card_bg =
        if palette.is_dark { Color32::from_rgb(palette.raised_bg.r(), palette.raised_bg.g(), palette.raised_bg.b()) } else { Color32::WHITE };
    let shadow_alpha = if palette.is_dark { 130 } else { 42 };

    let modal = Area::new(egui::Id::NULL.with("textcraft_find_overlay"))
        .order(Order::Tooltip)
        .fade_in(false)
        .movable(true)
        .constrain(true)
        .default_pos(default_pos)
        .show(ctx, |ui| {
            let frame = Frame::NONE
                .fill(card_bg)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(CornerRadius::same(10))
                .shadow(Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(shadow_alpha) })
                .inner_margin(Margin::symmetric(8, 7));
            frame.show(ui, |ui| {
                ui.set_width(card_w - 16.0);
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 6.0);

                let rows_height = if state.show_replace { 62.0 } else { 28.0 };
                let input_w = (card_w - 16.0 - 24.0 - 168.0).clamp(170.0, 260.0);

                ui.horizontal_top(|ui| {
                    let chevron = if state.show_replace { FindGlyph::ChevronDown } else { FindGlyph::ChevronRight };
                    if find_chevron_toggle(ui, rows_height, chevron, palette) {
                        state.show_replace = !state.show_replace;
                    }

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 6.0);

                        // Row 1: Composite Find input + match counter + icon toolbar (↑ ↓ ≡ ×).
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            if let Some(ev) = show_find_input_box(ui, state, input_w, palette) {
                                event = Some(ev);
                            }

                            show_match_counter(ui, state, palette);

                            let has_matches = !state.matches.is_empty();
                            if find_icon_button(ui, FindGlyph::ArrowUp, tr("Previous Match"), Some("Shift+Enter"), has_matches, palette).clicked() {
                                event = Some(FindReplaceEvent::Prev);
                            }
                            if find_icon_button(ui, FindGlyph::ArrowDown, tr("Next Match"), Some("Enter"), has_matches, palette).clicked() {
                                event = Some(FindReplaceEvent::Next);
                            }

                            let has_query = !state.query.is_empty();
                            let actions_resp =
                                find_icon_button(ui, FindGlyph::LineActions, tr("Line Actions (Mark / Extract / Filter)"), None, has_query, palette);
                            if actions_resp.clicked() {
                                toggle_dropdown(ui.ctx(), FIND_ACTIONS_MENU_ID);
                            }
                            if is_dropdown_open(ui.ctx(), FIND_ACTIONS_MENU_ID) {
                                let mut entries = vec![
                                    DropdownEntry::Item {
                                        label: tr("Bookmark All Matching Lines").to_owned(),
                                        value: FindReplaceEvent::BookmarkAll,
                                        checked: false,
                                    },
                                    DropdownEntry::Item {
                                        label: tr("Extract Matching Lines to New Tab").to_owned(),
                                        value: FindReplaceEvent::ExtractLines,
                                        checked: false,
                                    },
                                ];
                                if !read_only {
                                    entries.push(DropdownEntry::Item {
                                        label: tr("Filter: Keep Matching Lines").to_owned(),
                                        value: FindReplaceEvent::FilterKeepMatching,
                                        checked: false,
                                    });
                                }
                                let cfg = DropdownConfig {
                                    id_salt: FIND_ACTIONS_MENU_ID,
                                    anchor_rect: actions_resp.rect,
                                    placement: PopupPlacement::Below,
                                    highlight: RowHighlight::Soft,
                                    min_width: 230.0,
                                    searchable: false,
                                    search_placeholder: "",
                                };
                                if let Some(picked) = show_dropdown_popup(ui.ctx(), &cfg, &entries, palette) {
                                    event = Some(picked);
                                }
                            }

                            if find_icon_button(ui, FindGlyph::Close, tr("Close"), Some("Esc"), true, palette).clicked()
                                || ui.input(|i| i.key_pressed(Key::Escape))
                            {
                                event = Some(FindReplaceEvent::Close);
                            }
                        });

                        // Row 2: Replace input + Replace One / Replace All icon buttons.
                        if state.show_replace {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                if show_replace_input_box(ui, state, input_w, palette) && !read_only {
                                    event = Some(FindReplaceEvent::ReplaceOne);
                                }
                                ui.add_space(2.0);
                                let can_replace = !read_only && !state.query.is_empty();
                                if find_icon_button(ui, FindGlyph::ReplaceOne, tr("Replace Current"), Some("Enter"), can_replace, palette).clicked() {
                                    event = Some(FindReplaceEvent::ReplaceOne);
                                }
                                if find_icon_button(ui, FindGlyph::ReplaceAll, tr("Replace All"), None, can_replace, palette).clicked() {
                                    event = Some(FindReplaceEvent::ReplaceAll);
                                }
                            });
                        }
                    });
                });
            });
        });
    ctx.move_to_top(modal.response.layer_id);

    event
}

fn find_chevron_toggle(ui: &mut Ui, height: f32, glyph: FindGlyph, palette: &EditorPalette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(20.0, height), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Toggle Replace"));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.hover_bg, Stroke::NONE);
    }
    paint_find_glyph(ui.painter(), rect.center(), glyph, palette.text_muted);
    show_codex_tooltip_placed(ui, &resp, tr("Toggle Replace"), Some("Ctrl+H"), TooltipPlacement::Below, palette);
    resp.clicked()
}

fn show_find_input_box(ui: &mut Ui, state: &mut FindReplaceState, width: f32, palette: &EditorPalette) -> Option<FindReplaceEvent> {
    let mut event = None;
    let box_bg = if palette.is_dark { palette.editor_bg } else { Color32::WHITE };
    let edit_id = ui.make_persistent_id("textcraft_find_query_edit");
    let has_focus = ui.ctx().memory(|m| m.has_focus(edit_id));
    let border = if state.error.is_some() {
        palette.diff_del_fg
    } else if has_focus {
        palette.caret
    } else {
        palette.border
    };

    Frame::NONE.fill(box_bg).stroke(Stroke::new(1.0, border)).corner_radius(CornerRadius::same(6)).inner_margin(Margin::symmetric(6, 2)).show(
        ui,
        |ui| {
            ui.set_width(width - 12.0);
            ui.set_height(24.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let text_w = (ui.available_width() - 98.0).max(60.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.query)
                        .id(edit_id)
                        .hint_text(tr("Find"))
                        .frame(Frame::NONE)
                        .desired_width(text_w)
                        .font(FontId::proportional(13.5)),
                );
                ui.ctx().accesskit_node_builder(resp.id, |node| {
                    node.set_label(tr("Find"));
                });
                if state.focus_query {
                    resp.request_focus();
                    state.focus_query = false;
                }
                if resp.changed() {
                    state.history_cursor = None;
                    event = Some(FindReplaceEvent::Recompute);
                }
                if resp.has_focus() {
                    if ui.input(|i| i.key_pressed(Key::Enter)) {
                        let shift = ui.input(|i| i.modifiers.shift);
                        state.record_history();
                        event = Some(if shift { FindReplaceEvent::Prev } else { FindReplaceEvent::Next });
                    } else if !state.history.is_empty() && ui.input(|i| i.key_pressed(Key::ArrowUp)) {
                        let next_idx = state.history_cursor.map_or(0, |c| (c + 1).min(state.history.len().saturating_sub(1)));
                        state.history_cursor = Some(next_idx);
                        state.query = state.history[next_idx].clone();
                        event = Some(FindReplaceEvent::Recompute);
                    } else if ui.input(|i| i.key_pressed(Key::ArrowDown))
                        && let Some(cur) = state.history_cursor
                    {
                        if cur == 0 {
                            state.history_cursor = None;
                            state.query.clear();
                        } else {
                            let next_idx = cur - 1;
                            state.history_cursor = Some(next_idx);
                            state.query = state.history[next_idx].clone();
                        }
                        event = Some(FindReplaceEvent::Recompute);
                    }
                }

                // Inline VS Code option icons: Aa (case), ab̲ (whole word), .* / \n (regex/extended), Sel (in selection).
                if inline_case_toggle(ui, &mut state.options.case_sensitive, palette) {
                    event = Some(FindReplaceEvent::Recompute);
                }
                if inline_word_toggle(ui, &mut state.options.whole_word, palette) {
                    event = Some(FindReplaceEvent::Recompute);
                }
                if inline_mode_toggle(ui, &mut state.options.mode, palette) {
                    event = Some(FindReplaceEvent::Recompute);
                }
                if inline_selection_toggle(ui, &mut state.in_selection, palette) {
                    event = Some(FindReplaceEvent::Recompute);
                }
            });
        },
    );

    event
}

fn show_replace_input_box(ui: &mut Ui, state: &mut FindReplaceState, width: f32, palette: &EditorPalette) -> bool {
    let mut submitted = false;
    let box_bg = if palette.is_dark { palette.editor_bg } else { Color32::WHITE };
    let edit_id = ui.make_persistent_id("textcraft_find_replace_edit");
    let has_focus = ui.ctx().memory(|m| m.has_focus(edit_id));
    let border = if has_focus { palette.caret } else { palette.border };

    Frame::NONE.fill(box_bg).stroke(Stroke::new(1.0, border)).corner_radius(CornerRadius::same(6)).inner_margin(Margin::symmetric(6, 2)).show(
        ui,
        |ui| {
            ui.set_width(width - 12.0);
            ui.set_height(24.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.replacement)
                        .id(edit_id)
                        .hint_text(tr("Replace"))
                        .frame(Frame::NONE)
                        .desired_width(ui.available_width())
                        .font(FontId::proportional(13.5)),
                );
                ui.ctx().accesskit_node_builder(resp.id, |node| {
                    node.set_label(tr("Replace"));
                });
                if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submitted = true;
                }
            });
        },
    );

    submitted
}

fn show_match_counter(ui: &mut Ui, state: &FindReplaceState, palette: &EditorPalette) {
    let (text, color, tip) = match (&state.error, state.matches.len(), state.active_match) {
        (Some(err), _, _) => (tr("Invalid").to_owned(), palette.diff_del_fg, Some(err.as_str())),
        (None, 0, _) if state.query.is_empty() => (String::new(), palette.text_muted, None),
        (None, 0, _) => (tr("No results").to_owned(), palette.text_muted, None),
        (None, total, Some(idx)) => {
            let suffix = if state.truncated { "+" } else { "" };
            (format!("{}/{total}{suffix}", idx + 1), palette.text_muted, None)
        }
        (None, total, None) => {
            let suffix = if state.truncated { "+" } else { "" };
            (format!("{total}{suffix}"), palette.text_muted, None)
        }
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(56.0, 24.0), Sense::hover());
    if !text.is_empty() {
        ui.painter().text(Pos2::new(rect.min.x + 4.0, rect.center().y), Align2::LEFT_CENTER, text, FontId::proportional(12.5), color);
    }
    if let Some(err) = tip {
        show_codex_tooltip(ui, &resp, err, None, palette);
    }
}

fn inline_option_chrome(ui: &mut Ui, active: bool, label: &str, palette: &EditorPalette) -> (Rect, egui::Response, Color32) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if active {
        let edge = Color32::from_rgba_unmultiplied(palette.caret.r(), palette.caret.g(), palette.caret.b(), 150);
        paint_smooth_rounded_rect(ui.painter(), rect, 4.0, palette.accent_soft, Stroke::new(1.0, edge));
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, 4.0, palette.hover_bg, Stroke::NONE);
    }
    let ink = if active { palette.accent_text } else { palette.text_muted };
    (rect, resp, ink)
}

fn inline_case_toggle(ui: &mut Ui, active: &mut bool, palette: &EditorPalette) -> bool {
    let tip = tr("Match Case");
    let (rect, resp, ink) = inline_option_chrome(ui, *active, tip, palette);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Aa", FontId::proportional(11.5), ink);
    let clicked = resp.clicked();
    show_codex_tooltip_placed(ui, &resp, tip, None, TooltipPlacement::Below, palette);
    if clicked {
        *active = !*active;
    }
    clicked
}

fn inline_selection_toggle(ui: &mut Ui, active: &mut bool, palette: &EditorPalette) -> bool {
    let tip = tr("Find in Selection");
    let (rect, resp, ink) = inline_option_chrome(ui, *active, tip, palette);
    // Clean 3-line indented selection glyph.
    let c = rect.center();
    let stroke = Stroke::new(1.25, ink);
    ui.painter().line_segment([Pos2::new(c.x - 5.5, c.y - 3.5), Pos2::new(c.x + 5.5, c.y - 3.5)], stroke);
    ui.painter().line_segment([Pos2::new(c.x - 3.5, c.y), Pos2::new(c.x + 5.5, c.y)], stroke);
    ui.painter().line_segment([Pos2::new(c.x - 5.5, c.y + 3.5), Pos2::new(c.x + 3.5, c.y + 3.5)], stroke);
    let clicked = resp.clicked();
    show_codex_tooltip_placed(ui, &resp, tip, None, TooltipPlacement::Below, palette);
    if clicked {
        *active = !*active;
    }
    clicked
}

fn inline_word_toggle(ui: &mut Ui, active: &mut bool, palette: &EditorPalette) -> bool {
    let tip = tr("Match Whole Word");
    let (rect, resp, ink) = inline_option_chrome(ui, *active, tip, palette);
    let c = rect.center();
    ui.painter().text(Pos2::new(c.x, c.y - 1.5), Align2::CENTER_CENTER, "ab", FontId::proportional(11.0), ink);
    // VS Code-style bracketed underline under "ab".
    let y = c.y + 5.5;
    let stroke = Stroke::new(1.15, ink);
    ui.painter().line_segment([Pos2::new(c.x - 6.5, y), Pos2::new(c.x + 6.5, y)], stroke);
    ui.painter().line_segment([Pos2::new(c.x - 6.5, y - 2.0), Pos2::new(c.x - 6.5, y)], stroke);
    ui.painter().line_segment([Pos2::new(c.x + 6.5, y - 2.0), Pos2::new(c.x + 6.5, y)], stroke);
    let clicked = resp.clicked();
    show_codex_tooltip_placed(ui, &resp, tip, None, TooltipPlacement::Below, palette);
    if clicked {
        *active = !*active;
    }
    clicked
}

fn inline_mode_toggle(ui: &mut Ui, mode: &mut SearchMode, palette: &EditorPalette) -> bool {
    let active = *mode != SearchMode::Literal;
    let (glyph, tip) = match *mode {
        SearchMode::Literal => (".*", tr("Use Regular Expression (click cycles Regex / Extended \\n / Literal)")),
        SearchMode::Regex => (".*", tr("Regular Expression Active (click for Extended \\n)")),
        SearchMode::Extended => (r"\n", tr("Extended Escapes (\\n, \\t) Active (click for Literal)")),
    };
    let (rect, resp, ink) = inline_option_chrome(ui, active, tip, palette);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::monospace(11.0), ink);
    let clicked = resp.clicked();
    show_codex_tooltip_placed(ui, &resp, tip, None, TooltipPlacement::Below, palette);
    if clicked {
        *mode = match *mode {
            SearchMode::Literal => SearchMode::Regex,
            SearchMode::Regex => SearchMode::Extended,
            SearchMode::Extended => SearchMode::Literal,
        };
    }
    clicked
}

fn find_icon_button(ui: &mut Ui, glyph: FindGlyph, tooltip: &str, shortcut: Option<&str>, enabled: bool, palette: &EditorPalette) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(26.0, 26.0), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tooltip));
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.hover_bg, Stroke::NONE);
    }
    let ink = if enabled {
        if resp.hovered() { palette.text_normal } else { palette.text_muted }
    } else {
        Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 95)
    };
    paint_find_glyph(ui.painter(), rect.center(), glyph, ink);
    show_codex_tooltip_placed(ui, &resp, tooltip, shortcut, TooltipPlacement::Below, palette);
    resp
}

fn paint_find_glyph(painter: &egui::Painter, c: Pos2, glyph: FindGlyph, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    match glyph {
        FindGlyph::ChevronRight => {
            painter.line_segment([Pos2::new(c.x - 2.0, c.y - 4.0), Pos2::new(c.x + 2.5, c.y)], stroke);
            painter.line_segment([Pos2::new(c.x + 2.5, c.y), Pos2::new(c.x - 2.0, c.y + 4.0)], stroke);
        }
        FindGlyph::ChevronDown => {
            painter.line_segment([Pos2::new(c.x - 4.0, c.y - 2.0), Pos2::new(c.x, c.y + 2.5)], stroke);
            painter.line_segment([Pos2::new(c.x, c.y + 2.5), Pos2::new(c.x + 4.0, c.y - 2.0)], stroke);
        }
        FindGlyph::ArrowUp => {
            painter.line_segment([Pos2::new(c.x, c.y + 5.5), Pos2::new(c.x, c.y - 5.5)], stroke);
            painter.line_segment([Pos2::new(c.x - 4.0, c.y - 1.5), Pos2::new(c.x, c.y - 5.5)], stroke);
            painter.line_segment([Pos2::new(c.x + 4.0, c.y - 1.5), Pos2::new(c.x, c.y - 5.5)], stroke);
        }
        FindGlyph::ArrowDown => {
            painter.line_segment([Pos2::new(c.x, c.y - 5.5), Pos2::new(c.x, c.y + 5.5)], stroke);
            painter.line_segment([Pos2::new(c.x - 4.0, c.y + 1.5), Pos2::new(c.x, c.y + 5.5)], stroke);
            painter.line_segment([Pos2::new(c.x + 4.0, c.y + 1.5), Pos2::new(c.x, c.y + 5.5)], stroke);
        }
        FindGlyph::LineActions => {
            painter.line_segment([Pos2::new(c.x - 5.5, c.y - 4.0), Pos2::new(c.x + 5.5, c.y - 4.0)], stroke);
            painter.line_segment([Pos2::new(c.x - 5.5, c.y), Pos2::new(c.x + 3.0, c.y)], stroke);
            painter.line_segment([Pos2::new(c.x - 5.5, c.y + 4.0), Pos2::new(c.x + 5.5, c.y + 4.0)], stroke);
        }
        FindGlyph::Close => {
            painter.line_segment([Pos2::new(c.x - 4.5, c.y - 4.5), Pos2::new(c.x + 4.5, c.y + 4.5)], stroke);
            painter.line_segment([Pos2::new(c.x + 4.5, c.y - 4.5), Pos2::new(c.x - 4.5, c.y + 4.5)], stroke);
        }
        FindGlyph::ReplaceOne => {
            // Crisp geometric "□ -> ■" single-replacement icon matching ↑ ↓ ≡ × stroke weight.
            let line = Stroke::new(1.35, color);
            let src = Rect::from_min_size(Pos2::new(c.x - 6.5, c.y - 6.0), Vec2::new(5.5, 5.5));
            painter.rect_stroke(src, CornerRadius::same(1), line, StrokeKind::Inside);
            // Smooth right-then-down arrow into the single replaced square.
            let ax = c.x + 3.7;
            painter.line_segment([Pos2::new(c.x + 0.5, c.y - 3.3), Pos2::new(ax, c.y - 3.3)], line);
            painter.line_segment([Pos2::new(ax, c.y - 3.3), Pos2::new(ax, c.y - 0.5)], line);
            painter.line_segment([Pos2::new(ax - 2.0, c.y - 2.3), Pos2::new(ax, c.y - 0.3)], line);
            painter.line_segment([Pos2::new(ax + 2.0, c.y - 2.3), Pos2::new(ax, c.y - 0.3)], line);
            let dst = Rect::from_min_size(Pos2::new(c.x + 1.0, c.y + 1.2), Vec2::new(5.5, 5.5));
            painter.rect_filled(dst, CornerRadius::same(1), color);
        }
        FindGlyph::ReplaceAll => {
            // Crisp geometric "□ -> ■■" multi-replacement icon (1 source -> multiple replaced).
            let line = Stroke::new(1.3, color);
            let src = Rect::from_min_size(Pos2::new(c.x - 6.8, c.y - 6.0), Vec2::new(5.0, 5.0));
            painter.rect_stroke(src, CornerRadius::same(1), line, StrokeKind::Inside);
            // Branching arrow pointing down into two replaced squares.
            let a1 = c.x - 0.4;
            let a2 = c.x + 4.8;
            painter.line_segment([Pos2::new(c.x - 0.6, c.y - 3.5), Pos2::new(a2, c.y - 3.5)], line);
            painter.line_segment([Pos2::new(a1, c.y - 3.5), Pos2::new(a1, c.y - 0.4)], line);
            painter.line_segment([Pos2::new(a1 - 1.7, c.y - 2.0), Pos2::new(a1, c.y - 0.3)], line);
            painter.line_segment([Pos2::new(a1 + 1.7, c.y - 2.0), Pos2::new(a1, c.y - 0.3)], line);
            painter.line_segment([Pos2::new(a2, c.y - 3.5), Pos2::new(a2, c.y - 0.4)], line);
            painter.line_segment([Pos2::new(a2 - 1.7, c.y - 2.0), Pos2::new(a2, c.y - 0.3)], line);
            painter.line_segment([Pos2::new(a2 + 1.7, c.y - 2.0), Pos2::new(a2, c.y - 0.3)], line);
            let dst1 = Rect::from_min_size(Pos2::new(c.x - 2.6, c.y + 1.4), Vec2::new(4.4, 4.8));
            let dst2 = Rect::from_min_size(Pos2::new(c.x + 2.6, c.y + 1.4), Vec2::new(4.4, 4.8));
            painter.rect_filled(dst1, CornerRadius::same(1), color);
            painter.rect_filled(dst2, CornerRadius::same(1), color);
        }
    }
}

/// Renders a clean soft-filled rounded-rectangle toggle button matching TextCraft's `PushButtonLook::Filled`
/// buttons with zero harsh dark border at rest and a soft accent-blue highlight when active.
fn soft_toggle_button(ui: &mut Ui, label: &str, active: &mut bool, tooltip: &str, palette: &EditorPalette) -> bool {
    let font = egui::FontId::proportional(13.5);
    let text_color = if *active { palette.accent_text } else { palette.text_normal };
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font, text_color));
    let width = (galley.size().x + 20.0).max(36.0);
    let height = 26.0;
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::new(width, height), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *active, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let fill = if *active {
        palette.accent_soft
    } else if resp.hovered() {
        palette.hover_bg
    } else if palette.is_dark {
        Color32::from_rgba_unmultiplied(255, 255, 255, 18)
    } else {
        Color32::from_rgb(232, 234, 239)
    };

    let painter = ui.painter();
    let stroke = if *active {
        let edge = Color32::from_rgba_unmultiplied(palette.caret.r(), palette.caret.g(), palette.caret.b(), 140);
        Stroke::new(1.0, edge)
    } else {
        Stroke::NONE
    };
    paint_smooth_rounded_rect(painter, rect, UiRadius::CONTROL, fill, stroke);
    let text_pos = Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
    painter.galley(text_pos, galley, text_color);

    let clicked = resp.clicked();
    show_codex_tooltip(ui, &resp, tooltip, None, palette);
    if clicked {
        *active = !*active;
    }
    clicked
}

/// State for the quick Go-to-Line popup (`Ctrl+G`).
#[derive(Default)]
pub struct GoToLineState {
    /// Whether the Go-to-Line popup is visible.
    pub open: bool,
    /// One-based line number text input.
    pub input: String,
    /// Focus the input field next frame.
    pub focus_input: bool,
}

/// Renders the floating top-center Go-to-Line card and returns a zero-based line index when submitted.
pub fn show_goto_line_overlay(ctx: &egui::Context, state: &mut GoToLineState, max_lines: usize, palette: &EditorPalette) -> Option<usize> {
    if !state.open {
        return None;
    }
    let mut target = None;
    let screen = ctx.content_rect();
    let card_w = 340.0f32.min((screen.width() - 32.0).max(260.0));
    let default_pos = Pos2::new((screen.min.x + (screen.width() - card_w) * 0.5).round(), screen.min.y + 74.0);
    let opaque_bg = Color32::from_rgb(palette.raised_bg.r(), palette.raised_bg.g(), palette.raised_bg.b());

    let modal = Area::new(egui::Id::NULL.with("textcraft_goto_overlay"))
        .order(Order::Tooltip)
        .fade_in(false)
        .movable(true)
        .constrain(true)
        .default_pos(default_pos)
        .show(ctx, |ui| {
            let frame = Frame::NONE
                .fill(opaque_bg)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(CornerRadius::same(8))
                .shadow(Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(120) })
                .inner_margin(Margin::same(10));
            frame.show(ui, |ui| {
                let _ = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                    let max_s = max_lines.to_string();
                    let _ = Text::new(tr_fmt("Line (1..={max})", &[("max", &max_s)])).shade(Shade::Muted).show(ui);
                    let resp = TextField::new("Line number", Bind::bound(&mut state.input)).width_chars(10).keeps_on_escape().show(ui);
                    if state.focus_input {
                        resp.response.request_focus();
                        state.focus_input = false;
                    }
                    let submit = Button::new(tr("Go")).variant(Variant::PRIMARY).show(ui).clicked() || resp.submitted;
                    if submit && let Ok(one_based) = state.input.trim().parse::<usize>() {
                        target = Some(one_based.saturating_sub(1).min(max_lines.saturating_sub(1)));
                        state.open = false;
                    }
                    let close_btn = IconButton::new(IconId::new("close")).label(tr("Close")).show(ui);
                    show_codex_tooltip_placed(ui, &close_btn.response, tr("Close"), Some("Esc"), TooltipPlacement::Below, palette);
                    if close_btn.clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        state.open = false;
                    }
                });
            });
        });
    ctx.move_to_top(modal.response.layer_id);

    target
}

/// State for the docked Find-in-Files bottom panel.
pub struct FindInFilesState {
    /// Whether the panel is open.
    pub open: bool,
    /// Directory root to search.
    pub directory: String,
    /// Query string.
    pub query: String,
    /// Comma/semicolon-separated glob include/exclude filters (e.g. `"*.rs, !target/**"`).
    pub globs: String,
    /// Search matching options (`Aa`, `Word`, `Literal`/`Extended`/`Regex`).
    pub options: SearchOptions,
    /// `true` while a background parallel search thread is running.
    pub searching: bool,
    /// Streamed matches received so far.
    pub matches: Vec<FileMatch>,
    /// Final completion statistics once the latest search finishes.
    pub summary: Option<DirectorySearchSummary>,
    /// Last search error, if any.
    pub error: Option<String>,
}

impl Default for FindInFilesState {
    fn default() -> Self {
        let cwd = std::env::current_dir().map_or_else(|_| ".".to_owned(), |p| p.display().to_string());
        Self {
            open: false,
            directory: cwd,
            query: String::new(),
            globs: String::new(),
            options: SearchOptions::default(),
            searching: false,
            matches: Vec::new(),
            summary: None,
            error: None,
        }
    }
}

/// Events emitted by [`show_find_in_files_panel`].
#[derive(Clone, Debug)]
pub enum FindInFilesEvent {
    /// Open native folder picker for the search directory.
    BrowseDirectory,
    /// Start a background parallel directory search now.
    RunSearch,
    /// Cancel any in-flight background directory search.
    CancelSearch,
    /// Open a matched file and jump to `line_number` (1-based).
    OpenMatch { path: PathBuf, line_number: usize },
}

/// Renders the bottom Find-in-Files panel using `craft-ui` layout and controls.
pub fn show_find_in_files_panel(ui: &mut Ui, state: &mut FindInFilesState) -> Option<FindInFilesEvent> {
    if !state.open {
        return None;
    }
    let mut event = None;

    let _ = Stack::new().fill_width().pad(Pad::Control).gap(Gap::Tight).show(ui, |ui, _| {
        let _ = Row::new().fill_width().gap(Gap::Item).show(ui, |ui, _| {
            let _ = Text::new(tr("Find in Files")).show(ui);
            let _ = TextField::new("Folder", Bind::bound(&mut state.directory)).placeholder(tr("Folder path…")).width_chars(24).show(ui);
            if Button::new(tr("Browse…")).icon(IconId::new("folder")).show(ui).clicked() {
                event = Some(FindInFilesEvent::BrowseDirectory);
            }
            let query_resp =
                TextField::search("Query", Bind::bound(&mut state.query)).placeholder(tr("Search across files…")).width_chars(22).show(ui);
            if state.searching {
                if Button::new(tr("Cancel")).show(ui).clicked() {
                    event = Some(FindInFilesEvent::CancelSearch);
                }
            } else if Button::new(tr("Search")).variant(Variant::PRIMARY).show(ui).clicked() || query_resp.submitted {
                event = Some(FindInFilesEvent::RunSearch);
            }
            let fif_close = IconButton::new(IconId::new("close")).label(tr("Close")).show(ui);
            let close_palette = EditorPalette::resolve_from_ui(ui);
            show_codex_tooltip(ui, &fif_close.response, tr("Close"), None, &close_palette);
            if fif_close.clicked() {
                state.open = false;
                if state.searching {
                    event = Some(FindInFilesEvent::CancelSearch);
                }
            }
        });

        let _ = Row::new().fill_width().gap(Gap::Item).show(ui, |ui, _| {
            let _ = Text::new(tr("Files")).shade(Shade::Muted).show(ui);
            let glob_resp = TextField::new("File Globs", Bind::bound(&mut state.globs)).placeholder("*.rs, !target/**").width_chars(24).show(ui);
            if glob_resp.submitted && !state.searching {
                event = Some(FindInFilesEvent::RunSearch);
            }
            let fif_palette = EditorPalette::resolve_from_ui(ui);
            let _ = soft_toggle_button(ui, "Aa", &mut state.options.case_sensitive, tr("Match Case"), &fif_palette);
            let _ = soft_toggle_button(ui, "ab", &mut state.options.whole_word, tr("Match Whole Word"), &fif_palette);
            let mode_label = match state.options.mode {
                SearchMode::Literal => tr("Literal"),
                SearchMode::Extended => tr(r"Extended (\n)"),
                SearchMode::Regex => tr("Regex"),
            };
            let mode_btn = Button::new(mode_label).show(ui);
            show_codex_tooltip(ui, &mode_btn.response, tr("Cycle Literal / Extended / Regex"), None, &fif_palette);
            if mode_btn.clicked() {
                state.options.mode = match state.options.mode {
                    SearchMode::Literal => SearchMode::Extended,
                    SearchMode::Extended => SearchMode::Regex,
                    SearchMode::Regex => SearchMode::Literal,
                };
            }

            if let Some(err) = &state.error {
                let _ = Text::new(format!("Error: {err}")).tone(Tone::Bad).elide(Elide::End).show(ui);
            } else if state.searching {
                let count = state.matches.len().to_string();
                let _ = Text::new(tr_fmt("Searching… {count} match(es) found", &[("count", &count)])).shade(Shade::Muted).show(ui);
            } else if let Some(summary) = state.summary {
                let suffix = match (summary.truncated, summary.cancelled) {
                    (_, true) => tr(", cancelled"),
                    (true, false) => tr(", truncated"),
                    (false, false) => "",
                };
                let matches = state.matches.len().to_string();
                let files = summary.files_searched.to_string();
                let binary = summary.files_skipped_binary.to_string();
                let large = summary.files_skipped_large.to_string();
                let _ = Text::new(tr_fmt(
                    "{matches} match(es) across {files} file(s) (skipped {binary} binary, {large} large{suffix})",
                    &[("matches", &matches), ("files", &files), ("binary", &binary), ("large", &large), ("suffix", suffix)],
                ))
                .shade(Shade::Muted)
                .elide(Elide::End)
                .show(ui);
            }
        });

        if !state.matches.is_empty() && !ui.is_sizing_pass() {
            ScrollArea::vertical().id_salt("textcraft_fif_results").max_height(150.0).show(ui, |ui| {
                for hit in &state.matches {
                    let label = format!("{}:{}:{}  {}", hit.path.display(), hit.line_number, hit.column, hit.line_text.trim());
                    if Button::new(label).variant(Variant::GHOST).align(HAlign::Start).show(ui).clicked() {
                        event = Some(FindInFilesEvent::OpenMatch { path: hit.path.clone(), line_number: hit.line_number });
                    }
                }
            });
        }
    });

    event
}
