//! Unified Fuzzy Quick Switcher (`Ctrl+P`) across MRU open tabs, recent files, and sibling files
//! in the active document's directory — fast file switching without a permanent IDE sidebar tree.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use craft_ui::contract::{Bind, Show as _};
use craft_ui::text::TextField;
use egui::{Align2, Area, CornerRadius, FontId, Frame, Key, Margin, Order, Pos2, ScrollArea, Sense, Shadow, Stroke, Vec2};
use textcraft_engine::{Document, DocumentId};

use crate::command_palette::FuzzyScorer;
use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

const MAX_SIBLING_FILES: usize = 120;

/// Persistent UI state for the Quick Switcher modal (`Ctrl+P`).
#[derive(Default)]
pub struct QuickSwitcherState {
    /// Whether the Quick Switcher modal is currently open.
    pub open: bool,
    /// Current fuzzy filter query.
    pub query: String,
    /// Highlighted row index inside the filtered candidates.
    pub selected: usize,
    /// Request keyboard focus on the query input next frame.
    pub focus_input: bool,
    /// Cached sibling directory entries gathered when opened (avoids per-frame `read_dir`).
    sibling_files: Vec<PathBuf>,
}

impl QuickSwitcherState {
    /// Opens the Quick Switcher freshly and snapshots text-friendly sibling files next to `active_path`.
    pub fn open_fresh(&mut self, active_path: Option<&Path>) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
        self.focus_input = true;
        self.sibling_files = active_path.and_then(Path::parent).map(scan_sibling_files).unwrap_or_default();
    }
}

/// Source group badge shown on each Quick Switcher candidate row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchItemKind {
    OpenTab { dirty: bool },
    RecentFile,
    SiblingFile,
}

/// Target action emitted when the user picks a Quick Switcher item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickSwitchAction {
    /// Activate an already open document tab.
    SelectTab(DocumentId),
    /// Open a recent or sibling file path from disk.
    OpenPath(PathBuf),
}

struct CandidateRow {
    title: String,
    subtitle: String,
    kind: SwitchItemKind,
    action: QuickSwitchAction,
    priority: i32,
}

fn scan_sibling_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_file() && !is_likely_binary_extension(&path) {
            files.push(path);
            if files.len() >= MAX_SIBLING_FILES {
                break;
            }
        }
    }
    files.sort();
    files
}

fn is_likely_binary_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "dll"
            | "pdb"
            | "msi"
            | "zip"
            | "7z"
            | "gz"
            | "tar"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "ico"
            | "webp"
            | "pdf"
            | "mp4"
            | "mp3"
            | "wav"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "o"
            | "obj"
            | "lib"
            | "a"
            | "rlib"
            | "rmeta"
    )
}

fn display_parent(path: &Path) -> String {
    path.parent().map(|p| p.display().to_string()).unwrap_or_default()
}

fn build_candidates(
    documents: &[Document],
    mru_order: &[DocumentId],
    recent_files: &[PathBuf],
    siblings: &[PathBuf],
    query: &str,
) -> Vec<CandidateRow> {
    let mut open_paths: HashSet<PathBuf> = HashSet::new();
    let mut rows = Vec::new();

    // 1. Open tabs sorted by MRU order (most recently used first, active second when switching fast).
    let mut ordered_docs: Vec<&Document> = Vec::with_capacity(documents.len());
    for &id in mru_order {
        if let Some(doc) = documents.iter().find(|d| d.id == id) {
            ordered_docs.push(doc);
        }
    }
    for doc in documents {
        if !ordered_docs.iter().any(|d| d.id == doc.id) {
            ordered_docs.push(doc);
        }
    }
    for (rank, doc) in ordered_docs.into_iter().enumerate() {
        if let Some(p) = &doc.path {
            open_paths.insert(p.clone());
        }
        rows.push(CandidateRow {
            title: doc.title.clone(),
            subtitle: doc.path.as_deref().map(display_parent).unwrap_or_default(),
            kind: SwitchItemKind::OpenTab { dirty: doc.is_dirty() },
            action: QuickSwitchAction::SelectTab(doc.id),
            priority: 200 - (rank as i32).min(100),
        });
    }

    // 2. Recent files not already open.
    for (rank, path) in recent_files.iter().enumerate() {
        if open_paths.contains(path) {
            continue;
        }
        open_paths.insert(path.clone());
        let title = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
        if title.is_empty() {
            continue;
        }
        rows.push(CandidateRow {
            title,
            subtitle: display_parent(path),
            kind: SwitchItemKind::RecentFile,
            action: QuickSwitchAction::OpenPath(path.clone()),
            priority: 100 - (rank as i32).min(80),
        });
    }

    // 3. Sibling files in the active document's parent folder.
    for path in siblings {
        if open_paths.contains(path) {
            continue;
        }
        let title = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
        if title.is_empty() {
            continue;
        }
        rows.push(CandidateRow {
            title,
            subtitle: display_parent(path),
            kind: SwitchItemKind::SiblingFile,
            action: QuickSwitchAction::OpenPath(path.clone()),
            priority: 10,
        });
    }

    let trimmed = query.trim();
    if trimmed.is_empty() {
        return rows;
    }

    let mut scorer = FuzzyScorer::new(trimmed);
    let mut scored: Vec<(i32, usize, CandidateRow)> = rows
        .into_iter()
        .enumerate()
        .filter_map(|(idx, row)| {
            let title_score = scorer.score(&row.title).map(|s| s + 40);
            let full_score = scorer.score(&format!("{} {}", row.title, row.subtitle));
            let best = match (title_score, full_score) {
                (Some(a), Some(b)) => a.max(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => return None,
            };
            Some((best + row.priority / 4, idx, row))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, r)| r).collect()
}

/// Renders the centered Quick Switcher (`Ctrl+P`) overlay and returns any selected action.
pub fn show_quick_switcher(
    ctx: &egui::Context,
    state: &mut QuickSwitcherState,
    documents: &[Document],
    mru_order: &[DocumentId],
    recent_files: &[PathBuf],
    palette: &EditorPalette,
) -> Option<QuickSwitchAction> {
    if !state.open {
        return None;
    }
    let candidates = build_candidates(documents, mru_order, recent_files, &state.sibling_files, &state.query);
    if candidates.is_empty() {
        state.selected = 0;
    } else if state.selected >= candidates.len() {
        state.selected = candidates.len() - 1;
    }

    let (esc, enter, up, down) =
        ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter), i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
    if esc {
        state.open = false;
        return None;
    }
    if up && !candidates.is_empty() {
        state.selected = if state.selected == 0 { candidates.len() - 1 } else { state.selected - 1 };
    }
    if down && !candidates.is_empty() {
        state.selected = (state.selected + 1) % candidates.len();
    }
    if enter && let Some(row) = candidates.get(state.selected) {
        let chosen = row.action.clone();
        state.open = false;
        return Some(chosen);
    }

    let mut chosen: Option<QuickSwitchAction> = None;
    let screen = ctx.content_rect();
    let width = 560.0_f32.min((screen.width() - 32.0).max(320.0));
    let mut should_close = false;

    let area_resp = Area::new(egui::Id::NULL.with("textcraft_quick_switcher"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 56.0))
        .show(ctx, |ui| {
            let shadow =
                Shadow { offset: [0, 8], blur: 24, spread: 0, color: egui::Color32::from_black_alpha(if palette.is_dark { 145 } else { 42 }) };
            Frame::NONE
                .fill(palette.card_bg)
                .stroke(Stroke::new(1.0, palette.card_border))
                .corner_radius(CornerRadius::same(UiRadius::CARD as u8))
                .shadow(shadow)
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(width);
                    let prev_query = state.query.clone();
                    let field_resp = TextField::search("Quick Switcher", Bind::bound(&mut state.query))
                        .placeholder(tr("Switch open tab, recent file, or sibling file…"))
                        .width_chars(56)
                        .keeps_on_escape()
                        .show(ui);
                    if state.focus_input {
                        field_resp.response.request_focus();
                        state.focus_input = false;
                    }
                    if state.query != prev_query {
                        state.selected = 0;
                    }
                    ui.add_space(6.0);

                    ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                        if candidates.is_empty() {
                            ui.label(egui::RichText::new(tr("No matching files or tabs.")).size(12.5).color(palette.text_muted));
                            return;
                        }
                        for (idx, row) in candidates.iter().enumerate() {
                            let is_selected = idx == state.selected;
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
                            if is_selected || resp.hovered() {
                                let fill = if is_selected { palette.accent_soft } else { palette.card_row_hover_bg };
                                paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, fill, Stroke::NONE);
                            }
                            let inner = rect.shrink2(Vec2::new(10.0, 0.0));
                            let mid_y = rect.center().y;

                            let (badge_text, badge_color) = match row.kind {
                                SwitchItemKind::OpenTab { dirty: true } => (tr("Open •"), palette.accent_text),
                                SwitchItemKind::OpenTab { dirty: false } => (tr("Open"), palette.accent_text),
                                SwitchItemKind::RecentFile => (tr("Recent"), palette.text_muted),
                                SwitchItemKind::SiblingFile => (tr("Folder"), palette.text_muted),
                            };
                            ui.painter().text(
                                Pos2::new(inner.max.x, mid_y),
                                Align2::RIGHT_CENTER,
                                badge_text,
                                UiType::proportional(11.0),
                                badge_color,
                            );

                            let title_color = if is_selected { palette.accent_text } else { palette.text_normal };
                            let title_galley = ui.fonts_mut(|f| f.layout_no_wrap(row.title.clone(), FontId::proportional(13.0), title_color));
                            let title_w = title_galley.size().x;
                            ui.painter().galley(Pos2::new(inner.min.x, mid_y - title_galley.size().y * 0.5), title_galley, title_color);

                            if !row.subtitle.is_empty() {
                                let sub_left = inner.min.x + title_w + 10.0;
                                let sub_right = (inner.max.x - 56.0).max(sub_left);
                                if sub_right > sub_left + 20.0 {
                                    let clip = egui::Rect::from_min_max(Pos2::new(sub_left, rect.min.y), Pos2::new(sub_right, rect.max.y));
                                    ui.painter_at(clip).text(
                                        Pos2::new(sub_left, mid_y),
                                        Align2::LEFT_CENTER,
                                        &row.subtitle,
                                        UiType::proportional(11.5),
                                        palette.text_muted,
                                    );
                                }
                            }
                            if resp.clicked() {
                                chosen = Some(row.action.clone());
                                should_close = true;
                            }
                        }
                    });
                });
        });

    if ctx.input(|i| i.pointer.any_pressed())
        && let Some(pos) = ctx.pointer_interact_pos()
        && !area_resp.response.rect.contains(pos)
    {
        should_close = true;
    }
    if should_close {
        state.open = false;
    }
    chosen
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use textcraft_engine::Engine;

    use super::{QuickSwitchAction, build_candidates};

    #[test]
    fn prioritizes_mru_open_tabs_and_fuzzy_matches_recent_files() {
        let mut engine = Engine::new();
        let first_id = engine.active_document().map(|d| d.id).unwrap_or(textcraft_engine::DocumentId(1));
        let _ = engine.execute(textcraft_engine::Command::NewTab);
        let second_id = engine.active_document().map(|d| d.id).unwrap_or(textcraft_engine::DocumentId(2));
        let recent = vec![PathBuf::from("C:/logs/server_error.log")];

        let all = build_candidates(engine.documents(), &[second_id, first_id], &recent, &[], "");
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].action, QuickSwitchAction::SelectTab(second_id));
        assert_eq!(all[1].action, QuickSwitchAction::SelectTab(first_id));

        let filtered = build_candidates(engine.documents(), &[second_id, first_id], &recent, &[], "serr");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].action, QuickSwitchAction::OpenPath(PathBuf::from("C:/logs/server_error.log")));
    }
}
