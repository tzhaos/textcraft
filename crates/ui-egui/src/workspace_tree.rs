//! On-Demand Lazy Single-Level Workspace File Tree (allocated ONLY in `WorkbenchTier::Workspace`).
//!
//! Reads only immediate directory children when a folder is expanded (never recursively scans huge
//! repositories on open), skips noisy build/VCS directories (`.git`, `target`, `node_modules`),
//! and is dropped completely to reclaim memory whenever switching back to `Minimal` or `Standard`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use craft_ui::contract::{Bind, Show as _};
use craft_ui::text::TextField;
use egui::{Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui, Vec2};

use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

const MAX_DIR_CHILDREN: usize = 400;

/// Cached entry for one immediate child inside an expanded directory.
#[derive(Clone, Debug)]
struct TreeEntry {
    path: PathBuf,
    name: String,
    is_dir: bool,
}

/// Lazily-allocated Workspace File Tree state (`Option<Box<WorkspaceTreeState>>` in `TextCraftApp`).
#[derive(Default)]
pub struct WorkspaceTreeState {
    /// Active workspace root folder, if opened.
    pub root: Option<PathBuf>,
    /// Live substring filter applied to loaded visible tree entries.
    pub filter: String,
    /// Set of currently expanded directory paths.
    expanded: HashSet<PathBuf>,
    /// Single-level cached children per expanded directory (lazy: populated on demand only).
    children: HashMap<PathBuf, Vec<TreeEntry>>,
}

/// Action emitted by [`show_workspace_tree`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceTreeEvent {
    /// Open or focus a file from the tree.
    OpenFile(PathBuf),
    /// Prompt the OS folder picker to switch workspace root.
    PickRootFolder,
    /// Refresh all currently expanded directory listings from disk.
    Refresh,
}

impl WorkspaceTreeState {
    /// Sets a new root directory and lazily loads ONLY its immediate top-level children.
    pub fn set_root(&mut self, root: PathBuf) {
        self.expanded.clear();
        self.children.clear();
        self.expanded.insert(root.clone());
        let entries = read_dir_single_level(&root);
        self.children.insert(root.clone(), entries);
        self.root = Some(root);
    }

    /// Refreshes all currently expanded folders without crawling collapsed folders.
    pub fn refresh_expanded(&mut self) {
        let dirs: Vec<PathBuf> = self.expanded.iter().cloned().collect();
        self.children.clear();
        for dir in dirs {
            if dir.is_dir() {
                self.children.insert(dir.clone(), read_dir_single_level(&dir));
            }
        }
    }

    fn toggle_dir(&mut self, dir: &Path) {
        if self.expanded.contains(dir) {
            let _ = self.expanded.remove(dir);
        } else {
            self.expanded.insert(dir.to_path_buf());
            if !self.children.contains_key(dir) {
                self.children.insert(dir.to_path_buf(), read_dir_single_level(dir));
            }
        }
    }
}

fn is_ignored_dir_name(name: &str) -> bool {
    matches!(name, ".git" | "target" | "node_modules" | ".svn" | ".hg" | "__pycache__" | ".next" | "dist")
}

fn read_dir_single_level(dir: &Path) -> Vec<TreeEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(ToOwned::to_owned) else {
            continue;
        };
        let is_dir = path.is_dir();
        if is_dir && is_ignored_dir_name(&name) {
            continue;
        }
        let item = TreeEntry { path, name, is_dir };
        if is_dir {
            dirs.push(item);
        } else {
            files.push(item);
        }
        if dirs.len() + files.len() >= MAX_DIR_CHILDREN {
            break;
        }
    }
    dirs.sort_by_key(|a| a.name.to_ascii_lowercase());
    files.sort_by_key(|a| a.name.to_ascii_lowercase());
    dirs.extend(files);
    dirs
}

/// Renders the left-hand collapsible Workspace File Tree panel.
pub fn show_workspace_tree(
    ui: &mut Ui,
    state: &mut WorkspaceTreeState,
    active_file: Option<&Path>,
    palette: &EditorPalette,
) -> Option<WorkspaceTreeEvent> {
    let mut event = None;
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, palette.gutter_bg);

    // Header strip (32px, pixel-aligned with TAB_BAR_HEIGHT) with root name + Open Folder & Refresh icons.
    let header_h = 32.0;
    let (header_rect, _) = ui.allocate_exact_size(Vec2::new(rect.width(), header_h), Sense::hover());
    ui.painter().rect_filled(header_rect, 0.0, palette.chrome_bg);
    ui.painter().line_segment(
        [Pos2::new(header_rect.min.x, header_rect.max.y), Pos2::new(header_rect.max.x, header_rect.max.y)],
        Stroke::new(1.0, palette.gutter_divider),
    );
    let root_label = state.root.as_deref().and_then(|p| p.file_name().and_then(|n| n.to_str())).unwrap_or_else(|| tr("Workspace")).to_owned();

    let inner_hdr = header_rect.shrink2(Vec2::new(10.0, 3.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner_hdr), |ui| {
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new(root_label).size(12.0).strong().color(palette.text_normal));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if header_icon_btn(ui, "ws_open_dir", paint_folder_icon, tr("Open Folder…"), palette) {
                    event = Some(WorkspaceTreeEvent::PickRootFolder);
                }
                if state.root.is_some() && header_icon_btn(ui, "ws_refresh", paint_refresh_icon, tr("Refresh Workspace"), palette) {
                    event = Some(WorkspaceTreeEvent::Refresh);
                }
            });
        });
    });

    if let Some(ev) = show_workspace_tree_body(ui, state, active_file, palette) {
        event = Some(ev);
    }
    event
}

/// Renders ONLY the workspace folder toolbar + file list body (used inside the Visual Studio dock container).
pub fn show_workspace_tree_body(
    ui: &mut Ui,
    state: &mut WorkspaceTreeState,
    active_file: Option<&Path>,
    palette: &EditorPalette,
) -> Option<WorkspaceTreeEvent> {
    let mut event = None;
    if let Some(root) = &state.root {
        let root_name = root.file_name().and_then(|n| n.to_str()).unwrap_or_else(|| tr("Workspace"));
        Frame::NONE.inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(root_name).size(11.5).strong().color(palette.text_muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if header_icon_btn(ui, "ws_dock_open_dir", paint_folder_icon, tr("Open Folder…"), palette) {
                        event = Some(WorkspaceTreeEvent::PickRootFolder);
                    }
                    if header_icon_btn(ui, "ws_dock_refresh", paint_refresh_icon, tr("Refresh Workspace"), palette) {
                        event = Some(WorkspaceTreeEvent::Refresh);
                    }
                });
            });
        });
    }

    if state.root.is_none() {
        Frame::NONE.inner_margin(Margin::symmetric(14, 24)).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(tr("No folder opened yet.")).size(12.5).color(palette.text_muted));
                ui.add_space(10.0);
                let btn = ui.add(
                    egui::Button::new(RichText::new(tr("Open Folder…")).size(12.0).color(palette.accent_on_solid))
                        .fill(palette.accent_solid)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
                        .min_size(Vec2::new(112.0, 28.0)),
                );
                if btn.clicked() {
                    event = Some(WorkspaceTreeEvent::PickRootFolder);
                }
            });
        });
        return event;
    }

    // Instant filename filter input.
    Frame::NONE.inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
        let _ = TextField::search("Filter Workspace Files", Bind::bound(&mut state.filter)).placeholder(tr("Filter files…")).width_chars(24).show(ui);
    });

    let needle = state.filter.trim().to_ascii_lowercase();
    let Some(root_path) = state.root.clone() else {
        return event;
    };

    // Flatten currently expanded visible rows cleanly.
    let mut flat_rows: Vec<(usize, TreeEntry)> = Vec::new();
    collect_visible_rows(state, &root_path, 0, &needle, &mut flat_rows);

    let mut toggle_dir_req: Option<PathBuf> = None;
    ScrollArea::vertical().id_salt("textcraft_workspace_tree_scroll").auto_shrink([false, false]).show(ui, |ui| {
        Frame::NONE.inner_margin(Margin::symmetric(6, 2)).show(ui, |ui| {
            if flat_rows.is_empty() {
                ui.add_space(12.0);
                ui.label(RichText::new(tr("No matching files.")).size(12.0).color(palette.text_muted));
                return;
            }
            for (depth, entry) in &flat_rows {
                let is_active = !entry.is_dir && active_file.is_some_and(|p| p == entry.path);
                let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
                if is_active || resp.hovered() {
                    let fill = if is_active { palette.accent_soft } else { palette.card_row_hover_bg };
                    paint_smooth_rounded_rect(ui.painter(), row_rect, UiRadius::SM, fill, Stroke::NONE);
                }
                let indent = (depth.min(&6) * 12) as f32;
                let left_x = row_rect.min.x + 6.0 + indent;
                let mid_y = row_rect.center().y;
                if entry.is_dir {
                    let expanded = state.expanded.contains(&entry.path);
                    paint_tree_chevron(ui.painter(), Pos2::new(left_x + 4.0, mid_y), expanded, palette.text_muted);
                    paint_folder_icon(ui.painter(), Pos2::new(left_x + 17.0, mid_y), palette.accent_text);
                } else {
                    paint_file_icon(ui.painter(), Pos2::new(left_x + 17.0, mid_y), if is_active { palette.accent_text } else { palette.text_muted });
                }
                let label_left = left_x + 28.0;
                let label_clip = Rect::from_min_max(Pos2::new(label_left, row_rect.min.y), Pos2::new(row_rect.max.x - 4.0, row_rect.max.y));
                ui.painter_at(label_clip).text(
                    Pos2::new(label_left, mid_y),
                    Align2::LEFT_CENTER,
                    &entry.name,
                    FontId::proportional(12.0),
                    if is_active { palette.accent_text } else { palette.text_normal },
                );
                if resp.clicked() {
                    if entry.is_dir {
                        toggle_dir_req = Some(entry.path.clone());
                    } else {
                        event = Some(WorkspaceTreeEvent::OpenFile(entry.path.clone()));
                    }
                }
            }
        });
    });

    if let Some(dir) = toggle_dir_req {
        state.toggle_dir(&dir);
    }
    event
}

fn collect_visible_rows(state: &WorkspaceTreeState, dir: &Path, depth: usize, needle: &str, out: &mut Vec<(usize, TreeEntry)>) {
    let Some(list) = state.children.get(dir) else {
        return;
    };
    for entry in list {
        let matches = needle.is_empty() || entry.name.to_ascii_lowercase().contains(needle);
        if entry.is_dir {
            let expanded = state.expanded.contains(&entry.path);
            let before = out.len();
            out.push((depth, entry.clone()));
            if expanded {
                collect_visible_rows(state, &entry.path, depth + 1, needle, out);
            }
            if !matches && out.len() == before + 1 {
                let _ = out.pop();
            }
        } else if matches {
            out.push((depth, entry.clone()));
        }
    }
}

fn header_icon_btn(ui: &mut Ui, id: &str, paint: fn(&egui::Painter, Pos2, Color32), tooltip: &str, palette: &EditorPalette) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), r, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
    }
    let color = if resp.hovered() { palette.text_normal } else { palette.text_muted };
    paint(ui.painter(), r.center(), color);
    let _ = ui.interact(r, ui.make_persistent_id(id), Sense::hover());
    show_codex_tooltip_placed(ui, &resp, tooltip, None, TooltipPlacement::Below, palette);
    resp.clicked()
}

fn paint_tree_chevron(painter: &egui::Painter, c: Pos2, expanded: bool, color: Color32) {
    let s = Stroke::new(1.25, color);
    if expanded {
        painter.line_segment([Pos2::new(c.x - 2.8, c.y - 1.3), Pos2::new(c.x, c.y + 1.6)], s);
        painter.line_segment([Pos2::new(c.x, c.y + 1.6), Pos2::new(c.x + 2.8, c.y - 1.3)], s);
    } else {
        painter.line_segment([Pos2::new(c.x - 1.3, c.y - 2.8), Pos2::new(c.x + 1.6, c.y)], s);
        painter.line_segment([Pos2::new(c.x + 1.6, c.y), Pos2::new(c.x - 1.3, c.y + 2.8)], s);
    }
}

fn paint_folder_icon(painter: &egui::Painter, c: Pos2, color: Color32) {
    let s = Stroke::new(1.25, color);
    let pts = vec![
        Pos2::new(c.x - 5.2, c.y - 4.0),
        Pos2::new(c.x - 1.4, c.y - 4.0),
        Pos2::new(c.x - 0.2, c.y - 2.6),
        Pos2::new(c.x + 5.2, c.y - 2.6),
        Pos2::new(c.x + 5.2, c.y + 4.2),
        Pos2::new(c.x - 5.2, c.y + 4.2),
    ];
    painter.add(egui::epaint::PathShape::closed_line(pts, s));
}

fn paint_file_icon(painter: &egui::Painter, c: Pos2, color: Color32) {
    let s = Stroke::new(1.2, color);
    let pts = vec![
        Pos2::new(c.x - 3.8, c.y - 4.8),
        Pos2::new(c.x + 1.2, c.y - 4.8),
        Pos2::new(c.x + 3.8, c.y - 2.2),
        Pos2::new(c.x + 3.8, c.y + 4.8),
        Pos2::new(c.x - 3.8, c.y + 4.8),
    ];
    painter.add(egui::epaint::PathShape::closed_line(pts, s));
    painter.line_segment([Pos2::new(c.x + 1.2, c.y - 4.8), Pos2::new(c.x + 1.2, c.y - 2.2)], s);
    painter.line_segment([Pos2::new(c.x + 1.2, c.y - 2.2), Pos2::new(c.x + 3.8, c.y - 2.2)], s);
}

fn paint_refresh_icon(painter: &egui::Painter, c: Pos2, color: Color32) {
    let s = Stroke::new(1.25, color);
    painter.circle_stroke(c, 4.4, s);
    painter.line_segment([Pos2::new(c.x + 2.0, c.y - 4.8), Pos2::new(c.x + 4.6, c.y - 3.2)], s);
    painter.line_segment([Pos2::new(c.x + 4.6, c.y - 3.2), Pos2::new(c.x + 2.4, c.y - 1.2)], s);
}

#[cfg(test)]
mod tests {
    use super::{WorkspaceTreeState, is_ignored_dir_name};

    #[test]
    fn lazily_loads_only_root_level_and_ignores_noisy_build_dirs() {
        assert!(is_ignored_dir_name(".git"));
        assert!(is_ignored_dir_name("target"));
        assert!(!is_ignored_dir_name("src"));

        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("notes");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(tmp.path().join("readme.md"), "# hi").unwrap();
        std::fs::write(sub.join("nested.md"), "# nested").unwrap();

        let mut tree = WorkspaceTreeState::default();
        tree.set_root(tmp.path().to_path_buf());
        // Only root is populated initially; `notes/` stays unloaded until expanded!
        assert!(tree.children.contains_key(tmp.path()));
        assert!(!tree.children.contains_key(&sub));

        tree.toggle_dir(&sub);
        assert!(tree.children.contains_key(&sub));
    }
}
