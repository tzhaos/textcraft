//! Non-destructive Live Line Filter strip (`Ctrl+Alt+F`) for logs and structured text.
//!
//! Projects only matching (or inverted non-matching) lines through [`crate::editor_view::EditorFrame::visible_line_filter`]
//! without mutating a single byte of the underlying document buffer.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::text::TextField;
use egui::{Align, Color32, CornerRadius, Key, Layout, RichText, Sense, Stroke, Ui, Vec2};
use textcraft_buffer::TextBuffer;
use textcraft_engine::DocumentId;
use textcraft_search::{SearchMode, SearchOptions, compile_pattern};

use crate::i18n::{tr, tr_fmt};
use crate::palette::EditorPalette;
use crate::ui_kit::UiRadius;

/// Persistent per-workbench state for the non-destructive Live Line Filter bar.
#[derive(Default)]
pub struct LiveFilterState {
    /// Whether the live filter bar is open.
    pub open: bool,
    /// Current filter pattern entered by the user.
    pub query: String,
    /// Case-sensitive matching flag.
    pub case_sensitive: bool,
    /// Regex matching flag.
    pub regex: bool,
    /// When `true`, shows lines that do NOT match `query`.
    pub invert: bool,
    /// Request focus on the filter input next frame.
    pub focus_input: bool,
    cached_key: Option<FilterCacheKey>,
    matching_lines: Vec<usize>,
    error: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
struct FilterCacheKey {
    doc_id: DocumentId,
    revision: u64,
    query: String,
    case_sensitive: bool,
    regex: bool,
    invert: bool,
}

/// User action emitted by the live line filter bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveFilterEvent {
    /// Copy the currently filtered lines into a new document tab.
    ExtractToNewTab,
    /// Close and clear the live line filter.
    Close,
}

impl LiveFilterState {
    /// Opens the filter bar and focuses its input box.
    pub fn open_fresh(&mut self) {
        self.open = true;
        self.focus_input = true;
    }

    /// Returns the active filtered line indices if the filter bar is open and has a non-empty valid query.
    #[must_use]
    pub fn active_lines_for(&self, doc_id: DocumentId) -> Option<&[usize]> {
        if !self.open || self.query.is_empty() || self.error.is_some() {
            return None;
        }
        let key = self.cached_key.as_ref()?;
        (key.doc_id == doc_id).then_some(self.matching_lines.as_slice())
    }

    /// Recomputes matching line indices on demand when document revision or filter parameters change.
    pub fn sync_for_document(&mut self, doc_id: DocumentId, buffer: &TextBuffer) {
        if !self.open || self.query.is_empty() {
            self.matching_lines.clear();
            self.error = None;
            self.cached_key = None;
            return;
        }
        let key = FilterCacheKey {
            doc_id,
            revision: buffer.revision(),
            query: self.query.clone(),
            case_sensitive: self.case_sensitive,
            regex: self.regex,
            invert: self.invert,
        };
        if self.cached_key.as_ref() == Some(&key) {
            return;
        }
        let opts = SearchOptions {
            mode: if self.regex { SearchMode::Regex } else { SearchMode::Literal },
            case_sensitive: self.case_sensitive,
            whole_word: false,
        };
        match compile_pattern(&self.query, &opts) {
            Ok(compiled) => {
                let total = buffer.len_lines();
                let mut matches = Vec::new();
                for line_idx in 0..total {
                    if let Some(clean) = buffer.line_without_eol(line_idx) {
                        let hit = compiled.is_match(&clean);
                        if hit != self.invert {
                            matches.push(line_idx);
                        }
                    }
                }
                self.matching_lines = matches;
                self.error = None;
                self.cached_key = Some(key);
            }
            Err(err) => {
                self.matching_lines.clear();
                self.error = Some(err.to_string());
                self.cached_key = Some(key);
            }
        }
    }

    /// Returns [`SearchOptions`] matching the filter bar's current mode toggles.
    #[must_use]
    pub const fn search_options(&self) -> SearchOptions {
        SearchOptions {
            mode: if self.regex { SearchMode::Regex } else { SearchMode::Literal },
            case_sensitive: self.case_sensitive,
            whole_word: false,
        }
    }
}

/// Renders the compact top Live Line Filter strip above the editor workspace.
pub fn show_live_filter_bar(ui: &mut Ui, state: &mut LiveFilterState, total_lines: usize, palette: &EditorPalette) -> Option<LiveFilterEvent> {
    if !state.open {
        return None;
    }
    let mut event = None;

    if ui.ctx().input(|i| i.key_pressed(Key::Escape)) {
        state.open = false;
        return Some(LiveFilterEvent::Close);
    }

    let bar_h = 34.0;
    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), bar_h), Sense::hover());
    ui.painter().rect_filled(bar_rect, 0.0, palette.chrome_bg);
    ui.painter().line_segment(
        [egui::pos2(bar_rect.min.x, bar_rect.max.y), egui::pos2(bar_rect.max.x, bar_rect.max.y)],
        Stroke::new(1.0, palette.gutter_divider),
    );
    let inner_rect = bar_rect.shrink2(Vec2::new(10.0, 4.0));

    ui.scope_builder(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(tr("Live Filter")).size(12.0).strong().color(palette.accent_text));

            let input = TextField::search("Live Line Filter", Bind::bound(&mut state.query))
                .placeholder(tr("Filter visible lines…"))
                .width_chars(32)
                .keeps_on_escape()
                .show(ui);
            if state.focus_input {
                input.response.request_focus();
                state.focus_input = false;
            }

            if filter_toggle_chip(ui, "Aa", state.case_sensitive, palette) {
                state.case_sensitive = !state.case_sensitive;
            }
            if filter_toggle_chip(ui, ".*", state.regex, palette) {
                state.regex = !state.regex;
            }
            if filter_toggle_chip(ui, tr("Invert"), state.invert, palette) {
                state.invert = !state.invert;
            }

            if let Some(err) = &state.error {
                ui.label(RichText::new(err).size(11.5).color(palette.diff_del_fg));
            } else if !state.query.is_empty() {
                let matched_s = state.matching_lines.len().to_string();
                let total_s = total_lines.to_string();
                let counter = tr_fmt("{matched} / {total} lines", &[("matched", &matched_s), ("total", &total_s)]);
                ui.label(RichText::new(counter).size(11.5).color(palette.text_muted));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("×").size(14.0).color(palette.text_muted))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(22.0, 22.0)),
                    )
                    .clicked()
                {
                    state.open = false;
                    event = Some(LiveFilterEvent::Close);
                }

                if !state.query.is_empty() && state.error.is_none() && !state.invert && filter_action_chip(ui, tr("Extract to Tab"), palette) {
                    event = Some(LiveFilterEvent::ExtractToNewTab);
                }
            });
        });
    });

    event
}

fn filter_toggle_chip(ui: &mut Ui, label: &str, active: bool, palette: &EditorPalette) -> bool {
    let fill = if active { palette.accent_soft } else { palette.control_fill };
    let stroke = if active { palette.accent_solid } else { palette.control_border };
    let ink = if active { palette.accent_text } else { palette.text_normal };
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(ink))
            .fill(fill)
            .stroke(Stroke::new(1.0, stroke))
            .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
            .min_size(Vec2::new(28.0, 22.0)),
    )
    .clicked()
}

fn filter_action_chip(ui: &mut Ui, label: &str, palette: &EditorPalette) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(palette.text_normal))
            .fill(palette.control_fill)
            .stroke(Stroke::new(1.0, palette.control_border))
            .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
            .min_size(Vec2::new(0.0, 22.0)),
    )
    .clicked()
}

#[cfg(test)]
mod tests {
    use textcraft_buffer::TextBuffer;
    use textcraft_engine::DocumentId;

    use super::LiveFilterState;

    #[test]
    fn computes_literal_regex_and_inverted_line_filters_without_mutating_buffer() {
        let buf = TextBuffer::from_text("INFO start\nWARN slow\nERROR fail\nINFO done");
        let doc_id = DocumentId(1);
        let mut st = LiveFilterState::default();
        st.open_fresh();
        st.query = "ERROR".to_owned();
        st.sync_for_document(doc_id, &buf);
        assert_eq!(st.active_lines_for(doc_id), Some(&[2][..]));

        st.invert = true;
        st.sync_for_document(doc_id, &buf);
        assert_eq!(st.active_lines_for(doc_id), Some(&[0, 1, 3][..]));

        st.invert = false;
        st.regex = true;
        st.query = r"^(WARN|ERROR)".to_owned();
        st.sync_for_document(doc_id, &buf);
        assert_eq!(st.active_lines_for(doc_id), Some(&[1, 2][..]));
        assert_eq!(buf.len_lines(), 4);
    }
}
