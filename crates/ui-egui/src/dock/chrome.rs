//! Interactive 4-edge rail bars, multi-tab panel containers, edge splitters, Auto-Hide flyouts,
//! Floating tool windows, and Visual Studio 4-edge compass drop guides.

use egui::{Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Id, Key, Order, Pos2, Rect, Sense, Shadow, Stroke, Ui, Vec2};

use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::storage::{DockEdge, DockLayoutConfig, DockPanelId, DockPanelMode};
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

use super::layout::{
    compass_badge_rect, detach_panel_floating, detect_drop_target, move_panel_to_edge, panel_mode, panels_on_edge, reorder_panel_on_edge,
    toggle_panel, toggle_panel_float, toggle_panel_pin,
};
use super::{DRAG_ACTIVATION_PX, DockDrag, DockDropTarget, DockPanelContainerSpec, DockRuntimeState, DockWorkspaceRects, FloatResize};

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
    runtime.reorder_target = None;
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
    // Calm `#F8F9FC` (light) / elevated slate (dark) rail lane matching the menu bar, sidebars,
    // and footer, letting the pure-white 12px floating island button capsule float cleanly above it.
    ui.painter().rect_filled(rail_rect, 0.0, palette.island_header_bg);
    let divider_stroke = Stroke::new(1.0, palette.card_divider);
    match edge {
        DockEdge::Left => {
            ui.painter()
                .line_segment([Pos2::new(rail_rect.max.x - 0.5, rail_rect.min.y), Pos2::new(rail_rect.max.x - 0.5, rail_rect.max.y)], divider_stroke);
        }
        DockEdge::Right => {
            ui.painter()
                .line_segment([Pos2::new(rail_rect.min.x + 0.5, rail_rect.min.y), Pos2::new(rail_rect.min.x + 0.5, rail_rect.max.y)], divider_stroke);
        }
        DockEdge::Top => {
            ui.painter()
                .line_segment([Pos2::new(rail_rect.min.x, rail_rect.max.y - 0.5), Pos2::new(rail_rect.max.x, rail_rect.max.y - 0.5)], divider_stroke);
        }
        DockEdge::Bottom => {
            ui.painter()
                .line_segment([Pos2::new(rail_rect.min.x, rail_rect.min.y + 0.5), Pos2::new(rail_rect.max.x, rail_rect.min.y + 0.5)], divider_stroke);
        }
    }

    let panels = panels_on_edge(layout, edge);
    if panels.is_empty() {
        return false;
    }

    // Floating Search-Studio 12px rounded capsule framing the rail buttons with soft elevation.
    let mut item_rects: Vec<(DockPanelId, Rect)> = Vec::with_capacity(panels.len());
    if edge.is_vertical() {
        let cap_top = rail_rect.min.y + 8.0;
        let mut cy = cap_top + 4.0;
        for &panel in &panels {
            let r = Rect::from_center_size(Pos2::new(rail_rect.center().x, cy + 14.0), Vec2::splat(28.0));
            item_rects.push((panel, r));
            cy += 34.0;
        }
        let cap_h = (panels.len() as f32 * 34.0 + 6.0).min((rail_rect.height() - 12.0).max(36.0));
        let cap_rect = Rect::from_min_size(Pos2::new((rail_rect.center().x - 18.0).round(), cap_top), Vec2::new(36.0, cap_h));
        let shadow_col = Color32::from_black_alpha(if palette.is_dark { 36 } else { 11 });
        paint_smooth_rounded_rect(ui.painter(), cap_rect.translate(Vec2::new(0.0, 1.5)), UiRadius::CARD, shadow_col, Stroke::NONE);
        paint_smooth_rounded_rect(ui.painter(), cap_rect, UiRadius::CARD, palette.card_bg, Stroke::new(1.0, palette.card_border));
    } else {
        let cap_left = rail_rect.min.x + 8.0;
        let mut cx = cap_left + 4.0;
        for &panel in &panels {
            let label = panel.title();
            let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), FontId::proportional(11.5), palette.text_normal).size().x);
            let w = (text_w + 34.0).round().max(64.0);
            let r = Rect::from_center_size(Pos2::new(cx + w * 0.5, rail_rect.center().y), Vec2::new(w, 24.0));
            item_rects.push((panel, r));
            cx += w + 5.0;
        }
        let cap_w = (cx - cap_left + 1.0).min((rail_rect.width() - 16.0).max(72.0));
        let cap_rect = Rect::from_min_size(Pos2::new(cap_left, (rail_rect.center().y - 16.0).round()), Vec2::new(cap_w, 32.0));
        let shadow_col = Color32::from_black_alpha(if palette.is_dark { 36 } else { 11 });
        paint_smooth_rounded_rect(ui.painter(), cap_rect.translate(Vec2::new(0.0, 1.5)), UiRadius::CARD, shadow_col, Stroke::NONE);
        paint_smooth_rounded_rect(ui.painter(), cap_rect, UiRadius::CARD, palette.card_bg, Stroke::new(1.0, palette.card_border));
    }

    for (panel, btn_rect) in item_rects {
        let mode = panel_mode(layout, panel);
        let is_active = (mode == DockPanelMode::Docked && layout.active_on(edge) == Some(panel))
            || (mode == DockPanelMode::AutoHide && runtime.flyout == Some((edge, panel)));

        let resp = ui.interact(btn_rect, ui.make_persistent_id(("dock_rail_btn", edge as u8, panel as u8)), Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, panel.title()));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        if is_active {
            let pill_border = Color32::from_rgba_unmultiplied(
                palette.accent_solid.r(),
                palette.accent_solid.g(),
                palette.accent_solid.b(),
                if palette.is_dark { 96 } else { 72 },
            );
            paint_smooth_rounded_rect(ui.painter(), btn_rect, UiRadius::CONTROL, palette.accent_soft, Stroke::new(1.0, pill_border));
        } else if resp.hovered() {
            paint_smooth_rounded_rect(ui.painter(), btn_rect, UiRadius::CONTROL, palette.card_row_hover_bg, Stroke::NONE);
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
        if runtime.drag.is_none() && !is_active {
            show_codex_tooltip_placed(ui, &resp, panel.title(), None, tip_place, palette);
        }

        if resp.clicked() {
            toggle_panel(layout, runtime, panel);
            changed = true;
        }
        if let Some(drag) = runtime.drag
            && drag.active
            && !drag.from_floating
            && drag.panel != panel
            && btn_rect.expand(4.0).contains(drag.pointer)
            && layout.panels.iter().any(|p| p.id == drag.panel && p.edge == edge)
        {
            runtime.reorder_target = Some((edge, panel));
            paint_smooth_rounded_rect(ui.painter(), btn_rect, UiRadius::SM, Color32::TRANSPARENT, Stroke::new(1.5, palette.accent_solid));
        }
        if resp.drag_started()
            && let Some(ptr) = ui.ctx().pointer_interact_pos()
        {
            runtime.drag = Some(DockDrag { panel, origin: ptr, pointer: ptr, grab_offset: Vec2::ZERO, active: false, from_floating: false });
        }
    }
    changed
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
    let floating_card = spec.floating_card;
    let mut layout_changed = false;

    let header_h = 34.0_f32.min(panel_rect.height());
    let header_rect = Rect::from_min_size(panel_rect.min, Vec2::new(panel_rect.width(), header_h));
    let body_rect = if floating_card {
        let shadow_col = Color32::from_black_alpha(if palette.is_dark { 34 } else { 10 });
        paint_smooth_rounded_rect(ui.painter(), panel_rect.translate(Vec2::new(0.0, 1.5)), UiRadius::CARD, shadow_col, Stroke::NONE);
        paint_smooth_rounded_rect(ui.painter(), panel_rect, UiRadius::CARD, palette.card_bg, Stroke::NONE);
        let header_rounding = CornerRadius { nw: UiRadius::CARD as u8, ne: UiRadius::CARD as u8, sw: 0, se: 0 };
        ui.painter().rect_filled(header_rect, header_rounding, palette.island_header_bg);
        ui.painter().line_segment(
            [Pos2::new(header_rect.min.x + 1.0, header_rect.max.y - 0.5), Pos2::new(header_rect.max.x - 1.0, header_rect.max.y - 0.5)],
            Stroke::new(1.0, palette.card_divider),
        );
        Rect::from_min_max(
            Pos2::new(panel_rect.min.x + 2.0, header_rect.max.y),
            Pos2::new(panel_rect.max.x - 2.0, (panel_rect.max.y - 8.0).max(header_rect.max.y)),
        )
    } else {
        // Flush extended sidebar inside the unified rounded sheet: subtle elevated header/sidebar tone
        // with straight 1px internal borders and zero redundant rounded corners.
        ui.painter().rect_filled(panel_rect, 0.0, palette.island_header_bg);
        ui.painter().line_segment(
            [Pos2::new(header_rect.min.x, header_rect.max.y - 0.5), Pos2::new(header_rect.max.x, header_rect.max.y - 0.5)],
            Stroke::new(1.0, palette.card_divider),
        );
        Rect::from_min_max(Pos2::new(panel_rect.min.x, header_rect.max.y), panel_rect.max)
    };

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

    // Left side: clean single active panel title (outer edge rails already own panel switching —
    // zero redundant inner tabs inside the panel header) with full-header drag-to-dock/float.
    let title_drag_rect = Rect::from_min_max(
        Pos2::new(header_rect.min.x + 4.0, header_rect.min.y),
        Pos2::new(tabs_max_x.max(header_rect.min.x + 28.0), header_rect.max.y),
    );
    let drag_resp = ui.interact(
        title_drag_rect,
        ui.make_persistent_id(("dock_hdr_title_drag", active_panel as u8, edge_or_floating.map_or(9u8, |e| e as u8))),
        Sense::drag(),
    );
    if drag_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    paint_lucide_icon(ui.ctx(), ui.painter(), Pos2::new(header_rect.min.x + 15.0, cy), 13.5, active_panel.icon(), palette.accent_text);
    if title_drag_rect.width() >= 48.0 {
        let label_clip = Rect::from_min_max(Pos2::new(header_rect.min.x + 25.0, header_rect.min.y), Pos2::new(tabs_max_x, header_rect.max.y));
        ui.painter().with_clip_rect(label_clip).text(
            Pos2::new(header_rect.min.x + 27.0, cy),
            Align2::LEFT_CENTER,
            active_panel.title(),
            FontId::proportional(12.0),
            palette.text_normal,
        );
    }
    if drag_resp.drag_started()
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

    if body_rect.width() > 4.0 && body_rect.height() > 4.0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect).id_salt(("dock_panel_body", active_panel as u8)), |ui| {
            ui.set_clip_rect(body_rect);
            render_body(ui, body_rect);
        });
    }

    if floating_card {
        // Floating/flyout cards keep their crisp 12px Search-Studio perimeter.
        paint_smooth_rounded_rect(ui.painter(), panel_rect, UiRadius::CARD, Color32::TRANSPARENT, Stroke::new(1.0, palette.card_border));
    } else if let Some(edge) = edge_or_floating {
        // Docked sidebars separate cleanly from the editor canvas with a straight 1px hairline.
        let stroke = Stroke::new(1.0, palette.card_divider);
        match edge {
            DockEdge::Left => {
                ui.painter()
                    .line_segment([Pos2::new(panel_rect.max.x - 0.5, panel_rect.min.y), Pos2::new(panel_rect.max.x - 0.5, panel_rect.max.y)], stroke);
            }
            DockEdge::Right => {
                ui.painter()
                    .line_segment([Pos2::new(panel_rect.min.x + 0.5, panel_rect.min.y), Pos2::new(panel_rect.min.x + 0.5, panel_rect.max.y)], stroke);
            }
            DockEdge::Top => {
                ui.painter()
                    .line_segment([Pos2::new(panel_rect.min.x, panel_rect.max.y - 0.5), Pos2::new(panel_rect.max.x, panel_rect.max.y - 0.5)], stroke);
            }
            DockEdge::Bottom => {
                ui.painter()
                    .line_segment([Pos2::new(panel_rect.min.x, panel_rect.min.y + 0.5), Pos2::new(panel_rect.max.x, panel_rect.min.y + 0.5)], stroke);
            }
        }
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
    if active {
        ui.painter().line_segment(seg, Stroke::new(2.0, palette.accent_solid));
    }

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
            ui.painter().add(shadow.as_shape(local_rect, CornerRadius::same(UiRadius::CARD as u8)));
            if show_dock_panel_container(
                ui,
                DockPanelContainerSpec { rect: local_rect, edge: Some(edge), active_panel: panel, floating_card: true },
                layout,
                runtime,
                palette,
                |ui, body_r| {
                    render_panel(ui, panel, body_r);
                },
            ) {
                changed = true;
            }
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
                ui.painter().add(shadow.as_shape(local_rect, CornerRadius::same(UiRadius::CARD as u8)));
                if show_dock_panel_container(
                    ui,
                    DockPanelContainerSpec { rect: local_rect, edge: None, active_panel: panel, floating_card: true },
                    layout,
                    runtime,
                    palette,
                    |ui, body_r| {
                        render_panel(ui, panel, body_r);
                    },
                ) {
                    changed = true;
                }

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
        let reorder_target = runtime.reorder_target.take();
        runtime.drag = None;
        if drag.active {
            if let Some((_, target_panel)) = reorder_target
                && reorder_panel_on_edge(layout, drag.panel, target_panel)
            {
                return true;
            }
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
