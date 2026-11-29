//! Modern macOS/ChatGPT-style rounded dropdown menus and searchable pickers:
//! soft filled trigger with vector chevron, 12px rounded floating card with subtle border and
//! shadow, 8px inset rounded-rectangle hover rows, crisp right-aligned vector checkmarks, and
//! smooth `ScrollArea` scrolling (never legacy `▲`/`▼` scroll stepper buttons).

use egui::{
    Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Margin, Order, Pos2, Rect, ScrollArea, Sense, Shadow, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::i18n::tr;
use crate::palette::EditorPalette;

const CARD_RADIUS: u8 = 12;
const ROW_RADIUS: u8 = 8;
const TRIGGER_RADIUS: u8 = 8;
const ROW_HEIGHT: f32 = 30.0;
const HEADING_HEIGHT: f32 = 22.0;
const DIVIDER_HEIGHT: f32 = 9.0;
const MAX_LIST_HEIGHT: f32 = 300.0;
const POPUP_GAP: f32 = 4.0;

const OPEN_POPUP_KEY: &str = "textcraft_open_rounded_dropdown_id";
const OPENED_FRAME_KEY: &str = "textcraft_open_rounded_dropdown_frame";
const POPUP_FILTER_KEY: &str = "textcraft_open_rounded_dropdown_filter";
const POPUP_ACTIVE_IDX_KEY: &str = "textcraft_open_rounded_dropdown_active_idx";

/// Preferred vertical placement for a dropdown popup relative to its trigger button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupPlacement {
    /// Open below the trigger (flips above if space below is insufficient).
    Below,
    /// Open above the trigger (used by bottom status-bar pickers).
    Above,
}

/// Visual highlight tone for hovered / keyboard-focused dropdown rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowHighlight {
    /// Soft neutral rounded-rectangle fill (ChatGPT/macOS dropdown style).
    Soft,
    /// Rounded-rectangle accent-blue highlight with crisp light ink.
    Accent,
}

/// One row entry inside a [`show_dropdown_popup`] menu.
#[derive(Clone, Debug)]
pub enum DropdownEntry<T> {
    /// Selectable item with a display label, optional active checkmark, and return value.
    Item { label: String, value: T, checked: bool },
    /// Non-interactive muted section header.
    Heading(String),
    /// Subtle horizontal separator rule.
    Divider,
}

/// Configuration for [`show_dropdown_popup`].
pub struct DropdownConfig<'a> {
    /// Unique identifier distinguishing this dropdown from others on screen.
    pub id_salt: &'a str,
    /// Screen-space rectangle of the trigger button that opened the popup.
    pub anchor_rect: Rect,
    /// Preferred vertical placement (`Below` for Settings, `Above` for Status Bar).
    pub placement: PopupPlacement,
    /// Row hover/active highlight style.
    pub highlight: RowHighlight,
    /// Minimum width of the floating menu card in logical points.
    pub min_width: f32,
    /// When `true`, displays a live filter search input at the top of the card.
    pub searchable: bool,
    /// Placeholder shown inside the search input when `searchable` is `true`.
    pub search_placeholder: &'a str,
}

/// Renders a sleek soft-filled rounded-rectangle dropdown trigger (`Label  ⌄`) with a delicate
/// border and zero thick dark outline. Returns `(clicked, trigger_rect)`.
pub fn show_dropdown_trigger(ui: &mut Ui, id_salt: &str, label: &str, palette: &EditorPalette) -> (bool, Rect) {
    let font = FontId::proportional(13.0);
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font, palette.text_normal));
    let left_pad = 12.0;
    let gap = 8.0;
    let chevron_w = 10.0;
    let right_pad = 10.0;
    let width = (left_pad + galley.size().x + gap + chevron_w + right_pad).max(76.0);
    let height = 28.0;

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let is_open = is_dropdown_open(ui.ctx(), id_salt);
    let fill = if palette.is_dark {
        if is_open || resp.hovered() {
            blend_rgb(palette.raised_bg, palette.text_normal, 0.14)
        } else {
            blend_rgb(palette.raised_bg, palette.text_normal, 0.08)
        }
    } else if is_open || resp.hovered() {
        Color32::from_rgb(233, 236, 241)
    } else {
        Color32::from_rgb(242, 244, 247)
    };
    let stroke_color = if is_open {
        palette.caret
    } else if palette.is_dark {
        blend_rgb(palette.raised_bg, palette.text_normal, 0.16)
    } else {
        Color32::from_rgb(220, 224, 231)
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(TRIGGER_RADIUS), fill);
    painter.rect_stroke(rect, CornerRadius::same(TRIGGER_RADIUS), Stroke::new(1.0, stroke_color), StrokeKind::Inside);

    let text_pos = Pos2::new(rect.min.x + left_pad, rect.center().y - galley.size().y * 0.5);
    painter.galley(text_pos, galley, palette.text_normal);

    let chev_cx = rect.max.x - right_pad - chevron_w * 0.5;
    let chev_cy = rect.center().y + 0.5;
    let chev_stroke = Stroke::new(1.35, palette.text_muted);
    painter.line_segment([Pos2::new(chev_cx - 3.5, chev_cy - 1.8), Pos2::new(chev_cx, chev_cy + 1.8)], chev_stroke);
    painter.line_segment([Pos2::new(chev_cx, chev_cy + 1.8), Pos2::new(chev_cx + 3.5, chev_cy - 1.8)], chev_stroke);

    if resp.clicked() {
        toggle_dropdown(ui.ctx(), id_salt);
    }
    (resp.clicked(), rect)
}

fn temp_id(key: &str) -> Id {
    Id::NULL.with(key)
}

/// Returns `true` when the dropdown identified by `id_salt` is currently open.
#[must_use]
pub fn is_dropdown_open(ctx: &egui::Context, id_salt: &str) -> bool {
    ctx.data(|d| d.get_temp::<String>(temp_id(OPEN_POPUP_KEY))).as_deref() == Some(id_salt)
}

/// Toggles the open state of the dropdown identified by `id_salt`, closing any other open dropdown.
pub fn toggle_dropdown(ctx: &egui::Context, id_salt: &str) {
    let already_open = is_dropdown_open(ctx, id_salt);
    let frame_nr = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        if already_open {
            d.remove_temp::<String>(temp_id(OPEN_POPUP_KEY));
        } else {
            d.insert_temp(temp_id(OPEN_POPUP_KEY), id_salt.to_owned());
            d.insert_temp(temp_id(OPENED_FRAME_KEY), frame_nr);
            d.insert_temp(temp_id(POPUP_FILTER_KEY), String::new());
            d.remove_temp::<usize>(temp_id(POPUP_ACTIVE_IDX_KEY));
        }
    });
}

/// Closes whichever rounded dropdown is currently open.
pub fn close_active_dropdown(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove_temp::<String>(temp_id(OPEN_POPUP_KEY));
    });
}

/// Convenience helper combining [`show_dropdown_trigger`] + [`show_dropdown_popup`] for a flat
/// list of string choices. Returns the newly chosen index when changed.
pub fn show_select_dropdown(
    ui: &mut Ui,
    id_salt: &str,
    options: &[String],
    current_idx: usize,
    palette: &EditorPalette,
    searchable: bool,
) -> Option<usize> {
    let current_label = options.get(current_idx).map_or("", String::as_str);
    let (_, trigger_rect) = show_dropdown_trigger(ui, id_salt, current_label, palette);
    if !is_dropdown_open(ui.ctx(), id_salt) {
        return None;
    }

    let entries: Vec<DropdownEntry<usize>> = options
        .iter()
        .enumerate()
        .map(|(idx, label)| DropdownEntry::Item { label: label.clone(), value: idx, checked: idx == current_idx })
        .collect();
    let cfg = DropdownConfig {
        id_salt,
        anchor_rect: trigger_rect,
        placement: PopupPlacement::Below,
        highlight: RowHighlight::Soft,
        min_width: trigger_rect.width().max(196.0),
        searchable,
        search_placeholder: tr("Filter…"),
    };
    show_dropdown_popup(ui.ctx(), &cfg, &entries, palette)
}

/// Renders the floating rounded dropdown menu when `cfg.id_salt` is currently open.
/// Returns `Some(value)` when the user selects an item (and automatically closes the popup).
pub fn show_dropdown_popup<T: Clone>(
    ctx: &egui::Context,
    cfg: &DropdownConfig<'_>,
    entries: &[DropdownEntry<T>],
    palette: &EditorPalette,
) -> Option<T> {
    if !is_dropdown_open(ctx, cfg.id_salt) {
        return None;
    }

    let opened_pass = ctx.data(|d| d.get_temp::<u64>(temp_id(OPENED_FRAME_KEY))).unwrap_or(0);
    let just_opened = ctx.cumulative_pass_nr() <= opened_pass.saturating_add(1);

    let mut filter = if cfg.searchable { ctx.data(|d| d.get_temp::<String>(temp_id(POPUP_FILTER_KEY))).unwrap_or_default() } else { String::new() };
    let needle = filter.trim().to_lowercase();

    // Filter entries when a search query is active; skip headings/dividers during active search.
    let visible: Vec<&DropdownEntry<T>> = if needle.is_empty() {
        entries.iter().collect()
    } else {
        entries.iter().filter(|entry| matches!(entry, DropdownEntry::Item { label, .. } if label.to_lowercase().contains(&needle))).collect()
    };

    let selectable_indices: Vec<usize> =
        visible.iter().enumerate().filter_map(|(vis_idx, e)| matches!(e, DropdownEntry::Item { .. }).then_some(vis_idx)).collect();

    let mut active_sel_pos: Option<usize> = ctx.data(|d| d.get_temp::<usize>(temp_id(POPUP_ACTIVE_IDX_KEY)));
    if let Some(pos) = active_sel_pos
        && pos >= selectable_indices.len()
    {
        active_sel_pos = if selectable_indices.is_empty() { None } else { Some(0) };
    }

    let (esc, down, up, enter) =
        ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::ArrowUp), i.key_pressed(Key::Enter)));

    let mut chosen: Option<T> = None;
    let mut should_close = esc;

    if !selectable_indices.is_empty() {
        if down {
            active_sel_pos = Some(active_sel_pos.map_or(0, |p| (p + 1) % selectable_indices.len()));
        } else if up {
            active_sel_pos =
                Some(active_sel_pos.map_or(selectable_indices.len() - 1, |p| (p + selectable_indices.len() - 1) % selectable_indices.len()));
        } else if enter {
            let target_pos = active_sel_pos.unwrap_or(0);
            if let Some(&vis_idx) = selectable_indices.get(target_pos)
                && let Some(DropdownEntry::Item { value, .. }) = visible.get(vis_idx)
            {
                chosen = Some(value.clone());
                should_close = true;
            }
        }
    }

    let screen = ctx.content_rect();
    let card_w = cfg.min_width.clamp(160.0, (screen.width() - 24.0).max(160.0));
    let raw_list_h: f32 = visible
        .iter()
        .map(|entry| match entry {
            DropdownEntry::Item { .. } => ROW_HEIGHT,
            DropdownEntry::Heading(_) => HEADING_HEIGHT,
            DropdownEntry::Divider => DIVIDER_HEIGHT,
        })
        .sum();
    let list_h = raw_list_h.clamp(ROW_HEIGHT, MAX_LIST_HEIGHT);
    let search_h = if cfg.searchable { 38.0 } else { 0.0 };
    let est_card_h = list_h + search_h + 14.0;

    let x = (cfg.anchor_rect.max.x - card_w).clamp(screen.min.x + 8.0, (screen.max.x - card_w - 8.0).max(screen.min.x + 8.0));
    let place_above = match cfg.placement {
        PopupPlacement::Above => true,
        PopupPlacement::Below => {
            let room_below = screen.max.y - cfg.anchor_rect.max.y - POPUP_GAP - 8.0;
            let room_above = cfg.anchor_rect.min.y - screen.min.y - POPUP_GAP - 8.0;
            room_below < est_card_h && room_above > room_below
        }
    };
    let y = if place_above {
        (cfg.anchor_rect.min.y - POPUP_GAP - est_card_h).clamp(screen.min.y + 8.0, (screen.max.y - est_card_h - 8.0).max(screen.min.y + 8.0))
    } else {
        (cfg.anchor_rect.max.y + POPUP_GAP).clamp(screen.min.y + 8.0, (screen.max.y - est_card_h - 8.0).max(screen.min.y + 8.0))
    };

    let card_bg =
        if palette.is_dark { Color32::from_rgb(palette.raised_bg.r(), palette.raised_bg.g(), palette.raised_bg.b()) } else { Color32::WHITE };
    let card_border = if palette.is_dark { blend_rgb(palette.raised_bg, palette.text_normal, 0.14) } else { Color32::from_rgb(225, 228, 234) };
    let shadow_alpha = if palette.is_dark { 130 } else { 36 };

    let popup_area = Area::new(Id::NULL.with(("textcraft_rounded_dropdown_popup", cfg.id_salt)))
        .order(Order::Tooltip)
        .fade_in(false)
        .fixed_pos(Pos2::new(x.round(), y.round()))
        .show(ctx, |ui| {
            let frame = Frame::NONE
                .fill(card_bg)
                .stroke(Stroke::new(1.0, card_border))
                .corner_radius(CornerRadius::same(CARD_RADIUS))
                .shadow(Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(shadow_alpha) })
                .inner_margin(Margin::same(6));
            frame.show(ui, |ui| {
                ui.set_width(card_w - 12.0);
                ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);

                if cfg.searchable {
                    let search_bg =
                        if palette.is_dark { blend_rgb(palette.raised_bg, palette.text_normal, 0.08) } else { Color32::from_rgb(242, 244, 247) };
                    Frame::NONE.fill(search_bg).corner_radius(CornerRadius::same(ROW_RADIUS)).inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
                        let edit = egui::TextEdit::singleline(&mut filter)
                            .hint_text(cfg.search_placeholder)
                            .frame(Frame::NONE)
                            .desired_width(ui.available_width())
                            .font(FontId::proportional(13.0));
                        let resp = ui.add(edit);
                        if just_opened {
                            resp.request_focus();
                        }
                        if resp.changed() {
                            active_sel_pos = Some(0);
                        }
                    });
                    ui.add_space(4.0);
                }

                if visible.is_empty() {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::hover());
                    ui.painter().text(
                        Pos2::new(rect.min.x + 10.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        tr("No matching items"),
                        FontId::proportional(12.5),
                        palette.text_muted,
                    );
                } else {
                    ScrollArea::vertical()
                        .id_salt(("textcraft_dropdown_scroll", cfg.id_salt))
                        .max_height(MAX_LIST_HEIGHT)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
                            let row_w = ui.available_width();
                            let active_vis_idx = active_sel_pos.and_then(|pos| selectable_indices.get(pos).copied());
                            for (vis_idx, entry) in visible.iter().enumerate() {
                                match entry {
                                    DropdownEntry::Heading(title) => {
                                        let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, HEADING_HEIGHT), Sense::hover());
                                        ui.painter().text(
                                            Pos2::new(rect.min.x + 10.0, rect.center().y + 1.0),
                                            Align2::LEFT_CENTER,
                                            title,
                                            FontId::proportional(11.0),
                                            palette.text_muted,
                                        );
                                    }
                                    DropdownEntry::Divider => {
                                        let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, DIVIDER_HEIGHT), Sense::hover());
                                        let line_c = if palette.is_dark {
                                            blend_rgb(palette.raised_bg, palette.text_normal, 0.10)
                                        } else {
                                            Color32::from_rgb(235, 237, 241)
                                        };
                                        ui.painter().line_segment(
                                            [Pos2::new(rect.min.x + 8.0, rect.center().y), Pos2::new(rect.max.x - 8.0, rect.center().y)],
                                            Stroke::new(1.0, line_c),
                                        );
                                    }
                                    DropdownEntry::Item { label, value, checked } => {
                                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, ROW_HEIGHT), Sense::click());
                                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *checked, label.as_str()));
                                        if resp.hovered() {
                                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                            if let Some(pos) = selectable_indices.iter().position(|&v| v == vis_idx) {
                                                active_sel_pos = Some(pos);
                                            }
                                        }

                                        let highlighted = resp.hovered() || active_vis_idx == Some(vis_idx);
                                        let (row_fill, ink_color) = if highlighted {
                                            match cfg.highlight {
                                                RowHighlight::Soft => {
                                                    let bg = if palette.is_dark {
                                                        blend_rgb(palette.raised_bg, palette.text_normal, 0.11)
                                                    } else {
                                                        Color32::from_rgb(239, 241, 245)
                                                    };
                                                    (Some(bg), palette.text_normal)
                                                }
                                                RowHighlight::Accent => (Some(palette.caret), Color32::WHITE),
                                            }
                                        } else {
                                            (None, palette.text_normal)
                                        };

                                        let painter = ui.painter();
                                        if let Some(bg) = row_fill {
                                            painter.rect_filled(rect, CornerRadius::same(ROW_RADIUS), bg);
                                        }

                                        painter.text(
                                            Pos2::new(rect.min.x + 10.0, rect.center().y),
                                            Align2::LEFT_CENTER,
                                            label,
                                            FontId::proportional(13.0),
                                            ink_color,
                                        );

                                        if *checked {
                                            paint_checkmark(painter, Pos2::new(rect.max.x - 16.0, rect.center().y), ink_color);
                                        }

                                        if resp.clicked() {
                                            chosen = Some(value.clone());
                                            should_close = true;
                                        }
                                    }
                                }
                            }
                        });
                }
            });
        });

    ctx.move_to_top(popup_area.response.layer_id);

    // Dismiss when clicking outside both the popup card and its anchor trigger.
    if !just_opened
        && !should_close
        && ctx.input(|i| i.pointer.any_pressed())
        && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
        && !popup_area.response.rect.contains(pos)
        && !cfg.anchor_rect.contains(pos)
    {
        should_close = true;
    }

    if should_close {
        close_active_dropdown(ctx);
    } else {
        ctx.data_mut(|d| {
            if cfg.searchable {
                d.insert_temp(temp_id(POPUP_FILTER_KEY), filter);
            }
            if let Some(pos) = active_sel_pos {
                d.insert_temp(temp_id(POPUP_ACTIVE_IDX_KEY), pos);
            }
        });
    }

    chosen
}

fn paint_checkmark(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let p0 = Pos2::new(center.x - 4.2, center.y + 0.2);
    let p1 = Pos2::new(center.x - 1.2, center.y + 3.4);
    let p2 = Pos2::new(center.x + 4.5, center.y - 3.2);
    painter.line_segment([p0, p1], stroke);
    painter.line_segment([p1, p2], stroke);
}

fn blend_rgb(base: Color32, target: Color32, factor: f32) -> Color32 {
    let f = factor.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| -> u8 { (f32::from(a) * (1.0 - f) + f32::from(b) * f).round().clamp(0.0, 255.0) as u8 };
    Color32::from_rgb(mix(base.r(), target.r()), mix(base.g(), target.g()), mix(base.b(), target.b()))
}
