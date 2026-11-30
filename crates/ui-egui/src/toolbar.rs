//! Modern customizable Floating & Draggable Icon Toolbar with 100% pure-Rust pixel-snapped vector icons.
//!
//! Floats cleanly over the Markdown Live WYSIWYG canvas without interfering with plain-text or
//! source code editing areas, supporting free dragging, magnetic snapping to all 4 edges
//! (Top/Bottom horizontal, Left/Right vertical), and double-click grip orientation toggling.

use egui::{Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Margin, Order, Pos2, Rect, Sense, Shadow, Stroke, Ui, Vec2};

use crate::display::snap_to_pixel;
use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::markdown::parser::AlertKind;
use crate::markdown::{MarkdownFormatAction, MarkdownViewMode};
use crate::palette::{EditorPalette, blend_rgb};
use crate::storage::{ToolbarColorScheme, ToolbarConfig, ToolbarPosition, ToolbarVisibility};
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

/// Semantic icon glyph rendered with official Lucide 24×24 vector icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolIcon {
    ClearFormat,
    Heading2,
    Heading3,
    HeadingMenu,
    Bold,
    Italic,
    Strike,
    InlineCode,
    Link,
    Table,
    TaskCheck,
    AlertMenu,
    CodeBlock,
    BulletList,
    Quote,
    ModeSource,
    ModeSplit,
    ModeLive,
    FocusFrame,
    OutlineDrawer,
}

/// High-level editing/formatting action emitted by [`show_floating_toolbar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarEvent {
    MarkdownFormat(MarkdownFormatAction),
    /// User dragged or double-clicked the floating toolbar grip to change its dock/anchor.
    MoveToolbar {
        position: ToolbarPosition,
        floating_anchor: Option<[u16; 2]>,
    },
}

/// Read-only frame state consumed by [`show_floating_toolbar`] (pure Live WYSIWYG Markdown formatting).
#[derive(Clone, Copy, Debug)]
pub struct ToolbarStateSnapshot {
    pub config: ToolbarConfig,
}

/// Window-level view controls anchored at the fixed far-right of the TitleBar (before window captions).
#[derive(Clone, Copy, Debug)]
pub struct WorkbenchViewControlsSnapshot {
    pub is_minimal: bool,
    pub show_md_modes: bool,
    pub md_mode: MarkdownViewMode,
    pub focus_mode: bool,
    pub show_outline_btn: bool,
    pub outline_open: bool,
    pub show_new_tab_btn: bool,
}

/// Event emitted by the fixed TitleBar workbench view controls ([`show_titlebar_workbench_controls`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkbenchViewControlEvent {
    SetMarkdownMode(MarkdownViewMode),
    ToggleFocusMode,
    ToggleOutline,
    NewTab,
}

const HEADING_POPUP_KEY: &str = "textcraft_tb_heading_popup";
const ALERT_POPUP_KEY: &str = "textcraft_tb_alert_popup";
const DRAG_STATE_KEY: &str = "textcraft_tb_drag_state";
const GRIP_EXTENT: f32 = 16.0;
const PILL_PAD_MAIN: f32 = 7.0;
const PILL_PAD_CROSS: f32 = 4.0;
const CANVAS_EDGE_PAD: f32 = 12.0;
const SCROLLBAR_CLEARANCE: f32 = 20.0;

#[derive(Clone, Copy, Debug, Default)]
struct ToolbarDragState {
    dragging: bool,
    grab_offset: Vec2,
    live_center: Pos2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SnapZone {
    None,
    Top,
    Bottom,
    Left,
    Right,
}

/// Returns `true` when the floating formatting toolbox should be rendered under `cfg`.
///
/// Restricted to Live WYSIWYG mode (`is_live_wysiwyg == true`) so it never collides with
/// plain-text or source-code editing areas.
#[must_use]
pub const fn should_show_toolbar(cfg: ToolbarConfig, is_live_wysiwyg: bool) -> bool {
    match cfg.visibility {
        ToolbarVisibility::Hidden => false,
        ToolbarVisibility::LiveOnly => is_live_wysiwyg,
    }
}

fn detect_snap_zone(center: Pos2, canvas_rect: Rect) -> SnapZone {
    let w = canvas_rect.width().max(1.0);
    let h = canvas_rect.height().max(1.0);
    let d_left = ((center.x - canvas_rect.min.x) / w).clamp(0.0, 1.0);
    let d_right = ((canvas_rect.max.x - center.x) / w).clamp(0.0, 1.0);
    let d_top = ((center.y - canvas_rect.min.y) / h).clamp(0.0, 1.0);
    let d_bottom = ((canvas_rect.max.y - center.y) / h).clamp(0.0, 1.0);
    let min_d = d_left.min(d_right).min(d_top).min(d_bottom);
    if min_d > 0.16 {
        return SnapZone::None;
    }
    if (min_d - d_top).abs() <= f32::EPSILON {
        SnapZone::Top
    } else if (min_d - d_bottom).abs() <= f32::EPSILON {
        SnapZone::Bottom
    } else if (min_d - d_left).abs() <= f32::EPSILON {
        SnapZone::Left
    } else {
        SnapZone::Right
    }
}

fn clamp_pill_rect_in_canvas(center: Pos2, size: Vec2, canvas_rect: Rect) -> Rect {
    let min_x = canvas_rect.min.x + CANVAS_EDGE_PAD;
    let min_y = canvas_rect.min.y + CANVAS_EDGE_PAD;
    let max_x = (canvas_rect.max.x - SCROLLBAR_CLEARANCE - size.x).max(min_x);
    let max_y = (canvas_rect.max.y - SCROLLBAR_CLEARANCE - size.y).max(min_y);
    let left = (center.x - size.x * 0.5).clamp(min_x, max_x).round();
    let top = (center.y - size.y * 0.5).clamp(min_y, max_y).round();
    Rect::from_min_size(Pos2::new(left, top), size)
}

fn default_pill_center(position: ToolbarPosition, size: Vec2, canvas_rect: Rect) -> Pos2 {
    match position {
        ToolbarPosition::FloatingTop => Pos2::new(canvas_rect.center().x, canvas_rect.min.y + CANVAS_EDGE_PAD + size.y * 0.5),
        ToolbarPosition::FloatingBottom => Pos2::new(canvas_rect.center().x, canvas_rect.max.y - SCROLLBAR_CLEARANCE - size.y * 0.5),
        ToolbarPosition::FloatingLeft => Pos2::new(canvas_rect.min.x + CANVAS_EDGE_PAD + size.x * 0.5, canvas_rect.center().y),
        ToolbarPosition::FloatingRight => Pos2::new(canvas_rect.max.x - SCROLLBAR_CLEARANCE - size.x * 0.5, canvas_rect.center().y),
    }
}

fn resolve_floating_rect(cfg: ToolbarConfig, canvas_rect: Rect, drag: ToolbarDragState, horiz_size: Vec2, vert_size: Vec2) -> (Rect, bool, SnapZone) {
    if drag.dragging {
        let zone = detect_snap_zone(drag.live_center, canvas_rect);
        let vertical = match zone {
            SnapZone::Left | SnapZone::Right => true,
            SnapZone::Top | SnapZone::Bottom => false,
            SnapZone::None => cfg.position.is_vertical(),
        };
        let size = if vertical { vert_size } else { horiz_size };
        return (clamp_pill_rect_in_canvas(drag.live_center, size, canvas_rect), vertical, zone);
    }
    let vertical = cfg.position.is_vertical();
    let size = if vertical { vert_size } else { horiz_size };
    let desired_center = match cfg.floating_anchor {
        Some([rx, ry]) => Pos2::new(
            canvas_rect.min.x + canvas_rect.width() * (f32::from(rx.min(1000)) / 1000.0),
            canvas_rect.min.y + canvas_rect.height() * (f32::from(ry.min(1000)) / 1000.0),
        ),
        None => default_pill_center(cfg.position, size, canvas_rect),
    };
    (clamp_pill_rect_in_canvas(desired_center, size, canvas_rect), vertical, SnapZone::None)
}

fn compute_toolbar_metrics(items: &[ToolSlot], cfg: ToolbarConfig, max_span: f32, vertical: bool) -> (f32, f32, f32, Vec2) {
    let base_btn = cfg.size.button_px();
    let natural_main = measure_toolbar_main(items, base_btn, 2.0, vertical) + GRIP_EXTENT;
    let avail = max_span.max(120.0);
    let (btn_px, gap, icon_px) = if natural_main > avail {
        let ratio = (avail / natural_main).clamp(0.76, 1.0);
        ((base_btn * ratio).clamp(21.0, base_btn), 1.0, (cfg.size.icon_px() * ratio).clamp(11.5, cfg.size.icon_px()))
    } else {
        (base_btn, 2.0, cfg.size.icon_px())
    };
    let main_len = (measure_toolbar_main(items, btn_px, gap, vertical) + GRIP_EXTENT).min(avail);
    let cross_len = (if vertical { btn_px + 6.0 } else { btn_px }) + PILL_PAD_CROSS * 2.0;
    let size = if vertical { Vec2::new(cross_len, main_len) } else { Vec2::new(main_len, cross_len) };
    (btn_px, gap, icon_px, size)
}

/// Renders the floating, draggable Formatting Toolbox hovering cleanly over `canvas_rect`
/// without stealing top chrome space; snaps magnetically to Bottom (horizontal) or Right (vertical).
pub fn show_floating_toolbar(ui: &mut Ui, canvas_rect: Rect, snap: &ToolbarStateSnapshot, palette: &EditorPalette) -> Option<ToolbarEvent> {
    if ui.is_sizing_pass() || canvas_rect.width() < 120.0 || canvas_rect.height() < 90.0 {
        return None;
    }
    let items = build_toolbar_layout(snap);
    if items.is_empty() {
        return None;
    }

    let cfg = snap.config;
    let ctx = ui.ctx().clone();
    let drag_id = Id::NULL.with(DRAG_STATE_KEY);
    let mut drag = ctx.data(|d| d.get_temp::<ToolbarDragState>(drag_id)).unwrap_or_default();

    let max_h_span = (canvas_rect.width() - CANVAS_EDGE_PAD - SCROLLBAR_CLEARANCE).max(120.0);
    let max_v_span = (canvas_rect.height() - CANVAS_EDGE_PAD - SCROLLBAR_CLEARANCE).max(120.0);
    let (h_btn, h_gap, h_icon, horiz_size) = compute_toolbar_metrics(&items, cfg, max_h_span, false);
    let (v_btn, v_gap, v_icon, vert_size) = compute_toolbar_metrics(&items, cfg, max_v_span, true);

    let (pill_rect, vertical, snap_zone) = resolve_floating_rect(cfg, canvas_rect, drag, horiz_size, vert_size);
    let (btn_px, gap, icon_px) = if vertical { (v_btn, v_gap, v_icon) } else { (h_btn, h_gap, h_icon) };

    if drag.dragging && snap_zone != SnapZone::None {
        paint_toolbar_snap_preview(&ctx, canvas_rect, snap_zone, horiz_size, vert_size, palette);
    }

    let tooltip_place = if vertical {
        if pill_rect.center().x <= canvas_rect.center().x { TooltipPlacement::Right } else { TooltipPlacement::Left }
    } else if pill_rect.center().y >= canvas_rect.center().y {
        TooltipPlacement::Above
    } else {
        TooltipPlacement::Below
    };

    let heading_open = ctx.data(|d| d.get_temp::<bool>(Id::NULL.with(HEADING_POPUP_KEY)).unwrap_or(false));
    let alert_open = ctx.data(|d| d.get_temp::<bool>(Id::NULL.with(ALERT_POPUP_KEY)).unwrap_or(false));

    let mut event: Option<ToolbarEvent> = None;
    let mut heading_anchor: Option<Rect> = None;
    let mut alert_anchor: Option<Rect> = None;

    let _ = Area::new(Id::NULL.with("textcraft_floating_toolbar_overlay")).order(Order::Middle).fade_in(false).fixed_pos(pill_rect.min).show(
        &ctx,
        |ui| {
            let (local_pill, _) = ui.allocate_exact_size(pill_rect.size(), Sense::hover());
            paint_floating_pill_surface(ui.painter(), local_pill, cfg.color_scheme, drag.dragging, palette);

            let grip_params = ToolbarGripParams { local_pill, canvas_rect, current_pos: cfg.position, vertical, tooltip_place };
            if let Some(grip_ev) = handle_toolbar_grip(ui, &grip_params, &mut drag, palette) {
                event = Some(grip_ev);
            }

            let layout_params = ToolbarButtonsParams {
                pill_rect: local_pill,
                vertical,
                btn_px,
                gap,
                icon_px,
                color_scheme: cfg.color_scheme,
                tooltip_place,
                heading_open,
                alert_open,
            };
            let btn_out = paint_toolbar_buttons(ui, &items, &layout_params, palette);
            if btn_out.event.is_some() {
                event = btn_out.event;
            }
            heading_anchor = btn_out.heading_anchor;
            alert_anchor = btn_out.alert_anchor;
        },
    );

    // Safeguard: if pointer released outside the grip response, still finalize drag cleanly.
    if drag.dragging && !ctx.input(|i| i.pointer.primary_down()) {
        drag.dragging = false;
        if event.is_none() {
            event = Some(commit_toolbar_drop(drag.live_center, canvas_rect, cfg.position));
        }
    }
    ctx.data_mut(|d| d.insert_temp(drag_id, drag));

    let popup_side = if vertical {
        if pill_rect.center().x <= canvas_rect.center().x { PopupSide::Right } else { PopupSide::Left }
    } else if pill_rect.center().y >= canvas_rect.center().y {
        PopupSide::Above
    } else {
        PopupSide::Below
    };
    if heading_open
        && let Some(anchor) = heading_anchor
        && let Some(level) = show_heading_popup(&ctx, anchor, popup_side, palette)
    {
        event = Some(ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Heading(level)));
        ctx.data_mut(|d| d.insert_temp(Id::NULL.with(HEADING_POPUP_KEY), false));
    }
    if alert_open
        && let Some(anchor) = alert_anchor
        && let Some(kind) = show_alert_popup(&ctx, anchor, popup_side, palette)
    {
        event = Some(ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Alert(kind)));
        ctx.data_mut(|d| d.insert_temp(Id::NULL.with(ALERT_POPUP_KEY), false));
    }

    event
}

struct ToolbarGripParams {
    local_pill: Rect,
    canvas_rect: Rect,
    current_pos: ToolbarPosition,
    vertical: bool,
    tooltip_place: TooltipPlacement,
}

fn handle_toolbar_grip(ui: &mut Ui, p: &ToolbarGripParams, drag: &mut ToolbarDragState, palette: &EditorPalette) -> Option<ToolbarEvent> {
    let grip_rect = if p.vertical {
        Rect::from_min_size(p.local_pill.min + Vec2::new(2.0, 2.0), Vec2::new(p.local_pill.width() - 4.0, GRIP_EXTENT))
    } else {
        Rect::from_min_size(p.local_pill.min + Vec2::new(2.0, 2.0), Vec2::new(GRIP_EXTENT, p.local_pill.height() - 4.0))
    };
    let grip_resp = ui.interact(grip_rect, ui.make_persistent_id("tb_drag_grip"), Sense::click_and_drag());
    let tip = tr("Drag to move (snaps to Top, Bottom, Left, or Right; double-click to flip)");
    grip_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    if grip_resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if grip_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    paint_drag_grip(ui.painter(), grip_rect.center(), p.vertical, grip_resp.hovered() || drag.dragging, palette);
    if !drag.dragging {
        show_codex_tooltip_placed(ui, &grip_resp, tip, None, p.tooltip_place, palette);
    }

    if grip_resp.double_clicked() {
        drag.dragging = false;
        let next_pos = match p.current_pos {
            ToolbarPosition::FloatingTop => ToolbarPosition::FloatingLeft,
            ToolbarPosition::FloatingLeft => ToolbarPosition::FloatingTop,
            ToolbarPosition::FloatingBottom => ToolbarPosition::FloatingRight,
            ToolbarPosition::FloatingRight => ToolbarPosition::FloatingBottom,
        };
        return Some(ToolbarEvent::MoveToolbar { position: next_pos, floating_anchor: None });
    }
    if grip_resp.drag_started()
        && let Some(ptr) = ui.ctx().pointer_interact_pos()
    {
        drag.dragging = true;
        drag.grab_offset = p.local_pill.center() - ptr;
        drag.live_center = p.local_pill.center();
        ui.ctx().data_mut(|d| {
            d.insert_temp(Id::NULL.with(HEADING_POPUP_KEY), false);
            d.insert_temp(Id::NULL.with(ALERT_POPUP_KEY), false);
        });
    } else if drag.dragging && grip_resp.dragged() {
        if let Some(ptr) = ui.ctx().pointer_interact_pos() {
            drag.live_center = ptr + drag.grab_offset;
        }
    } else if drag.dragging && grip_resp.drag_stopped() {
        drag.dragging = false;
        return Some(commit_toolbar_drop(drag.live_center, p.canvas_rect, p.current_pos));
    }
    None
}

fn commit_toolbar_drop(center: Pos2, canvas_rect: Rect, prev_position: ToolbarPosition) -> ToolbarEvent {
    match detect_snap_zone(center, canvas_rect) {
        SnapZone::Top => ToolbarEvent::MoveToolbar { position: ToolbarPosition::FloatingTop, floating_anchor: None },
        SnapZone::Bottom => ToolbarEvent::MoveToolbar { position: ToolbarPosition::FloatingBottom, floating_anchor: None },
        SnapZone::Left => ToolbarEvent::MoveToolbar { position: ToolbarPosition::FloatingLeft, floating_anchor: None },
        SnapZone::Right => ToolbarEvent::MoveToolbar { position: ToolbarPosition::FloatingRight, floating_anchor: None },
        SnapZone::None => {
            let w = canvas_rect.width().max(1.0);
            let h = canvas_rect.height().max(1.0);
            let rx = (((center.x - canvas_rect.min.x) / w).clamp(0.05, 0.95) * 1000.0).round() as u16;
            let ry = (((center.y - canvas_rect.min.y) / h).clamp(0.05, 0.95) * 1000.0).round() as u16;
            ToolbarEvent::MoveToolbar { position: prev_position, floating_anchor: Some([rx, ry]) }
        }
    }
}

fn paint_floating_pill_surface(painter: &egui::Painter, rect: Rect, scheme: ToolbarColorScheme, dragging: bool, palette: &EditorPalette) {
    let shadow_alpha = if palette.is_dark {
        if dragging { 132 } else { 96 }
    } else if dragging {
        44
    } else {
        26
    };
    let shadow = Shadow {
        offset: [0, if dragging { 6 } else { 3 }],
        blur: if dragging { 18 } else { 12 },
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    painter.add(shadow.as_shape(rect, CornerRadius::same(12)));
    let pill_fill = match scheme {
        ToolbarColorScheme::AccentTinted => blend_rgb(palette.card_bg, palette.accent_solid, if palette.is_dark { 0.08 } else { 0.04 }),
        _ => palette.card_bg,
    };
    let pill_border = if dragging {
        palette.accent_solid
    } else {
        match scheme {
            ToolbarColorScheme::AccentTinted => blend_rgb(palette.card_border, palette.accent_solid, 0.28),
            _ => palette.card_border,
        }
    };
    paint_smooth_rounded_rect(painter, rect, 12.0, pill_fill, Stroke::new(if dragging { 1.4 } else { 1.0 }, pill_border));
}

fn paint_drag_grip(painter: &egui::Painter, center: Pos2, vertical_bar: bool, active: bool, palette: &EditorPalette) {
    let dot_color = if active { palette.text_normal } else { palette.gutter_text };
    if vertical_bar {
        for &dx in &[-4.0_f32, 0.0, 4.0] {
            for &dy in &[-2.0_f32, 2.0] {
                painter.circle_filled(Pos2::new(center.x + dx, center.y + dy), 1.1, dot_color);
            }
        }
    } else {
        for &dx in &[-2.0_f32, 2.0] {
            for &dy in &[-4.0_f32, 0.0, 4.0] {
                painter.circle_filled(Pos2::new(center.x + dx, center.y + dy), 1.1, dot_color);
            }
        }
    }
}

fn paint_toolbar_snap_preview(ctx: &egui::Context, canvas_rect: Rect, zone: SnapZone, horiz_size: Vec2, vert_size: Vec2, palette: &EditorPalette) {
    let (target_pos, size, label) = match zone {
        SnapZone::Top => (ToolbarPosition::FloatingTop, horiz_size, tr("Snap Top")),
        SnapZone::Bottom => (ToolbarPosition::FloatingBottom, horiz_size, tr("Snap Bottom")),
        SnapZone::Left => (ToolbarPosition::FloatingLeft, vert_size, tr("Snap Left")),
        SnapZone::Right => (ToolbarPosition::FloatingRight, vert_size, tr("Snap Right")),
        SnapZone::None => return,
    };
    let center = default_pill_center(target_pos, size, canvas_rect);
    let preview = clamp_pill_rect_in_canvas(center, size, canvas_rect);
    let fill = Color32::from_rgba_unmultiplied(palette.accent_solid.r(), palette.accent_solid.g(), palette.accent_solid.b(), 32);
    let stroke = Stroke::new(1.5, palette.accent_solid);
    let _ =
        Area::new(Id::NULL.with("textcraft_tb_snap_preview")).order(Order::Middle).interactable(false).fade_in(false).fixed_pos(preview.min).show(
            ctx,
            |ui| {
                let (rect, _) = ui.allocate_exact_size(preview.size(), Sense::hover());
                paint_smooth_rounded_rect(ui.painter(), rect, 12.0, fill, stroke);
                if matches!(zone, SnapZone::Top | SnapZone::Bottom) {
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(11.5), palette.accent_text);
                }
            },
        );
}

struct ToolbarButtonsParams {
    pill_rect: Rect,
    vertical: bool,
    btn_px: f32,
    gap: f32,
    icon_px: f32,
    color_scheme: ToolbarColorScheme,
    tooltip_place: TooltipPlacement,
    heading_open: bool,
    alert_open: bool,
}

struct ToolbarButtonsOut {
    event: Option<ToolbarEvent>,
    heading_anchor: Option<Rect>,
    alert_anchor: Option<Rect>,
}

fn paint_toolbar_buttons(ui: &mut Ui, items: &[ToolSlot], p: &ToolbarButtonsParams, palette: &EditorPalette) -> ToolbarButtonsOut {
    let mut out = ToolbarButtonsOut { event: None, heading_anchor: None, alert_anchor: None };
    let ctx = ui.ctx().clone();
    let ppp = ctx.pixels_per_point();
    let mut cursor = if p.vertical { p.pill_rect.min.y + GRIP_EXTENT + 2.0 } else { p.pill_rect.min.x + GRIP_EXTENT + 2.0 };
    let max_main = if p.vertical { p.pill_rect.max.y - PILL_PAD_MAIN } else { p.pill_rect.max.x - PILL_PAD_MAIN };
    let mid_cross = if p.vertical { p.pill_rect.center().x } else { p.pill_rect.center().y };

    for slot in items {
        match *slot {
            ToolSlot::Divider => {
                if cursor + 7.0 > max_main {
                    break;
                }
                let pos = snap_to_pixel(cursor + 3.5, ppp);
                let seg = if p.vertical {
                    [Pos2::new(mid_cross - 7.0, pos), Pos2::new(mid_cross + 7.0, pos)]
                } else {
                    [Pos2::new(pos, mid_cross - 7.0), Pos2::new(pos, mid_cross + 7.0)]
                };
                ui.painter().line_segment(seg, Stroke::new(1.0, palette.card_divider));
                cursor += 8.0;
            }
            ToolSlot::IconBtn { icon, tooltip, active, has_chevron, group, action } => {
                let main_sz = if !p.vertical && has_chevron { p.btn_px + 7.0 } else { p.btn_px };
                let cross_sz = if p.vertical && has_chevron { p.btn_px + 6.0 } else { p.btn_px };
                if cursor + main_sz > max_main + 1.5 {
                    break;
                }
                let rect = if p.vertical {
                    Rect::from_center_size(Pos2::new(mid_cross, cursor + main_sz * 0.5), Vec2::new(cross_sz, main_sz))
                } else {
                    Rect::from_center_size(Pos2::new(cursor + main_sz * 0.5, mid_cross), Vec2::new(main_sz, cross_sz))
                };
                let is_active = active || (icon == ToolIcon::HeadingMenu && p.heading_open) || (icon == ToolIcon::AlertMenu && p.alert_open);
                let resp = ui.interact(rect, ui.make_persistent_id(("tb_icon", icon as u8)), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                paint_tool_button_bg(ui.painter(), rect, is_active, resp.hovered(), p.color_scheme, palette);
                let icon_color = resolve_icon_color(group, is_active, resp.hovered(), p.color_scheme, palette);
                let icon_center = Pos2::new(if has_chevron { rect.center().x - 3.0 } else { rect.center().x }, rect.center().y);
                paint_tool_icon(ui.ctx(), ui.painter(), icon_center, p.icon_px, icon, icon_color);
                if has_chevron {
                    paint_mini_chevron(ui.painter(), Pos2::new(rect.max.x - 5.5, rect.center().y + 0.5), palette.text_muted);
                }
                let popup_is_open = (icon == ToolIcon::HeadingMenu && p.heading_open) || (icon == ToolIcon::AlertMenu && p.alert_open);
                if !popup_is_open {
                    show_codex_tooltip_placed(ui, &resp, tooltip, None, p.tooltip_place, palette);
                }
                if resp.clicked() {
                    if icon == ToolIcon::HeadingMenu {
                        let next = !p.heading_open;
                        ctx.data_mut(|d| {
                            d.insert_temp(Id::NULL.with(HEADING_POPUP_KEY), next);
                            d.insert_temp(Id::NULL.with(ALERT_POPUP_KEY), false);
                        });
                    } else if icon == ToolIcon::AlertMenu {
                        let next = !p.alert_open;
                        ctx.data_mut(|d| {
                            d.insert_temp(Id::NULL.with(ALERT_POPUP_KEY), next);
                            d.insert_temp(Id::NULL.with(HEADING_POPUP_KEY), false);
                        });
                    } else {
                        out.event = Some(action);
                    }
                }
                if icon == ToolIcon::HeadingMenu {
                    out.heading_anchor = Some(rect);
                } else if icon == ToolIcon::AlertMenu {
                    out.alert_anchor = Some(rect);
                }
                cursor += main_sz + p.gap;
            }
        }
    }
    out
}

/// Renders fixed window-level workbench controls (`[Focus]  [Source | Split | Live]  |  [Outline]`)
/// inside the TitleBar's trailing slot (immediately left of the window caption buttons).
///
/// Because these controls live in the full-width TitleBar rather than inside the resizable editor
/// tab strip, toggling Outline, Workspace Tree, or Split Preview NEVER shifts any button's position.
pub fn show_titlebar_workbench_controls(
    ui: &mut Ui,
    _bar_center_y: f32,
    snap: &WorkbenchViewControlsSnapshot,
    palette: &EditorPalette,
) -> Option<WorkbenchViewControlEvent> {
    let show_focus = snap.show_md_modes && snap.md_mode == MarkdownViewMode::Live;
    let has_trailing = snap.show_outline_btn || snap.show_new_tab_btn;
    let mode_w = if snap.is_minimal { 56.0 } else { 84.0 };
    let mut total_w = 0.0f32;
    if show_focus {
        total_w += 26.0 + 6.0;
    }
    if snap.show_md_modes {
        total_w += mode_w;
    }
    if snap.show_md_modes && has_trailing {
        total_w += 11.0;
    }
    if has_trailing {
        total_w += 26.0;
    }
    if total_w <= 0.0 {
        return None;
    }

    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(total_w + 4.0, 24.0), Sense::hover());
    if ui.is_sizing_pass() {
        return None;
    }

    let mut event = None;
    let center_y = bar_rect.center().y.round();
    let ctrl_h = bar_rect.height().min(22.0);
    let mut cursor_right = bar_rect.max.x - 4.0;

    // 1. Far-right fixed slot: Document Outline sidebar toggle (Standard/Workspace) or `+` New Tab
    //    shortcut when Minimal mode collapses the single-tab strip.
    if snap.show_outline_btn {
        let rect = Rect::from_center_size(Pos2::new(cursor_right - 13.0, center_y), Vec2::new(26.0, ctrl_h));
        let resp = ui.interact(rect, ui.make_persistent_id("titlebar_outline_btn"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Document Outline")));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        paint_header_floating_icon_btn_bg(ui.painter(), rect, snap.outline_open, resp.hovered(), palette);
        let color = if snap.outline_open {
            palette.accent_text
        } else if resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        paint_tool_icon(ui.ctx(), ui.painter(), rect.center(), 14.5, ToolIcon::OutlineDrawer, color);
        show_codex_tooltip_placed(ui, &resp, tr("Document Outline"), Some("Ctrl+Shift+O"), TooltipPlacement::Below, palette);
        if resp.clicked() {
            event = Some(WorkbenchViewControlEvent::ToggleOutline);
        }
        cursor_right = rect.min.x;
    } else if snap.show_new_tab_btn {
        let rect = Rect::from_center_size(Pos2::new(cursor_right - 13.0, center_y), Vec2::new(26.0, ctrl_h));
        let resp = ui.interact(rect, ui.make_persistent_id("titlebar_new_tab_btn"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("New Tab (Ctrl+N)")));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        paint_tool_button_bg(ui.painter(), rect, false, resp.hovered(), ToolbarColorScheme::Monochrome, palette);
        let color = if resp.hovered() { palette.text_normal } else { palette.text_muted };
        paint_lucide_icon(ui.ctx(), ui.painter(), rect.center(), 14.5, LucideIcon::Plus, color);
        show_codex_tooltip_placed(ui, &resp, tr("New Tab"), Some("Ctrl+N"), TooltipPlacement::Below, palette);
        if resp.clicked() {
            event = Some(WorkbenchViewControlEvent::NewTab);
        }
        cursor_right = rect.min.x;
    }

    if snap.show_md_modes && has_trailing {
        let sep_x = snap_to_pixel(cursor_right - 5.5, ui.ctx().pixels_per_point());
        ui.painter().line_segment([Pos2::new(sep_x, center_y - 5.5), Pos2::new(sep_x, center_y + 5.5)], Stroke::new(1.0, palette.card_divider));
        cursor_right -= 11.0;
    }

    // 2. Fixed Markdown mode capsule: 2-state (`Source | Live`) in Minimal, 3-state (`Source | Split | Live`) otherwise.
    if snap.show_md_modes {
        let seg_rect = Rect::from_center_size(Pos2::new(cursor_right - mode_w * 0.5, center_y), Vec2::new(mode_w, ctrl_h));
        if let Some(next_mode) = show_mode_icon_capsule(ui, seg_rect, snap.md_mode, snap.is_minimal, palette) {
            event = Some(WorkbenchViewControlEvent::SetMarkdownMode(next_mode));
        }
        cursor_right = seg_rect.min.x - 6.0;
    }

    // 3. Optional Focus Mode icon button (sits to the left so toggling Live never shifts mode switcher or Outline).
    if show_focus {
        let rect = Rect::from_center_size(Pos2::new(cursor_right - 13.0, center_y), Vec2::new(26.0, ctrl_h));
        let resp = ui.interact(rect, ui.make_persistent_id("titlebar_focus_btn"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Focus Mode")));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        paint_header_floating_icon_btn_bg(ui.painter(), rect, snap.focus_mode, resp.hovered(), palette);
        let color = if snap.focus_mode {
            palette.accent_text
        } else if resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        paint_tool_icon(ui.ctx(), ui.painter(), rect.center(), 14.5, ToolIcon::FocusFrame, color);
        show_codex_tooltip_placed(ui, &resp, tr("Focus Mode"), None, TooltipPlacement::Below, palette);
        if resp.clicked() {
            event = Some(WorkbenchViewControlEvent::ToggleFocusMode);
        }
    }

    event
}

#[derive(Clone, Copy)]
enum ToolGroup {
    Heading,
    Inline,
    Insert,
    Alert,
    Task,
}

#[derive(Clone, Copy)]
enum ToolSlot {
    Divider,
    IconBtn { icon: ToolIcon, tooltip: &'static str, active: bool, has_chevron: bool, group: ToolGroup, action: ToolbarEvent },
}

fn push_divider_if_needed(slots: &mut Vec<ToolSlot>) {
    if !slots.is_empty() && !matches!(slots.last(), Some(ToolSlot::Divider)) {
        slots.push(ToolSlot::Divider);
    }
}

fn build_toolbar_layout(snap: &ToolbarStateSnapshot) -> Vec<ToolSlot> {
    let mut slots = Vec::with_capacity(18);
    append_markdown_slots(&mut slots, snap.config);
    slots
}

fn append_markdown_slots(slots: &mut Vec<ToolSlot>, cfg: ToolbarConfig) {
    if cfg.show_headings {
        push_divider_if_needed(slots);
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Heading2,
            tooltip: tr("Heading 2"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Heading,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Heading(2)),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Heading3,
            tooltip: tr("Heading 3"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Heading,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Heading(3)),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::HeadingMenu,
            tooltip: tr("Heading Level (H1–H6)"),
            active: false,
            has_chevron: true,
            group: ToolGroup::Heading,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Heading(1)),
        });
    }

    if cfg.show_inline_style {
        push_divider_if_needed(slots);
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Bold,
            tooltip: tr("Bold (Ctrl+B)"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Inline,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Bold),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Italic,
            tooltip: tr("Italic (Ctrl+I)"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Inline,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Italic),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Strike,
            tooltip: tr("Strikethrough (Ctrl+Shift+X)"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Inline,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Strike),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::InlineCode,
            tooltip: tr("Inline Code"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Inline,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::InlineCode),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::ClearFormat,
            tooltip: tr("Clear Formatting"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Inline,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::ClearFormatting),
        });
    }

    if cfg.show_insert_blocks {
        push_divider_if_needed(slots);
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Link,
            tooltip: tr("Insert Link (Ctrl+K)"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Insert,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Link),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Table,
            tooltip: tr("Insert Table"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Insert,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Table),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::TaskCheck,
            tooltip: tr("Insert Task List"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Task,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::TaskItem),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::AlertMenu,
            tooltip: tr("Insert Alert Callout"),
            active: false,
            has_chevron: true,
            group: ToolGroup::Alert,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Alert(AlertKind::Note)),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::CodeBlock,
            tooltip: tr("Insert Code Block"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Insert,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::CodeFence),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::BulletList,
            tooltip: tr("Bullet List"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Insert,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::BulletList),
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Quote,
            tooltip: tr("Blockquote"),
            active: false,
            has_chevron: false,
            group: ToolGroup::Insert,
            action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Quote),
        });
    }
}

fn measure_toolbar_main(slots: &[ToolSlot], btn_px: f32, gap: f32, vertical: bool) -> f32 {
    let mut span = PILL_PAD_MAIN + 4.0;
    for slot in slots {
        match *slot {
            ToolSlot::Divider => span += 8.0,
            ToolSlot::IconBtn { has_chevron, .. } => span += if !vertical && has_chevron { btn_px + 7.0 + gap } else { btn_px + gap },
        }
    }
    span
}

fn paint_tool_button_bg(painter: &egui::Painter, rect: Rect, active: bool, hovered: bool, scheme: ToolbarColorScheme, palette: &EditorPalette) {
    if active {
        let stroke =
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(palette.accent_solid.r(), palette.accent_solid.g(), palette.accent_solid.b(), 95));
        paint_smooth_rounded_rect(painter, rect, UiRadius::SM, palette.accent_soft, stroke);
    } else if hovered {
        let fill = match scheme {
            ToolbarColorScheme::AccentTinted => palette.accent_soft,
            _ => palette.card_row_hover_bg,
        };
        paint_smooth_rounded_rect(painter, rect, UiRadius::SM, fill, Stroke::NONE);
    }
}

fn resolve_icon_color(group: ToolGroup, active: bool, hovered: bool, scheme: ToolbarColorScheme, palette: &EditorPalette) -> Color32 {
    if active {
        return palette.accent_text;
    }
    match scheme {
        ToolbarColorScheme::Monochrome => {
            if hovered {
                palette.text_normal
            } else {
                blend_rgb(palette.text_normal, palette.text_muted, 0.25)
            }
        }
        ToolbarColorScheme::AccentTinted => {
            if hovered {
                palette.accent_text
            } else {
                blend_rgb(palette.text_normal, palette.accent_text, 0.35)
            }
        }
        ToolbarColorScheme::SemanticColor => match group {
            ToolGroup::Heading => palette.accent_text,
            ToolGroup::Inline => palette.syntax_color(textcraft_syntax::HighlightRole::Function),
            ToolGroup::Insert => palette.syntax_color(textcraft_syntax::HighlightRole::Type),
            ToolGroup::Task => palette.diff_add_fg,
            ToolGroup::Alert => palette.warn_fg,
        },
    }
}

fn paint_header_floating_icon_btn_bg(painter: &egui::Painter, rect: Rect, active: bool, hovered: bool, palette: &EditorPalette) {
    let shadow_col = Color32::from_black_alpha(if palette.is_dark { 28 } else { 9 });
    paint_smooth_rounded_rect(painter, rect.translate(Vec2::new(0.0, 1.0)), UiRadius::CONTROL, shadow_col, Stroke::NONE);
    if active {
        let stroke = Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(
                palette.accent_solid.r(),
                palette.accent_solid.g(),
                palette.accent_solid.b(),
                if palette.is_dark { 96 } else { 78 },
            ),
        );
        paint_smooth_rounded_rect(painter, rect, UiRadius::CONTROL, palette.accent_soft, stroke);
    } else if hovered {
        paint_smooth_rounded_rect(painter, rect, UiRadius::CONTROL, palette.card_row_hover_bg, Stroke::new(1.0, palette.control_border));
    } else {
        paint_smooth_rounded_rect(painter, rect, UiRadius::CONTROL, palette.card_bg, Stroke::new(1.0, palette.card_border));
    }
}

/// Sleek icon-only Markdown view mode floating white island capsule (`Source | Live` in Minimal,
/// `Source | Split | Live` in Standard/Workspace).
fn show_mode_icon_capsule(
    ui: &mut Ui,
    rect: Rect,
    active_mode: MarkdownViewMode,
    is_minimal: bool,
    palette: &EditorPalette,
) -> Option<MarkdownViewMode> {
    let mut picked = None;
    let shadow_col = Color32::from_black_alpha(if palette.is_dark { 30 } else { 10 });
    paint_smooth_rounded_rect(ui.painter(), rect.translate(Vec2::new(0.0, 1.0)), UiRadius::CONTROL, shadow_col, Stroke::NONE);
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, palette.card_bg, Stroke::new(1.0, palette.card_border));
    let inner = rect.shrink(2.0);
    let modes_min: [(MarkdownViewMode, ToolIcon, &str, Option<&str>); 2] = [
        (MarkdownViewMode::Source, ToolIcon::ModeSource, tr("Source Mode"), None),
        (MarkdownViewMode::Live, ToolIcon::ModeLive, tr("Live WYSIWYG"), Some("Ctrl+Shift+V")),
    ];
    let modes_full: [(MarkdownViewMode, ToolIcon, &str, Option<&str>); 3] = [
        (MarkdownViewMode::Source, ToolIcon::ModeSource, tr("Source Mode"), None),
        (MarkdownViewMode::Split, ToolIcon::ModeSplit, tr("Split Preview"), Some("Ctrl+Shift+V")),
        (MarkdownViewMode::Live, ToolIcon::ModeLive, tr("Live WYSIWYG"), None),
    ];
    let slice: &[(MarkdownViewMode, ToolIcon, &str, Option<&str>)] = if is_minimal { &modes_min } else { &modes_full };
    let count = slice.len() as f32;
    let seg_gap = 2.0;
    let seg_w = (inner.width() - seg_gap * (count - 1.0)) / count;
    for (idx, &(mode, icon, tip, shortcut)) in slice.iter().enumerate() {
        let seg_rect = Rect::from_min_size(Pos2::new(inner.min.x + idx as f32 * (seg_w + seg_gap), inner.min.y), Vec2::new(seg_w, inner.height()));
        let is_active = active_mode == mode;
        let resp = ui.interact(seg_rect, ui.make_persistent_id(("titlebar_md_mode", idx)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if is_active {
            paint_smooth_rounded_rect(ui.painter(), seg_rect, UiRadius::SM, palette.accent_solid, Stroke::NONE);
        } else if resp.hovered() {
            paint_smooth_rounded_rect(ui.painter(), seg_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
        }
        let color = if is_active {
            palette.accent_on_solid
        } else if resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        paint_tool_icon(ui.ctx(), ui.painter(), seg_rect.center(), 13.5, icon, color);
        show_codex_tooltip_placed(ui, &resp, tip, shortcut, TooltipPlacement::Below, palette);
        if resp.clicked() {
            picked = Some(mode);
        }
    }
    picked
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PopupSide {
    Above,
    Below,
    Left,
    Right,
}

fn clamped_popup_pos(anchor: Rect, popup_size: Vec2, side: PopupSide, screen: Rect) -> Pos2 {
    let raw = match side {
        PopupSide::Above => Pos2::new(anchor.min.x, anchor.min.y - popup_size.y - 6.0),
        PopupSide::Below => Pos2::new(anchor.min.x, anchor.max.y + 6.0),
        PopupSide::Left => Pos2::new(anchor.min.x - popup_size.x - 6.0, anchor.center().y - popup_size.y * 0.5),
        PopupSide::Right => Pos2::new(anchor.max.x + 6.0, anchor.center().y - popup_size.y * 0.5),
    };
    let min_x = screen.min.x + 8.0;
    let min_y = screen.min.y + 8.0;
    let max_x = (screen.max.x - popup_size.x - 8.0).max(min_x);
    let max_y = (screen.max.y - popup_size.y - 8.0).max(min_y);
    Pos2::new(raw.x.clamp(min_x, max_x).round(), raw.y.clamp(min_y, max_y).round())
}

fn show_heading_popup(ctx: &egui::Context, anchor: Rect, side: PopupSide, palette: &EditorPalette) -> Option<u8> {
    let mut picked = None;
    let pos = clamped_popup_pos(anchor, Vec2::new(158.0, 192.0), side, ctx.content_rect());
    let area = Area::new(Id::NULL.with("textcraft_tb_heading_menu")).order(Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
        Frame::NONE
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0, palette.card_border))
            .corner_radius(CornerRadius::same(10))
            .shadow(Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 120 } else { 36 }) })
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.set_width(146.0);
                for (level, label, size) in [
                    (1u8, tr("Heading 1"), 15.0),
                    (2, tr("Heading 2"), 14.0),
                    (3, tr("Heading 3"), 13.0),
                    (4, tr("Heading 4"), 12.5),
                    (5, tr("Heading 5"), 12.0),
                    (6, tr("Heading 6"), 11.5),
                    (0, tr("Plain Paragraph"), 12.0),
                ] {
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(134.0, 24.0), Sense::click());
                    if resp.hovered() {
                        paint_smooth_rounded_rect(ui.painter(), r, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
                    }
                    ui.painter().text(
                        Pos2::new(r.min.x + 8.0, r.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(size),
                        palette.text_normal,
                    );
                    if resp.clicked() {
                        picked = Some(level);
                    }
                }
            });
    });
    if ctx.input(|i| i.pointer.any_pressed())
        && let Some(p) = ctx.pointer_interact_pos()
        && !area.response.rect.contains(p)
        && !anchor.contains(p)
    {
        ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with(HEADING_POPUP_KEY), false));
    }
    picked
}

fn show_alert_popup(ctx: &egui::Context, anchor: Rect, side: PopupSide, palette: &EditorPalette) -> Option<AlertKind> {
    let mut picked = None;
    let pos = clamped_popup_pos(anchor, Vec2::new(154.0, 144.0), side, ctx.content_rect());
    let area = Area::new(Id::NULL.with("textcraft_tb_alert_menu")).order(Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
        Frame::NONE
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0, palette.card_border))
            .corner_radius(CornerRadius::same(10))
            .shadow(Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 120 } else { 36 }) })
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.set_width(142.0);
                for (kind, dot) in [
                    (AlertKind::Note, palette.accent_solid),
                    (AlertKind::Tip, palette.diff_add_fg),
                    (AlertKind::Important, Color32::from_rgb(130, 80, 223)),
                    (AlertKind::Warning, palette.warn_fg),
                    (AlertKind::Caution, palette.diff_del_fg),
                ] {
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(130.0, 24.0), Sense::click());
                    if resp.hovered() {
                        paint_smooth_rounded_rect(ui.painter(), r, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
                    }
                    ui.painter().circle_filled(Pos2::new(r.min.x + 11.0, r.center().y), 3.5, dot);
                    ui.painter().text(
                        Pos2::new(r.min.x + 22.0, r.center().y),
                        Align2::LEFT_CENTER,
                        kind.title(),
                        FontId::proportional(12.0),
                        palette.text_normal,
                    );
                    if resp.clicked() {
                        picked = Some(kind);
                    }
                }
            });
    });
    if ctx.input(|i| i.pointer.any_pressed())
        && let Some(p) = ctx.pointer_interact_pos()
        && !area.response.rect.contains(p)
        && !anchor.contains(p)
    {
        ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with(ALERT_POPUP_KEY), false));
    }
    picked
}

fn paint_mini_chevron(painter: &egui::Painter, c: Pos2, color: Color32) {
    let s = Stroke::new(1.2, color);
    painter.line_segment([Pos2::new(c.x - 2.3, c.y - 1.1), Pos2::new(c.x, c.y + 1.3)], s);
    painter.line_segment([Pos2::new(c.x, c.y + 1.3), Pos2::new(c.x + 2.3, c.y - 1.1)], s);
}

/// Maps a semantic [`ToolIcon`] onto its official Lucide 24×24 SVG icon.
impl ToolIcon {
    #[must_use]
    pub const fn to_lucide(self) -> LucideIcon {
        match self {
            Self::ClearFormat => LucideIcon::RemoveFormatting,
            Self::Heading2 => LucideIcon::Heading2,
            Self::Heading3 => LucideIcon::Heading3,
            Self::HeadingMenu => LucideIcon::Heading,
            Self::Bold => LucideIcon::Bold,
            Self::Italic => LucideIcon::Italic,
            Self::Strike => LucideIcon::Strikethrough,
            Self::InlineCode => LucideIcon::Code,
            Self::Link => LucideIcon::Link2,
            Self::Table => LucideIcon::Table2,
            Self::TaskCheck => LucideIcon::ListChecks,
            Self::AlertMenu => LucideIcon::MessageSquareWarning,
            Self::CodeBlock => LucideIcon::SquareCode,
            Self::BulletList => LucideIcon::List,
            Self::Quote => LucideIcon::Quote,
            Self::ModeSplit => LucideIcon::Columns2,
            Self::ModeSource => LucideIcon::CodeXml,
            Self::ModeLive => LucideIcon::BookOpen,
            Self::FocusFrame => LucideIcon::Focus,
            Self::OutlineDrawer => LucideIcon::PanelRight,
        }
    }
}

/// Paints a crisp DPI-aware Lucide SVG toolbar icon centered at `c` with logical size `sz`.
pub fn paint_tool_icon(ctx: &egui::Context, painter: &egui::Painter, c: Pos2, sz: f32, icon: ToolIcon, color: Color32) {
    paint_lucide_icon(ctx, painter, c, sz, icon.to_lucide(), color);
}

#[cfg(test)]
mod tests {
    use crate::storage::{ToolbarConfig, ToolbarVisibility};

    use super::{ToolbarStateSnapshot, build_toolbar_layout, should_show_toolbar};

    #[test]
    fn visibility_and_group_toggles_adapt_cleanly_between_live_and_hidden() {
        let mut cfg = ToolbarConfig::default();
        assert!(!should_show_toolbar(cfg, false));
        assert!(should_show_toolbar(cfg, true));

        cfg.visibility = ToolbarVisibility::Hidden;
        assert!(!should_show_toolbar(cfg, true));

        cfg.visibility = ToolbarVisibility::LiveOnly;
        let md_snap = ToolbarStateSnapshot { config: cfg };
        let md_full = build_toolbar_layout(&md_snap).len();
        cfg.show_insert_blocks = false;
        let md_trimmed = build_toolbar_layout(&ToolbarStateSnapshot { config: cfg }).len();
        assert!(md_trimmed < md_full);
    }

    #[test]
    fn floating_toolbar_snaps_to_all_four_edges_and_stays_inside_canvas() {
        use egui::{Pos2, Rect, Vec2};

        use crate::storage::ToolbarPosition;

        let canvas = Rect::from_min_max(Pos2::new(100.0, 60.0), Pos2::new(1100.0, 760.0));
        let horiz = Vec2::new(320.0, 37.0);
        let vert = Vec2::new(43.0, 320.0);

        // Near all 4 edges snaps cleanly to Top / Bottom / Left / Right.
        assert_eq!(
            super::commit_toolbar_drop(Pos2::new(560.0, 95.0), canvas, ToolbarPosition::FloatingBottom),
            super::ToolbarEvent::MoveToolbar { position: ToolbarPosition::FloatingTop, floating_anchor: None }
        );
        assert_eq!(
            super::commit_toolbar_drop(Pos2::new(560.0, 710.0), canvas, ToolbarPosition::FloatingTop),
            super::ToolbarEvent::MoveToolbar { position: ToolbarPosition::FloatingBottom, floating_anchor: None }
        );
        assert_eq!(
            super::commit_toolbar_drop(Pos2::new(140.0, 360.0), canvas, ToolbarPosition::FloatingBottom),
            super::ToolbarEvent::MoveToolbar { position: ToolbarPosition::FloatingLeft, floating_anchor: None }
        );
        assert_eq!(
            super::commit_toolbar_drop(Pos2::new(1040.0, 360.0), canvas, ToolbarPosition::FloatingBottom),
            super::ToolbarEvent::MoveToolbar { position: ToolbarPosition::FloatingRight, floating_anchor: None }
        );

        // Left & Right resolve to vertical pills; Top & Bottom resolve to horizontal pills.
        for (pos, expect_vert) in [
            (ToolbarPosition::FloatingTop, false),
            (ToolbarPosition::FloatingBottom, false),
            (ToolbarPosition::FloatingLeft, true),
            (ToolbarPosition::FloatingRight, true),
        ] {
            let cfg = ToolbarConfig { position: pos, floating_anchor: None, ..ToolbarConfig::default() };
            let (rect, vertical, _) = super::resolve_floating_rect(cfg, canvas, super::ToolbarDragState::default(), horiz, vert);
            assert_eq!(vertical, expect_vert);
            assert!(canvas.contains_rect(rect));
        }

        // Mid-canvas drop preserves custom normalized anchor and clamps cleanly inside canvas.
        let free = super::commit_toolbar_drop(Pos2::new(450.0, 340.0), canvas, ToolbarPosition::FloatingLeft);
        let super::ToolbarEvent::MoveToolbar { position, floating_anchor } = free else {
            panic!("expected MoveToolbar event");
        };
        assert_eq!(position, ToolbarPosition::FloatingLeft);
        let anchor = floating_anchor.expect("custom floating anchor");
        let cfg = ToolbarConfig { position, floating_anchor: Some(anchor), ..ToolbarConfig::default() };
        let (rect, vertical, _) = super::resolve_floating_rect(cfg, canvas, super::ToolbarDragState::default(), horiz, vert);
        assert!(vertical);
        assert!(canvas.contains_rect(rect));
    }
}
