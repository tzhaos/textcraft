//! Centered, movable, modeless Search / Replace / Mark / Compare / Find-in-Files Studio,
//! plus Go-to-Line and Unsaved Close confirmation overlays.

use std::path::PathBuf;

use craft_behavior::IconId;
use craft_theme::Variant;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::text::TextField;
use egui::{
    Align, Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Layout, Margin, Order, Pos2, Rect, ScrollArea, Sense, Shadow,
    Stroke, Ui, Vec2,
};
use textcraft_engine::DocumentId;
use textcraft_search::{DirectorySearchSummary, FileMatch, MatchSpan, SearchMode, SearchOptions};

use crate::display::{hairline_stroke_width, snap_to_pixel};
use crate::dropdown::{DropdownConfig, DropdownEntry, PopupPlacement, RowHighlight, is_dropdown_open, show_dropdown_popup, toggle_dropdown};
use crate::i18n::{tr, tr_fmt};
use crate::palette::{EditorPalette, blend_rgb};
use crate::tooltip::{TooltipPlacement, show_codex_tooltip, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

const STUDIO_WIDTH: f32 = 592.0;
const FIND_HISTORY_MENU_ID: &str = "textcraft_find_query_history";
const REPLACE_HISTORY_MENU_ID: &str = "textcraft_replace_query_history";
const COMPARE_TAB_PICKER_ID: &str = "textcraft_compare_tab_picker";

/// Active mode tab inside the centered movable Search & Compare Studio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchStudioTab {
    /// Incremental Find with multi-cursor selection and match copy.
    #[default]
    Find,
    /// Single, All, Selection, Preserve-Case, and All-Open-Tabs Replace.
    Replace,
    /// Bookmark matching lines, extract to new tab, copy lines, or filter keep/delete.
    Mark,
    /// Launch side-by-side Diff against Disk, Open Tab, Split Panes, or any local file.
    Compare,
    /// Parallel multi-file search across a directory with glob filtering.
    InFiles,
}

impl SearchStudioTab {
    const ALL: &'static [(Self, &'static str)] =
        &[(Self::Find, "Find"), (Self::Replace, "Replace"), (Self::Mark, "Mark"), (Self::Compare, "Compare"), (Self::InFiles, "In Files")];
}

/// Read-only workspace context passed into the Compare tab of the Search Studio.
pub struct SearchCompareContext<'a> {
    /// Active document title.
    pub active_title: &'a str,
    /// Whether the active document is backed by an on-disk file.
    pub active_has_path: bool,
    /// Whether the active document has unsaved modifications.
    pub active_is_dirty: bool,
    /// Other open tabs `(DocumentId, title)` available to compare against.
    pub other_tabs: &'a [(DocumentId, String)],
    /// Whether a multi-pane split layout is currently active.
    pub is_split: bool,
}

/// State for the centered movable Search / Replace / Mark / Compare Studio.
pub struct FindReplaceState {
    /// Whether the floating studio window is open.
    pub open: bool,
    /// Active tab inside the studio.
    pub active_tab: SearchStudioTab,
    /// Kept in sync with `active_tab == SearchStudioTab::Replace` for existing callers.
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
    /// Recent search queries recalled via Up/Down or history dropdown (newest first, max 20).
    pub history: Vec<String>,
    /// Recent replacement strings (newest first, max 20).
    pub replace_history: Vec<String>,
    /// Current navigation index into `history`.
    pub history_cursor: Option<usize>,
    /// Restrict Find & Replace strictly to `selection_scope` byte range when enabled.
    pub in_selection: bool,
    /// Active byte range `(start_byte, end_byte)` when `in_selection` is enabled.
    pub selection_scope: Option<(usize, usize)>,
    /// Wrap around from end-of-file to start-of-file when stepping through matches.
    pub wrap_around: bool,
    /// Match original casing pattern (`lower` / `Title` / `UPPER`) when replacing.
    pub preserve_case: bool,
    /// Prefix extracted lines with 1-based line numbers in the Mark tab.
    pub extract_include_line_numbers: bool,
    /// Selected open tab target in the Compare tab.
    pub compare_target_tab: Option<DocumentId>,
}

impl Default for FindReplaceState {
    fn default() -> Self {
        Self {
            open: false,
            active_tab: SearchStudioTab::Find,
            show_replace: false,
            query: String::new(),
            replacement: String::new(),
            options: SearchOptions::default(),
            matches: Vec::new(),
            truncated: false,
            active_match: None,
            error: None,
            focus_query: false,
            history: Vec::new(),
            replace_history: Vec::new(),
            history_cursor: None,
            in_selection: false,
            selection_scope: None,
            wrap_around: true,
            preserve_case: false,
            extract_include_line_numbers: true,
            compare_target_tab: None,
        }
    }
}

impl FindReplaceState {
    /// Opens the studio on a specific tab and requests query focus.
    pub fn open_tab(&mut self, tab: SearchStudioTab) {
        self.open = true;
        self.active_tab = tab;
        self.show_replace = tab == SearchStudioTab::Replace;
        self.focus_query = matches!(tab, SearchStudioTab::Find | SearchStudioTab::Replace | SearchStudioTab::Mark | SearchStudioTab::InFiles);
    }

    /// Pushes the active non-empty query to the front of `history` (deduplicated, max 20).
    pub fn record_history(&mut self) {
        let q = self.query.trim();
        if !q.is_empty() {
            let owned = self.query.clone();
            self.history.retain(|h| h != &owned);
            self.history.insert(0, owned);
            self.history.truncate(20);
            self.history_cursor = None;
        }
        if !self.replacement.is_empty() {
            let rep = self.replacement.clone();
            self.replace_history.retain(|h| h != &rep);
            self.replace_history.insert(0, rep);
            self.replace_history.truncate(20);
        }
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
    let scrim_layer = egui::LayerId::new(Order::Foreground, Id::NULL.with("textcraft_unsaved_scrim"));
    ctx.layer_painter(scrim_layer).rect_filled(screen, 0.0, Color32::from_black_alpha(if palette.is_dark { 130 } else { 64 }));

    let card_w = 400.0f32.min((screen.width() - 32.0).max(280.0));
    let shadow_alpha = if palette.is_dark { 160 } else { 52 };
    let area = Area::new(Id::NULL.with("textcraft_unsaved_close_dialog"))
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

/// Events emitted by the centered movable Search / Replace / Mark / Compare Studio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindReplaceEvent {
    /// Query or options changed; recompute matches.
    Recompute,
    /// Jump to next match.
    Next,
    /// Jump to previous match.
    Prev,
    /// Convert all matches in the active document into multi-cursors (`Alt+Enter`).
    SelectAllMatches,
    /// Copy all matched spans (newline-separated) to clipboard.
    CopyAllMatches,
    /// Replace the currently selected match.
    ReplaceOne,
    /// Replace every match in the document (or selection).
    ReplaceAll,
    /// Replace every match across all open writable documents.
    ReplaceAllInOpenTabs,
    /// Bookmark every line matching the current query.
    BookmarkAll,
    /// Clear all bookmarks in the active document.
    ClearBookmarks,
    /// Extract all matching lines into a new tab.
    ExtractLines,
    /// Copy all matching lines to clipboard.
    CopyMatchingLines,
    /// Keep only matching lines in the active document (undoable).
    FilterKeepMatching,
    /// Delete all matching lines in the active document (undoable).
    FilterDeleteMatching,
    /// Compare active document with its saved on-disk version.
    CompareWithDisk,
    /// Compare active document with another open tab.
    CompareWithTab(DocumentId),
    /// Compare visible split panes.
    CompareSplitPanes,
    /// Open native file picker to compare active document against any file on disk.
    CompareWithFileDialog,
    /// Forward a multi-file search event from the `In Files` tab.
    InFiles(FindInFilesEvent),
    /// Close the studio overlay.
    Close,
}

/// Renders the centered, draggable, modeless Search / Replace / Mark / Compare / In-Files Studio.
pub fn show_find_replace_overlay(
    ctx: &egui::Context,
    state: &mut FindReplaceState,
    fif: &mut FindInFilesState,
    compare: &SearchCompareContext<'_>,
    read_only: bool,
    palette: &EditorPalette,
) -> Option<FindReplaceEvent> {
    if !state.open {
        return None;
    }
    let mut event = None;
    let screen = ctx.content_rect();
    let card_w = STUDIO_WIDTH.min((screen.width() - 32.0).max(380.0));
    let default_pos =
        Pos2::new((screen.min.x + (screen.width() - card_w) * 0.5).round(), (screen.min.y + (screen.height() * 0.14).clamp(64.0, 136.0)).round());
    let shadow_alpha = if palette.is_dark { 150 } else { 44 };

    let modal = Area::new(Id::NULL.with("textcraft_search_studio"))
        .order(Order::Tooltip)
        .fade_in(false)
        .movable(true)
        .constrain(true)
        .default_pos(default_pos)
        .show(ctx, |ui| {
            let frame = Frame::NONE
                .fill(palette.card_bg)
                .stroke(Stroke::new(1.0, palette.card_border))
                .corner_radius(CornerRadius::same(UiRadius::CARD as u8))
                .shadow(Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(shadow_alpha) })
                .inner_margin(Margin::same(0));
            frame.show(ui, |ui| {
                ui.set_width(card_w);

                if render_studio_header(ui, state, fif, palette) {
                    event = Some(FindReplaceEvent::Close);
                }

                Frame::NONE.inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
                    ui.set_width(card_w - 28.0);
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 8.0);

                    match state.active_tab {
                        SearchStudioTab::Find => {
                            if let Some(ev) = render_query_and_options(ui, state, false, palette) {
                                event = Some(ev);
                            }
                            if let Some(ev) = render_find_footer(ui, state, palette) {
                                event = Some(ev);
                            }
                        }
                        SearchStudioTab::Replace => {
                            if let Some(ev) = render_query_and_options(ui, state, true, palette) {
                                event = Some(ev);
                            }
                            if let Some(ev) = render_replace_footer(ui, state, read_only, palette) {
                                event = Some(ev);
                            }
                        }
                        SearchStudioTab::Mark => {
                            if let Some(ev) = render_query_and_options(ui, state, false, palette) {
                                event = Some(ev);
                            }
                            if let Some(ev) = render_mark_footer(ui, state, read_only, palette) {
                                event = Some(ev);
                            }
                        }
                        SearchStudioTab::Compare => {
                            if let Some(ev) = render_compare_tab(ui, state, compare, palette) {
                                event = Some(ev);
                            }
                        }
                        SearchStudioTab::InFiles => {
                            if let Some(ev) = render_in_files_tab(ui, fif, state.focus_query, palette) {
                                event = Some(FindReplaceEvent::InFiles(ev));
                            }
                            state.focus_query = false;
                        }
                    }
                });
            });
        });
    ctx.move_to_top(modal.response.layer_id);

    if ui_escape_pressed(ctx) {
        event = Some(FindReplaceEvent::Close);
    }

    event
}

fn ui_escape_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(Key::Escape))
}

fn render_studio_header(ui: &mut Ui, state: &mut FindReplaceState, fif: &FindInFilesState, palette: &EditorPalette) -> bool {
    let mut close_clicked = false;
    let ppp = ui.ctx().pixels_per_point();
    let header_bg = if palette.is_dark { blend_rgb(palette.card_bg, Color32::WHITE, 0.03) } else { Color32::from_rgb(248, 249, 252) };

    Frame::NONE
        .fill(header_bg)
        .corner_radius(CornerRadius { nw: UiRadius::CARD as u8, ne: UiRadius::CARD as u8, sw: 0, se: 0 })
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // Subtle 6-dot drag grip cue on left.
                let (grip_rect, _) = ui.allocate_exact_size(Vec2::new(12.0, 24.0), Sense::hover());
                paint_drag_grip(ui.painter(), grip_rect.center(), palette.text_muted);

                for &(tab, label) in SearchStudioTab::ALL {
                    let active = state.active_tab == tab;
                    if paint_studio_tab(ui, tab, tr(label), active, palette) {
                        state.active_tab = tab;
                        state.show_replace = tab == SearchStudioTab::Replace;
                        state.focus_query = true;
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if paint_icon_close_btn(ui, palette) {
                        close_clicked = true;
                    }
                    if matches!(state.active_tab, SearchStudioTab::Find | SearchStudioTab::Replace | SearchStudioTab::Mark) {
                        render_match_pill(ui, state, palette);
                    } else if state.active_tab == SearchStudioTab::InFiles && !fif.matches.is_empty() {
                        let label = format!("{}", fif.matches.len());
                        render_status_chip(ui, &label, palette.accent_soft, palette.accent_text);
                    }
                });
            });
        });

    let sep_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 1.0));
    let y = snap_to_pixel(sep_rect.min.y, ppp);
    ui.painter()
        .line_segment([Pos2::new(sep_rect.min.x, y), Pos2::new(sep_rect.max.x, y)], Stroke::new(hairline_stroke_width(ppp), palette.card_divider));
    ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    close_clicked
}

fn paint_drag_grip(painter: &egui::Painter, center: Pos2, color: Color32) {
    let dot_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 120);
    for row in [-4.0f32, 0.0, 4.0] {
        for col in [-2.0f32, 2.0] {
            painter.circle_filled(Pos2::new(center.x + col, center.y + row), 1.1, dot_col);
        }
    }
}

fn paint_studio_tab(ui: &mut Ui, tab: SearchStudioTab, label: &str, active: bool, palette: &EditorPalette) -> bool {
    let fg = if active { palette.accent_on_solid } else { palette.text_muted };
    let font = FontId::proportional(12.5);
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font, fg));
    let size = Vec2::new((galley.size().x + 20.0).max(52.0), 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if active {
        palette.accent_solid
    } else if resp.hovered() {
        palette.hover_bg
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, fill, Stroke::NONE);
    }
    let final_fg = if active {
        palette.accent_on_solid
    } else if resp.hovered() {
        palette.text_normal
    } else {
        palette.text_muted
    };
    let draw_galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), FontId::proportional(12.5), final_fg));
    ui.painter().galley(rect.center() - draw_galley.size() * 0.5, draw_galley, final_fg);
    let _ = tab;
    resp.clicked()
}

fn render_match_pill(ui: &mut Ui, state: &FindReplaceState, palette: &EditorPalette) {
    let (text, bg, fg, tip) = match (&state.error, state.matches.len(), state.active_match) {
        (Some(err), _, _) => (tr("Invalid").to_owned(), palette.diff_del_bg, palette.diff_del_fg, Some(err.as_str())),
        (None, 0, _) if state.query.is_empty() => return,
        (None, 0, _) => (tr("No results").to_owned(), palette.control_fill, palette.text_muted, None),
        (None, total, Some(idx)) => {
            let suffix = if state.truncated { "+" } else { "" };
            (format!("{} / {total}{suffix}", idx + 1), palette.accent_soft, palette.accent_text, None)
        }
        (None, total, None) => {
            let suffix = if state.truncated { "+" } else { "" };
            (format!("{total}{suffix}"), palette.accent_soft, palette.accent_text, None)
        }
    };
    let resp = render_status_chip(ui, &text, bg, fg);
    if let Some(err) = tip {
        show_codex_tooltip(ui, &resp, err, None, palette);
    }
}

fn render_status_chip(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) -> egui::Response {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), UiType::proportional(UiType::CHIP), fg));
    let size = Vec2::new((galley.size().x + 14.0).max(28.0), 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, bg, Stroke::NONE);
    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, fg);
    resp
}

fn render_query_and_options(ui: &mut Ui, state: &mut FindReplaceState, show_replace: bool, palette: &EditorPalette) -> Option<FindReplaceEvent> {
    let mut event = None;
    let total_w = ui.available_width();

    // Row 1: Find input + history dropdown + Aa / ab toggles.
    if let Some(ev) = render_find_input_row(ui, state, total_w, palette) {
        event = Some(ev);
    }

    // Row 2 (Replace tab only): Replace input + history dropdown.
    if show_replace && render_replace_input_row(ui, state, total_w, palette) {
        event = Some(FindReplaceEvent::ReplaceOne);
    }

    // Row 3: Search mode segmented selector + scope/wrap/preserve-case chips.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        if render_search_mode_segment(ui, &mut state.options.mode, palette) {
            event = Some(FindReplaceEvent::Recompute);
        }
        if render_option_chip(ui, "Aa", &mut state.options.case_sensitive, Some(tr("Match Case")), palette) {
            event = Some(FindReplaceEvent::Recompute);
        }
        if render_option_chip(ui, "ab", &mut state.options.whole_word, Some(tr("Match Whole Word")), palette) {
            event = Some(FindReplaceEvent::Recompute);
        }
        if render_option_chip(ui, tr("In Selection"), &mut state.in_selection, None, palette) {
            event = Some(FindReplaceEvent::Recompute);
        }
        let _ = render_option_chip(ui, tr("Wrap"), &mut state.wrap_around, None, palette);
        if show_replace {
            let _ = render_option_chip(ui, tr("Preserve Case"), &mut state.preserve_case, None, palette);
        }
    });

    event
}

fn render_find_input_row(ui: &mut Ui, state: &mut FindReplaceState, width: f32, palette: &EditorPalette) -> Option<FindReplaceEvent> {
    let mut event = None;
    let box_bg = if palette.is_dark { palette.editor_bg } else { Color32::WHITE };
    let edit_id = ui.make_persistent_id("textcraft_studio_find_edit");
    let has_focus = ui.ctx().memory(|m| m.has_focus(edit_id));
    let border = if state.error.is_some() {
        palette.diff_del_fg
    } else if has_focus {
        palette.accent_solid
    } else {
        palette.control_border
    };

    Frame::NONE
        .fill(box_bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_width(width - 16.0);
            ui.set_height(26.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let history_w = if state.history.is_empty() { 0.0 } else { 24.0 };
                let text_w = (ui.available_width() - history_w).max(120.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.query)
                        .id(edit_id)
                        .hint_text(tr("Find what…"))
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
                        let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
                        state.record_history();
                        event = Some(if alt {
                            FindReplaceEvent::SelectAllMatches
                        } else if shift {
                            FindReplaceEvent::Prev
                        } else {
                            FindReplaceEvent::Next
                        });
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

                if !state.history.is_empty() {
                    let hist_btn = paint_history_chevron(ui, tr("Recent Searches"), palette);
                    if hist_btn.clicked() {
                        toggle_dropdown(ui.ctx(), FIND_HISTORY_MENU_ID);
                    }
                    if is_dropdown_open(ui.ctx(), FIND_HISTORY_MENU_ID) {
                        let entries: Vec<DropdownEntry<String>> = state
                            .history
                            .iter()
                            .map(|h| DropdownEntry::Item { label: h.clone(), value: h.clone(), checked: *h == state.query })
                            .collect();
                        let cfg = DropdownConfig {
                            id_salt: FIND_HISTORY_MENU_ID,
                            anchor_rect: hist_btn.rect,
                            placement: PopupPlacement::Below,
                            highlight: RowHighlight::Soft,
                            min_width: 240.0,
                            searchable: false,
                            search_placeholder: "",
                        };
                        if let Some(picked) = show_dropdown_popup(ui.ctx(), &cfg, &entries, palette) {
                            state.query = picked;
                            state.history_cursor = None;
                            event = Some(FindReplaceEvent::Recompute);
                        }
                    }
                }
            });
        });
    event
}

fn render_replace_input_row(ui: &mut Ui, state: &mut FindReplaceState, width: f32, palette: &EditorPalette) -> bool {
    let mut submitted = false;
    let box_bg = if palette.is_dark { palette.editor_bg } else { Color32::WHITE };
    let edit_id = ui.make_persistent_id("textcraft_studio_replace_edit");
    let has_focus = ui.ctx().memory(|m| m.has_focus(edit_id));
    let border = if has_focus { palette.accent_solid } else { palette.control_border };

    Frame::NONE
        .fill(box_bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_width(width - 16.0);
            ui.set_height(26.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let history_w = if state.replace_history.is_empty() { 0.0 } else { 24.0 };
                let text_w = (ui.available_width() - history_w).max(120.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.replacement)
                        .id(edit_id)
                        .hint_text(tr("Replace with…"))
                        .frame(Frame::NONE)
                        .desired_width(text_w)
                        .font(FontId::proportional(13.5)),
                );
                ui.ctx().accesskit_node_builder(resp.id, |node| {
                    node.set_label(tr("Replace"));
                });
                if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submitted = true;
                }

                if !state.replace_history.is_empty() {
                    let hist_btn = paint_history_chevron(ui, tr("Recent Replacements"), palette);
                    if hist_btn.clicked() {
                        toggle_dropdown(ui.ctx(), REPLACE_HISTORY_MENU_ID);
                    }
                    if is_dropdown_open(ui.ctx(), REPLACE_HISTORY_MENU_ID) {
                        let entries: Vec<DropdownEntry<String>> = state
                            .replace_history
                            .iter()
                            .map(|h| DropdownEntry::Item { label: h.clone(), value: h.clone(), checked: *h == state.replacement })
                            .collect();
                        let cfg = DropdownConfig {
                            id_salt: REPLACE_HISTORY_MENU_ID,
                            anchor_rect: hist_btn.rect,
                            placement: PopupPlacement::Below,
                            highlight: RowHighlight::Soft,
                            min_width: 240.0,
                            searchable: false,
                            search_placeholder: "",
                        };
                        if let Some(picked) = show_dropdown_popup(ui.ctx(), &cfg, &entries, palette) {
                            state.replacement = picked;
                        }
                    }
                }
            });
        });
    submitted
}

fn render_search_mode_segment(ui: &mut Ui, mode: &mut SearchMode, palette: &EditorPalette) -> bool {
    let mut changed = false;
    let items = [(SearchMode::Literal, tr("Normal")), (SearchMode::Extended, tr(r"Extended (\n)")), (SearchMode::Regex, tr("Regex"))];
    Frame::NONE
        .fill(palette.control_fill)
        .stroke(Stroke::new(1.0, palette.control_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (candidate, label) in items {
                    let active = *mode == candidate;
                    let fg = if active { palette.accent_on_solid } else { palette.text_muted };
                    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), FontId::proportional(11.8), fg));
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 14.0, 21.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, active, label));
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if active {
                        paint_smooth_rounded_rect(ui.painter(), rect, 4.5, palette.accent_solid, Stroke::NONE);
                    } else if resp.hovered() {
                        paint_smooth_rounded_rect(ui.painter(), rect, 4.5, palette.control_hover_fill, Stroke::NONE);
                    }
                    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, fg);
                    if resp.clicked() && !active {
                        *mode = candidate;
                        changed = true;
                    }
                }
            });
        });
    changed
}

fn render_option_chip(ui: &mut Ui, label: &str, active: &mut bool, tooltip: Option<&str>, palette: &EditorPalette) -> bool {
    let fg = if *active { palette.accent_text } else { palette.text_muted };
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), FontId::proportional(12.0), fg));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new((galley.size().x + 14.0).max(28.0), 25.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *active, tooltip.unwrap_or(label)));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let (fill, stroke) = if *active {
        let edge = Color32::from_rgba_unmultiplied(palette.accent_solid.r(), palette.accent_solid.g(), palette.accent_solid.b(), 145);
        (palette.accent_soft, Stroke::new(1.0, edge))
    } else if resp.hovered() {
        (palette.control_hover_fill, Stroke::new(1.0, palette.control_border))
    } else {
        (palette.control_fill, Stroke::new(1.0, palette.control_border))
    };
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, fill, stroke);
    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, fg);
    if let Some(tip) = tooltip {
        show_codex_tooltip_placed(ui, &resp, tip, None, TooltipPlacement::Below, palette);
    }
    if resp.clicked() {
        *active = !*active;
        return true;
    }
    false
}

fn render_find_footer(ui: &mut Ui, state: &FindReplaceState, palette: &EditorPalette) -> Option<FindReplaceEvent> {
    let mut event = None;
    let has_matches = !state.matches.is_empty();
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if paint_action_btn(ui, tr("Select All Cursors"), false, has_matches, palette) {
            event = Some(FindReplaceEvent::SelectAllMatches);
        }
        if paint_action_btn(ui, tr("Copy Matches"), false, has_matches, palette) {
            event = Some(FindReplaceEvent::CopyAllMatches);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if paint_action_btn(ui, tr("Next"), true, has_matches, palette) {
                event = Some(FindReplaceEvent::Next);
            }
            if paint_action_btn(ui, tr("Previous"), false, has_matches, palette) {
                event = Some(FindReplaceEvent::Prev);
            }
        });
    });
    event
}

fn render_replace_footer(ui: &mut Ui, state: &FindReplaceState, read_only: bool, palette: &EditorPalette) -> Option<FindReplaceEvent> {
    let mut event = None;
    let can_replace = !read_only && !state.query.is_empty();
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if paint_action_btn(ui, tr("Replace in All Tabs"), false, !state.query.is_empty(), palette) {
            event = Some(FindReplaceEvent::ReplaceAllInOpenTabs);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if paint_action_btn(ui, tr("Replace"), true, can_replace, palette) {
                event = Some(FindReplaceEvent::ReplaceOne);
            }
            if paint_action_btn(ui, tr("Replace All"), false, can_replace, palette) {
                event = Some(FindReplaceEvent::ReplaceAll);
            }
        });
    });
    event
}

fn render_mark_footer(ui: &mut Ui, state: &mut FindReplaceState, read_only: bool, palette: &EditorPalette) -> Option<FindReplaceEvent> {
    let mut event = None;
    let has_query = !state.query.is_empty();
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        if paint_action_btn(ui, tr("Bookmark Matching Lines"), true, has_query, palette) {
            event = Some(FindReplaceEvent::BookmarkAll);
        }
        if paint_action_btn(ui, tr("Clear Bookmarks"), false, true, palette) {
            event = Some(FindReplaceEvent::ClearBookmarks);
        }
        let _ = render_option_chip(ui, tr("Include Line Numbers"), &mut state.extract_include_line_numbers, None, palette);
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        if paint_action_btn(ui, tr("Extract to New Tab"), false, has_query, palette) {
            event = Some(FindReplaceEvent::ExtractLines);
        }
        if paint_action_btn(ui, tr("Copy Matching Lines"), false, has_query, palette) {
            event = Some(FindReplaceEvent::CopyMatchingLines);
        }
        if paint_action_btn(ui, tr("Keep Matching Lines"), false, has_query && !read_only, palette) {
            event = Some(FindReplaceEvent::FilterKeepMatching);
        }
        if paint_action_btn(ui, tr("Delete Matching Lines"), false, has_query && !read_only, palette) {
            event = Some(FindReplaceEvent::FilterDeleteMatching);
        }
    });
    event
}

fn render_compare_tab(
    ui: &mut Ui,
    state: &mut FindReplaceState,
    compare: &SearchCompareContext<'_>,
    palette: &EditorPalette,
) -> Option<FindReplaceEvent> {
    let mut event = None;

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(tr("Active Document")).size(12.2).color(palette.text_muted));
        render_status_chip(ui, compare.active_title, palette.accent_soft, palette.accent_text);
        if compare.active_is_dirty {
            render_status_chip(ui, tr("Modified"), palette.warn_bg, palette.warn_fg);
        }
    });

    // Option 1: Compare with Disk + Split Panes + File Picker.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
        if paint_action_btn(ui, tr("Compare with Disk"), compare.active_is_dirty && compare.active_has_path, compare.active_has_path, palette) {
            event = Some(FindReplaceEvent::CompareWithDisk);
        }
        if paint_action_btn(ui, tr("Compare Split Panes"), false, compare.is_split, palette) {
            event = Some(FindReplaceEvent::CompareSplitPanes);
        }
        if paint_action_btn(ui, tr("Compare with File…"), !compare.active_has_path, true, palette) {
            event = Some(FindReplaceEvent::CompareWithFileDialog);
        }
    });

    // Option 2: Compare with any other open tab.
    if !compare.other_tabs.is_empty() {
        let selected_id =
            state.compare_target_tab.filter(|id| compare.other_tabs.iter().any(|(tid, _)| tid == id)).unwrap_or(compare.other_tabs[0].0);
        state.compare_target_tab = Some(selected_id);
        let selected_title = compare.other_tabs.iter().find(|(tid, _)| *tid == selected_id).map_or("", |(_, t)| t.as_str());

        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(egui::RichText::new(tr("Compare with Open Tab")).size(12.5).color(palette.text_muted));
            let picker_resp = paint_picker_trigger(ui, selected_title, 220.0, palette);
            if picker_resp.clicked() {
                toggle_dropdown(ui.ctx(), COMPARE_TAB_PICKER_ID);
            }
            if is_dropdown_open(ui.ctx(), COMPARE_TAB_PICKER_ID) {
                let entries: Vec<DropdownEntry<DocumentId>> = compare
                    .other_tabs
                    .iter()
                    .map(|(id, title)| DropdownEntry::Item { label: title.clone(), value: *id, checked: *id == selected_id })
                    .collect();
                let cfg = DropdownConfig {
                    id_salt: COMPARE_TAB_PICKER_ID,
                    anchor_rect: picker_resp.rect,
                    placement: PopupPlacement::Below,
                    highlight: RowHighlight::Accent,
                    min_width: 220.0,
                    searchable: false,
                    search_placeholder: "",
                };
                if let Some(picked) = show_dropdown_popup(ui.ctx(), &cfg, &entries, palette) {
                    state.compare_target_tab = Some(picked);
                }
            }
            if paint_action_btn(ui, tr("Compare"), true, true, palette) {
                event = Some(FindReplaceEvent::CompareWithTab(selected_id));
            }
        });
    } else {
        ui.label(egui::RichText::new(tr("Open a second tab to compare open documents side by side.")).size(12.2).color(palette.text_muted));
    }

    event
}

fn render_in_files_tab(ui: &mut Ui, state: &mut FindInFilesState, focus_query: bool, palette: &EditorPalette) -> Option<FindInFilesEvent> {
    let mut event = None;
    let total_w = ui.available_width();

    // Query row.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let query_w = (total_w - 86.0).max(160.0);
        let box_bg = if palette.is_dark { palette.editor_bg } else { Color32::WHITE };
        let q_id = ui.make_persistent_id("textcraft_studio_fif_query");
        let focused = ui.ctx().memory(|m| m.has_focus(q_id));
        let border = if focused { palette.accent_solid } else { palette.control_border };
        Frame::NONE
            .fill(box_bg)
            .stroke(Stroke::new(1.0, border))
            .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.set_width(query_w - 16.0);
                ui.set_height(24.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.query)
                        .id(q_id)
                        .hint_text(tr("Search across files…"))
                        .frame(Frame::NONE)
                        .desired_width(ui.available_width())
                        .font(FontId::proportional(13.0)),
                );
                if focus_query {
                    resp.request_focus();
                }
                if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !state.searching {
                    event = Some(FindInFilesEvent::RunSearch);
                }
            });
        if state.searching {
            if paint_action_btn(ui, tr("Cancel"), false, true, palette) {
                event = Some(FindInFilesEvent::CancelSearch);
            }
        } else if paint_action_btn(ui, tr("Search"), true, !state.query.trim().is_empty(), palette) {
            event = Some(FindInFilesEvent::RunSearch);
        }
    });

    // Directory + Glob row.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let box_bg = if palette.is_dark { palette.editor_bg } else { Color32::WHITE };
        let dir_w = (total_w * 0.52 - 74.0).max(120.0);
        Frame::NONE
            .fill(box_bg)
            .stroke(Stroke::new(1.0, palette.control_border))
            .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.set_width(dir_w);
                ui.set_height(22.0);
                ui.add(
                    egui::TextEdit::singleline(&mut state.directory)
                        .hint_text(tr("Folder path…"))
                        .frame(Frame::NONE)
                        .desired_width(ui.available_width())
                        .font(FontId::proportional(12.2)),
                );
            });
        if paint_action_btn(ui, tr("Browse…"), false, true, palette) {
            event = Some(FindInFilesEvent::BrowseDirectory);
        }
        let glob_w = (ui.available_width() - 16.0).max(90.0);
        Frame::NONE
            .fill(box_bg)
            .stroke(Stroke::new(1.0, palette.control_border))
            .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.set_width(glob_w);
                ui.set_height(22.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.globs)
                        .hint_text("*.rs, !target/**")
                        .frame(Frame::NONE)
                        .desired_width(ui.available_width())
                        .font(FontId::proportional(12.2)),
                );
                if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !state.searching {
                    event = Some(FindInFilesEvent::RunSearch);
                }
            });
    });

    // Options + Summary row.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        let _ = render_search_mode_segment(ui, &mut state.options.mode, palette);
        let _ = render_option_chip(ui, "Aa", &mut state.options.case_sensitive, Some(tr("Match Case")), palette);
        let _ = render_option_chip(ui, "ab", &mut state.options.whole_word, Some(tr("Match Whole Word")), palette);
    });

    if let Some(err) = &state.error {
        ui.label(egui::RichText::new(err).size(12.0).color(palette.diff_del_fg));
    } else if state.searching {
        let count = state.matches.len().to_string();
        ui.label(egui::RichText::new(tr_fmt("Searching… {count} match(es) found", &[("count", &count)])).size(12.0).color(palette.text_muted));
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
        let summary_text = tr_fmt(
            "{matches} match(es) across {files} file(s) (skipped {binary} binary, {large} large{suffix})",
            &[("matches", &matches), ("files", &files), ("binary", &binary), ("large", &large), ("suffix", suffix)],
        );
        ui.label(egui::RichText::new(summary_text).size(11.8).color(palette.text_muted));
    }

    if !state.matches.is_empty() && !ui.is_sizing_pass() {
        ScrollArea::vertical().id_salt("textcraft_studio_fif_results").max_height(180.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (idx, hit) in state.matches.iter().enumerate() {
                let label = format!("{}:{}  {}", hit.path.display(), hit.line_number, hit.line_text.trim());
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
                }
                let clip = ui.painter().with_clip_rect(rect.shrink2(Vec2::new(6.0, 0.0)));
                clip.text(Pos2::new(rect.min.x + 8.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::monospace(11.8), palette.text_normal);
                let _ = idx;
                if resp.clicked() {
                    event = Some(FindInFilesEvent::OpenMatch { path: hit.path.clone(), line_number: hit.line_number });
                }
            }
        });
    }

    event
}

fn paint_history_chevron(ui: &mut Ui, tooltip: &str, palette: &EditorPalette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.hover_bg, Stroke::NONE);
    }
    let c = rect.center();
    let stroke = Stroke::new(1.3, if resp.hovered() { palette.text_normal } else { palette.text_muted });
    ui.painter().line_segment([Pos2::new(c.x - 3.5, c.y - 1.5), Pos2::new(c.x, c.y + 2.0)], stroke);
    ui.painter().line_segment([Pos2::new(c.x, c.y + 2.0), Pos2::new(c.x + 3.5, c.y - 1.5)], stroke);
    show_codex_tooltip_placed(ui, &resp, tooltip, None, TooltipPlacement::Below, palette);
    resp
}

fn paint_icon_close_btn(ui: &mut Ui, palette: &EditorPalette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Close")));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.hover_bg, Stroke::NONE);
    }
    let c = rect.center();
    let ink = if resp.hovered() { palette.text_normal } else { palette.text_muted };
    let stroke = Stroke::new(1.4, ink);
    ui.painter().line_segment([Pos2::new(c.x - 4.2, c.y - 4.2), Pos2::new(c.x + 4.2, c.y + 4.2)], stroke);
    ui.painter().line_segment([Pos2::new(c.x + 4.2, c.y - 4.2), Pos2::new(c.x - 4.2, c.y + 4.2)], stroke);
    show_codex_tooltip_placed(ui, &resp, tr("Close"), Some("Esc"), TooltipPlacement::Below, palette);
    resp.clicked()
}

fn paint_picker_trigger(ui: &mut Ui, label: &str, width: f32, palette: &EditorPalette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() { palette.control_hover_fill } else { palette.control_fill };
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, fill, Stroke::new(1.0, palette.control_border));
    let clip = ui.painter().with_clip_rect(Rect::from_min_max(Pos2::new(rect.min.x + 8.0, rect.min.y), Pos2::new(rect.max.x - 24.0, rect.max.y)));
    clip.text(Pos2::new(rect.min.x + 10.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(12.5), palette.text_normal);
    let cx = rect.max.x - 13.0;
    let cy = rect.center().y;
    let stroke = Stroke::new(1.3, palette.text_muted);
    ui.painter().line_segment([Pos2::new(cx - 3.5, cy - 1.5), Pos2::new(cx, cy + 2.0)], stroke);
    ui.painter().line_segment([Pos2::new(cx, cy + 2.0), Pos2::new(cx + 3.5, cy - 1.5)], stroke);
    resp
}

fn paint_action_btn(ui: &mut Ui, label: &str, primary: bool, enabled: bool, palette: &EditorPalette) -> bool {
    let fg = if !enabled {
        Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 110)
    } else if primary {
        palette.accent_on_solid
    } else {
        palette.text_normal
    };
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), FontId::proportional(12.5), fg));
    let size = Vec2::new((galley.size().x + 20.0).max(58.0), 28.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let (fill, stroke) = if !enabled {
        (palette.control_fill, Stroke::new(1.0, palette.card_divider))
    } else if primary {
        let base = if resp.hovered() { blend_rgb(palette.accent_solid, palette.accent_on_solid, 0.12) } else { palette.accent_solid };
        (base, Stroke::NONE)
    } else if resp.hovered() {
        (palette.control_hover_fill, Stroke::new(1.0, palette.control_border))
    } else {
        (palette.control_fill, Stroke::new(1.0, palette.control_border))
    };
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, fill, stroke);
    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, fg);
    enabled && resp.clicked()
}

/// Adapts `replacement` to mirror the casing pattern of `matched` (`UPPER`, `Title`, or `lower`).
#[must_use]
pub fn apply_preserve_case(matched: &str, replacement: &str) -> String {
    let mut letters = matched.chars().filter(|c| c.is_alphabetic());
    let Some(first) = letters.next() else {
        return replacement.to_owned();
    };
    let rest: Vec<char> = letters.collect();
    if first.is_uppercase() && !rest.is_empty() && rest.iter().all(|c| c.is_uppercase()) {
        return replacement.to_uppercase();
    }
    if first.is_uppercase() && rest.iter().all(|c| c.is_lowercase()) {
        let mut chars = replacement.chars();
        return match chars.next() {
            Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str().to_lowercase()),
            None => String::new(),
        };
    }
    if first.is_lowercase() && rest.iter().all(|c| c.is_lowercase()) {
        return replacement.to_lowercase();
    }
    replacement.to_owned()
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

    let modal = Area::new(Id::NULL.with("textcraft_goto_overlay"))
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

/// State for multi-file directory search (hosted inside the Search Studio `In Files` tab).
pub struct FindInFilesState {
    /// Kept for compatibility; mirrors opening the Search Studio on [`SearchStudioTab::InFiles`].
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

/// Events emitted by the `In Files` tab of the Search Studio.
#[derive(Clone, Debug, PartialEq, Eq)]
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

#[cfg(test)]
mod tests {
    use super::apply_preserve_case;

    #[test]
    fn preserve_case_adapts_upper_title_and_lower() {
        assert_eq!(apply_preserve_case("FOO", "bar"), "BAR");
        assert_eq!(apply_preserve_case("Foo", "bar"), "Bar");
        assert_eq!(apply_preserve_case("foo", "Bar"), "bar");
        assert_eq!(apply_preserve_case("fOo", "BaR"), "BaR");
    }
}
