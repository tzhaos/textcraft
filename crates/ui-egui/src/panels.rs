//! Find/Replace bar, Go-to-Line bar and Find-in-Files bottom panel for TextCraft.

use std::path::PathBuf;

use egui::{Key, ScrollArea, TextEdit, Ui};
use textcraft_search::{DirectorySearchReport, MatchSpan, SearchMode, SearchOptions};

/// State for the inline Find & Replace bar.
#[derive(Default)]
pub struct FindReplaceState {
    /// Whether the Find bar is visible.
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
    /// Index of the focused match inside `matches`.
    pub active_match: Option<usize>,
    /// Last pattern compile error, if any.
    pub error: Option<String>,
    /// Request keyboard focus on the query field next frame.
    pub focus_query: bool,
}

/// Events emitted by [`show_find_replace_bar`].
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
    /// Close the bar.
    Close,
}

/// Renders the inline Find & Replace bar.
pub fn show_find_replace_bar(ui: &mut Ui, state: &mut FindReplaceState, read_only: bool) -> Option<FindReplaceEvent> {
    if !state.open {
        return None;
    }
    let mut event = None;

    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label("Find:");
            let resp = ui.add(TextEdit::singleline(&mut state.query).desired_width(240.0).hint_text("Search..."));
            if state.focus_query {
                resp.request_focus();
                state.focus_query = false;
            }
            if resp.changed() {
                event = Some(FindReplaceEvent::Recompute);
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                event = Some(if ui.input(|i| i.modifiers.shift) { FindReplaceEvent::Prev } else { FindReplaceEvent::Next });
            }

            if ui.selectable_label(state.options.case_sensitive, "Aa").on_hover_text("Match case").clicked() {
                state.options.case_sensitive = !state.options.case_sensitive;
                event = Some(FindReplaceEvent::Recompute);
            }
            if ui.selectable_label(state.options.whole_word, "Word").on_hover_text("Whole word").clicked() {
                state.options.whole_word = !state.options.whole_word;
                event = Some(FindReplaceEvent::Recompute);
            }
            let mode_label = match state.options.mode {
                SearchMode::Literal => "Literal",
                SearchMode::Extended => r"Extended (\n)",
                SearchMode::Regex => "Regex",
            };
            if ui.button(mode_label).on_hover_text("Cycle Literal / Extended / Regex").clicked() {
                state.options.mode = match state.options.mode {
                    SearchMode::Literal => SearchMode::Extended,
                    SearchMode::Extended => SearchMode::Regex,
                    SearchMode::Regex => SearchMode::Literal,
                };
                event = Some(FindReplaceEvent::Recompute);
            }

            if ui.button("Prev").clicked() {
                event = Some(FindReplaceEvent::Prev);
            }
            if ui.button("Next").clicked() {
                event = Some(FindReplaceEvent::Next);
            }
            if ui.selectable_label(state.show_replace, "Replace").clicked() {
                state.show_replace = !state.show_replace;
            }

            let counter = match (&state.error, state.matches.len(), state.active_match) {
                (Some(err), _, _) => format!("Error: {err}"),
                (None, 0, _) if state.query.is_empty() => String::new(),
                (None, 0, _) => "0 matches".to_owned(),
                (None, total, Some(idx)) => format!("{} / {total}", idx + 1),
                (None, total, None) => format!("{total} matches"),
            };
            if !counter.is_empty() {
                ui.label(counter);
            }

            if ui.button("×").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                event = Some(FindReplaceEvent::Close);
            }
        });

        if state.show_replace {
            ui.horizontal(|ui| {
                ui.label("Replace:");
                ui.add(TextEdit::singleline(&mut state.replacement).desired_width(240.0).hint_text("Replacement..."));
                if ui.add_enabled(!read_only, egui::Button::new("Replace")).clicked() {
                    event = Some(FindReplaceEvent::ReplaceOne);
                }
                if ui.add_enabled(!read_only, egui::Button::new("Replace All")).clicked() {
                    event = Some(FindReplaceEvent::ReplaceAll);
                }
            });
        }
    });

    ui.separator();
    event
}

/// State for the quick Go-to-Line bar (`Ctrl+G`).
#[derive(Default)]
pub struct GoToLineState {
    /// Whether the Go-to-Line bar is visible.
    pub open: bool,
    /// One-based line number text input.
    pub input: String,
    /// Focus the input field next frame.
    pub focus_input: bool,
}

/// Renders the inline Go-to-Line bar and returns a zero-based line index when submitted.
pub fn show_goto_line_bar(ui: &mut Ui, state: &mut GoToLineState, max_lines: usize) -> Option<usize> {
    if !state.open {
        return None;
    }
    let mut target = None;
    ui.horizontal(|ui| {
        ui.label(format!("Go to line (1..={max_lines}):"));
        let resp = ui.add(TextEdit::singleline(&mut state.input).desired_width(120.0));
        if state.focus_input {
            resp.request_focus();
            state.focus_input = false;
        }
        let submit = ui.button("Go").clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
        if submit && let Ok(one_based) = state.input.trim().parse::<usize>() {
            target = Some(one_based.saturating_sub(1).min(max_lines.saturating_sub(1)));
            state.open = false;
        }
        if ui.button("×").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            state.open = false;
        }
    });
    ui.separator();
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
    /// Last directory search report, if any.
    pub report: Option<DirectorySearchReport>,
    /// Last search error, if any.
    pub error: Option<String>,
}

impl Default for FindInFilesState {
    fn default() -> Self {
        let cwd = std::env::current_dir().map_or_else(|_| ".".to_owned(), |p| p.display().to_string());
        Self { open: false, directory: cwd, query: String::new(), report: None, error: None }
    }
}

/// Events emitted by [`show_find_in_files_panel`].
#[derive(Clone, Debug)]
pub enum FindInFilesEvent {
    /// Open native folder picker for the search directory.
    BrowseDirectory,
    /// Execute directory search now.
    RunSearch,
    /// Open a matched file and jump to `line_number` (1-based).
    OpenMatch { path: PathBuf, line_number: usize },
}

/// Renders the bottom Find-in-Files panel.
pub fn show_find_in_files_panel(ui: &mut Ui, state: &mut FindInFilesState) -> Option<FindInFilesEvent> {
    if !state.open {
        return None;
    }
    let mut event = None;

    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("Find in Files");
        ui.label("Folder:");
        ui.add(TextEdit::singleline(&mut state.directory).desired_width(240.0));
        if ui.button("Browse…").clicked() {
            event = Some(FindInFilesEvent::BrowseDirectory);
        }
        ui.label("Query:");
        let q = ui.add(TextEdit::singleline(&mut state.query).desired_width(200.0));
        if ui.button("Search").clicked() || (q.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
            event = Some(FindInFilesEvent::RunSearch);
        }
        if ui.button("×").clicked() {
            state.open = false;
        }
    });

    if let Some(err) = &state.error {
        ui.label(format!("Error: {err}"));
    } else if let Some(report) = &state.report {
        ui.label(format!(
            "{} match(es) across {} file(s) (skipped {} binary, {} large{})",
            report.matches.len(),
            report.files_searched,
            report.files_skipped_binary,
            report.files_skipped_large,
            if report.truncated { ", truncated" } else { "" }
        ));
        ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
            for hit in &report.matches {
                let label = format!("{}:{}:{}  {}", hit.path.display(), hit.line_number, hit.column, hit.line_text.trim());
                if ui.selectable_label(false, label).clicked() {
                    event = Some(FindInFilesEvent::OpenMatch { path: hit.path.clone(), line_number: hit.line_number });
                }
            }
        });
    }

    event
}
