//! Design-system primitives, typography/radius scales, high-resolution smooth vector geometry,
//! and lock-safe temporary state helpers shared across all TextCraft UI surfaces.

use egui::epaint::PathShape;
use egui::{Color32, Context, FontId, Id, Pos2, Rect, Stroke, StrokeKind, Vec2};

use crate::display::{adaptive_corner_segments, hairline_stroke_width, snap_rect_to_pixels, snap_to_pixel, snap_to_pixel_center};

/// Unified proportional typography scale calibrated for crisp CJK + Latin UI legibility.
pub struct UiType;

impl UiType {
    /// Compact badge / chip text (`11.5pt`).
    pub const CHIP: f32 = 11.5;
    /// Section captions, headings, and shortcut hints (`12.0pt`).
    pub const CAPTION: f32 = 12.0;
    /// Status bar readouts and compact controls (`12.5pt`).
    pub const STATUS: f32 = 12.5;
    /// Dark pill hover tooltip label (`13.0pt`).
    pub const TOOLTIP: f32 = 13.0;
    /// Primary interactive UI labels, menu items, and inputs (`13.5pt`).
    pub const BODY: f32 = 13.5;
    /// Settings card group headers (`14.0pt`).
    pub const SECTION: f32 = 14.0;
    /// Settings navigation sidebar title (`17.0pt`).
    pub const SIDEBAR_TITLE: f32 = 17.0;
    /// Settings page primary heading (`24.0pt`).
    pub const PAGE_TITLE: f32 = 24.0;

    /// Returns a proportional [`FontId`] for `size`.
    #[must_use]
    pub fn proportional(size: f32) -> FontId {
        FontId::proportional(size)
    }
}

/// Unified corner-radius scale for buttons, hover pills, tooltips, and floating cards.
pub struct UiRadius;

impl UiRadius {
    /// Small inline icon buttons (`6px`).
    pub const SM: f32 = 6.0;
    /// Compact status-bar pills and chips (`7px`).
    pub const PILL: f32 = 7.0;
    /// Standard buttons, triggers, and inset hover rows (`8px`).
    pub const CONTROL: f32 = 8.0;
    /// Codex dark pill tooltips (`10px`).
    pub const TOOLTIP: f32 = 10.0;
    /// Floating menu/dropdown cards and grouped settings cards (`12px`).
    pub const CARD: f32 = 12.0;
}

/// Paints a DPI-adaptive high-resolution anti-aliased rounded rectangle (12–24 arc segments per
/// corner scaled to physical pixel radius, snapped to physical pixel edges) to eliminate polygonal
/// faceting and fractional-DPI edge blur across 100%–250% displays.
pub fn paint_smooth_rounded_rect(painter: &egui::Painter, rect: Rect, radius: f32, fill: Color32, stroke: Stroke) {
    let ppp = painter.pixels_per_point();
    let snapped = snap_rect_to_pixels(rect, ppp);
    let crisp_stroke = if stroke.width > 0.0 && stroke.width <= 1.05 { Stroke::new(hairline_stroke_width(ppp), stroke.color) } else { stroke };
    let r = radius.clamp(0.0, snapped.width().min(snapped.height()) * 0.5);
    if r <= 0.5 {
        painter.rect_filled(snapped, 0.0, fill);
        if crisp_stroke.width > 0.0 {
            painter.rect_stroke(snapped, 0.0, crisp_stroke, StrokeKind::Inside);
        }
        return;
    }
    let segments = adaptive_corner_segments(r, ppp);
    let mut pts = Vec::with_capacity((segments + 1) * 4);
    let corners = [
        (Pos2::new(snapped.max.x - r, snapped.min.y + r), -std::f32::consts::FRAC_PI_2, 0.0),
        (Pos2::new(snapped.max.x - r, snapped.max.y - r), 0.0, std::f32::consts::FRAC_PI_2),
        (Pos2::new(snapped.min.x + r, snapped.max.y - r), std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
        (Pos2::new(snapped.min.x + r, snapped.min.y + r), std::f32::consts::PI, std::f32::consts::PI + std::f32::consts::FRAC_PI_2),
    ];
    for (center, start_angle, end_angle) in corners {
        for i in 0..=segments {
            let t = i as f32 / segments as f32;
            let angle = start_angle + (end_angle - start_angle) * t;
            pts.push(Pos2::new(center.x + r * angle.cos(), center.y + r * angle.sin()));
        }
    }
    painter.add(PathShape::convex_polygon(pts, fill, crisp_stroke));
}

/// Paints a crisp monochrome vector checkmark centered at `center`.
pub fn paint_checkmark(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let p0 = Pos2::new(center.x - 4.5, center.y + 0.2);
    let p1 = Pos2::new(center.x - 1.4, center.y + 3.4);
    let p2 = Pos2::new(center.x + 4.8, center.y - 3.3);
    painter.line_segment([p0, p1], stroke);
    painter.line_segment([p1, p2], stroke);
}

/// Paints a crisp monochrome right-pointing submenu chevron centered at `center`.
pub fn paint_right_chevron(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    painter.line_segment([Pos2::new(center.x - 2.0, center.y - 3.6), Pos2::new(center.x + 2.0, center.y)], stroke);
    painter.line_segment([Pos2::new(center.x + 2.0, center.y), Pos2::new(center.x - 2.0, center.y + 3.6)], stroke);
}

/// Paints a crisp monochrome down-pointing dropdown chevron centered at `center`.
pub fn paint_down_chevron(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.35, color);
    painter.line_segment([Pos2::new(center.x - 3.6, center.y - 1.6), Pos2::new(center.x, center.y + 2.2)], stroke);
    painter.line_segment([Pos2::new(center.x, center.y + 2.2), Pos2::new(center.x + 3.6, center.y - 1.6)], stroke);
}

/// Paints an optically centered vector minus (`−`) glyph snapped to physical pixel centers.
pub fn paint_minus_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let ppp = painter.pixels_per_point();
    let stroke = Stroke::new(1.5, color);
    let y = snap_to_pixel_center(center.y, ppp);
    painter.line_segment([Pos2::new(snap_to_pixel(center.x - 4.5, ppp), y), Pos2::new(snap_to_pixel(center.x + 4.5, ppp), y)], stroke);
}

/// Paints an optically centered vector plus (`+`) glyph snapped to physical pixel centers.
pub fn paint_plus_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let ppp = painter.pixels_per_point();
    let stroke = Stroke::new(1.5, color);
    let cx = snap_to_pixel_center(center.x, ppp);
    let cy = snap_to_pixel_center(center.y, ppp);
    painter.line_segment([Pos2::new(snap_to_pixel(center.x - 4.5, ppp), cy), Pos2::new(snap_to_pixel(center.x + 4.5, ppp), cy)], stroke);
    painter.line_segment([Pos2::new(cx, snap_to_pixel(center.y - 4.5, ppp)), Pos2::new(cx, snap_to_pixel(center.y + 4.5, ppp))], stroke);
}

/// Paints a crisp monochrome counter-clockwise reset arrow centered at `center`.
pub fn paint_reset_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.35, color);
    let r = 4.6_f32;
    let steps = 14usize;
    let start_angle = -std::f32::consts::FRAC_PI_2 - 0.55;
    let sweep = std::f32::consts::TAU * 0.76;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = start_angle + sweep * (i as f32 / steps as f32);
        pts.push(Pos2::new(center.x + r * a.cos(), center.y + r * a.sin()));
    }
    painter.add(PathShape::line(pts, stroke));
    let tip = Pos2::new(center.x + r * start_angle.cos(), center.y + r * start_angle.sin());
    painter.line_segment([tip, Pos2::new(tip.x + 3.2, tip.y - 0.6)], stroke);
    painter.line_segment([tip, Pos2::new(tip.x + 0.5, tip.y + 3.1)], stroke);
}

/// Safe viewport inset applied by all edge-aware floating menus and popups.
pub const POPUP_VIEWPORT_MARGIN: f32 = 8.0;

/// Computes an edge-aware screen origin for a point-anchored floating menu (right-click context menu).
///
/// Prefers opening down-and-right from `anchor`, flipping left when overflowing the right viewport
/// edge and flipping up when overflowing the bottom edge (if more space is available above), then
/// clamping cleanly inside `screen` with [`POPUP_VIEWPORT_MARGIN`].
#[must_use]
pub fn compute_point_popup_pos(anchor: Pos2, card_size: Vec2, screen: Rect) -> Pos2 {
    let m = POPUP_VIEWPORT_MARGIN;
    let min_x = screen.min.x + m;
    let max_x = (screen.max.x - card_size.x - m).max(min_x);
    let min_y = screen.min.y + m;
    let max_y = (screen.max.y - card_size.y - m).max(min_y);

    let room_right = screen.max.x - anchor.x - m;
    let room_left = anchor.x - screen.min.x - m;
    let raw_x = if room_right >= card_size.x || room_right >= room_left { anchor.x } else { anchor.x - card_size.x };

    let room_below = screen.max.y - anchor.y - m;
    let room_above = anchor.y - screen.min.y - m;
    let raw_y = if room_below >= card_size.y || room_below >= room_above { anchor.y } else { anchor.y - card_size.y };

    Pos2::new(raw_x.clamp(min_x, max_x).round(), raw_y.clamp(min_y, max_y).round())
}

/// Computes an edge-aware screen origin for a rect-anchored floating menu (MenuBar, Dropdown, Status Picker).
///
/// Automatically flips vertically (`Below` <-> `Above`) and horizontally (`Left` <-> `Right` alignment)
/// when the preferred side overflows `screen`.
#[must_use]
pub fn compute_rect_popup_pos(anchor: Rect, card_size: Vec2, screen: Rect, prefer_above: bool, align_right: bool, gap: f32) -> Pos2 {
    let m = POPUP_VIEWPORT_MARGIN;
    let min_x = screen.min.x + m;
    let max_x = (screen.max.x - card_size.x - m).max(min_x);
    let min_y = screen.min.y + m;
    let max_y = (screen.max.y - card_size.y - m).max(min_y);

    let raw_x = if align_right {
        let right_aligned = anchor.max.x - card_size.x;
        if right_aligned < min_x && anchor.min.x + card_size.x <= screen.max.x - m { anchor.min.x } else { right_aligned }
    } else {
        let left_aligned = anchor.min.x;
        if left_aligned + card_size.x > screen.max.x - m && anchor.max.x - card_size.x >= min_x { anchor.max.x - card_size.x } else { left_aligned }
    };

    let room_below = screen.max.y - anchor.max.y - gap - m;
    let room_above = anchor.min.y - screen.min.y - gap - m;
    let place_above =
        if prefer_above { room_above >= card_size.y || room_above >= room_below } else { room_below < card_size.y && room_above > room_below };
    let raw_y = if place_above { anchor.min.y - gap - card_size.y } else { anchor.max.y + gap };

    Pos2::new(raw_x.clamp(min_x, max_x).round(), raw_y.clamp(min_y, max_y).round())
}

/// Computes an edge-aware screen origin for a nested submenu card next to `parent_card_rect`.
///
/// Prefers opening to the right of `parent_card_rect`, flipping cleanly to the left when near the
/// right viewport edge, and flipping vertically when near the bottom viewport edge.
#[must_use]
pub fn compute_submenu_pos(parent_row_rect: Rect, parent_card_rect: Rect, sub_size: Vec2, screen: Rect) -> Pos2 {
    let m = POPUP_VIEWPORT_MARGIN;
    let gap = 3.0;
    let min_x = screen.min.x + m;
    let max_x = (screen.max.x - sub_size.x - m).max(min_x);
    let min_y = screen.min.y + m;
    let max_y = (screen.max.y - sub_size.y - m).max(min_y);

    let right_x = parent_card_rect.max.x + gap;
    let left_x = parent_card_rect.min.x - sub_size.x - gap;
    let raw_x = if right_x + sub_size.x <= screen.max.x - m || left_x < min_x { right_x } else { left_x };

    let down_y = parent_row_rect.min.y - 6.0;
    let up_y = parent_row_rect.max.y + 6.0 - sub_size.y;
    let raw_y = if down_y + sub_size.y <= screen.max.y - m { down_y } else { up_y };

    Pos2::new(raw_x.clamp(min_x, max_x).round(), raw_y.clamp(min_y, max_y).round())
}

/// Strips legacy Windows `&` accelerator prefixes (`"&File"` -> `"File"`) while preserving literal `"&&"`.
#[must_use]
pub fn clean_menu_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '&' {
            if chars.peek() == Some(&'&') {
                let _ = chars.next();
                out.push('&');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Reads temporary UI state `T` from `ctx`, mutates it completely outside `ctx`'s internal `RwLock`,
/// and writes it back atomically — making reentrant `ctx.data_mut` self-deadlocks structurally impossible.
pub fn update_temp_state<T, R>(ctx: &Context, id: Id, f: impl FnOnce(&mut T) -> R) -> R
where
    T: Clone + Default + Send + Sync + 'static,
{
    let mut state = ctx.data(|d| d.get_temp::<T>(id)).unwrap_or_default();
    let result = f(&mut state);
    ctx.data_mut(|d| d.insert_temp(id, state));
    result
}

#[cfg(test)]
mod tests {
    use egui::{Pos2, Rect, Vec2};

    use super::{clean_menu_label, compute_point_popup_pos, compute_rect_popup_pos, compute_submenu_pos};

    #[test]
    fn clean_menu_label_strips_accelerators_and_preserves_escaped_ampersand() {
        assert_eq!(clean_menu_label("&File"), "File");
        assert_eq!(clean_menu_label("Save &As…"), "Save As…");
        assert_eq!(clean_menu_label("Find && Replace"), "Find & Replace");
        assert_eq!(clean_menu_label("文件"), "文件");
    }

    #[test]
    fn point_popup_flips_intelligently_near_all_four_edges() {
        let screen = Rect::from_min_max(Pos2::ZERO, Pos2::new(1000.0, 700.0));
        let card = Vec2::new(220.0, 260.0);

        // Center-left click opens down-and-right.
        let p_tl = compute_point_popup_pos(Pos2::new(100.0, 100.0), card, screen);
        assert_eq!(p_tl, Pos2::new(100.0, 100.0));

        // Bottom-right corner click flips cleanly up-and-left inside safe margins.
        let p_br = compute_point_popup_pos(Pos2::new(960.0, 660.0), card, screen);
        assert_eq!(p_br, Pos2::new(740.0, 400.0));

        // Top-right corner click flips left while staying downward.
        let p_tr = compute_point_popup_pos(Pos2::new(920.0, 40.0), card, screen);
        assert_eq!(p_tr, Pos2::new(700.0, 40.0));

        // Bottom-left corner click flips up while staying rightward.
        let p_bl = compute_point_popup_pos(Pos2::new(30.0, 640.0), card, screen);
        assert_eq!(p_bl, Pos2::new(30.0, 380.0));
    }

    #[test]
    fn rect_and_submenu_popups_flip_cleanly_at_viewport_bounds() {
        let screen = Rect::from_min_max(Pos2::ZERO, Pos2::new(1000.0, 700.0));
        let anchor = Rect::from_min_size(Pos2::new(820.0, 660.0), Vec2::new(120.0, 24.0));
        let card = Vec2::new(240.0, 200.0);
        let pos = compute_rect_popup_pos(anchor, card, screen, false, false, 4.0);
        assert!(pos.x + card.x <= screen.max.x - 8.0);
        assert!(pos.y + card.y <= anchor.min.y);

        let parent_card = Rect::from_min_size(Pos2::new(760.0, 420.0), Vec2::new(220.0, 240.0));
        let parent_row = Rect::from_min_size(Pos2::new(766.0, 600.0), Vec2::new(208.0, 31.0));
        let sub = Vec2::new(200.0, 140.0);
        let sub_pos = compute_submenu_pos(parent_row, parent_card, sub, screen);
        assert!(sub_pos.x < parent_card.min.x, "submenu should flip to left of parent card near right edge");
        assert!(sub_pos.y + sub.y <= screen.max.y - 8.0, "submenu should stay above bottom edge");
    }
}
