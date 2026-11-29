//! Native `craft-ui` right-click context menus for the editor canvas, individual document tabs,
//! and the tab bar empty area.

use std::path::Path;

use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Divider;
use craft_ui::menu::{Menu, MenuItem};
use egui::{Response, Ui};
use textcraft_engine::DocumentId;

use crate::i18n::tr;
use crate::split::SplitDirection;

/// High-level action selected from the editor canvas right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorContextAction {
    Undo,
    Redo,
    Cut,
    Copy,
    SelectAll,
    Find,
    Replace,
    DuplicateLines,
    DeleteLines,
    ToggleComment,
    Uppercase,
    Lowercase,
    ToggleBookmark,
    ToggleFold,
    ToggleWordWrap,
    ToggleReadOnly,
}

/// Renders the native right-click context menu for an editor canvas.
pub fn show_editor_context_menu(
    ui: &mut Ui,
    opener: &Response,
    has_selection: bool,
    read_only: bool,
    word_wrap: bool,
) -> Option<EditorContextAction> {
    let mut chosen = None;
    let _ = Menu::context("Editor Context Menu", opener).show(ui, |ui, _| {
        if MenuItem::new(tr("Undo")).shortcut("Ctrl+Z").enabled(!read_only).show(ui).ran {
            chosen = Some(EditorContextAction::Undo);
        }
        if MenuItem::new(tr("Redo")).shortcut("Ctrl+Y").enabled(!read_only).show(ui).ran {
            chosen = Some(EditorContextAction::Redo);
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Cut")).shortcut("Ctrl+X").enabled(has_selection && !read_only).show(ui).ran {
            chosen = Some(EditorContextAction::Cut);
        }
        if MenuItem::new(tr("Copy")).shortcut("Ctrl+C").enabled(has_selection).show(ui).ran {
            chosen = Some(EditorContextAction::Copy);
        }
        if MenuItem::new(tr("Select All")).shortcut("Ctrl+A").show(ui).ran {
            chosen = Some(EditorContextAction::SelectAll);
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Find…")).shortcut("Ctrl+F").show(ui).ran {
            chosen = Some(EditorContextAction::Find);
        }
        if MenuItem::new(tr("Replace…")).shortcut("Ctrl+H").show(ui).ran {
            chosen = Some(EditorContextAction::Replace);
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Duplicate Line / Selection")).shortcut("Ctrl+D").enabled(!read_only).show(ui).ran {
            chosen = Some(EditorContextAction::DuplicateLines);
        }
        if MenuItem::new(tr("Delete Line")).shortcut("Ctrl+Shift+K").enabled(!read_only).show(ui).ran {
            chosen = Some(EditorContextAction::DeleteLines);
        }
        if MenuItem::new(tr("Toggle Line Comment")).shortcut("Ctrl+/").enabled(!read_only).show(ui).ran {
            chosen = Some(EditorContextAction::ToggleComment);
        }
        let _ = Menu::submenu_row_enabled(ui, tr("Convert Case"), !read_only, |ui, _| {
            if MenuItem::new(tr("UPPERCASE")).shortcut("Ctrl+Shift+U").show(ui).ran {
                chosen = Some(EditorContextAction::Uppercase);
            }
            if MenuItem::new(tr("lowercase")).shortcut("Ctrl+U").show(ui).ran {
                chosen = Some(EditorContextAction::Lowercase);
            }
        });
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Toggle Bookmark")).shortcut("Ctrl+F2").show(ui).ran {
            chosen = Some(EditorContextAction::ToggleBookmark);
        }
        if MenuItem::new(tr("Toggle Code Fold")).shortcut("Ctrl+Shift+[").show(ui).ran {
            chosen = Some(EditorContextAction::ToggleFold);
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Word Wrap")).check(word_wrap).show(ui).ran {
            chosen = Some(EditorContextAction::ToggleWordWrap);
        }
        if MenuItem::new(tr("Read-Only Mode")).check(read_only).show(ui).ran {
            chosen = Some(EditorContextAction::ToggleReadOnly);
        }
    });
    chosen
}

/// Metadata for the tab whose context menu is open.
#[derive(Clone, Debug)]
pub struct TabContextInfo {
    /// Target tab's document ID.
    pub doc_id: DocumentId,
    /// Whether this tab is currently the active tab.
    pub is_active: bool,
    /// Whether this tab has a backing path on disk.
    pub has_path: bool,
    /// Whether this tab is read-only.
    pub read_only: bool,
    /// Whether other tabs exist alongside this tab.
    pub has_others: bool,
    /// Whether tabs exist to the right of this tab.
    pub has_tabs_to_right: bool,
}

/// High-level action selected from an individual tab's right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabContextAction {
    Close(DocumentId),
    CloseOthers(DocumentId),
    CloseToRight(DocumentId),
    CloseAll,
    Save(DocumentId),
    SaveAs(DocumentId),
    CloneToSplit(DocumentId, SplitDirection),
    CompareWithActive(DocumentId),
    CompareWithDisk(DocumentId),
    CopyPath(DocumentId),
    CopyFileName(DocumentId),
    RevealInExplorer(DocumentId),
    ToggleReadOnly(DocumentId),
}

/// Renders the native right-click context menu for a specific document tab.
pub fn show_tab_context_menu(ui: &mut Ui, opener: &Response, info: &TabContextInfo) -> Option<TabContextAction> {
    let mut chosen = None;
    let id = info.doc_id;
    let _ = Menu::context("Tab Context Menu", opener).show(ui, |ui, _| {
        if MenuItem::new(tr("Close Tab")).shortcut("Ctrl+W").show(ui).ran {
            chosen = Some(TabContextAction::Close(id));
        }
        if MenuItem::new(tr("Close Other Tabs")).enabled(info.has_others).show(ui).ran {
            chosen = Some(TabContextAction::CloseOthers(id));
        }
        if MenuItem::new(tr("Close Tabs to the Right")).enabled(info.has_tabs_to_right).show(ui).ran {
            chosen = Some(TabContextAction::CloseToRight(id));
        }
        if MenuItem::new(tr("Close All Tabs")).show(ui).ran {
            chosen = Some(TabContextAction::CloseAll);
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Save")).shortcut("Ctrl+S").show(ui).ran {
            chosen = Some(TabContextAction::Save(id));
        }
        if MenuItem::new(tr("Save As…")).shortcut("Ctrl+Shift+S").show(ui).ran {
            chosen = Some(TabContextAction::SaveAs(id));
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Open in Split Right (Sync View)")).show(ui).ran {
            chosen = Some(TabContextAction::CloneToSplit(id, SplitDirection::Right));
        }
        if MenuItem::new(tr("Open in Split Down (Sync View)")).show(ui).ran {
            chosen = Some(TabContextAction::CloneToSplit(id, SplitDirection::Down));
        }
        if !info.is_active && MenuItem::new(tr("Compare with Active Tab (Diff)")).show(ui).ran {
            chosen = Some(TabContextAction::CompareWithActive(id));
        }
        if info.has_path && MenuItem::new(tr("Compare with Disk (Unsaved Changes)")).show(ui).ran {
            chosen = Some(TabContextAction::CompareWithDisk(id));
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Copy Full Path")).enabled(info.has_path).show(ui).ran {
            chosen = Some(TabContextAction::CopyPath(id));
        }
        if MenuItem::new(tr("Copy File Name")).show(ui).ran {
            chosen = Some(TabContextAction::CopyFileName(id));
        }
        if MenuItem::new(tr("Reveal in File Explorer")).enabled(info.has_path).show(ui).ran {
            chosen = Some(TabContextAction::RevealInExplorer(id));
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Read-Only Mode")).check(info.read_only).show(ui).ran {
            chosen = Some(TabContextAction::ToggleReadOnly(id));
        }
    });
    chosen
}

/// High-level action selected from the tab bar empty-area right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabBarContextAction {
    NewTab,
    OpenFile,
    OpenSettings,
    ToggleFileTree,
    CloseAllTabs,
}

/// Renders the native right-click context menu for the tab bar's empty space.
pub fn show_tab_bar_context_menu(ui: &mut Ui, opener: &Response, tree_open: bool) -> Option<TabBarContextAction> {
    let mut chosen = None;
    let _ = Menu::context("Tab Bar Menu", opener).show(ui, |ui, _| {
        if MenuItem::new(tr("New Tab")).shortcut("Ctrl+N").show(ui).ran {
            chosen = Some(TabBarContextAction::NewTab);
        }
        if MenuItem::new(tr("Open File…")).shortcut("Ctrl+O").show(ui).ran {
            chosen = Some(TabBarContextAction::OpenFile);
        }
        if MenuItem::new(tr("Settings…")).shortcut("Ctrl+,").show(ui).ran {
            chosen = Some(TabBarContextAction::OpenSettings);
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Workspace File Tree")).shortcut("Ctrl+B").check(tree_open).show(ui).ran {
            chosen = Some(TabBarContextAction::ToggleFileTree);
        }
        let _ = Divider::horizontal().show(ui);
        if MenuItem::new(tr("Close All Tabs")).show(ui).ran {
            chosen = Some(TabBarContextAction::CloseAllTabs);
        }
    });
    chosen
}

/// Opens the platform's native file explorer highlighting `path`.
pub fn reveal_in_file_explorer(path: &Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(parent) = path.parent() {
            let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
        }
    }
}
