//! Pure layout geometry and panel-state transitions for the 4-edge Visual Studio dock system.

use egui::{Pos2, Rect, Vec2};

use crate::storage::{DockEdge, DockLayoutConfig, DockPanelId, DockPanelMode};

use super::{DockDropTarget, DockRuntimeState, DockWorkspaceRects, HORIZ_RAIL_HEIGHT, RAIL_WIDTH};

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

/// Swaps/reorders `dragged` onto `target`'s slot when both non-floating panels live on the same edge.
pub fn reorder_panel_on_edge(layout: &mut DockLayoutConfig, dragged: DockPanelId, target: DockPanelId) -> bool {
    if dragged == target {
        return false;
    }
    layout.ensure_all_panels();
    let drag_edge = layout.panels.iter().find(|p| p.id == dragged && p.mode != DockPanelMode::Floating).map(|p| p.edge);
    let target_edge = layout.panels.iter().find(|p| p.id == target && p.mode != DockPanelMode::Floating).map(|p| p.edge);
    let (Some(e1), Some(e2)) = (drag_edge, target_edge) else {
        return false;
    };
    if e1 != e2 {
        return false;
    }
    let mut ordered = panels_on_edge(layout, e1);
    let (Some(from_idx), Some(to_idx)) = (ordered.iter().position(|&id| id == dragged), ordered.iter().position(|&id| id == target)) else {
        return false;
    };
    let moved = ordered.remove(from_idx);
    ordered.insert(to_idx, moved);
    for (idx, panel_id) in ordered.into_iter().enumerate() {
        if let Some(st) = layout.panels.iter_mut().find(|p| p.id == panel_id) {
            st.order = idx as u8;
        }
    }
    true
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

pub(super) fn compass_badge_rect(edge: DockEdge, total_rect: Rect) -> Rect {
    let c = total_rect.center();
    let center = match edge {
        DockEdge::Left => Pos2::new(total_rect.min.x + 56.0, c.y),
        DockEdge::Right => Pos2::new(total_rect.max.x - 56.0, c.y),
        DockEdge::Top => Pos2::new(c.x, total_rect.min.y + 44.0),
        DockEdge::Bottom => Pos2::new(c.x, total_rect.max.y - 44.0),
    };
    Rect::from_center_size(center, Vec2::splat(36.0))
}

/// Computes exact flush screen rectangles for all 4 edge rails, expanded docked panels, and the center editor area
/// inside the unified rounded sheet. In Minimal mode (`rails_visible == false`), every rail and sidebar disappears cleanly.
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
