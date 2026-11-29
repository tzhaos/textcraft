//! Collapsible, lazily-populated Workspace File Tree sidebar (`Ctrl+B`) built on `craft-ui`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use craft_behavior::IconId;
use craft_theme::Variant;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Divider, Elide, Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::primitives::HAlign;
use craft_ui::text::TextField;
use egui::{ScrollArea, Ui};

use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};

const DEFAULT_IGNORED_DIRS: &[&str] = &[".git", "target", "node_modules", ".idea", ".vscode", "dist", "build"];
const MAX_ENTRIES_PER_DIR: usize = 300;

/// One cached directory entry inside the file tree.
#[derive(Clone, Debug)]
pub struct TreeEntry {
    /// Entry display name.
    pub name: String,
    /// Full path on disk.
    pub path: PathBuf,
    /// `true` when this entry is a subdirectory.
    pub is_dir: bool,
}

/// Persistent state for the collapsible Workspace File Tree sidebar.
pub struct FileTreeState {
    /// Whether the left sidebar is currently visible.
    pub open: bool,
    /// Root folder currently displayed.
    pub root: PathBuf,
    /// Quick filename filter string.
    pub filter: String,
    /// Whether hidden/ignored directories (e.g. `.git`, `target`) are shown.
    pub show_hidden: bool,
    expanded: HashSet<PathBuf>,
    cache: HashMap<PathBuf, Vec<TreeEntry>>,
}

impl Default for FileTreeState {
    fn default() -> Self {
        let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::with_root(root)
    }
}

impl FileTreeState {
    /// Creates a collapsed file tree rooted at `root`.
    #[must_use]
    pub fn with_root(root: PathBuf) -> Self {
        let mut expanded = HashSet::new();
        let _ = expanded.insert(root.clone());
        Self { open: false, root, filter: String::new(), show_hidden: false, expanded, cache: HashMap::new() }
    }

    /// Switches the workspace tree to `root`, clearing cached directory listings.
    pub fn set_root(&mut self, root: PathBuf) {
        self.root = root.clone();
        self.expanded.clear();
        let _ = self.expanded.insert(root);
        self.cache.clear();
    }

    /// Drops cached directory entries so the next frame reloads from disk.
    pub fn refresh(&mut self) {
        self.cache.clear();
    }

    /// Returns lazily cached children for `dir`, sorting directories before files alphabetically.
    pub fn children_of(&mut self, dir: &Path) -> &[TreeEntry] {
        let key = dir.to_path_buf();
        if !self.cache.contains_key(&key) {
            let entries = read_dir_sorted(dir, self.show_hidden);
            self.cache.insert(key.clone(), entries);
        }
        self.cache.get(&key).map_or(&[], Vec::as_slice)
    }
}

fn read_dir_sorted(dir: &Path, show_hidden: bool) -> Vec<TreeEntry> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|ft| ft.is_dir());
        if !show_hidden {
            if name.starts_with('.') && is_dir {
                continue;
            }
            if is_dir && DEFAULT_IGNORED_DIRS.contains(&name.as_str()) {
                continue;
            }
        }
        entries.push(TreeEntry { name, path, is_dir });
        if entries.len() >= MAX_ENTRIES_PER_DIR {
            break;
        }
    }
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    entries
}

/// Actions emitted by [`show_file_tree_sidebar`].
#[derive(Clone, Debug)]
pub enum FileTreeEvent {
    /// Prompt the user to pick a new workspace root folder.
    BrowseRoot,
    /// Open `path` in the active editor pane.
    OpenFile(PathBuf),
    /// Hide the sidebar.
    Close,
}

/// Renders the left collapsible Workspace File Tree inside an `AppShell::start` slot.
pub fn show_file_tree_sidebar(ui: &mut Ui, state: &mut FileTreeState, active_path: Option<&Path>) -> Option<FileTreeEvent> {
    ui.set_min_width(236.0);
    ui.set_max_width(248.0);
    if ui.is_sizing_pass() {
        let _ = ui.allocate_space(egui::Vec2::new(240.0, ui.available_height().max(24.0)));
        return None;
    }

    let mut event = None;
    let root_name = state.root.file_name().map_or_else(|| state.root.display().to_string(), |n| n.to_string_lossy().into_owned());

    ui.vertical(|ui| {
        ui.add_space(4.0);
        let tree_palette = EditorPalette::resolve_from_ui(ui);
        let _ = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            let _ = Text::new(tr("Explorer")).show(ui);
            let folder_btn = Button::new(tr("Folder…")).variant(Variant::GHOST).show(ui);
            show_codex_tooltip_placed(ui, &folder_btn.response, tr("Open Workspace Folder"), None, TooltipPlacement::Below, &tree_palette);
            if folder_btn.clicked() {
                event = Some(FileTreeEvent::BrowseRoot);
            }
            let reload_btn = Button::new(tr("Reload")).variant(Variant::GHOST).show(ui);
            show_codex_tooltip_placed(ui, &reload_btn.response, tr("Refresh Workspace Tree"), None, TooltipPlacement::Below, &tree_palette);
            if reload_btn.clicked() {
                state.refresh();
            }
            let close_btn = IconButton::new(IconId::new("close")).label(tr("Close")).show(ui);
            show_codex_tooltip_placed(ui, &close_btn.response, tr("Hide Sidebar"), Some("Ctrl+B"), TooltipPlacement::Below, &tree_palette);
            if close_btn.clicked() {
                event = Some(FileTreeEvent::Close);
            }
        });
        let _ = Text::new(root_name).shade(Shade::Muted).elide(Elide::Middle).show(ui);
        let _ = TextField::search("Filter files", Bind::bound(&mut state.filter)).placeholder(tr("Filter files…")).width_chars(24).show(ui);
        let _ = Divider::horizontal().show(ui);

        let filter_lower = state.filter.trim().to_lowercase();
        let root = state.root.clone();
        ScrollArea::vertical().id_salt("textcraft_file_tree_scroll").auto_shrink([false, false]).show(ui, |ui| {
            render_dir_children(ui, state, &root, 0, &filter_lower, active_path, &mut event);
        });
    });

    event
}

fn render_dir_children(
    ui: &mut Ui,
    state: &mut FileTreeState,
    dir: &Path,
    depth: usize,
    filter_lower: &str,
    active_path: Option<&Path>,
    event: &mut Option<FileTreeEvent>,
) {
    if depth > 6 {
        return;
    }
    let children = state.children_of(dir).to_vec();
    let indent = "  ".repeat(depth);

    for entry in children {
        if entry.is_dir {
            let is_expanded = state.expanded.contains(&entry.path);
            let marker = if is_expanded { "v" } else { ">" };
            let label = format!("{indent}{marker} {}/", entry.name);
            if Button::new(label).variant(Variant::GHOST).align(HAlign::Start).show(ui).clicked() {
                if is_expanded {
                    let _ = state.expanded.remove(&entry.path);
                } else {
                    let _ = state.expanded.insert(entry.path.clone());
                }
            }
            if is_expanded {
                render_dir_children(ui, state, &entry.path, depth + 1, filter_lower, active_path, event);
            }
        } else {
            if !filter_lower.is_empty() && !entry.name.to_lowercase().contains(filter_lower) {
                continue;
            }
            let is_active = active_path.is_some_and(|p| p == entry.path);
            let label = format!("{indent}  {}", entry.name);
            let variant = if is_active { Variant::PRIMARY } else { Variant::GHOST };
            if Button::new(label).variant(variant).align(HAlign::Start).show(ui).clicked() {
                *event = Some(FileTreeEvent::OpenFile(entry.path.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_tree_lazy_reads_and_sorts_dirs_before_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("mkdir src");
        std::fs::create_dir_all(dir.path().join("target")).expect("mkdir target");
        std::fs::write(dir.path().join("README.md"), "# hi").expect("write readme");
        std::fs::write(dir.path().join("Cargo.toml"), "").expect("write toml");

        let mut tree = FileTreeState::with_root(dir.path().to_path_buf());
        let root = tree.root.clone();
        let entries = tree.children_of(&root);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        // Directories come first, `target` is skipped by default, files sorted case-insensitively.
        assert_eq!(names, vec!["src", "Cargo.toml", "README.md"]);
    }
}
