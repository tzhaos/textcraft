//! Design-system primitives, typography/radius scales, high-resolution smooth vector geometry,
//! and lock-safe temporary state helpers shared across all TextCraft UI surfaces.

use egui::epaint::PathShape;
use egui::{Color32, Context, FontId, Id, Pos2, Rect, Stroke, StrokeKind};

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

/// Paints a high-resolution anti-aliased rounded rectangle (16 arc segments per corner, <0.02px
/// chord deviation) to eliminate the polygonal faceting of `egui`'s default coarse corner tessellation.
pub fn paint_smooth_rounded_rect(painter: &egui::Painter, rect: Rect, radius: f32, fill: Color32, stroke: Stroke) {
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    if r <= 0.5 {
        painter.rect_filled(rect, 0.0, fill);
        if stroke.width > 0.0 {
            painter.rect_stroke(rect, 0.0, stroke, StrokeKind::Inside);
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
    use super::clean_menu_label;

    #[test]
    fn clean_menu_label_strips_accelerators_and_preserves_escaped_ampersand() {
        assert_eq!(clean_menu_label("&File"), "File");
        assert_eq!(clean_menu_label("Save &As…"), "Save As…");
        assert_eq!(clean_menu_label("Find && Replace"), "Find & Replace");
        assert_eq!(clean_menu_label("文件"), "文件");
    }
}
