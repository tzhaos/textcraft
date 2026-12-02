//! Unified edge-aware right-click context menus for the editor canvas, document tabs,
//! and tab bar empty area.
//!
//! Shares the exact same floating rounded card renderer (`MenuRow`, `show_menu_card_inner`),
//! four-direction viewport edge awareness (`compute_point_popup_pos`, `compute_submenu_pos`),
//! accent hover highlight (`palette.accent_solid` + `palette.accent_on_solid`), and global
//! popup mutual exclusion as the top MenuBar and Dropdown menus.

use std::path::Path;

use egui::{Id, Key, Pos2, Rect, Response, Ui, Vec2};
use textcraft_engine::DocumentId;

use crate::dropdown::close_active_dropdown;
use crate::i18n::tr;
use crate::icons::LucideIcon;
use crate::markdown::MarkdownFormatAction;
use crate::markdown::parser::AlertKind;
use crate::menu_bar::{MenuCardParams, MenuIconButton, MenuRow, close_menu_bar, estimate_menu_height, estimate_menu_width, show_menu_card_inner};
use crate::palette::EditorPalette;
use crate::ui_kit::{compute_point_popup_pos, compute_submenu_pos, update_temp_state};

const CONTEXT_MENU_STATE_KEY: &str = "textcraft_context_menu_overlay_state";

#[derive(Clone, Debug, Default)]
struct ContextMenuOverlayState {
    open_id: Option<String>,
    anchor_pos: Pos2,
    opened_pass: u64,
    open_submenu: Option<usize>,
    submenu_anchor_rect: Option<Rect>,
}

fn state_id() -> Id {
    Id::NULL.with(CONTEXT_MENU_STATE_KEY)
}

/// Closes whichever right-click context menu is currently open.
pub fn close_context_menu(ctx: &egui::Context) {
    update_temp_state::<ContextMenuOverlayState, ()>(ctx, state_id(), |s| {
        s.open_id = None;
        s.open_submenu = None;
        s.submenu_anchor_rect = None;
    });
}

fn show_unified_context_menu<T: Clone>(
    ui: &Ui,
    menu_id: &str,
    trigger_pos: Option<Pos2>,
    items: &[MenuRow<T>],
    palette: &EditorPalette,
) -> Option<T> {
    if ui.is_sizing_pass() {
        return None;
    }
    let ctx = ui.ctx().clone();
    let current_pass = ctx.cumulative_pass_nr();

    if let Some(pos) = trigger_pos {
        close_menu_bar(&ctx);
        close_active_dropdown(&ctx);
        update_temp_state::<ContextMenuOverlayState, ()>(&ctx, state_id(), |s| {
            s.open_id = Some(menu_id.to_owned());
            s.anchor_pos = pos;
            s.opened_pass = current_pass;
            s.open_submenu = None;
            s.submenu_anchor_rect = None;
        });
    }

    let state = ctx.data(|d| d.get_temp::<ContextMenuOverlayState>(state_id())).unwrap_or_default();
    if state.open_id.as_deref() != Some(menu_id) {
        return None;
    }

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        close_context_menu(&ctx);
        return None;
    }

    let just_opened = current_pass <= state.opened_pass.saturating_add(1);
    let screen = ctx.content_rect();
    let card_w = estimate_menu_width(&ctx, items).clamp(210.0, 320.0);
    let card_h = estimate_menu_height(items, screen.height());
    let main_pos = compute_point_popup_pos(state.anchor_pos, Vec2::new(card_w, card_h), screen);

    let mut chosen: Option<T> = None;
    let mut open_submenu = state.open_submenu;
    let mut submenu_anchor: Option<(usize, Rect)> = None;

    let main_params = MenuCardParams { pos: main_pos, card_w, items, palette, active_submenu: open_submenu };
    let main_out = show_menu_card_inner(&ctx, ("textcraft_context_popup", menu_id), &main_params);
    let main_area = main_out.rect;
    if let Some(val) = main_out.chosen {
        chosen = Some(val);
    }
    if let Some(sub_hover) = main_out.hovered_submenu {
        match sub_hover {
            Some((row_idx, row_rect)) => {
                open_submenu = Some(row_idx);
                submenu_anchor = Some((row_idx, row_rect));
            }
            None => {
                open_submenu = None;
            }
        }
    }

    let mut sub_rect: Option<Rect> = None;
    let mut next_anchor_rect = state.submenu_anchor_rect;
    if let Some(sub_idx) = open_submenu
        && let Some(MenuRow::Submenu { children, enabled: true, .. }) = items.get(sub_idx)
        && let Some((_, parent_row_rect)) = submenu_anchor.or_else(|| next_anchor_rect.map(|r| (sub_idx, r)))
    {
        next_anchor_rect = Some(parent_row_rect);
        let sub_w = estimate_menu_width(&ctx, children).clamp(196.0, 320.0);
        let est_sub_h = estimate_menu_height(children, screen.height());
        let sub_pos = compute_submenu_pos(parent_row_rect, main_area, Vec2::new(sub_w, est_sub_h), screen);
        let sub_params = MenuCardParams { pos: sub_pos, card_w: sub_w, items: children, palette, active_submenu: None };
        let sub_out = show_menu_card_inner(&ctx, ("textcraft_context_subpopup", menu_id, sub_idx), &sub_params);
        if let Some(val) = sub_out.chosen {
            chosen = Some(val);
        }
        sub_rect = Some(sub_out.rect);
    }

    if chosen.is_some() {
        close_context_menu(&ctx);
        return chosen;
    }

    update_temp_state::<ContextMenuOverlayState, ()>(&ctx, state_id(), |s| {
        s.open_submenu = open_submenu;
        s.submenu_anchor_rect = next_anchor_rect;
    });

    if !just_opened
        && ctx.input(|i| i.pointer.any_pressed())
        && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
    {
        let in_main = main_area.contains(pos);
        let in_sub = sub_rect.is_some_and(|r| r.contains(pos));
        if !in_main && !in_sub {
            close_context_menu(&ctx);
        }
    }

    None
}

fn action_row<T>(label: &str, shortcut: &'static str, enabled: bool, checked: bool, value: T) -> MenuRow<T> {
    MenuRow::Action { label: label.to_owned(), shortcut, checked, enabled, value }
}

fn build_markdown_toolbox_rows<T>(enabled: bool, map_fmt: impl Fn(MarkdownFormatAction) -> T) -> Vec<MenuRow<T>> {
    let icon_strip = MenuRow::IconStrip(vec![
        MenuIconButton { icon: LucideIcon::Bold, tooltip: tr("Bold (Ctrl+B)"), enabled, value: map_fmt(MarkdownFormatAction::Bold) },
        MenuIconButton { icon: LucideIcon::Italic, tooltip: tr("Italic (Ctrl+I)"), enabled, value: map_fmt(MarkdownFormatAction::Italic) },
        MenuIconButton {
            icon: LucideIcon::Strikethrough,
            tooltip: tr("Strikethrough (Ctrl+Shift+X)"),
            enabled,
            value: map_fmt(MarkdownFormatAction::Strike),
        },
        MenuIconButton { icon: LucideIcon::Code, tooltip: tr("Inline Code"), enabled, value: map_fmt(MarkdownFormatAction::InlineCode) },
        MenuIconButton { icon: LucideIcon::Link2, tooltip: tr("Insert Link (Ctrl+K)"), enabled, value: map_fmt(MarkdownFormatAction::Link) },
        MenuIconButton {
            icon: LucideIcon::RemoveFormatting,
            tooltip: tr("Clear Formatting"),
            enabled,
            value: map_fmt(MarkdownFormatAction::ClearFormatting),
        },
    ]);

    let heading_menu = MenuRow::Submenu {
        label: tr("Heading").to_owned(),
        enabled,
        children: vec![
            action_row(tr("Plain Paragraph"), "", enabled, false, map_fmt(MarkdownFormatAction::Heading(0))),
            MenuRow::Divider,
            action_row(tr("Heading 1"), "", enabled, false, map_fmt(MarkdownFormatAction::Heading(1))),
            action_row(tr("Heading 2"), "", enabled, false, map_fmt(MarkdownFormatAction::Heading(2))),
            action_row(tr("Heading 3"), "", enabled, false, map_fmt(MarkdownFormatAction::Heading(3))),
            action_row(tr("Heading 4"), "", enabled, false, map_fmt(MarkdownFormatAction::Heading(4))),
            action_row(tr("Heading 5"), "", enabled, false, map_fmt(MarkdownFormatAction::Heading(5))),
            action_row(tr("Heading 6"), "", enabled, false, map_fmt(MarkdownFormatAction::Heading(6))),
        ],
    };

    let insert_menu = MenuRow::Submenu {
        label: tr("Insert Block").to_owned(),
        enabled,
        children: vec![
            action_row(tr("Insert Table"), "", enabled, false, map_fmt(MarkdownFormatAction::Table)),
            action_row(tr("Insert Task List"), "", enabled, false, map_fmt(MarkdownFormatAction::TaskItem)),
            action_row(tr("Insert Code Block"), "", enabled, false, map_fmt(MarkdownFormatAction::CodeFence)),
            action_row(tr("Bullet List"), "", enabled, false, map_fmt(MarkdownFormatAction::BulletList)),
            action_row(tr("Blockquote"), "", enabled, false, map_fmt(MarkdownFormatAction::Quote)),
            MenuRow::Divider,
            MenuRow::Heading(tr("Alert").to_owned()),
            action_row(AlertKind::Note.title(), "", enabled, false, map_fmt(MarkdownFormatAction::Alert(AlertKind::Note))),
            action_row(AlertKind::Tip.title(), "", enabled, false, map_fmt(MarkdownFormatAction::Alert(AlertKind::Tip))),
            action_row(AlertKind::Important.title(), "", enabled, false, map_fmt(MarkdownFormatAction::Alert(AlertKind::Important))),
            action_row(AlertKind::Warning.title(), "", enabled, false, map_fmt(MarkdownFormatAction::Alert(AlertKind::Warning))),
            action_row(AlertKind::Caution.title(), "", enabled, false, map_fmt(MarkdownFormatAction::Alert(AlertKind::Caution))),
        ],
    };

    vec![icon_strip, heading_menu, insert_menu]
}

/// High-level action selected from the Markdown Live WYSIWYG canvas right-click toolbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveContextAction {
    Format(MarkdownFormatAction),
    Undo,
    Redo,
    Copy,
    SwitchToSource,
}

/// Renders the unified hybrid right-click syntax toolbox for the Markdown Live WYSIWYG canvas.
pub fn show_markdown_live_context_menu(
    ui: &Ui,
    trigger_pos: Option<Pos2>,
    read_only: bool,
    has_copyable: bool,
    palette: &EditorPalette,
) -> Option<LiveContextAction> {
    let mut items = Vec::with_capacity(10);
    if !read_only {
        items.extend(build_markdown_toolbox_rows(true, LiveContextAction::Format));
        items.push(MenuRow::Divider);
    }
    items.extend([
        action_row(tr("Undo"), "Ctrl+Z", !read_only, false, LiveContextAction::Undo),
        action_row(tr("Redo"), "Ctrl+Y", !read_only, false, LiveContextAction::Redo),
        MenuRow::Divider,
        action_row(tr("Copy"), "Ctrl+C", has_copyable, false, LiveContextAction::Copy),
        MenuRow::Divider,
        action_row(tr("Source Mode"), "Ctrl+Shift+V", true, false, LiveContextAction::SwitchToSource),
    ]);

    show_unified_context_menu(ui, "markdown_live_ctx", trigger_pos, &items, palette)
}

/// Options describing the active editor state when building its right-click context menu.
#[derive(Clone, Copy, Debug)]
pub struct EditorContextOpts {
    pub has_selection: bool,
    pub read_only: bool,
    pub word_wrap: bool,
    pub is_markdown: bool,
}

/// High-level action selected from the editor canvas right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorContextAction {
    MarkdownFormat(MarkdownFormatAction),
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

/// Renders the unified edge-aware right-click context menu for an editor canvas.
pub fn show_editor_context_menu(ui: &mut Ui, opener: &Response, opts: EditorContextOpts, palette: &EditorPalette) -> Option<EditorContextAction> {
    let trigger_pos = if opener.secondary_clicked() {
        ui.ctx().pointer_latest_pos().or_else(|| opener.interact_pointer_pos()).or(Some(opener.rect.center()))
    } else {
        None
    };

    let mut items = Vec::with_capacity(24);
    if opts.is_markdown && !opts.read_only {
        items.extend(build_markdown_toolbox_rows(true, EditorContextAction::MarkdownFormat));
        items.push(MenuRow::Divider);
    }
    items.extend([
        action_row(tr("Undo"), "Ctrl+Z", !opts.read_only, false, EditorContextAction::Undo),
        action_row(tr("Redo"), "Ctrl+Y", !opts.read_only, false, EditorContextAction::Redo),
        MenuRow::Divider,
        action_row(tr("Cut"), "Ctrl+X", opts.has_selection && !opts.read_only, false, EditorContextAction::Cut),
        action_row(tr("Copy"), "Ctrl+C", opts.has_selection, false, EditorContextAction::Copy),
        action_row(tr("Select All"), "Ctrl+A", true, false, EditorContextAction::SelectAll),
        MenuRow::Divider,
        action_row(tr("Find…"), "Ctrl+F", true, false, EditorContextAction::Find),
        action_row(tr("Replace…"), "Ctrl+H", true, false, EditorContextAction::Replace),
        MenuRow::Divider,
        action_row(tr("Duplicate Line / Selection"), "Ctrl+D", !opts.read_only, false, EditorContextAction::DuplicateLines),
        action_row(tr("Delete Line"), "Ctrl+Shift+K", !opts.read_only, false, EditorContextAction::DeleteLines),
        action_row(tr("Toggle Line Comment"), "Ctrl+/", !opts.read_only, false, EditorContextAction::ToggleComment),
        MenuRow::Submenu {
            label: tr("Convert Case").to_owned(),
            enabled: !opts.read_only,
            children: vec![
                action_row(tr("UPPERCASE"), "Ctrl+Shift+U", true, false, EditorContextAction::Uppercase),
                action_row(tr("lowercase"), "Ctrl+U", true, false, EditorContextAction::Lowercase),
            ],
        },
        MenuRow::Divider,
        action_row(tr("Toggle Bookmark"), "Ctrl+F2", true, false, EditorContextAction::ToggleBookmark),
        action_row(tr("Toggle Code Fold"), "Ctrl+Shift+[", true, false, EditorContextAction::ToggleFold),
        MenuRow::Divider,
        action_row(tr("Word Wrap"), "", true, opts.word_wrap, EditorContextAction::ToggleWordWrap),
        action_row(tr("Read-Only Mode"), "", true, opts.read_only, EditorContextAction::ToggleReadOnly),
    ]);

    show_unified_context_menu(ui, "editor_canvas_ctx", trigger_pos, &items, palette)
}

/// Metadata for the tab whose context menu is open.
#[derive(Clone, Debug)]
pub struct TabContextInfo {
    /// Target tab's document ID.
    pub doc_id: DocumentId,
    /// Whether this tab is currently the active tab.
    pub is_active: bool,
    /// Whether this tab is currently pinned to the left edge of the tab bar.
    pub is_pinned: bool,
    /// Whether this tab has a backing path on disk.
    pub has_path: bool,
    /// Whether this tab is read-only.
    pub read_only: bool,
    /// Whether other tabs exist alongside this tab.
    pub has_others: bool,
    /// Whether tabs exist to the right of this tab.
    pub has_tabs_to_right: bool,
    /// Whether another live TextCraft window is open and available for tab merging.
    pub has_peer_window: bool,
}

/// High-level action selected from an individual tab's right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabContextAction {
    TogglePin(DocumentId),
    MoveToNewWindow(DocumentId),
    MergeIntoPeerWindow(DocumentId),
    Close(DocumentId),
    CloseOthers(DocumentId),
    CloseToRight(DocumentId),
    CloseAll,
    Save(DocumentId),
    SaveAs(DocumentId),
    CompareWithActive(DocumentId),
    CompareWithDisk(DocumentId),
    CopyPath(DocumentId),
    CopyFileName(DocumentId),
    RevealInExplorer(DocumentId),
    ToggleReadOnly(DocumentId),
}

/// Renders the unified edge-aware right-click context menu for a specific document tab.
pub fn show_tab_context_menu(ui: &mut Ui, trigger_pos: Option<Pos2>, info: &TabContextInfo, palette: &EditorPalette) -> Option<TabContextAction> {
    let id = info.doc_id;
    let pin_label = if info.is_pinned { tr("Unpin Tab") } else { tr("Pin Tab") };
    let mut items = vec![
        action_row(pin_label, "", true, info.is_pinned, TabContextAction::TogglePin(id)),
        action_row(tr("Move to New Window"), "", info.has_others, false, TabContextAction::MoveToNewWindow(id)),
    ];
    if info.has_peer_window {
        items.push(action_row(tr("Merge into Another Window"), "", true, false, TabContextAction::MergeIntoPeerWindow(id)));
    }
    items.extend([
        MenuRow::Divider,
        action_row(tr("Close Tab"), "Ctrl+W", true, false, TabContextAction::Close(id)),
        action_row(tr("Close Other Tabs"), "", info.has_others, false, TabContextAction::CloseOthers(id)),
        action_row(tr("Close Tabs to the Right"), "", info.has_tabs_to_right, false, TabContextAction::CloseToRight(id)),
        action_row(tr("Close All Tabs"), "", true, false, TabContextAction::CloseAll),
        MenuRow::Divider,
        action_row(tr("Save"), "Ctrl+S", true, false, TabContextAction::Save(id)),
        action_row(tr("Save As…"), "Ctrl+Shift+S", true, false, TabContextAction::SaveAs(id)),
        MenuRow::Divider,
    ]);
    if !info.is_active {
        items.push(action_row(tr("Compare with Active Tab (Diff)"), "", true, false, TabContextAction::CompareWithActive(id)));
    }
    if info.has_path {
        items.push(action_row(tr("Compare with Disk (Unsaved Changes)"), "", true, false, TabContextAction::CompareWithDisk(id)));
    }
    items.extend([
        MenuRow::Divider,
        action_row(tr("Copy Full Path"), "", info.has_path, false, TabContextAction::CopyPath(id)),
        action_row(tr("Copy File Name"), "", true, false, TabContextAction::CopyFileName(id)),
        action_row(tr("Reveal in File Explorer"), "", info.has_path, false, TabContextAction::RevealInExplorer(id)),
        MenuRow::Divider,
        action_row(tr("Read-Only Mode"), "", true, info.read_only, TabContextAction::ToggleReadOnly(id)),
    ]);

    show_unified_context_menu(ui, "tab_item_ctx", trigger_pos, &items, palette)
}

/// High-level action selected from the tab bar empty-area right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabBarContextAction {
    NewTab,
    OpenFile,
    OpenSettings,
    CloseAllTabs,
}

/// Renders the unified edge-aware right-click context menu for the tab bar's empty space.
pub fn show_tab_bar_context_menu(ui: &mut Ui, trigger_pos: Option<Pos2>, palette: &EditorPalette) -> Option<TabBarContextAction> {
    let items = vec![
        action_row(tr("New Tab"), "Ctrl+N", true, false, TabBarContextAction::NewTab),
        action_row(tr("Open File…"), "Ctrl+O", true, false, TabBarContextAction::OpenFile),
        action_row(tr("Settings…"), "Ctrl+,", true, false, TabBarContextAction::OpenSettings),
        MenuRow::Divider,
        action_row(tr("Close All Tabs"), "", true, false, TabBarContextAction::CloseAllTabs),
    ];

    show_unified_context_menu(ui, "tab_bar_empty_ctx", trigger_pos, &items, palette)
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

#[cfg(test)]
mod tests {
    use super::{LiveContextAction, build_markdown_toolbox_rows};
    use crate::menu_bar::{MenuRow, estimate_menu_height};

    #[test]
    fn markdown_toolbox_rows_produce_compact_icon_strip_and_two_submenus() {
        let rows = build_markdown_toolbox_rows(true, LiveContextAction::Format);
        assert_eq!(rows.len(), 3);
        let MenuRow::IconStrip(btns) = &rows[0] else {
            panic!("expected top MenuRow::IconStrip");
        };
        assert_eq!(btns.len(), 6);
        assert!(matches!(&rows[1], MenuRow::Submenu { children, .. } if children.len() == 8));
        assert!(matches!(&rows[2], MenuRow::Submenu { children, .. } if children.len() == 12));
        let h = estimate_menu_height(&rows, 800.0);
        assert!(h > 90.0 && h < 140.0, "compact toolbox height should stay tight: {h}");
    }
}
