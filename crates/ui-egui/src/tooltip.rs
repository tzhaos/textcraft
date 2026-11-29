//! Codex-style dark pill hover tooltips with inline shortcut keycap badges and 4-edge viewport adaptation.
//!
//! Centered horizontally on the hovered button, automatically flipping vertically when near top/bottom
//! window edges and clamping inward with an 8px margin when near left/right edges so tooltips never clip.

use std::time::Duration;

use egui::epaint::PathShape;
use egui::{Align2, Area, Color32, CornerRadius, FontId, Id, Order, Pos2, Rect, Response, Shadow, Stroke, Ui, Vec2};

use crate::palette::EditorPalette;

const TOOLTIP_STATE_KEY: &str = "textcraft_codex_tooltip_hover_state";
const HOVER_DELAY_SECS: f64 = 0.24;
const HANDOFF_WINDOW_SECS: f64 = 0.28;
const ANCHOR_GAP: f32 = 6.0;
const EDGE_MARGIN: f32 = 8.0;

/// Preferred placement of a Codex hover tooltip relative to its anchor button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooltipPlacement {
    /// Automatically places below for upper-half controls and above for lower-half controls, flipping if tight.
    Auto,
    /// Prefers below the button, flipping above when near the bottom viewport edge.
    Below,
    /// Prefers above the button, flipping below when near the top viewport edge.
    Above,
    /// Prefers to the right of the button (vertically centered), flipping left when near the right edge.
    Right,
}

#[derive(Clone, Copy, Debug)]
struct HoverTracker {
    active_id: Option<Id>,
    hover_since: f64,
    last_visible_at: f64,
}

impl Default for HoverTracker {
    fn default() -> Self {
        Self { active_id: None, hover_since: 0.0, last_visible_at: -10.0 }
    }
}

/// Shows a Codex-style dark rounded pill tooltip when `response` is hovered.
///
/// - Renders centered relative to `response.rect`, adapting smoothly to all 4 app viewport edges.
/// - When `shortcut` is `Some("Ctrl+N")`, appends an inline translucent keycap badge right beside `label`.
/// - Uses a crisp 240ms hover delay with instant handoff while scanning across adjacent toolbar icons.
pub fn show_codex_tooltip(ui: &Ui, response: &Response, label: &str, shortcut: Option<&str>, palette: &EditorPalette) {
    show_codex_tooltip_placed(ui, response, label, shortcut, TooltipPlacement::Auto, palette);
}

/// Same as [`show_codex_tooltip`] with an explicit [`TooltipPlacement`] preference.
pub fn show_codex_tooltip_placed(
    ui: &Ui,
    response: &Response,
    label: &str,
    shortcut: Option<&str>,
    placement: TooltipPlacement,
    palette: &EditorPalette,
) {
    if response.hovered() {
        show_codex_tooltip_rect(ui, response.id, response.rect, label, shortcut, placement, palette);
    }
}

/// Shows a Codex-style dark rounded pill tooltip anchored to an arbitrary hovered screen `anchor_rect`
/// (used for composite controls such as individual `TabStrip` tabs).
pub fn show_codex_tooltip_rect(
    ui: &Ui,
    anchor_id: Id,
    anchor_rect: Rect,
    label: &str,
    shortcut: Option<&str>,
    placement: TooltipPlacement,
    palette: &EditorPalette,
) {
    if ui.is_sizing_pass() || label.is_empty() {
        return;
    }

    let ctx = ui.ctx();
    let (now, any_down) = ctx.input(|i| (i.time, i.pointer.any_down()));
    if any_down {
        return;
    }

    let state_id = Id::NULL.with(TOOLTIP_STATE_KEY);
    let mut tracker = ctx.data(|d| d.get_temp::<HoverTracker>(state_id)).unwrap_or_default();
    let switched_while_warm = now - tracker.last_visible_at <= HANDOFF_WINDOW_SECS;

    if tracker.active_id != Some(anchor_id) {
        tracker.active_id = Some(anchor_id);
        tracker.hover_since = if switched_while_warm { now - HOVER_DELAY_SECS } else { now };
    }

    let elapsed = now - tracker.hover_since;
    if elapsed < HOVER_DELAY_SECS {
        ctx.data_mut(|d| d.insert_temp(state_id, tracker));
        let remaining = (HOVER_DELAY_SECS - elapsed).max(0.016);
        ctx.request_repaint_after(Duration::from_secs_f64(remaining));
        return;
    }

    tracker.last_visible_at = now;
    ctx.data_mut(|d| d.insert_temp(state_id, tracker));

    paint_tooltip_pill(ctx, anchor_id, anchor_rect, label, shortcut, placement, palette);
}

/// Paints a high-resolution anti-aliased rounded rectangle (16 arc segments per corner, <0.02px
/// chord deviation) to eliminate the polygonal faceting of `egui`'s default coarse corner tessellation.
pub fn paint_smooth_rounded_rect(painter: &egui::Painter, rect: Rect, radius: f32, fill: Color32, stroke: Stroke) {
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    if r <= 0.5 {
        painter.rect_filled(rect, 0.0, fill);
        if stroke.width > 0.0 {
            painter.rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Inside);
        }
        return;
    }
    const SEGMENTS_PER_CORNER: usize = 16;
    let mut pts = Vec::with_capacity((SEGMENTS_PER_CORNER + 1) * 4);
    let corners = [
        (Pos2::new(rect.max.x - r, rect.min.y + r), -std::f32::consts::FRAC_PI_2, 0.0),
        (Pos2::new(rect.max.x - r, rect.max.y - r), 0.0, std::f32::consts::FRAC_PI_2),
        (Pos2::new(rect.min.x + r, rect.max.y - r), std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
        (Pos2::new(rect.min.x + r, rect.min.y + r), std::f32::consts::PI, std::f32::consts::PI + std::f32::consts::FRAC_PI_2),
    ];
    for (center, start_angle, end_angle) in corners {
        for i in 0..=SEGMENTS_PER_CORNER {
            let t = i as f32 / SEGMENTS_PER_CORNER as f32;
            let angle = start_angle + (end_angle - start_angle) * t;
            pts.push(Pos2::new(center.x + r * angle.cos(), center.y + r * angle.sin()));
        }
    }
    painter.add(PathShape::convex_polygon(pts, fill, stroke));
}

fn paint_tooltip_pill(
    ctx: &egui::Context,
    anchor_id: Id,
    anchor: Rect,
    label: &str,
    shortcut: Option<&str>,
    placement: TooltipPlacement,
    palette: &EditorPalette,
) {
    let label_font = FontId::proportional(13.0);
    let key_font = FontId::proportional(12.0);
    let label_color = Color32::from_rgb(248, 249, 252);
    let key_color = Color32::from_rgb(232, 236, 244);

    let (label_galley, key_galley) = ctx.fonts_mut(|fonts| {
        let lg = fonts.layout_no_wrap(label.to_owned(), label_font, label_color);
        let kg = shortcut.filter(|s| !s.is_empty()).map(|s| fonts.layout_no_wrap(s.to_owned(), key_font, key_color));
        (lg, kg)
    });

    let pad_l = 11.0;
    let pad_r = if key_galley.is_some() { 6.0 } else { 11.0 };
    let pad_v = 6.0;
    let key_gap = 7.0;
    let key_pad_h = 7.0;
    let key_pad_v = 2.0;

    let key_size = key_galley.as_ref().map(|g| Vec2::new(g.size().x + key_pad_h * 2.0, g.size().y + key_pad_v * 2.0));
    let content_h = label_galley.size().y.max(key_size.map_or(0.0, |s| s.y));
    let pill_w = pad_l + label_galley.size().x + key_size.map_or(0.0, |s| key_gap + s.x) + pad_r;
    let pill_h = (content_h + pad_v * 2.0).max(28.0);
    let pill_size = Vec2::new(pill_w.ceil(), pill_h.ceil());

    let screen = ctx.content_rect();
    let pos = compute_clamped_position(anchor, pill_size, screen, placement);

    let bg = if palette.is_dark { Color32::from_rgb(38, 41, 49) } else { Color32::from_rgb(25, 26, 30) };
    let border = if palette.is_dark { Stroke::new(1.0, Color32::from_rgb(66, 70, 82)) } else { Stroke::NONE };
    let key_bg = Color32::from_rgba_unmultiplied(255, 255, 255, if palette.is_dark { 34 } else { 38 });
    let shadow_alpha = if palette.is_dark { 130 } else { 44 };

    let area = Area::new(Id::NULL.with(("textcraft_codex_tooltip", anchor_id)))
        .order(Order::Tooltip)
        .interactable(false)
        .fade_in(false)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(pill_size, egui::Sense::hover());
            let painter = ui.painter();
            let shadow = Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(shadow_alpha) };
            painter.add(shadow.as_shape(rect, CornerRadius::same(10)));
            paint_smooth_rounded_rect(painter, rect, 10.0, bg, border);

            let label_pos = Pos2::new(rect.min.x + pad_l, rect.center().y - label_galley.size().y * 0.5);
            painter.galley(label_pos, label_galley, label_color);

            if let (Some(kg), Some(ks)) = (key_galley, key_size) {
                let key_x = rect.max.x - pad_r - ks.x;
                let key_rect = Rect::from_min_size(Pos2::new(key_x, rect.center().y - ks.y * 0.5), ks);
                paint_smooth_rounded_rect(painter, key_rect, 6.0, key_bg, Stroke::NONE);
                painter.text(key_rect.center(), Align2::CENTER_CENTER, kg.text(), FontId::proportional(12.0), key_color);
            }
        });
    ctx.move_to_top(area.response.layer_id);
}

/// Computes the screen-clamped top-left origin for a tooltip of `pill_size` anchored to `anchor`.
#[must_use]
pub(crate) fn compute_clamped_position(anchor: Rect, pill_size: Vec2, screen: Rect, placement: TooltipPlacement) -> Pos2 {
    let min_x = screen.min.x + EDGE_MARGIN;
    let max_x = (screen.max.x - pill_size.x - EDGE_MARGIN).max(min_x);
    let min_y = screen.min.y + EDGE_MARGIN;
    let max_y = (screen.max.y - pill_size.y - EDGE_MARGIN).max(min_y);

    let effective = match placement {
        TooltipPlacement::Auto => {
            if anchor.center().y > screen.center().y {
                TooltipPlacement::Above
            } else {
                TooltipPlacement::Below
            }
        }
        other => other,
    };

    let (raw_x, raw_y) = match effective {
        TooltipPlacement::Below | TooltipPlacement::Auto => {
            let below_y = anchor.max.y + ANCHOR_GAP;
            let above_y = anchor.min.y - ANCHOR_GAP - pill_size.y;
            let y = if below_y + pill_size.y + EDGE_MARGIN <= screen.max.y {
                below_y
            } else if above_y >= min_y {
                above_y
            } else {
                below_y
            };
            (anchor.center().x - pill_size.x * 0.5, y)
        }
        TooltipPlacement::Above => {
            let above_y = anchor.min.y - ANCHOR_GAP - pill_size.y;
            let below_y = anchor.max.y + ANCHOR_GAP;
            let y = if above_y >= min_y {
                above_y
            } else if below_y + pill_size.y + EDGE_MARGIN <= screen.max.y {
                below_y
            } else {
                above_y
            };
            (anchor.center().x - pill_size.x * 0.5, y)
        }
        TooltipPlacement::Right => {
            let right_x = anchor.max.x + ANCHOR_GAP + 2.0;
            let left_x = anchor.min.x - ANCHOR_GAP - 2.0 - pill_size.x;
            let x = if right_x + pill_size.x + EDGE_MARGIN <= screen.max.x {
                right_x
            } else if left_x >= min_x {
                left_x
            } else {
                right_x
            };
            (x, anchor.center().y - pill_size.y * 0.5)
        }
    };

    Pos2::new(raw_x.clamp(min_x, max_x).round(), raw_y.clamp(min_y, max_y).round())
}

#[cfg(test)]
mod tests {
    use egui::{Pos2, Rect, Vec2};

    use super::{TooltipPlacement, compute_clamped_position};

    #[test]
    fn tooltip_centers_on_button_and_clamps_to_all_edges() {
        let screen = Rect::from_min_max(Pos2::ZERO, Pos2::new(1280.0, 800.0));
        let pill = Vec2::new(160.0, 30.0);

        // Middle-top button -> centered below.
        let center_btn = Rect::from_min_size(Pos2::new(600.0, 40.0), Vec2::new(28.0, 28.0));
        let pos = compute_clamped_position(center_btn, pill, screen, TooltipPlacement::Auto);
        assert!((pos.x - (614.0 - 80.0)).abs() <= 1.0);
        assert!((pos.y - 74.0).abs() <= 1.0);

        // Far-right edge button -> shifts inward to stay 8px inside right wall.
        let right_btn = Rect::from_min_size(Pos2::new(1248.0, 40.0), Vec2::new(26.0, 26.0));
        let pos_r = compute_clamped_position(right_btn, pill, screen, TooltipPlacement::Below);
        assert_eq!(pos_r.x, 1280.0 - 160.0 - 8.0);

        // Far-left edge button -> shifts inward to stay 8px inside left wall.
        let left_btn = Rect::from_min_size(Pos2::new(4.0, 40.0), Vec2::new(26.0, 26.0));
        let pos_l = compute_clamped_position(left_btn, pill, screen, TooltipPlacement::Below);
        assert_eq!(pos_l.x, 8.0);

        // Bottom status bar button -> automatically flips above the bar.
        let bottom_btn = Rect::from_min_size(Pos2::new(1180.0, 772.0), Vec2::new(60.0, 26.0));
        let pos_b = compute_clamped_position(bottom_btn, pill, screen, TooltipPlacement::Auto);
        assert!(pos_b.y < bottom_btn.min.y);
        assert_eq!(pos_b.x, 1280.0 - 160.0 - 8.0);
    }
}
