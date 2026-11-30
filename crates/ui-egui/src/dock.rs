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

use std::path::PathBuf;

use egui::{
    Align, Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Layout, Margin, Order, Pos2, Rect, RichText, ScrollArea, Sense,
    Shadow, Stroke, TextEdit, Ui, Vec2,
};
use textcraft_engine::Document;

use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::panels::{FindInFilesEvent, FindInFilesState};
use crate::split::TAB_BAR_HEIGHT;
use crate::storage::{DockEdge, DockLayoutConfig, DockPanelId, DockPanelMode};
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

/// Width of Left and Right vertical activity rails in logical points.
pub const RAIL_WIDTH: f32 = 36.0;
/// Height of Top and Bottom horizontal tool-window tab strips in logical points.
pub const HORIZ_RAIL_HEIGHT: f32 = 28.0;
const DRAG_ACTIVATION_PX: f32 = 6.0;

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
    drag: Option<DockDrag>,
    /// Active resize drag on a floating window's bottom-right corner grip.
    float_resize: Option<FloatResize>,
}

#[derive(Clone, Copy, Debug)]
struct DockDrag {
    panel: DockPanelId,
    origin: Pos2,
    pointer: Pos2,
    grab_offset: Vec2,
    active: bool,
    from_floating: bool,
}

#[derive(Clone, Copy, Debug)]
struct FloatResize {
    panel: DockPanelId,
    origin: Pos2,
    start_size: Vec2,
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

/// Ordered panels belonging to `edge` (excluding detached `Floating` windows).
#[must_use]
pub fn panels_on_edge(layout: &DockLayoutConfig, edge: DockEdge) -> Vec<DockPanelId> {
    let mut entries: Vec<(u8, DockPanelId)> =
        layout.panels.iter().filter(|p| p.mode != DockPanelMode::Floating && p.edge == edge).map(|p| (p.order, p.id)).collect();
    entries.sort_by_key(|(ord, _)| *ord);
    entries.into_iter().map(|(_, id)| id).collect()
}

/// Returns the persisted mode of `panel` inside `layout`.
#[must_use]
pub fn panel_mode(layout: &DockLayoutConfig, panel: DockPanelId) -> DockPanelMode {
    layout.panels.iter().find(|p| p.id == panel).map_or(DockPanelMode::Docked, |p| p.mode)
}

/// Opens or toggles a specific tool window (used by keyboard shortcuts / TitleBar / Menu actions).
pub fn toggle_panel(layout: &mut DockLayoutConfig, runtime: &mut DockRuntimeState, panel: DockPanelId) {
    layout.ensure_all_panels();
    let Some(st) = layout.panels.iter_mut().find(|p| p.id == panel) else {
        return;
    };
    let edge = st.edge;
    match st.mode {
        DockPanelMode::Floating => {
            st.float_open = !st.float_open;
        }
        DockPanelMode::AutoHide => {
            if runtime.flyout == Some((edge, panel)) {
                runtime.flyout = None;
            } else {
                runtime.flyout = Some((edge, panel));
            }
        }
        DockPanelMode::Docked => {
            let slot = layout.active_on_mut(edge);
            if *slot == Some(panel) {
                *slot = None;
            } else {
                *slot = Some(panel);
                if runtime.flyout.is_some_and(|(e, _)| e == edge) {
                    runtime.flyout = None;
                }
            }
        }
    }
}

/// Ensures `panel` is visible (expanding its dock, opening its auto-hide flyout, or showing its floating window).
pub fn reveal_panel(layout: &mut DockLayoutConfig, runtime: &mut DockRuntimeState, panel: DockPanelId) {
    layout.ensure_all_panels();
    let Some(st) = layout.panels.iter_mut().find(|p| p.id == panel) else {
        return;
    };
    let edge = st.edge;
    match st.mode {
        DockPanelMode::Floating => st.float_open = true,
        DockPanelMode::AutoHide => runtime.flyout = Some((edge, panel)),
        DockPanelMode::Docked => *layout.active_on_mut(edge) = Some(panel),
    }
}

/// Toggles `panel` between `Docked` (pinned) and `AutoHide` (unpinned flyout), matching Visual Studio's pin button.
pub fn toggle_panel_pin(layout: &mut DockLayoutConfig, runtime: &mut DockRuntimeState, panel: DockPanelId) {
    layout.ensure_all_panels();
    let Some(st) = layout.panels.iter_mut().find(|p| p.id == panel) else {
        return;
    };
    let edge = st.edge;
    match st.mode {
        DockPanelMode::Docked => {
            st.mode = DockPanelMode::AutoHide;
            if layout.active_on(edge) == Some(panel) {
                *layout.active_on_mut(edge) = None;
            }
            runtime.flyout = Some((edge, panel));
        }
        DockPanelMode::AutoHide | DockPanelMode::Floating => {
            st.mode = DockPanelMode::Docked;
            st.float_open = false;
            *layout.active_on_mut(edge) = Some(panel);
            if runtime.flyout.is_some_and(|(_, p)| p == panel) {
                runtime.flyout = None;
            }
        }
    }
}

/// Toggles `panel` between `Floating` and `Docked` on its remembered edge.
pub fn toggle_panel_float(layout: &mut DockLayoutConfig, runtime: &mut DockRuntimeState, panel: DockPanelId, total_rect: Rect) {
    layout.ensure_all_panels();
    let Some(st) = layout.panels.iter_mut().find(|p| p.id == panel) else {
        return;
    };
    let edge = st.edge;
    if st.mode == DockPanelMode::Floating {
        st.mode = DockPanelMode::Docked;
        st.float_open = false;
        *layout.active_on_mut(edge) = Some(panel);
    } else {
        st.mode = DockPanelMode::Floating;
        st.float_open = true;
        let w = f32::from(st.float_rect[2]).clamp(240.0, 520.0);
        let h = f32::from(st.float_rect[3]).clamp(220.0, 560.0);
        let cx = (total_rect.center().x - w * 0.5).clamp(total_rect.min.x + 24.0, (total_rect.max.x - w - 24.0).max(total_rect.min.x + 24.0));
        let cy = (total_rect.center().y - h * 0.5).clamp(total_rect.min.y + 24.0, (total_rect.max.y - h - 24.0).max(total_rect.min.y + 24.0));
        st.float_rect = [cx.round() as i16, cy.round() as i16, w.round() as i16, h.round() as i16];
        if layout.active_on(edge) == Some(panel) {
            *layout.active_on_mut(edge) =
                panels_on_edge(layout, edge).into_iter().find(|&id| id != panel && panel_mode(layout, id) == DockPanelMode::Docked);
        }
        if runtime.flyout.is_some_and(|(_, p)| p == panel) {
            runtime.flyout = None;
        }
    }
}

/// Moves `panel` cleanly onto `target_edge` as a pinned docked panel, updating active edge tabs.
pub fn move_panel_to_edge(layout: &mut DockLayoutConfig, runtime: &mut DockRuntimeState, panel: DockPanelId, target_edge: DockEdge) {
    layout.ensure_all_panels();
    let old_edge = layout.panels.iter().find(|p| p.id == panel).map(|p| p.edge);
    let next_order = layout.panels.iter().filter(|p| p.edge == target_edge && p.id != panel).count() as u8;
    if let Some(st) = layout.panels.iter_mut().find(|p| p.id == panel) {
        st.edge = target_edge;
        st.order = next_order;
        st.mode = DockPanelMode::Docked;
        st.float_open = false;
    }
    if let Some(prev) = old_edge
        && prev != target_edge
        && layout.active_on(prev) == Some(panel)
    {
        let fallback = panels_on_edge(layout, prev).into_iter().find(|&id| panel_mode(layout, id) == DockPanelMode::Docked);
        *layout.active_on_mut(prev) = fallback;
    }
    *layout.active_on_mut(target_edge) = Some(panel);
    if runtime.flyout.is_some_and(|(_, p)| p == panel) {
        runtime.flyout = None;
    }
}

/// Detaches `panel` into a Floating window centered around `drop_pos` inside `total_rect`.
pub fn detach_panel_floating(layout: &mut DockLayoutConfig, runtime: &mut DockRuntimeState, panel: DockPanelId, drop_pos: Pos2, total_rect: Rect) {
    layout.ensure_all_panels();
    let old_edge = layout.panels.iter().find(|p| p.id == panel).map(|p| p.edge);
    if let Some(st) = layout.panels.iter_mut().find(|p| p.id == panel) {
        let w = f32::from(st.float_rect[2]).clamp(260.0, 520.0);
        let h = f32::from(st.float_rect[3]).clamp(240.0, 560.0);
        let x = (drop_pos.x - w * 0.5).clamp(total_rect.min.x + 12.0, (total_rect.max.x - w - 12.0).max(total_rect.min.x + 12.0));
        let y = (drop_pos.y - 16.0).clamp(total_rect.min.y + 12.0, (total_rect.max.y - h - 12.0).max(total_rect.min.y + 12.0));
        st.mode = DockPanelMode::Floating;
        st.float_open = true;
        st.float_rect = [x.round() as i16, y.round() as i16, w.round() as i16, h.round() as i16];
    }
    if let Some(prev) = old_edge
        && layout.active_on(prev) == Some(panel)
    {
        let fallback = panels_on_edge(layout, prev).into_iter().find(|&id| panel_mode(layout, id) == DockPanelMode::Docked);
        *layout.active_on_mut(prev) = fallback;
    }
    if runtime.flyout.is_some_and(|(_, p)| p == panel) {
        runtime.flyout = None;
    }
}

/// Detects whether dragging a panel to `pointer` inside `total_rect` snaps to Left/Right/Top/Bottom or Floats.
#[must_use]
pub fn detect_drop_target(pointer: Pos2, total_rect: Rect) -> DockDropTarget {
    let w = total_rect.width().max(1.0);
    let h = total_rect.height().max(1.0);
    let edge_x = (w * 0.14).clamp(56.0, 128.0);
    let edge_y = (h * 0.15).clamp(48.0, 112.0);

    let d_left = (pointer.x - total_rect.min.x).max(0.0);
    let d_right = (total_rect.max.x - pointer.x).max(0.0);
    let d_top = (pointer.y - total_rect.min.y).max(0.0);
    let d_bottom = (total_rect.max.y - pointer.y).max(0.0);

    // Check compass badge direct hit zones first so users can aim directly at Visual Studio dock icons.
    for edge in DockEdge::ALL {
        if compass_badge_rect(*edge, total_rect).expand(8.0).contains(pointer) {
            return DockDropTarget::Edge(*edge);
        }
    }

    let mut best: Option<(f32, DockEdge)> = None;
    for (dist, limit, edge) in
        [(d_left, edge_x, DockEdge::Left), (d_right, edge_x, DockEdge::Right), (d_top, edge_y, DockEdge::Top), (d_bottom, edge_y, DockEdge::Bottom)]
    {
        if dist <= limit {
            let norm = dist / limit;
            if best.is_none_or(|(b, _)| norm < b) {
                best = Some((norm, edge));
            }
        }
    }
    best.map_or(DockDropTarget::Float, |(_, edge)| DockDropTarget::Edge(edge))
}

fn compass_badge_rect(edge: DockEdge, total_rect: Rect) -> Rect {
    let c = total_rect.center();
    let center = match edge {
        DockEdge::Left => Pos2::new(total_rect.min.x + 56.0, c.y),
        DockEdge::Right => Pos2::new(total_rect.max.x - 56.0, c.y),
        DockEdge::Top => Pos2::new(c.x, total_rect.min.y + 44.0),
        DockEdge::Bottom => Pos2::new(c.x, total_rect.max.y - 44.0),
    };
    Rect::from_center_size(center, Vec2::splat(36.0))
}

/// Computes exact screen rectangles for all 4 edge rails, expanded docked panels, and the center editor area.
#[must_use]
pub fn compute_dock_rects(total_rect: Rect, layout: &DockLayoutConfig, rails_visible: bool) -> DockWorkspaceRects {
    if !rails_visible {
        return DockWorkspaceRects {
            total_rect,
            center_rect: total_rect,
            left_rail: None,
            right_rail: None,
            top_bar: None,
            bottom_bar: None,
            left_panel: None,
            right_panel: None,
            top_panel: None,
            bottom_panel: None,
        };
    }

    let left_ids = panels_on_edge(layout, DockEdge::Left);
    let right_ids = panels_on_edge(layout, DockEdge::Right);
    let top_ids = panels_on_edge(layout, DockEdge::Top);
    let bottom_ids = panels_on_edge(layout, DockEdge::Bottom);

    let mut min_x = total_rect.min.x;
    let mut max_x = total_rect.max.x;
    let mut min_y = total_rect.min.y;
    let mut max_y = total_rect.max.y;

    let left_rail = (!left_ids.is_empty()).then(|| {
        let r = Rect::from_min_max(Pos2::new(min_x, min_y), Pos2::new((min_x + RAIL_WIDTH).min(max_x), max_y));
        min_x = r.max.x;
        r
    });
    let right_rail = (!right_ids.is_empty()).then(|| {
        let r = Rect::from_min_max(Pos2::new((max_x - RAIL_WIDTH).max(min_x), min_y), Pos2::new(max_x, max_y));
        max_x = r.min.x;
        r
    });

    let top_bar = (!top_ids.is_empty()).then(|| {
        let r = Rect::from_min_max(Pos2::new(min_x, min_y), Pos2::new(max_x, (min_y + HORIZ_RAIL_HEIGHT).min(max_y)));
        min_y = r.max.y;
        r
    });
    let bottom_bar = (!bottom_ids.is_empty()).then(|| {
        let r = Rect::from_min_max(Pos2::new(min_x, (max_y - HORIZ_RAIL_HEIGHT).max(min_y)), Pos2::new(max_x, max_y));
        max_y = r.min.y;
        r
    });

    let max_side_w = ((max_x - min_x) * 0.36).max(160.0);
    let active_left_docked = layout.active_left.filter(|&id| left_ids.contains(&id) && panel_mode(layout, id) == DockPanelMode::Docked);
    let left_panel = active_left_docked.map(|id| {
        let w = layout.extent_of(DockEdge::Left).clamp(160.0, max_side_w).min((max_x - min_x - 200.0).max(0.0));
        let r = Rect::from_min_max(Pos2::new(min_x, min_y), Pos2::new(min_x + w, max_y));
        min_x = r.max.x;
        (r, id)
    });

    let active_right_docked = layout.active_right.filter(|&id| right_ids.contains(&id) && panel_mode(layout, id) == DockPanelMode::Docked);
    let right_panel = active_right_docked.map(|id| {
        let w = layout.extent_of(DockEdge::Right).clamp(160.0, max_side_w).min((max_x - min_x - 200.0).max(0.0));
        let r = Rect::from_min_max(Pos2::new(max_x - w, min_y), Pos2::new(max_x, max_y));
        max_x = r.min.x;
        (r, id)
    });

    let max_vert_h = ((max_y - min_y) * 0.42).max(110.0);
    let active_top_docked = layout.active_top.filter(|&id| top_ids.contains(&id) && panel_mode(layout, id) == DockPanelMode::Docked);
    let top_panel = active_top_docked.map(|id| {
        let h = layout.extent_of(DockEdge::Top).clamp(110.0, max_vert_h).min((max_y - min_y - 140.0).max(0.0));
        let r = Rect::from_min_max(Pos2::new(min_x, min_y), Pos2::new(max_x, min_y + h));
        min_y = r.max.y;
        (r, id)
    });

    let active_bottom_docked = layout.active_bottom.filter(|&id| bottom_ids.contains(&id) && panel_mode(layout, id) == DockPanelMode::Docked);
    let bottom_panel = active_bottom_docked.map(|id| {
        let h = layout.extent_of(DockEdge::Bottom).clamp(110.0, max_vert_h).min((max_y - min_y - 140.0).max(0.0));
        let r = Rect::from_min_max(Pos2::new(min_x, max_y - h), Pos2::new(max_x, max_y));
        max_y = r.min.y;
        (r, id)
    });

    let center_rect = Rect::from_min_max(Pos2::new(min_x, min_y), Pos2::new(max_x.max(min_x), max_y.max(min_y)));
    DockWorkspaceRects { total_rect, center_rect, left_rail, right_rail, top_bar, bottom_bar, left_panel, right_panel, top_panel, bottom_panel }
}

/// Renders all visible edge rails (Left, Right, Top, Bottom), handling click-to-toggle & drag-to-move.
pub fn render_dock_rails(
    ui: &mut Ui,
    rects: &DockWorkspaceRects,
    layout: &mut DockLayoutConfig,
    runtime: &mut DockRuntimeState,
    palette: &EditorPalette,
) -> bool {
    if ui.is_sizing_pass() {
        return false;
    }
    let mut changed = false;
    for (edge, maybe_rect) in
        [(DockEdge::Left, rects.left_rail), (DockEdge::Right, rects.right_rail), (DockEdge::Top, rects.top_bar), (DockEdge::Bottom, rects.bottom_bar)]
    {
        let Some(rail_rect) = maybe_rect else {
            continue;
        };
        if render_single_rail(ui, edge, rail_rect, layout, runtime, palette) {
            changed = true;
        }
    }
    changed
}

fn render_single_rail(
    ui: &mut Ui,
    edge: DockEdge,
    rail_rect: Rect,
    layout: &mut DockLayoutConfig,
    runtime: &mut DockRuntimeState,
    palette: &EditorPalette,
) -> bool {
    let mut changed = false;
    let painter = ui.painter();
    painter.rect_filled(rail_rect, 0.0, palette.chrome_bg);
    let divider = match edge {
        DockEdge::Left => [Pos2::new(rail_rect.max.x - 0.5, rail_rect.min.y), Pos2::new(rail_rect.max.x - 0.5, rail_rect.max.y)],
        DockEdge::Right => [Pos2::new(rail_rect.min.x + 0.5, rail_rect.min.y), Pos2::new(rail_rect.min.x + 0.5, rail_rect.max.y)],
        DockEdge::Top => [Pos2::new(rail_rect.min.x, rail_rect.max.y - 0.5), Pos2::new(rail_rect.max.x, rail_rect.max.y - 0.5)],
        DockEdge::Bottom => [Pos2::new(rail_rect.min.x, rail_rect.min.y + 0.5), Pos2::new(rail_rect.max.x, rail_rect.min.y + 0.5)],
    };
    painter.line_segment(divider, Stroke::new(1.0, palette.gutter_divider));

    let panels = panels_on_edge(layout, edge);
    let mut cursor = if edge.is_vertical() { rail_rect.min.y + 8.0 } else { rail_rect.min.x + 8.0 };

    for panel in panels {
        let mode = panel_mode(layout, panel);
        let is_active = (mode == DockPanelMode::Docked && layout.active_on(edge) == Some(panel))
            || (mode == DockPanelMode::AutoHide && runtime.flyout == Some((edge, panel)));

        let btn_rect = if edge.is_vertical() {
            let r = Rect::from_center_size(Pos2::new(rail_rect.center().x, cursor + 14.0), Vec2::splat(28.0));
            cursor += 34.0;
            r
        } else {
            let label = panel.title();
            let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), FontId::proportional(11.5), palette.text_normal).size().x);
            let w = (text_w + 34.0).round().max(64.0);
            let r = Rect::from_center_size(Pos2::new(cursor + w * 0.5, rail_rect.center().y), Vec2::new(w, 22.0));
            cursor += w + 5.0;
            r
        };

        let resp = ui.interact(btn_rect, ui.make_persistent_id(("dock_rail_btn", edge as u8, panel as u8)), Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, panel.title()));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        if is_active {
            paint_smooth_rounded_rect(ui.painter(), btn_rect, UiRadius::SM, palette.accent_soft, Stroke::NONE);
            let bar = match edge {
                DockEdge::Left => Rect::from_min_size(Pos2::new(rail_rect.min.x, btn_rect.min.y + 4.0), Vec2::new(2.5, btn_rect.height() - 8.0)),
                DockEdge::Right => {
                    Rect::from_min_size(Pos2::new(rail_rect.max.x - 2.5, btn_rect.min.y + 4.0), Vec2::new(2.5, btn_rect.height() - 8.0))
                }
                DockEdge::Top => Rect::from_min_size(Pos2::new(btn_rect.min.x + 6.0, rail_rect.min.y), Vec2::new(btn_rect.width() - 12.0, 2.5)),
                DockEdge::Bottom => {
                    Rect::from_min_size(Pos2::new(btn_rect.min.x + 6.0, rail_rect.max.y - 2.5), Vec2::new(btn_rect.width() - 12.0, 2.5))
                }
            };
            ui.painter().rect_filled(bar, 1.0, palette.accent_solid);
        } else if resp.hovered() {
            paint_smooth_rounded_rect(ui.painter(), btn_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
        }

        let ink = if is_active {
            palette.accent_text
        } else if resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };

        if edge.is_vertical() {
            paint_lucide_icon(ui.ctx(), ui.painter(), btn_rect.center(), 16.0, panel.icon(), ink);
            if mode == DockPanelMode::AutoHide {
                // Subtle corner dot signals Auto-Hide mode at a glance.
                ui.painter().circle_filled(Pos2::new(btn_rect.max.x - 4.0, btn_rect.min.y + 4.0), 2.0, palette.gutter_text);
            }
        } else {
            paint_lucide_icon(ui.ctx(), ui.painter(), Pos2::new(btn_rect.min.x + 12.0, btn_rect.center().y), 13.5, panel.icon(), ink);
            ui.painter().text(
                Pos2::new(btn_rect.min.x + 23.0, btn_rect.center().y),
                Align2::LEFT_CENTER,
                panel.title(),
                FontId::proportional(11.5),
                ink,
            );
        }

        let tip_place = match edge {
            DockEdge::Left => TooltipPlacement::Right,
            DockEdge::Right => TooltipPlacement::Left,
            DockEdge::Top => TooltipPlacement::Below,
            DockEdge::Bottom => TooltipPlacement::Above,
        };
        if runtime.drag.is_none() {
            show_codex_tooltip_placed(ui, &resp, panel.title(), None, tip_place, palette);
        }

        if resp.clicked() {
            toggle_panel(layout, runtime, panel);
            changed = true;
        }
        if resp.drag_started()
            && let Some(ptr) = ui.ctx().pointer_interact_pos()
        {
            runtime.drag = Some(DockDrag { panel, origin: ptr, pointer: ptr, grab_offset: Vec2::ZERO, active: false, from_floating: false });
        }
    }
    changed
}

/// Parameters describing one Visual Studio multi-tab panel container instance.
#[derive(Clone, Copy, Debug)]
pub struct DockPanelContainerSpec {
    pub rect: Rect,
    pub edge: Option<DockEdge>,
    pub active_panel: DockPanelId,
}

/// Renders one Visual Studio multi-tab panel container (used for Docked, Auto-Hide Flyout, and Floating panels),
/// invoking `render_body` inside its clipped body rectangle.
pub fn show_dock_panel_container(
    ui: &mut Ui,
    spec: DockPanelContainerSpec,
    layout: &mut DockLayoutConfig,
    runtime: &mut DockRuntimeState,
    palette: &EditorPalette,
    render_body: impl FnOnce(&mut Ui, Rect),
) -> bool {
    let panel_rect = spec.rect;
    if ui.is_sizing_pass() {
        return false;
    }
    let edge_or_floating = spec.edge;
    let active_panel = spec.active_panel;
    let mut layout_changed = false;
    ui.painter().rect_filled(panel_rect, 0.0, palette.gutter_bg);

    let header_rect = Rect::from_min_size(panel_rect.min, Vec2::new(panel_rect.width(), TAB_BAR_HEIGHT.min(panel_rect.height())));
    let body_rect = Rect::from_min_max(Pos2::new(panel_rect.min.x, header_rect.max.y), panel_rect.max);

    ui.painter().rect_filled(header_rect, 0.0, palette.chrome_bg);
    ui.painter().line_segment(
        [Pos2::new(header_rect.min.x, header_rect.max.y - 0.5), Pos2::new(header_rect.max.x, header_rect.max.y - 0.5)],
        Stroke::new(1.0, palette.gutter_divider),
    );

    // Right-aligned header action buttons: Pin/Auto-Hide, Float/Dock, Close.
    let mode = panel_mode(layout, active_panel);
    let mut btn_right = header_rect.max.x - 6.0;
    let cy = header_rect.center().y.round();

    let close_rect = Rect::from_center_size(Pos2::new(btn_right - 11.0, cy), Vec2::splat(22.0));
    btn_right = close_rect.min.x - 2.0;
    let float_rect = Rect::from_center_size(Pos2::new(btn_right - 11.0, cy), Vec2::splat(22.0));
    btn_right = float_rect.min.x - 2.0;
    let pin_rect = Rect::from_center_size(Pos2::new(btn_right - 11.0, cy), Vec2::splat(22.0));
    let tabs_max_x = pin_rect.min.x - 6.0;

    let close_resp = paint_header_action(ui, close_rect, ("dock_hdr_close", active_panel as u8), LucideIcon::X, tr("Hide Panel"), false, palette);
    if close_resp.clicked() {
        match mode {
            DockPanelMode::Floating => {
                if let Some(st) = layout.panels.iter_mut().find(|p| p.id == active_panel) {
                    st.float_open = false;
                }
            }
            DockPanelMode::AutoHide => runtime.flyout = None,
            DockPanelMode::Docked => {
                if let Some(edge) = edge_or_floating {
                    *layout.active_on_mut(edge) = None;
                }
            }
        }
        layout_changed = true;
    }

    let float_tip = if mode == DockPanelMode::Floating { tr("Dock Panel") } else { tr("Float Panel") };
    let float_resp = paint_header_action(
        ui,
        float_rect,
        ("dock_hdr_float", active_panel as u8),
        LucideIcon::ExternalLink,
        float_tip,
        mode == DockPanelMode::Floating,
        palette,
    );
    if float_resp.clicked() {
        toggle_panel_float(layout, runtime, active_panel, ui.ctx().content_rect());
        layout_changed = true;
    }

    let is_pinned = mode == DockPanelMode::Docked;
    let pin_icon = if is_pinned { LucideIcon::Pin } else { LucideIcon::PinOff };
    let pin_tip = if is_pinned { tr("Auto-Hide Panel") } else { tr("Pin (Dock) Panel") };
    let pin_resp = paint_header_action(ui, pin_rect, ("dock_hdr_pin", active_panel as u8), pin_icon, pin_tip, is_pinned, palette);
    if pin_resp.clicked() {
        toggle_panel_pin(layout, runtime, active_panel);
        layout_changed = true;
    }

    // Left side: multi-tab strip (for Docked / AutoHide edges) or draggable floating header title.
    let tabs: Vec<DockPanelId> = match edge_or_floating {
        Some(edge) => panels_on_edge(layout, edge),
        None => vec![active_panel],
    };
    let mut tab_x = header_rect.min.x + 6.0;
    for tab_id in tabs {
        let is_cur = tab_id == active_panel;
        let label = tab_id.title();
        let tw = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), FontId::proportional(11.5), palette.text_normal).size().x);
        let tab_w = (tw + 28.0).round().min((tabs_max_x - tab_x).max(0.0));
        if tab_w < 26.0 {
            break;
        }
        let tab_rect = Rect::from_center_size(Pos2::new(tab_x + tab_w * 0.5, cy), Vec2::new(tab_w, 22.0));
        let tab_resp = ui.interact(
            tab_rect,
            ui.make_persistent_id(("dock_hdr_tab", tab_id as u8, edge_or_floating.map_or(9u8, |e| e as u8))),
            Sense::click_and_drag(),
        );
        if tab_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if is_cur {
            paint_smooth_rounded_rect(ui.painter(), tab_rect, UiRadius::SM, palette.card_bg, Stroke::new(1.0, palette.card_border));
        } else if tab_resp.hovered() {
            paint_smooth_rounded_rect(ui.painter(), tab_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
        }
        let ink = if is_cur { palette.text_normal } else { palette.text_muted };
        paint_lucide_icon(
            ui.ctx(),
            ui.painter(),
            Pos2::new(tab_rect.min.x + 11.0, cy),
            13.0,
            tab_id.icon(),
            if is_cur { palette.accent_text } else { ink },
        );
        if tab_w >= 46.0 {
            ui.painter().text(Pos2::new(tab_rect.min.x + 21.0, cy), Align2::LEFT_CENTER, label, FontId::proportional(11.5), ink);
        }
        if tab_resp.clicked()
            && !is_cur
            && let Some(edge) = edge_or_floating
        {
            if panel_mode(layout, tab_id) == DockPanelMode::AutoHide {
                runtime.flyout = Some((edge, tab_id));
            } else {
                *layout.active_on_mut(edge) = Some(tab_id);
                if runtime.flyout.is_some_and(|(e, _)| e == edge) {
                    runtime.flyout = None;
                }
            }
            layout_changed = true;
        }
        if tab_resp.drag_started()
            && let Some(ptr) = ui.ctx().pointer_interact_pos()
        {
            runtime.drag = Some(DockDrag {
                panel: tab_id,
                origin: ptr,
                pointer: ptr,
                grab_offset: ptr - panel_rect.min,
                active: false,
                from_floating: edge_or_floating.is_none(),
            });
        }
        tab_x = tab_rect.max.x + 4.0;
    }

    // Empty header space also drags the active panel (natural Visual Studio floating/re-dock feel).
    if tabs_max_x > tab_x + 8.0 {
        let drag_band = Rect::from_min_max(Pos2::new(tab_x, header_rect.min.y), Pos2::new(tabs_max_x, header_rect.max.y));
        let band_resp = ui.interact(drag_band, ui.make_persistent_id(("dock_hdr_drag_band", active_panel as u8)), Sense::drag());
        if band_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        if band_resp.drag_started()
            && let Some(ptr) = ui.ctx().pointer_interact_pos()
        {
            runtime.drag = Some(DockDrag {
                panel: active_panel,
                origin: ptr,
                pointer: ptr,
                grab_offset: ptr - panel_rect.min,
                active: false,
                from_floating: edge_or_floating.is_none(),
            });
        }
    }

    if body_rect.width() > 4.0 && body_rect.height() > 4.0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect).id_salt(("dock_panel_body", active_panel as u8)), |ui| {
            ui.set_clip_rect(body_rect);
            render_body(ui, body_rect);
        });
    }

    layout_changed
}

fn paint_header_action(
    ui: &mut Ui,
    rect: Rect,
    id_salt: (&str, u8),
    icon: LucideIcon,
    tooltip: &str,
    active: bool,
    palette: &EditorPalette,
) -> egui::Response {
    let resp = ui.interact(rect, ui.make_persistent_id(id_salt), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
    }
    let ink = if active && resp.hovered() {
        palette.accent_text
    } else if resp.hovered() {
        palette.text_normal
    } else if active {
        palette.accent_text
    } else {
        palette.text_muted
    };
    paint_lucide_icon(ui.ctx(), ui.painter(), rect.center(), 13.5, icon, ink);
    show_codex_tooltip_placed(ui, &resp, tooltip, None, TooltipPlacement::Below, palette);
    resp
}

/// Renders an interactive splitter along a docked panel edge and updates its persisted extent.
pub fn show_dock_edge_splitter(ui: &mut Ui, edge: DockEdge, panel_rect: Rect, layout: &mut DockLayoutConfig, palette: &EditorPalette) -> bool {
    if ui.is_sizing_pass() {
        return false;
    }
    let (hit, seg) = match edge {
        DockEdge::Left => {
            let x = panel_rect.max.x;
            (
                Rect::from_min_max(Pos2::new(x - 4.0, panel_rect.min.y), Pos2::new(x + 4.0, panel_rect.max.y)),
                [Pos2::new(x, panel_rect.min.y), Pos2::new(x, panel_rect.max.y)],
            )
        }
        DockEdge::Right => {
            let x = panel_rect.min.x;
            (
                Rect::from_min_max(Pos2::new(x - 4.0, panel_rect.min.y), Pos2::new(x + 4.0, panel_rect.max.y)),
                [Pos2::new(x, panel_rect.min.y), Pos2::new(x, panel_rect.max.y)],
            )
        }
        DockEdge::Top => {
            let y = panel_rect.max.y;
            (
                Rect::from_min_max(Pos2::new(panel_rect.min.x, y - 4.0), Pos2::new(panel_rect.max.x, y + 4.0)),
                [Pos2::new(panel_rect.min.x, y), Pos2::new(panel_rect.max.x, y)],
            )
        }
        DockEdge::Bottom => {
            let y = panel_rect.min.y;
            (
                Rect::from_min_max(Pos2::new(panel_rect.min.x, y - 4.0), Pos2::new(panel_rect.max.x, y + 4.0)),
                [Pos2::new(panel_rect.min.x, y), Pos2::new(panel_rect.max.x, y)],
            )
        }
    };
    let resp = ui.interact(hit, ui.make_persistent_id(("dock_edge_splitter", edge as u8)), Sense::click_and_drag());
    let active = resp.hovered() || resp.dragged();
    if active {
        ui.ctx().set_cursor_icon(if edge.is_vertical() { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
    }
    let stroke = if active { Stroke::new(2.0, palette.accent_solid) } else { Stroke::new(1.0, palette.gutter_divider) };
    ui.painter().line_segment(seg, stroke);

    if resp.double_clicked() {
        let def = match edge {
            DockEdge::Left => 244.0,
            DockEdge::Right => 248.0,
            DockEdge::Top => 180.0,
            DockEdge::Bottom => 196.0,
        };
        layout.set_extent_of(edge, def);
        return true;
    }
    if resp.dragged() {
        let delta = resp.drag_delta();
        let next = match edge {
            DockEdge::Left => layout.extent_of(edge) + delta.x,
            DockEdge::Right => layout.extent_of(edge) - delta.x,
            DockEdge::Top => layout.extent_of(edge) + delta.y,
            DockEdge::Bottom => layout.extent_of(edge) - delta.y,
        };
        layout.set_extent_of(edge, next);
        return true;
    }
    false
}

/// Renders the Auto-Hide flyout overlay (when an unpinned rail button is active) cleanly above the editor.
pub fn show_auto_hide_flyout(
    ctx: &egui::Context,
    rects: &DockWorkspaceRects,
    layout: &mut DockLayoutConfig,
    runtime: &mut DockRuntimeState,
    palette: &EditorPalette,
    render_panel: impl FnMut(&mut Ui, DockPanelId, Rect),
) -> bool {
    let Some((edge, panel)) = runtime.flyout else {
        return false;
    };
    if panel_mode(layout, panel) != DockPanelMode::AutoHide {
        runtime.flyout = None;
        return false;
    }
    let mut render_panel = render_panel;
    let flyout_rect = match edge {
        DockEdge::Left => {
            let x = rects.left_rail.map_or(rects.total_rect.min.x, |r| r.max.x);
            let w = layout.extent_of(DockEdge::Left).clamp(200.0, 420.0);
            Rect::from_min_size(Pos2::new(x, rects.total_rect.min.y), Vec2::new(w, rects.total_rect.height()))
        }
        DockEdge::Right => {
            let x = rects.right_rail.map_or(rects.total_rect.max.x, |r| r.min.x);
            let w = layout.extent_of(DockEdge::Right).clamp(200.0, 420.0);
            Rect::from_min_size(Pos2::new(x - w, rects.total_rect.min.y), Vec2::new(w, rects.total_rect.height()))
        }
        DockEdge::Top => {
            let y = rects.top_bar.map_or(rects.total_rect.min.y, |r| r.max.y);
            let h = layout.extent_of(DockEdge::Top).clamp(140.0, 320.0);
            Rect::from_min_size(Pos2::new(rects.center_rect.min.x, y), Vec2::new(rects.center_rect.width(), h))
        }
        DockEdge::Bottom => {
            let y = rects.bottom_bar.map_or(rects.total_rect.max.y, |r| r.min.y);
            let h = layout.extent_of(DockEdge::Bottom).clamp(140.0, 320.0);
            Rect::from_min_size(Pos2::new(rects.center_rect.min.x, y - h), Vec2::new(rects.center_rect.width(), h))
        }
    };

    let mut changed = false;
    let shadow = Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 140 } else { 42 }) };
    let _ =
        Area::new(Id::NULL.with("textcraft_dock_autohide_flyout")).order(Order::Middle).fade_in(false).fixed_pos(flyout_rect.min).show(ctx, |ui| {
            let (local_rect, _) = ui.allocate_exact_size(flyout_rect.size(), Sense::hover());
            ui.painter().add(shadow.as_shape(local_rect, CornerRadius::same(4)));
            if show_dock_panel_container(
                ui,
                DockPanelContainerSpec { rect: local_rect, edge: Some(edge), active_panel: panel },
                layout,
                runtime,
                palette,
                |ui, body_r| {
                    render_panel(ui, panel, body_r);
                },
            ) {
                changed = true;
            }
            ui.painter().rect_stroke(local_rect, CornerRadius::same(2), Stroke::new(1.0, palette.card_border), egui::StrokeKind::Inside);
        });

    // Auto-hide smoothly when clicking outside the flyout & its rail, or pressing Escape.
    let esc = ctx.input(|i| i.key_pressed(Key::Escape));
    let clicked_outside = ctx.input(|i| i.pointer.primary_pressed())
        && ctx.pointer_interact_pos().is_some_and(|p| {
            let rail = match edge {
                DockEdge::Left => rects.left_rail,
                DockEdge::Right => rects.right_rail,
                DockEdge::Top => rects.top_bar,
                DockEdge::Bottom => rects.bottom_bar,
            };
            !flyout_rect.contains(p) && !rail.is_some_and(|r| r.contains(p))
        });
    if esc || (clicked_outside && runtime.drag.is_none()) {
        runtime.flyout = None;
    }
    changed
}

/// Renders all open Floating tool windows with drag-to-move, bottom-right resize grip, and re-docking support.
pub fn show_floating_dock_windows(
    ctx: &egui::Context,
    total_rect: Rect,
    layout: &mut DockLayoutConfig,
    runtime: &mut DockRuntimeState,
    palette: &EditorPalette,
    mut render_panel: impl FnMut(&mut Ui, DockPanelId, Rect),
) -> bool {
    let floating_panels: Vec<(DockPanelId, [i16; 4])> =
        layout.panels.iter().filter(|p| p.mode == DockPanelMode::Floating && p.float_open).map(|p| (p.id, p.float_rect)).collect();
    if floating_panels.is_empty() {
        return false;
    }

    let mut changed = false;
    let shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 150 } else { 46 }) };

    for (panel, fr) in floating_panels {
        let w = f32::from(fr[2]).clamp(240.0, (total_rect.width() - 24.0).max(240.0));
        let h = f32::from(fr[3]).clamp(200.0, (total_rect.height() - 24.0).max(200.0));
        let x = f32::from(fr[0]).clamp(total_rect.min.x + 8.0, (total_rect.max.x - w - 8.0).max(total_rect.min.x + 8.0));
        let y = f32::from(fr[1]).clamp(total_rect.min.y + 8.0, (total_rect.max.y - h - 8.0).max(total_rect.min.y + 8.0));
        let win_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h));

        let _ = Area::new(Id::NULL.with(("textcraft_dock_floating_win", panel as u8)))
            .order(Order::Middle)
            .fade_in(false)
            .fixed_pos(win_rect.min)
            .show(ctx, |ui| {
                let (local_rect, _) = ui.allocate_exact_size(win_rect.size(), Sense::hover());
                ui.painter().add(shadow.as_shape(local_rect, CornerRadius::same(8)));
                if show_dock_panel_container(
                    ui,
                    DockPanelContainerSpec { rect: local_rect, edge: None, active_panel: panel },
                    layout,
                    runtime,
                    palette,
                    |ui, body_r| {
                        render_panel(ui, panel, body_r);
                    },
                ) {
                    changed = true;
                }
                ui.painter().rect_stroke(local_rect, CornerRadius::same(8), Stroke::new(1.0, palette.card_border), egui::StrokeKind::Inside);

                // Bottom-right corner resize grip.
                let grip = Rect::from_min_max(Pos2::new(local_rect.max.x - 14.0, local_rect.max.y - 14.0), local_rect.max);
                let grip_resp = ui.interact(grip, ui.make_persistent_id(("dock_float_resize", panel as u8)), Sense::drag());
                if grip_resp.hovered() || grip_resp.dragged() {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
                }
                let g_col = if grip_resp.hovered() || grip_resp.dragged() { palette.accent_solid } else { palette.gutter_text };
                ui.painter().line_segment(
                    [Pos2::new(grip.max.x - 4.0, grip.max.y - 9.0), Pos2::new(grip.max.x - 9.0, grip.max.y - 4.0)],
                    Stroke::new(1.2, g_col),
                );
                ui.painter().line_segment(
                    [Pos2::new(grip.max.x - 4.0, grip.max.y - 5.0), Pos2::new(grip.max.x - 5.0, grip.max.y - 4.0)],
                    Stroke::new(1.2, g_col),
                );
                if grip_resp.drag_started()
                    && let Some(ptr) = ctx.pointer_interact_pos()
                {
                    runtime.float_resize = Some(FloatResize { panel, origin: ptr, start_size: Vec2::new(w, h) });
                }
            });
    }

    // Apply ongoing floating window resize drag.
    if let Some(rz) = runtime.float_resize {
        if ctx.input(|i| i.pointer.primary_down()) {
            if let Some(ptr) = ctx.pointer_interact_pos()
                && let Some(st) = layout.panels.iter_mut().find(|p| p.id == rz.panel)
            {
                let nw = (rz.start_size.x + (ptr.x - rz.origin.x)).clamp(240.0, (total_rect.width() - 24.0).max(240.0));
                let nh = (rz.start_size.y + (ptr.y - rz.origin.y)).clamp(200.0, (total_rect.height() - 24.0).max(200.0));
                st.float_rect[2] = nw.round() as i16;
                st.float_rect[3] = nh.round() as i16;
                changed = true;
            }
        } else {
            runtime.float_resize = None;
        }
    }

    changed
}

/// Processes active panel drag gestures, renders Visual Studio 4-edge compass drop guides + preview rect,
/// and commits dock/swap/float transitions on mouse release.
pub fn update_and_paint_dock_drag(
    ctx: &egui::Context,
    total_rect: Rect,
    layout: &mut DockLayoutConfig,
    runtime: &mut DockRuntimeState,
    palette: &EditorPalette,
) -> bool {
    let Some(mut drag) = runtime.drag else {
        return false;
    };

    let (primary_down, pointer_opt) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.interact_pos()));
    if let Some(ptr) = pointer_opt {
        drag.pointer = ptr;
        if !drag.active && ptr.distance(drag.origin) >= DRAG_ACTIVATION_PX {
            drag.active = true;
        }
    }

    if !primary_down {
        runtime.drag = None;
        if drag.active {
            match detect_drop_target(drag.pointer, total_rect) {
                DockDropTarget::Edge(edge) => move_panel_to_edge(layout, runtime, drag.panel, edge),
                DockDropTarget::Float => {
                    let drop_pos = if drag.from_floating { drag.pointer - drag.grab_offset + Vec2::new(150.0, 16.0) } else { drag.pointer };
                    detach_panel_floating(layout, runtime, drag.panel, drop_pos, total_rect);
                }
            }
            return true;
        }
        return false;
    }

    // While dragging a floating window smoothly across the center, update its live rect immediately.
    if drag.active && drag.from_floating {
        let target = detect_drop_target(drag.pointer, total_rect);
        if target == DockDropTarget::Float
            && let Some(st) = layout.panels.iter_mut().find(|p| p.id == drag.panel)
        {
            let nx = (drag.pointer.x - drag.grab_offset.x)
                .clamp(total_rect.min.x + 8.0, (total_rect.max.x - f32::from(st.float_rect[2]) - 8.0).max(total_rect.min.x + 8.0));
            let ny = (drag.pointer.y - drag.grab_offset.y)
                .clamp(total_rect.min.y + 8.0, (total_rect.max.y - f32::from(st.float_rect[3]) - 8.0).max(total_rect.min.y + 8.0));
            st.float_rect[0] = nx.round() as i16;
            st.float_rect[1] = ny.round() as i16;
        }
    }

    runtime.drag = Some(drag);
    if !drag.active {
        return false;
    }

    ctx.set_cursor_icon(CursorIcon::Grabbing);
    let target = detect_drop_target(drag.pointer, total_rect);
    paint_vs_dock_overlay(ctx, total_rect, drag.panel, drag.pointer, target, layout, palette);
    ctx.request_repaint();
    false
}

fn paint_vs_dock_overlay(
    ctx: &egui::Context,
    total_rect: Rect,
    panel: DockPanelId,
    pointer: Pos2,
    target: DockDropTarget,
    layout: &DockLayoutConfig,
    palette: &EditorPalette,
) {
    let preview_rect = match target {
        DockDropTarget::Edge(DockEdge::Left) => {
            Rect::from_min_size(total_rect.min, Vec2::new(layout.extent_of(DockEdge::Left).min(total_rect.width() * 0.35), total_rect.height()))
        }
        DockDropTarget::Edge(DockEdge::Right) => {
            let w = layout.extent_of(DockEdge::Right).min(total_rect.width() * 0.35);
            Rect::from_min_size(Pos2::new(total_rect.max.x - w, total_rect.min.y), Vec2::new(w, total_rect.height()))
        }
        DockDropTarget::Edge(DockEdge::Top) => {
            Rect::from_min_size(total_rect.min, Vec2::new(total_rect.width(), layout.extent_of(DockEdge::Top).min(total_rect.height() * 0.38)))
        }
        DockDropTarget::Edge(DockEdge::Bottom) => {
            let h = layout.extent_of(DockEdge::Bottom).min(total_rect.height() * 0.38);
            Rect::from_min_size(Pos2::new(total_rect.min.x, total_rect.max.y - h), Vec2::new(total_rect.width(), h))
        }
        DockDropTarget::Float => Rect::from_center_size(pointer + Vec2::new(0.0, 90.0), Vec2::new(280.0, 220.0)).intersect(total_rect),
    };

    let _ = Area::new(Id::NULL.with("textcraft_vs_dock_overlay"))
        .order(Order::Foreground)
        .interactable(false)
        .fade_in(false)
        .fixed_pos(total_rect.min)
        .show(ctx, |ui| {
            let painter = ui.painter();
            let fill = Color32::from_rgba_unmultiplied(
                palette.accent_solid.r(),
                palette.accent_solid.g(),
                palette.accent_solid.b(),
                if palette.is_dark { 46 } else { 32 },
            );
            paint_smooth_rounded_rect(painter, preview_rect, 8.0, fill, Stroke::new(2.0, palette.accent_solid));

            // Visual Studio 4-edge compass dock guides.
            for (edge, icon) in [
                (DockEdge::Left, LucideIcon::PanelLeft),
                (DockEdge::Right, LucideIcon::PanelRight),
                (DockEdge::Top, LucideIcon::PanelTop),
                (DockEdge::Bottom, LucideIcon::PanelBottom),
            ] {
                let r = compass_badge_rect(edge, total_rect);
                let active = target == DockDropTarget::Edge(edge);
                let bg = if active { palette.accent_solid } else { palette.card_bg };
                let border = if active { palette.accent_solid } else { palette.card_border };
                let fg = if active { palette.accent_on_solid } else { palette.text_normal };
                paint_smooth_rounded_rect(painter, r, 8.0, bg, Stroke::new(1.2, border));
                paint_lucide_icon(ctx, painter, r.center(), 17.0, icon, fg);
            }

            // Floating cursor ghost pill describing the exact drop destination.
            let dest_label = match target {
                DockDropTarget::Edge(DockEdge::Left) => tr("Dock Left"),
                DockDropTarget::Edge(DockEdge::Right) => tr("Dock Right"),
                DockDropTarget::Edge(DockEdge::Top) => tr("Dock Top"),
                DockDropTarget::Edge(DockEdge::Bottom) => tr("Dock Bottom"),
                DockDropTarget::Float => tr("Float Window"),
            };
            let badge_text = format!("{} · {}", panel.title(), dest_label);
            let tw = ui.fonts_mut(|f| f.layout_no_wrap(badge_text.clone(), FontId::proportional(11.5), palette.text_normal).size().x);
            let pill = Rect::from_min_size(
                Pos2::new((pointer.x + 14.0).min(total_rect.max.x - tw - 40.0), (pointer.y - 14.0).max(total_rect.min.y + 8.0)),
                Vec2::new(tw + 34.0, 26.0),
            );
            paint_smooth_rounded_rect(painter, pill, 8.0, palette.card_bg, Stroke::new(1.2, palette.accent_solid));
            paint_lucide_icon(ctx, painter, Pos2::new(pill.min.x + 13.0, pill.center().y), 13.5, panel.icon(), palette.accent_text);
            painter.text(
                Pos2::new(pill.min.x + 25.0, pill.center().y),
                Align2::LEFT_CENTER,
                badge_text,
                FontId::proportional(11.5),
                palette.text_normal,
            );
        });
}

/// Renders the built-in Bookmarks tool window body inside any dock edge or floating window.
pub fn show_bookmarks_panel_body(ui: &mut Ui, doc: &Document, palette: &EditorPalette) -> Option<DockAction> {
    let mut action = None;
    let mut lines: Vec<usize> = doc.bookmarks.iter().copied().collect();
    lines.sort_unstable();

    Frame::NONE.inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.horizontal(|ui| {
            let toggle_resp = ui.add(
                egui::Button::new(RichText::new(tr("Toggle Here")).size(11.5).color(palette.text_normal))
                    .fill(palette.control_fill)
                    .stroke(Stroke::new(1.0, palette.control_border))
                    .corner_radius(CornerRadius::same(UiRadius::SM as u8))
                    .min_size(Vec2::new(0.0, 24.0)),
            );
            if toggle_resp.clicked() {
                action = Some(DockAction::ToggleBookmarkAtCaret);
            }
            if !lines.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clear_resp = ui.add(
                        egui::Button::new(RichText::new(tr("Clear")).size(11.5).color(palette.text_muted))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(0.0, 24.0)),
                    );
                    if clear_resp.clicked() {
                        action = Some(DockAction::ClearAllBookmarks);
                    }
                });
            }
        });
    });

    if lines.is_empty() {
        Frame::NONE.inner_margin(Margin::symmetric(12, 16)).show(ui, |ui| {
            ui.label(RichText::new(tr("No bookmarks in this document. Press Ctrl+F2 to add one.")).size(12.0).color(palette.text_muted));
        });
        return action;
    }

    ScrollArea::vertical().id_salt(("textcraft_dock_bookmarks_scroll", doc.id)).auto_shrink([false, false]).show(ui, |ui| {
        Frame::NONE.inner_margin(Margin::symmetric(6, 2)).show(ui, |ui| {
            for line in lines {
                let preview = doc.buffer.line_without_eol(line).unwrap_or_default();
                let trimmed = preview.trim();
                let display = if trimmed.is_empty() { tr("(blank line)") } else { trimmed };
                let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    paint_smooth_rounded_rect(ui.painter(), row_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
                }
                let ln_label = format!("L{}", line + 1);
                ui.painter().text(
                    Pos2::new(row_rect.min.x + 8.0, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    ln_label,
                    FontId::monospace(11.0),
                    palette.accent_text,
                );
                let clipped: String = display.chars().take(48).collect();
                ui.painter().text(
                    Pos2::new(row_rect.min.x + 48.0, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    clipped,
                    FontId::proportional(12.0),
                    palette.text_normal,
                );
                if resp.clicked() {
                    action = Some(DockAction::JumpToLine(line));
                }
            }
        });
    });
    action
}

/// Renders the built-in Search (Find in Files) tool window body inside any dock edge or floating window.
pub fn show_dock_search_panel_body(ui: &mut Ui, fif: &mut FindInFilesState, palette: &EditorPalette) -> Option<DockAction> {
    let mut action = None;
    Frame::NONE.inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let q_resp = ui.add(TextEdit::singleline(&mut fif.query).desired_width(ui.available_width()).hint_text(tr("Search in folder…")));
            let dir_resp = ui.add(TextEdit::singleline(&mut fif.directory).desired_width(ui.available_width()).hint_text(tr("Folder path…")));
            ui.horizontal(|ui| {
                let run_label = if fif.searching { tr("Cancel") } else { tr("Search") };
                let run_btn = ui.add(
                    egui::Button::new(RichText::new(run_label).size(11.5).color(palette.accent_on_solid))
                        .fill(palette.accent_solid)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(UiRadius::SM as u8))
                        .min_size(Vec2::new(64.0, 24.0)),
                );
                if run_btn.clicked() || ((q_resp.lost_focus() || dir_resp.lost_focus()) && ui.ctx().input(|i| i.key_pressed(Key::Enter))) {
                    action = Some(DockAction::FindInFiles(if fif.searching { FindInFilesEvent::CancelSearch } else { FindInFilesEvent::RunSearch }));
                }
                if !fif.matches.is_empty() {
                    ui.label(RichText::new(format!("{} matches", fif.matches.len())).size(11.0).color(palette.text_muted));
                }
            });
            if let Some(err) = &fif.error {
                ui.label(RichText::new(err).size(11.0).color(palette.diff_del_fg));
            }
        });
    });

    ScrollArea::vertical().id_salt("textcraft_dock_search_scroll").auto_shrink([false, false]).show(ui, |ui| {
        Frame::NONE.inner_margin(Margin::symmetric(6, 2)).show(ui, |ui| {
            for m in fif.matches.iter().take(300) {
                let file_name = m.path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    paint_smooth_rounded_rect(ui.painter(), row_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
                }
                let loc = format!("{file_name}:{}", m.line_number);
                let snippet: String = m.line_text.trim().chars().take(40).collect();
                ui.painter().text(
                    Pos2::new(row_rect.min.x + 6.0, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("{loc}  {snippet}"),
                    FontId::proportional(11.5),
                    palette.text_normal,
                );
                if resp.clicked() {
                    action = Some(DockAction::OpenFileAtLine { path: m.path.clone(), line: m.line_number.saturating_sub(1) });
                }
            }
        });
    });
    action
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
