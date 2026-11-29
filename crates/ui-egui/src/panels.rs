//! Floating VS Code-style Find/Replace & Go-to-Line overlays and docked Find-in-Files bottom panel
//! built on authentic `craft-ui` components.

use std::path::PathBuf;

use craft_behavior::IconId;
use craft_theme::{Variant, variant::Tone};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Bind, Gap, Pad, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Divider, Elide, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::HAlign;
use craft_ui::text::TextField;
use egui::{Area, Color32, CornerRadius, Frame, Key, Margin, Order, Pos2, ScrollArea, Shadow, Stroke, Ui};
use textcraft_search::{DirectorySearchSummary, FileMatch, MatchSpan, SearchMode, SearchOptions};

use crate::palette::EditorPalette;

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

/// Renders the VS Code-style floating, draggable Find & Replace card anchored to the top-right
/// of the editor viewport (zero layout shift on the editor canvas).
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
    let card_w = 510.0f32.min((screen.width() - 32.0).max(320.0));
    let default_pos = Pos2::new((screen.max.x - card_w - 24.0).max(screen.min.x + 12.0), screen.min.y + 74.0);
    let opaque_bg = Color32::from_rgb(palette.raised_bg.r(), palette.raised_bg.g(), palette.raised_bg.b());

    let modal = Area::new(egui::Id::NULL.with("textcraft_find_overlay"))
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
                ui.set_width(card_w - 20.0);
                let _ = Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                    let _ = Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                        let query_resp = TextField::search("Find", Bind::bound(&mut state.query))
                            .placeholder("Search…")
                            .width_chars(24)
                            .keeps_on_escape()
                            .show(ui);
                        if state.focus_query {
                            query_resp.response.request_focus();
                            state.focus_query = false;
                        }
                        if !query_resp.events.is_empty() {
                            event = Some(FindReplaceEvent::Recompute);
                        }
                        if query_resp.submitted {
                            let shift = ui.input(|i| i.modifiers.shift);
                            event = Some(if shift { FindReplaceEvent::Prev } else { FindReplaceEvent::Next });
                        }

                        if Button::new("Prev").variant(Variant::GHOST).tooltip("Previous Match (Shift+Enter)").show(ui).clicked() {
                            event = Some(FindReplaceEvent::Prev);
                        }
                        if Button::new("Next").variant(Variant::GHOST).tooltip("Next Match (Enter)").show(ui).clicked() {
                            event = Some(FindReplaceEvent::Next);
                        }
                        if soft_toggle_button(ui, "Replace", &mut state.show_replace, "Show Replace controls", palette) {
                            // Toggled Replace row visibility.
                        }

                        if IconButton::new(IconId::new("close")).label("Close Find").tooltip("Close (Esc)").show(ui).clicked()
                            || ui.input(|i| i.key_pressed(Key::Escape))
                        {
                            event = Some(FindReplaceEvent::Close);
                        }
                    });

                    let _ = Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                        if soft_toggle_button(ui, "Aa", &mut state.options.case_sensitive, "Match case", palette) {
                            event = Some(FindReplaceEvent::Recompute);
                        }
                        if soft_toggle_button(ui, "Word", &mut state.options.whole_word, "Match whole word", palette) {
                            event = Some(FindReplaceEvent::Recompute);
                        }
                        let mode_label = match state.options.mode {
                            SearchMode::Literal => "Literal",
                            SearchMode::Extended => r"Ext (\n)",
                            SearchMode::Regex => "Regex",
                        };
                        if Button::new(mode_label).tooltip("Cycle Literal / Extended / Regex").show(ui).clicked() {
                            state.options.mode = match state.options.mode {
                                SearchMode::Literal => SearchMode::Extended,
                                SearchMode::Extended => SearchMode::Regex,
                                SearchMode::Regex => SearchMode::Literal,
                            };
                            event = Some(FindReplaceEvent::Recompute);
                        }

                        let _ = Divider::vertical().show(ui);
                        let has_query = !state.query.is_empty();
                        if Button::new("Mark All")
                            .variant(Variant::GHOST)
                            .enabled(has_query)
                            .tooltip("Bookmark all matching lines")
                            .show(ui)
                            .clicked()
                        {
                            event = Some(FindReplaceEvent::BookmarkAll);
                        }
                        if Button::new("Extract")
                            .variant(Variant::GHOST)
                            .enabled(has_query)
                            .tooltip("Extract matching lines into a new tab")
                            .show(ui)
                            .clicked()
                        {
                            event = Some(FindReplaceEvent::ExtractLines);
                        }
                        if Button::new("Filter")
                            .variant(Variant::GHOST)
                            .enabled(has_query && !read_only)
                            .tooltip("Keep only matching lines (undoable with Ctrl+Z)")
                            .show(ui)
                            .clicked()
                        {
                            event = Some(FindReplaceEvent::FilterKeepMatching);
                        }

                        match (&state.error, state.matches.len(), state.active_match) {
                            (Some(err), _, _) => {
                                let _ = Text::new(format!("Error: {err}")).tone(Tone::Bad).elide(Elide::End).show(ui);
                            }
                            (None, 0, _) if state.query.is_empty() => {}
                            (None, 0, _) => {
                                let _ = Text::new("0").shade(Shade::Muted).show(ui);
                            }
                            (None, total, Some(idx)) => {
                                let suffix = if state.truncated { "+" } else { "" };
                                let _ = Text::new(format!("{}/{total}{suffix}", idx + 1)).shade(Shade::Muted).show(ui);
                            }
                            (None, total, None) => {
                                let suffix = if state.truncated { "+" } else { "" };
                                let _ = Text::new(format!("{total}{suffix}")).shade(Shade::Muted).show(ui);
                            }
                        }
                    });

                    if state.show_replace {
                        let _ = Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                            let _ =
                                TextField::new("Replace", Bind::bound(&mut state.replacement)).placeholder("Replace with…").width_chars(24).show(ui);
                            if Button::new("Replace").enabled(!read_only).show(ui).clicked() {
                                event = Some(FindReplaceEvent::ReplaceOne);
                            }
                            if Button::new("Replace All").enabled(!read_only).show(ui).clicked() {
                                event = Some(FindReplaceEvent::ReplaceAll);
                            }
                        });
                    }
                });
            });
        });
    ctx.move_to_top(modal.response.layer_id);

    event
}

/// Renders a clean soft-filled rounded-rectangle toggle button matching TextCraft's `PushButtonLook::Filled`
/// buttons with zero harsh dark border at rest and a soft accent-blue highlight when active.
fn soft_toggle_button(ui: &mut Ui, label: &str, active: &mut bool, tooltip: &str, palette: &EditorPalette) -> bool {
    let font = egui::FontId::proportional(13.0);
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
    painter.rect_filled(rect, CornerRadius::same(8), fill);
    if *active {
        let edge = Color32::from_rgba_unmultiplied(palette.caret.r(), palette.caret.g(), palette.caret.b(), 140);
        painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    }
    let text_pos = Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
    painter.galley(text_pos, galley, text_color);

    let clicked = resp.clicked();
    let _ = resp.on_hover_text(tooltip);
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
                    let _ = Text::new(format!("Line (1..={max_lines})")).shade(Shade::Muted).show(ui);
                    let resp = TextField::new("Line number", Bind::bound(&mut state.input)).width_chars(10).keeps_on_escape().show(ui);
                    if state.focus_input {
                        resp.response.request_focus();
                        state.focus_input = false;
                    }
                    let submit = Button::new("Go").variant(Variant::PRIMARY).show(ui).clicked() || resp.submitted;
                    if submit && let Ok(one_based) = state.input.trim().parse::<usize>() {
                        target = Some(one_based.saturating_sub(1).min(max_lines.saturating_sub(1)));
                        state.open = false;
                    }
                    if IconButton::new(IconId::new("close")).label("Close Go to Line").tooltip("Close (Esc)").show(ui).clicked()
                        || ui.input(|i| i.key_pressed(Key::Escape))
                    {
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
            let _ = Text::new("Find in Files").show(ui);
            let _ = TextField::new("Folder", Bind::bound(&mut state.directory)).placeholder("Folder path…").width_chars(24).show(ui);
            if Button::new("Browse…").icon(IconId::new("folder")).show(ui).clicked() {
                event = Some(FindInFilesEvent::BrowseDirectory);
            }
            let query_resp = TextField::search("Query", Bind::bound(&mut state.query)).placeholder("Search across files…").width_chars(22).show(ui);
            if state.searching {
                if Button::new("Cancel").show(ui).clicked() {
                    event = Some(FindInFilesEvent::CancelSearch);
                }
            } else if Button::new("Search").variant(Variant::PRIMARY).show(ui).clicked() || query_resp.submitted {
                event = Some(FindInFilesEvent::RunSearch);
            }
            if IconButton::new(IconId::new("close")).label("Close Find in Files").tooltip("Close").show(ui).clicked() {
                state.open = false;
                if state.searching {
                    event = Some(FindInFilesEvent::CancelSearch);
                }
            }
        });

        let _ = Row::new().fill_width().gap(Gap::Item).show(ui, |ui, _| {
            let _ = Text::new("Files").shade(Shade::Muted).show(ui);
            let glob_resp = TextField::new("File Globs", Bind::bound(&mut state.globs)).placeholder("*.rs, !target/**").width_chars(24).show(ui);
            if glob_resp.submitted && !state.searching {
                event = Some(FindInFilesEvent::RunSearch);
            }
            let fif_palette = EditorPalette::resolve_from_ui(ui);
            let _ = soft_toggle_button(ui, "Aa", &mut state.options.case_sensitive, "Match case", &fif_palette);
            let _ = soft_toggle_button(ui, "Word", &mut state.options.whole_word, "Match whole word", &fif_palette);
            let mode_label = match state.options.mode {
                SearchMode::Literal => "Literal",
                SearchMode::Extended => r"Extended (\n)",
                SearchMode::Regex => "Regex",
            };
            if Button::new(mode_label).tooltip("Cycle Literal / Extended / Regex").show(ui).clicked() {
                state.options.mode = match state.options.mode {
                    SearchMode::Literal => SearchMode::Extended,
                    SearchMode::Extended => SearchMode::Regex,
                    SearchMode::Regex => SearchMode::Literal,
                };
            }

            if let Some(err) = &state.error {
                let _ = Text::new(format!("Error: {err}")).tone(Tone::Bad).elide(Elide::End).show(ui);
            } else if state.searching {
                let _ = Text::new(format!("Searching… {} match(es) found", state.matches.len())).shade(Shade::Muted).show(ui);
            } else if let Some(summary) = state.summary {
                let suffix = match (summary.truncated, summary.cancelled) {
                    (_, true) => ", cancelled",
                    (true, false) => ", truncated",
                    (false, false) => "",
                };
                let _ = Text::new(format!(
                    "{} match(es) across {} file(s) (skipped {} binary, {} large{suffix})",
                    state.matches.len(),
                    summary.files_searched,
                    summary.files_skipped_binary,
                    summary.files_skipped_large,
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
