//! Visual Studio-grade 4-Edge Dock, Auto-Hide Flyout, and Floating Multi-Tab Tool Window System.
//!
//! Supports:
//! - **4 Dock Edges**: Left & Right vertical icon rails (`36px`) and Top & Bottom horizontal tab bars (`28px`).
//! - **3 Presentation Modes per Panel**:
//!   - **Docked (Pinned)**: Expands inside its edge dock with a draggable splitter resizing its extent.
//!   - **Auto-Hide (Unpinned)**: Collapses onto its edge rail; clicking its rail tab opens an overlay flyout
//!     over the editor without pushing editor text, automatically hiding on outside click or `Esc`.
//!   - **Floating**: Detached movable & resizable floating tool window over the workspace.
//! - **Free Drag-and-Drop**: Drag any rail button, panel header tab, or floating window header to swap/move
//!   panels freely across Left, Right, Top, Bottom, or center Floating with Visual Studio compass drop guides.

mod chrome;
mod layout;
mod panels;

use std::path::PathBuf;

use egui::{Pos2, Rect, Vec2};

use crate::i18n::tr;
use crate::icons::LucideIcon;
use crate::panels::FindInFilesEvent;
use crate::storage::{DockEdge, DockPanelId};

pub use self::chrome::{
    render_dock_rails, show_auto_hide_flyout, show_dock_edge_splitter, show_dock_panel_container, show_floating_dock_windows,
    update_and_paint_dock_drag,
};
pub use self::layout::{
    compute_dock_rects, detach_panel_floating, detect_drop_target, move_panel_to_edge, panel_mode, panels_on_edge, reorder_panel_on_edge,
    reveal_panel, toggle_panel, toggle_panel_float, toggle_panel_pin,
};
pub use self::panels::{show_bookmarks_panel_body, show_dock_search_panel_body};

/// Width of Left and Right vertical activity rail lanes hosting floating island capsules.
pub const RAIL_WIDTH: f32 = 46.0;
/// Height of Top and Bottom horizontal tool-window rail lanes hosting floating island capsules.
pub const HORIZ_RAIL_HEIGHT: f32 = 40.0;
pub(super) const DRAG_ACTIVATION_PX: f32 = 6.0;

/// Metadata helpers for built-in dockable tool windows.
impl DockPanelId {
    /// Localized display title for headers, tabs, and tooltips.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Explorer => tr("Explorer"),
            Self::Search => tr("Search"),
            Self::Outline => tr("Outline"),
            Self::Bookmarks => tr("Bookmarks"),
        }
    }

    /// Official Lucide 24×24 SVG icon representing this tool window.
    #[must_use]
    pub const fn icon(self) -> LucideIcon {
        match self {
            Self::Explorer => LucideIcon::FolderTree,
            Self::Search => LucideIcon::Search,
            Self::Outline => LucideIcon::List,
            Self::Bookmarks => LucideIcon::Bookmark,
        }
    }
}

/// Ephemeral runtime interaction state for the Visual Studio docking system (not persisted).
#[derive(Default)]
pub struct DockRuntimeState {
    /// Currently open Auto-Hide flyout overlay `(edge, panel)`.
    pub flyout: Option<(DockEdge, DockPanelId)>,
    /// Active drag of a rail button, panel header tab, or floating window header.
    pub(super) drag: Option<DockDrag>,
    /// Target rail/header tab hovered on the same edge during an active drag (for in-place tab reordering).
    pub(super) reorder_target: Option<(DockEdge, DockPanelId)>,
    /// Active resize drag on a floating window's bottom-right corner grip.
    pub(super) float_resize: Option<FloatResize>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct DockDrag {
    pub(super) panel: DockPanelId,
    pub(super) origin: Pos2,
    pub(super) pointer: Pos2,
    pub(super) grab_offset: Vec2,
    pub(super) active: bool,
    pub(super) from_floating: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct FloatResize {
    pub(super) panel: DockPanelId,
    pub(super) origin: Pos2,
    pub(super) start_size: Vec2,
}

/// Resolved destination when dropping a dragged tool window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockDropTarget {
    Edge(DockEdge),
    Float,
}

/// Computed workspace geometry after reserving active 4-edge rails and pinned docked panels.
#[derive(Clone, Copy, Debug)]
pub struct DockWorkspaceRects {
    pub total_rect: Rect,
    pub center_rect: Rect,
    pub left_rail: Option<Rect>,
    pub right_rail: Option<Rect>,
    pub top_bar: Option<Rect>,
    pub bottom_bar: Option<Rect>,
    pub left_panel: Option<(Rect, DockPanelId)>,
    pub right_panel: Option<(Rect, DockPanelId)>,
    pub top_panel: Option<(Rect, DockPanelId)>,
    pub bottom_panel: Option<(Rect, DockPanelId)>,
}

/// Parameters describing one Visual Studio multi-tab panel container instance.
#[derive(Clone, Copy, Debug)]
pub struct DockPanelContainerSpec {
    pub rect: Rect,
    pub edge: Option<DockEdge>,
    pub active_panel: DockPanelId,
    /// When `true` (Auto-Hide flyout or Floating window), renders as a 12px floating Search-Studio card.
    /// When `false` (Docked sidebar), extends seamlessly inside the unified rounded sheet with straight 1px edges.
    pub floating_card: bool,
}

/// High-level action emitted by built-in dockable tool window bodies or layout mutations.
#[derive(Clone, Debug)]
pub enum DockAction {
    LayoutChanged,
    JumpToLine(usize),
    ClearAllBookmarks,
    ToggleBookmarkAtCaret,
    FindInFiles(FindInFilesEvent),
    OpenFileAtLine { path: PathBuf, line: usize },
}

#[cfg(test)]
mod tests {
    use egui::{Pos2, Rect};

    use crate::storage::{DockEdge, DockLayoutConfig, DockPanelId, DockPanelMode};

    use super::{
        DockDropTarget, DockRuntimeState, compute_dock_rects, detach_panel_floating, detect_drop_target, move_panel_to_edge, panel_mode,
        panels_on_edge, toggle_panel_pin,
    };

    #[test]
    fn dock_panels_swap_across_all_four_edges_float_and_auto_hide() {
        let total = Rect::from_min_max(Pos2::new(0.0, 34.0), Pos2::new(1280.0, 800.0));
        let mut layout = DockLayoutConfig::default();
        let mut runtime = DockRuntimeState::default();

        // Default Left has Explorer + Search; Right has Outline + Bookmarks.
        assert_eq!(panels_on_edge(&layout, DockEdge::Left), vec![DockPanelId::Explorer, DockPanelId::Search]);
        assert_eq!(panels_on_edge(&layout, DockEdge::Right), vec![DockPanelId::Outline, DockPanelId::Bookmarks]);

        // Same-edge tab drag-to-reorder swaps Explorer & Search cleanly.
        assert!(super::reorder_panel_on_edge(&mut layout, DockPanelId::Search, DockPanelId::Explorer));
        assert_eq!(panels_on_edge(&layout, DockEdge::Left), vec![DockPanelId::Search, DockPanelId::Explorer]);
        assert!(super::reorder_panel_on_edge(&mut layout, DockPanelId::Explorer, DockPanelId::Search));
        assert_eq!(panels_on_edge(&layout, DockEdge::Left), vec![DockPanelId::Explorer, DockPanelId::Search]);

        // Drag Outline from Right to Bottom -> forms Bottom dock bar and opens Outline there.
        move_panel_to_edge(&mut layout, &mut runtime, DockPanelId::Outline, DockEdge::Bottom);
        assert_eq!(panels_on_edge(&layout, DockEdge::Bottom), vec![DockPanelId::Outline]);
        assert_eq!(layout.active_bottom, Some(DockPanelId::Outline));
        let rects = compute_dock_rects(total, &layout, true);
        assert!(rects.bottom_bar.is_some());
        assert!(rects.bottom_panel.is_some());
        assert!(rects.center_rect.height() < total.height());

        // Drag Explorer from Left to Top -> forms Top dock bar.
        move_panel_to_edge(&mut layout, &mut runtime, DockPanelId::Explorer, DockEdge::Top);
        assert_eq!(panels_on_edge(&layout, DockEdge::Top), vec![DockPanelId::Explorer]);
        let rects2 = compute_dock_rects(total, &layout, true);
        assert!(rects2.top_bar.is_some());
        assert!(rects2.top_panel.is_some());

        // Toggle pin -> switches Outline to AutoHide and opens its overlay flyout without pushing editor.
        toggle_panel_pin(&mut layout, &mut runtime, DockPanelId::Outline);
        assert_eq!(panel_mode(&layout, DockPanelId::Outline), DockPanelMode::AutoHide);
        assert_eq!(runtime.flyout, Some((DockEdge::Bottom, DockPanelId::Outline)));

        // Detach Search into Floating window.
        detach_panel_floating(&mut layout, &mut runtime, DockPanelId::Search, Pos2::new(640.0, 400.0), total);
        assert_eq!(panel_mode(&layout, DockPanelId::Search), DockPanelMode::Floating);

        // Verify 4-edge drop detection + center Float detection.
        assert_eq!(detect_drop_target(Pos2::new(30.0, 400.0), total), DockDropTarget::Edge(DockEdge::Left));
        assert_eq!(detect_drop_target(Pos2::new(1250.0, 400.0), total), DockDropTarget::Edge(DockEdge::Right));
        assert_eq!(detect_drop_target(Pos2::new(640.0, 60.0), total), DockDropTarget::Edge(DockEdge::Top));
        assert_eq!(detect_drop_target(Pos2::new(640.0, 770.0), total), DockDropTarget::Edge(DockEdge::Bottom));
        assert_eq!(detect_drop_target(Pos2::new(640.0, 400.0), total), DockDropTarget::Float);
    }
}
