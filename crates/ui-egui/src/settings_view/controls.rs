//! Reusable grouped-card Settings UI primitives (`grouped_card`, `card_setting_row`,
//! `render_soft_switch`, `render_numeric_stepper`, `render_segmented_control`, `render_accent_swatches`).

use egui::{Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use crate::display::{hairline_stroke_width, snap_to_pixel, snap_to_pixel_center};
use crate::dropdown::show_select_dropdown;
use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::{EditorPalette, blend_rgb, contrast_ink_on};
use crate::tooltip::show_codex_tooltip;
use crate::ui_kit::{UiRadius, UiType, paint_checkmark, paint_smooth_rounded_rect};

use super::{ACCENT_PRESETS, CARD_RADIUS, CONTROL_HEIGHT};

pub(super) fn matches_filter(filter: &str, haystack: &[&str]) -> bool {
    filter.is_empty() || haystack.iter().any(|s| s.to_lowercase().contains(filter))
}

/// Renders one titled white floating-island grouped card (12px corners, soft shadow, 1px hairline).
pub(super) fn grouped_card(ui: &mut Ui, group_title: &str, palette: &EditorPalette, body: impl FnOnce(&mut Ui)) {
    let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
    ui.painter().text(
        Pos2::new(hdr_rect.min.x + 2.0, hdr_rect.center().y),
        Align2::LEFT_CENTER,
        group_title,
        FontId::proportional(14.0),
        palette.text_normal,
    );
    ui.add_space(6.0);

    Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.card_border))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .shadow(egui::Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 42 } else { 11 }) })
        .inner_margin(Margin::symmetric(18, 4))
        .show(ui, |ui| {
            ui.set_width((ui.available_width()).max(280.0));
            body(ui);
        });
    ui.add_space(22.0);
}

pub(super) fn card_row_divider(ui: &mut Ui, palette: &EditorPalette) {
    let ppp = ui.ctx().pixels_per_point();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    let y = snap_to_pixel_center(rect.center().y, ppp);
    ui.painter().line_segment([Pos2::new(rect.min.x, y), Pos2::new(rect.max.x, y)], Stroke::new(hairline_stroke_width(ppp), palette.card_divider));
}

/// Renders one clean two-column setting row inside a grouped card.
pub(super) fn card_setting_row(
    ui: &mut Ui,
    first: &mut bool,
    palette: &EditorPalette,
    title: &str,
    description: &str,
    control: impl FnOnce(&mut Ui),
) {
    if !*first {
        card_row_divider(ui, palette);
    }
    *first = false;

    ui.add_space(12.0);
    let row_w = ui.available_width();
    let title_owned = title.to_owned();
    let desc_owned = description.to_owned();
    ui.allocate_ui_with_layout(Vec2::new(row_w, 0.0), Layout::left_to_right(Align::Center), |ui| {
        let label_w = (row_w * 0.54).clamp(180.0, 400.0);
        ui.allocate_ui_with_layout(Vec2::new(label_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(title_owned).size(13.5).color(palette.text_normal)).wrap().selectable(false));
            ui.add_space(3.0);
            ui.add(egui::Label::new(egui::RichText::new(desc_owned).size(12.5).color(palette.text_muted)).wrap().selectable(false));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    ui.add_space(12.0);
}

pub(super) fn card_switch_row(
    ui: &mut Ui,
    first: &mut bool,
    palette: &EditorPalette,
    id: &str,
    title: &'static str,
    description: &str,
    current: bool,
) -> Option<bool> {
    let mut next = current;
    card_setting_row(ui, first, palette, title, description, |ui| {
        if render_soft_switch(ui, id, title, current, palette) {
            next = !current;
        }
    });
    (next != current).then_some(next)
}

/// Renders a clean macOS/ArtCraft soft-filled pill switch with a crisp white thumb and
/// unified `palette.accent_solid` active track.
pub(super) fn render_soft_switch(ui: &mut Ui, id: &str, label: &str, checked: bool, palette: &EditorPalette) -> bool {
    let size = Vec2::new(38.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, checked, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let toggled = resp.clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Space) || i.key_pressed(egui::Key::Enter)));

    let t = ui.ctx().animate_bool_with_time(ui.make_persistent_id(id), checked, 0.12);
    let off_track = if palette.is_dark {
        if resp.hovered() { Color32::from_rgb(76, 82, 96) } else { Color32::from_rgb(62, 67, 78) }
    } else if resp.hovered() {
        Color32::from_rgb(188, 194, 204)
    } else {
        Color32::from_rgb(206, 211, 219)
    };
    let on_track = palette.accent_solid;
    let track_fill = blend_rgb(off_track, on_track, t);

    let painter = ui.painter();
    paint_smooth_rounded_rect(painter, rect, 11.0, track_fill, Stroke::NONE);
    if resp.has_focus() {
        paint_smooth_rounded_rect(painter, rect.expand(1.5), 12.0, Color32::TRANSPARENT, Stroke::new(1.5, palette.accent_solid));
    }

    let thumb_radius = 8.5f32;
    let min_cx = rect.min.x + 2.5 + thumb_radius;
    let max_cx = rect.max.x - 2.5 - thumb_radius;
    let center = Pos2::new(min_cx + (max_cx - min_cx) * t, rect.center().y);
    let thumb_color = blend_rgb(Color32::WHITE, palette.accent_on_solid, t);
    painter.circle_filled(center + Vec2::new(0.0, 0.8), thumb_radius, Color32::from_black_alpha(32));
    painter.circle_filled(center, thumb_radius, thumb_color);
    toggled
}

pub(super) struct StepperSpec<'a> {
    pub(super) id_salt: &'a str,
    pub(super) label: &'a str,
    pub(super) display_value: String,
    pub(super) value_width: f32,
    pub(super) can_dec: bool,
    pub(super) can_inc: bool,
    pub(super) is_modified: bool,
    pub(super) dec_tooltip: &'a str,
    pub(super) dec_shortcut: Option<&'a str>,
    pub(super) inc_tooltip: &'a str,
    pub(super) inc_shortcut: Option<&'a str>,
    pub(super) reset_tooltip: &'a str,
    pub(super) reset_shortcut: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StepperEvent {
    Dec,
    Inc,
    Reset,
}

/// Renders a unified 28px smooth-corner capsule numeric stepper (`[ − | value | + ]`) with
/// optically centered vector glyphs, subtle hairline dividers, per-zone hover tint, and an
/// optional quiet reset icon button shown only when the value differs from default.
pub(super) fn render_numeric_stepper(ui: &mut Ui, spec: &StepperSpec<'_>, palette: &EditorPalette) -> Option<StepperEvent> {
    let mut ev = None;
    let btn_w = 28.0;
    let total_w = (btn_w * 2.0 + spec.value_width).round();

    // Right-to-left layout: render the main capsule first (anchored flush right), then optional
    // reset icon cleanly to its left when modified.
    let (capsule_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, CONTROL_HEIGHT), Sense::hover());
    if !ui.is_sizing_pass() {
        let dec_rect = Rect::from_min_size(capsule_rect.min, Vec2::new(btn_w, CONTROL_HEIGHT));
        let val_rect = Rect::from_min_size(Pos2::new(dec_rect.max.x, capsule_rect.min.y), Vec2::new(spec.value_width, CONTROL_HEIGHT));
        let inc_rect = Rect::from_min_size(Pos2::new(val_rect.max.x, capsule_rect.min.y), Vec2::new(btn_w, CONTROL_HEIGHT));

        let dec_resp =
            ui.interact(dec_rect, ui.make_persistent_id((spec.id_salt, "dec")), if spec.can_dec { Sense::click() } else { Sense::hover() });
        let val_sense = if spec.is_modified { Sense::click() } else { Sense::hover() };
        let val_resp = ui.interact(val_rect, ui.make_persistent_id((spec.id_salt, "val")), val_sense);
        let inc_resp =
            ui.interact(inc_rect, ui.make_persistent_id((spec.id_salt, "inc")), if spec.can_inc { Sense::click() } else { Sense::hover() });

        dec_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, spec.can_dec, spec.dec_tooltip));
        if spec.is_modified {
            val_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {}", spec.label, spec.reset_tooltip)));
        }
        inc_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, spec.can_inc, spec.inc_tooltip));

        if (spec.can_dec && dec_resp.hovered()) || (spec.can_inc && inc_resp.hovered()) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let painter = ui.painter();
        let border_color =
            if dec_resp.hovered() || inc_resp.hovered() { blend_rgb(palette.control_border, palette.text_muted, 0.35) } else { palette.card_border };
        let shadow_col = Color32::from_black_alpha(if palette.is_dark { 26 } else { 9 });
        paint_smooth_rounded_rect(painter, capsule_rect.translate(Vec2::new(0.0, 1.0)), UiRadius::CONTROL, shadow_col, Stroke::NONE);
        paint_smooth_rounded_rect(painter, capsule_rect, UiRadius::CONTROL, palette.card_bg, Stroke::new(1.0, border_color));

        // Subtle inset hover fill strictly inside the left or right zone.
        if spec.can_dec && dec_resp.hovered() {
            let inset = Rect::from_min_max(dec_rect.min + Vec2::splat(2.0), Pos2::new(dec_rect.max.x - 1.0, dec_rect.max.y - 2.0));
            paint_smooth_rounded_rect(painter, inset, UiRadius::SM, palette.control_hover_fill, Stroke::NONE);
        }
        if spec.can_inc && inc_resp.hovered() {
            let inset = Rect::from_min_max(Pos2::new(inc_rect.min.x + 1.0, inc_rect.min.y + 2.0), inc_rect.max - Vec2::splat(2.0));
            paint_smooth_rounded_rect(painter, inset, UiRadius::SM, palette.control_hover_fill, Stroke::NONE);
        }

        // Hairline vertical separators snapped to physical pixel centers.
        let ppp = ui.ctx().pixels_per_point();
        let sep_y0 = snap_to_pixel(capsule_rect.min.y + 6.0, ppp);
        let sep_y1 = snap_to_pixel(capsule_rect.max.y - 6.0, ppp);
        let d0x = snap_to_pixel_center(dec_rect.max.x, ppp);
        let d1x = snap_to_pixel_center(inc_rect.min.x, ppp);
        let sep_stroke = Stroke::new(hairline_stroke_width(ppp), palette.card_divider);
        painter.line_segment([Pos2::new(d0x, sep_y0), Pos2::new(d0x, sep_y1)], sep_stroke);
        painter.line_segment([Pos2::new(d1x, sep_y0), Pos2::new(d1x, sep_y1)], sep_stroke);

        // Optically centered vector minus / plus icons.
        let disabled_ink = Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 96);
        let dec_ink = if !spec.can_dec {
            disabled_ink
        } else if dec_resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        let inc_ink = if !spec.can_inc {
            disabled_ink
        } else if inc_resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        paint_lucide_icon(ui.ctx(), painter, dec_rect.center(), 13.0, LucideIcon::Minus, dec_ink);
        paint_lucide_icon(ui.ctx(), painter, inc_rect.center(), 13.0, LucideIcon::Plus, inc_ink);

        // Centered value readout.
        painter.text(val_rect.center(), Align2::CENTER_CENTER, &spec.display_value, UiType::proportional(UiType::BODY), palette.text_normal);

        show_codex_tooltip(ui, &dec_resp, spec.dec_tooltip, spec.dec_shortcut, palette);
        show_codex_tooltip(ui, &inc_resp, spec.inc_tooltip, spec.inc_shortcut, palette);

        if spec.can_dec && dec_resp.clicked() {
            ev = Some(StepperEvent::Dec);
        } else if spec.can_inc && inc_resp.clicked() {
            ev = Some(StepperEvent::Inc);
        } else if spec.is_modified && val_resp.double_clicked() {
            ev = Some(StepperEvent::Reset);
        }
    }

    if spec.is_modified {
        ui.add_space(6.0);
        let (reset_rect, reset_resp) = ui.allocate_exact_size(Vec2::splat(CONTROL_HEIGHT), Sense::click());
        if !ui.is_sizing_pass() {
            reset_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, spec.reset_tooltip));
            if reset_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                paint_smooth_rounded_rect(ui.painter(), reset_rect, UiRadius::CONTROL, palette.control_hover_fill, Stroke::NONE);
            }
            let icon_ink = if reset_resp.hovered() { palette.text_normal } else { palette.text_muted };
            paint_lucide_icon(ui.ctx(), ui.painter(), reset_rect.center(), 13.0, LucideIcon::RotateCcw, icon_ink);
            show_codex_tooltip(ui, &reset_resp, spec.reset_tooltip, spec.reset_shortcut, palette);
            if reset_resp.clicked() {
                ev = Some(StepperEvent::Reset);
            }
        }
    }

    ev
}

/// Renders a unified 28px smooth-corner segmented control for 2–3 mutually exclusive choices
/// with clean inner spacing between segments so hovered and active pills never touch.
pub(super) fn render_segmented_control(ui: &mut Ui, id_salt: &str, labels: &[&str], current_idx: usize, palette: &EditorPalette) -> Option<usize> {
    let font = UiType::proportional(UiType::STATUS);
    let seg_widths: Vec<f32> = labels
        .iter()
        .map(|lbl| {
            let text_w = ui.fonts_mut(|f| f.layout_no_wrap((*lbl).to_owned(), font.clone(), palette.text_normal).size().x);
            (text_w + 20.0).max(46.0).round()
        })
        .collect();
    let pad = 3.0;
    let seg_gap = 4.0;
    let gaps_total = seg_gap * (labels.len().saturating_sub(1) as f32);
    let total_w: f32 = seg_widths.iter().sum::<f32>() + pad * 2.0 + gaps_total;

    let (track_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, CONTROL_HEIGHT), Sense::hover());
    if ui.is_sizing_pass() {
        return None;
    }

    let painter = ui.painter();
    let shadow_col = Color32::from_black_alpha(if palette.is_dark { 26 } else { 9 });
    paint_smooth_rounded_rect(painter, track_rect.translate(Vec2::new(0.0, 1.0)), UiRadius::CONTROL, shadow_col, Stroke::NONE);
    paint_smooth_rounded_rect(painter, track_rect, UiRadius::CONTROL, palette.card_bg, Stroke::new(1.0, palette.card_border));

    let mut picked = None;
    let mut cur_x = track_rect.min.x + pad;
    let seg_h = CONTROL_HEIGHT - pad * 2.0;
    for (idx, (&label, &seg_w)) in labels.iter().zip(seg_widths.iter()).enumerate() {
        let seg_rect = Rect::from_min_size(Pos2::new(cur_x, track_rect.min.y + pad), Vec2::new(seg_w, seg_h));
        cur_x += seg_w + seg_gap;

        let is_selected = idx == current_idx;
        let resp = ui.interact(seg_rect, ui.make_persistent_id((id_salt, idx)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, is_selected, label));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        if is_selected {
            paint_smooth_rounded_rect(painter, seg_rect, UiRadius::SM, palette.accent_solid, Stroke::NONE);
        } else if resp.hovered() {
            paint_smooth_rounded_rect(painter, seg_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
        }

        let ink = if is_selected {
            palette.accent_on_solid
        } else if resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        painter.text(seg_rect.center(), Align2::CENTER_CENTER, label, font.clone(), ink);
        if resp.clicked() && !is_selected {
            picked = Some(idx);
        }
    }

    picked
}

/// Visual role for unified 28px action buttons inside Settings cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsButtonKind {
    Primary,
    Secondary,
    Ghost,
}

/// Renders a unified 28px smooth-corner action button matching Settings' steppers, dropdowns,
/// and segmented controls (`UiRadius::CONTROL`, crisp 1px edge, optically centered CJK/Latin label).
pub(super) fn render_settings_button(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    kind: SettingsButtonKind,
    enabled: bool,
    palette: &EditorPalette,
) -> bool {
    let font = UiType::proportional(UiType::STATUS);
    let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), palette.text_normal).size().x);
    let btn_w = (text_w + 24.0).max(64.0).round();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(btn_w, CONTROL_HEIGHT), sense);
    if ui.is_sizing_pass() {
        return false;
    }

    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let (fill, stroke, ink) = match kind {
        SettingsButtonKind::Primary => {
            if !enabled {
                let muted = blend_rgb(palette.control_fill, palette.card_bg, 0.35);
                (muted, Stroke::new(1.0, palette.card_divider), palette.gutter_text)
            } else if pressed {
                let dark = blend_rgb(palette.accent_solid, Color32::BLACK, 0.14);
                (dark, Stroke::NONE, palette.accent_on_solid)
            } else if hovered {
                let lifted = blend_rgb(palette.accent_solid, Color32::WHITE, if palette.is_dark { 0.10 } else { 0.08 });
                (lifted, Stroke::NONE, palette.accent_on_solid)
            } else {
                (palette.accent_solid, Stroke::NONE, palette.accent_on_solid)
            }
        }
        SettingsButtonKind::Secondary => {
            if !enabled {
                (blend_rgb(palette.control_fill, palette.card_bg, 0.45), Stroke::new(1.0, palette.card_divider), palette.gutter_text)
            } else if pressed {
                (
                    blend_rgb(palette.card_row_hover_bg, palette.text_normal, 0.06),
                    Stroke::new(1.0, blend_rgb(palette.control_border, palette.text_muted, 0.45)),
                    palette.text_normal,
                )
            } else if hovered {
                (palette.card_row_hover_bg, Stroke::new(1.0, palette.control_border), palette.text_normal)
            } else {
                (palette.card_bg, Stroke::new(1.0, palette.card_border), palette.text_normal)
            }
        }
        SettingsButtonKind::Ghost => {
            if !enabled {
                (Color32::TRANSPARENT, Stroke::new(1.0, palette.card_divider), palette.gutter_text)
            } else if pressed {
                (
                    blend_rgb(palette.control_hover_fill, palette.text_normal, 0.06),
                    Stroke::new(1.0, blend_rgb(palette.control_border, palette.text_muted, 0.35)),
                    palette.text_normal,
                )
            } else if hovered {
                (palette.control_hover_fill, Stroke::new(1.0, palette.control_border), palette.text_normal)
            } else {
                (Color32::TRANSPARENT, Stroke::new(1.0, palette.card_divider), palette.text_muted)
            }
        }
    };

    let painter = ui.painter();
    paint_smooth_rounded_rect(painter, rect, UiRadius::CONTROL, fill, stroke);
    if enabled && resp.has_focus() {
        paint_smooth_rounded_rect(painter, rect.expand(1.5), UiRadius::CONTROL + 1.0, Color32::TRANSPARENT, Stroke::new(1.5, palette.accent_solid));
    }
    let _ = id_salt;
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, ink);

    enabled && (resp.clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space))))
}

/// Renders visual circular color swatches for Accent Color presets with an active accent ring & checkmark.
pub(super) fn render_accent_swatches(ui: &mut Ui, active_preset: &str, palette: &EditorPalette) -> Option<String> {
    let mut picked = None;
    let dot_size = 24.0;
    let gap = 6.0;
    let total_w = (ACCENT_PRESETS.len() as f32) * dot_size + ((ACCENT_PRESETS.len().saturating_sub(1)) as f32) * gap;
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, CONTROL_HEIGHT), Sense::hover());
    if ui.is_sizing_pass() {
        return None;
    }

    let painter = ui.painter();
    for (idx, &(name, rgb)) in ACCENT_PRESETS.iter().enumerate() {
        let cx = row_rect.min.x + dot_size * 0.5 + (idx as f32) * (dot_size + gap);
        let cy = row_rect.center().y;
        let hit_rect = Rect::from_center_size(Pos2::new(cx, cy), Vec2::splat(dot_size));
        let resp = ui.interact(hit_rect, ui.make_persistent_id(("settings_accent_swatch", idx)), Sense::click());
        let is_selected = name == active_preset || (idx == 0 && !ACCENT_PRESETS.iter().any(|(p, _)| *p == active_preset));
        let localized = tr(name);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, is_selected, localized));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let dot_color = match rgb {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => {
                if palette.is_dark {
                    Color32::from_rgb(236, 239, 244)
                } else {
                    Color32::from_rgb(28, 31, 38)
                }
            }
        };
        let r = if resp.hovered() || is_selected { 9.5 } else { 8.5 };
        if is_selected {
            painter.circle_stroke(Pos2::new(cx, cy), r + 2.5, Stroke::new(1.6, dot_color));
        }
        painter.circle_filled(Pos2::new(cx, cy), r, dot_color);
        painter.circle_stroke(Pos2::new(cx, cy), r, Stroke::new(1.0, Color32::from_black_alpha(32)));
        if is_selected {
            paint_checkmark(painter, Pos2::new(cx, cy), contrast_ink_on(dot_color));
        }

        show_codex_tooltip(ui, &resp, localized, None, palette);
        if resp.clicked() && !is_selected {
            picked = Some(name.to_owned());
        }
    }

    picked
}

pub(super) struct DropdownSpec<'a> {
    pub(super) menu_title: &'static str,
    pub(super) title: &'a str,
    pub(super) description: &'a str,
    pub(super) options: &'a [String],
    pub(super) current_idx: usize,
}

pub(super) fn card_dropdown_row(ui: &mut Ui, first: &mut bool, palette: &EditorPalette, spec: &DropdownSpec<'_>) -> Option<usize> {
    let mut picked = None;
    let searchable = spec.options.len() > 10;
    card_setting_row(ui, first, palette, spec.title, spec.description, |ui| {
        if let Some(idx) = show_select_dropdown(ui, spec.menu_title, spec.options, spec.current_idx, palette, searchable)
            && idx != spec.current_idx
        {
            picked = Some(idx);
        }
    });
    picked
}
