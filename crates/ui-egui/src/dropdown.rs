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
use crate::tooltip::paint_smooth_rounded_rect;

const CARD_RADIUS: u8 = 12;
const ROW_RADIUS: u8 = 8;
const TRIGGER_RADIUS: u8 = 8;
const ROW_HEIGHT: f32 = 31.0;
const HEADING_HEIGHT: f32 = 24.0;
const DIVIDER_HEIGHT: f32 = 9.0;
const MAX_LIST_HEIGHT: f32 = 300.0;
const POPUP_GAP: f32 = 4.0;

const OPEN_POPUP_KEY: &str = "textcraft_open_rounded_dropdown_id";
const OPENED_FRAME_KEY: &str = "textcraft_open_rounded_dropdown_frame";
const POPUP_FILTER_KEY: &str = "textcraft_open_rounded_dropdown_filter";
const POPUP_ACTIVE_IDX_KEY: &str = "textcraft_open_rounded_dropdown_active_idx";
const OPEN_MENUBAR_KEY: &str = "textcraft_open_menubar_idx";
const OPEN_MENUBAR_FRAME_KEY: &str = "textcraft_open_menubar_frame";
const OPEN_SUBMENU_KEY: &str = "textcraft_open_menubar_submenu_idx";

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
    let font = FontId::proportional(13.5);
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
                            .font(FontId::proportional(13.5));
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
                        FontId::proportional(13.0),
                        palette.text_muted,
                    );
                } else {
                    let needs_scroll = raw_list_h > MAX_LIST_HEIGHT;
                    let scrollbar_gutter = if needs_scroll { 12.0 } else { 0.0 };
                    ScrollArea::vertical()
                        .id_salt(("textcraft_dropdown_scroll", cfg.id_salt))
                        .max_height(MAX_LIST_HEIGHT)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
                            let row_w = (ui.available_width() - scrollbar_gutter).max(120.0);
                            let active_vis_idx = active_sel_pos.and_then(|pos| selectable_indices.get(pos).copied());
                            for (vis_idx, entry) in visible.iter().enumerate() {
                                match entry {
                                    DropdownEntry::Heading(title) => {
                                        let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, HEADING_HEIGHT), Sense::hover());
                                        ui.painter().text(
                                            Pos2::new(rect.min.x + 10.0, rect.center().y + 1.0),
                                            Align2::LEFT_CENTER,
                                            title,
                                            FontId::proportional(12.0),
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
                                            FontId::proportional(13.5),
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

fn paint_right_chevron(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.35, color);
    painter.line_segment([Pos2::new(center.x - 2.0, center.y - 3.5), Pos2::new(center.x + 2.0, center.y)], stroke);
    painter.line_segment([Pos2::new(center.x + 2.0, center.y), Pos2::new(center.x - 2.0, center.y + 3.5)], stroke);
}

fn blend_rgb(base: Color32, target: Color32, factor: f32) -> Color32 {
    let f = factor.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| -> u8 { (f32::from(a) * (1.0 - f) + f32::from(b) * f).round().clamp(0.0, 255.0) as u8 };
    Color32::from_rgb(mix(base.r(), target.r()), mix(base.g(), target.g()), mix(base.b(), target.b()))
}

/// Strips Windows `&` accelerator markers from catalog labels for clean modern display.
#[must_use]
pub fn clean_menu_label(raw: &str) -> String {
    raw.replace('&', "")
}

/// One row inside a unified top-level menu bar dropdown (sharing exact styling with Settings & Status dropdowns).
#[derive(Clone)]
pub enum MenuRow<T> {
    /// Clickable menu action with optional shortcut hint, checkmark, and enabled state.
    Action { label: String, shortcut: &'static str, checked: bool, enabled: bool, value: T },
    /// Expandable nested submenu opening cleanly beside the parent menu on hover.
    Submenu { label: String, enabled: bool, children: Vec<MenuRow<T>> },
    /// Muted section heading.
    Heading(String),
    /// Subtle horizontal separator rule.
    Divider,
}

impl<T> MenuRow<T> {
    /// Convenience constructor for an enabled action row.
    #[must_use]
    pub fn action(label: impl Into<String>, shortcut: &'static str, value: T) -> Self {
        Self::Action { label: clean_menu_label(&label.into()), shortcut, checked: false, enabled: true, value }
    }

    /// Convenience constructor for a checkable action row.
    #[must_use]
    pub fn check(label: impl Into<String>, shortcut: &'static str, checked: bool, value: T) -> Self {
        Self::Action { label: clean_menu_label(&label.into()), shortcut, checked, enabled: true, value }
    }

    /// Convenience constructor for a conditionally enabled action row.
    #[must_use]
    pub fn action_enabled(label: impl Into<String>, shortcut: &'static str, enabled: bool, value: T) -> Self {
        Self::Action { label: clean_menu_label(&label.into()), shortcut, checked: false, enabled, value }
    }

    /// Convenience constructor for a nested submenu row.
    #[must_use]
    pub fn submenu(label: impl Into<String>, enabled: bool, children: Vec<Self>) -> Self {
        Self::Submenu { label: clean_menu_label(&label.into()), enabled, children }
    }
}

/// One top-level menu in the unified MenuBar (`File`, `Edit`, `Search`, `View`, `Theme`).
pub struct TopMenu<T> {
    /// Display title (accelerator `&` stripped cleanly).
    pub title: String,
    /// Items shown inside the floating rounded menu card when open.
    pub items: Vec<MenuRow<T>>,
}

/// Renders TextCraft's unified modern rounded MenuBar so top menus, submenus, Settings dropdowns,
/// and Status Bar pickers all share the exact same 12px card, 8px inset rounded-rectangle hover,
/// crisp right-aligned checkmarks, and uniform 13px typography.
pub fn show_unified_menu_bar<T: Clone>(ui: &mut Ui, menus: &[TopMenu<T>], bar_center_y: f32, palette: &EditorPalette) -> Option<T> {
    let ctx = ui.ctx().clone();
    let is_sizing = ui.is_sizing_pass();
    let current_pass = ctx.cumulative_pass_nr();
    let mut open_idx = if is_sizing { None } else { ctx.data(|d| d.get_temp::<Option<usize>>(temp_id(OPEN_MENUBAR_KEY))).flatten() };
    let opened_pass = if is_sizing { 0 } else { ctx.data(|d| d.get_temp::<u64>(temp_id(OPEN_MENUBAR_FRAME_KEY))).unwrap_or(0) };
    let just_opened = current_pass <= opened_pass.saturating_add(1);

    let mut trigger_rects = Vec::with_capacity(menus.len());
    let mut bar_clicked_idx: Option<usize> = None;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let btn_h = 24.0;
        let font = FontId::proportional(13.5);
        for (idx, menu) in menus.iter().enumerate() {
            let label = clean_menu_label(&menu.title);
            let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.clone(), font.clone(), palette.text_normal));
            let w = (galley.size().x + 20.0).max(46.0);
            let (slot_rect, _) = ui.allocate_exact_size(Vec2::new(w, btn_h), Sense::hover());
            if is_sizing {
                continue;
            }
            let rect = Rect::from_center_size(Pos2::new(slot_rect.center().x, bar_center_y.round()), Vec2::new(w, btn_h));
            let resp = ui.interact(rect, ui.make_persistent_id(("textcraft_menubar_title", idx)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.as_str()));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }

            let is_open = open_idx == Some(idx);
            if is_open || resp.hovered() {
                paint_smooth_rounded_rect(ui.painter(), rect, f32::from(ROW_RADIUS), chrome_bar_hover_bg(palette), Stroke::NONE);
            }
            let text_pos = Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
            ui.painter().galley(text_pos, galley, palette.text_normal);

            if resp.clicked() {
                bar_clicked_idx = Some(idx);
            } else if resp.hovered() && open_idx.is_some() && !is_open {
                open_idx = Some(idx);
                ctx.data_mut(|d| {
                    d.insert_temp(temp_id(OPEN_MENUBAR_KEY), Some(idx));
                    d.insert_temp(temp_id(OPEN_MENUBAR_FRAME_KEY), current_pass);
                    d.remove_temp::<usize>(temp_id(OPEN_SUBMENU_KEY));
                });
            }
            trigger_rects.push(rect);
        }
    });

    if is_sizing {
        return None;
    }

    if let Some(clicked_idx) = bar_clicked_idx {
        close_active_dropdown(&ctx);
        let next = if open_idx == Some(clicked_idx) { None } else { Some(clicked_idx) };
        open_idx = next;
        ctx.data_mut(|d| {
            d.insert_temp(temp_id(OPEN_MENUBAR_KEY), next);
            d.insert_temp(temp_id(OPEN_MENUBAR_FRAME_KEY), current_pass);
            d.remove_temp::<usize>(temp_id(OPEN_SUBMENU_KEY));
        });
    }

    let active_idx = open_idx?;
    let (Some(menu), Some(&anchor)) = (menus.get(active_idx), trigger_rects.get(active_idx)) else {
        return None;
    };

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        close_menu_bar(&ctx);
        return None;
    }

    let mut chosen: Option<T> = None;
    let mut open_submenu = ctx.data(|d| d.get_temp::<usize>(temp_id(OPEN_SUBMENU_KEY)));
    let mut submenu_anchor: Option<(usize, Rect)> = None;

    let screen = ctx.content_rect();
    let card_w = estimate_menu_width(&ctx, &menu.items).clamp(210.0, 320.0);
    let x = anchor.min.x.clamp(screen.min.x + 6.0, (screen.max.x - card_w - 6.0).max(screen.min.x + 6.0));
    let y = anchor.max.y + POPUP_GAP;

    let main_params = MenuCardParams { pos: Pos2::new(x.round(), y.round()), card_w, items: &menu.items, palette, active_submenu: open_submenu };
    let main_out = show_menu_card_inner(&ctx, ("textcraft_menubar_popup", active_idx), &main_params);
    let main_area = main_out.rect;
    if let Some(val) = main_out.chosen {
        chosen = Some(val);
    }
    if let Some(sub_hover) = main_out.hovered_submenu {
        match sub_hover {
            Some((row_idx, row_rect)) => {
                open_submenu = Some(row_idx);
                submenu_anchor = Some((row_idx, row_rect));
            }
            None => {
                open_submenu = None;
            }
        }
    }

    let mut sub_rect: Option<Rect> = None;
    if let Some(sub_idx) = open_submenu
        && let Some(MenuRow::Submenu { children, enabled: true, .. }) = menu.items.get(sub_idx)
        && let Some((_, parent_row_rect)) = submenu_anchor.or_else(|| {
            // Keep submenu anchored at its previously hovered vertical slot while pointer travels into it.
            let stored = ctx.data(|d| d.get_temp::<Rect>(temp_id("textcraft_submenu_anchor_rect")));
            stored.map(|r| (sub_idx, r))
        })
    {
        ctx.data_mut(|d| d.insert_temp(temp_id("textcraft_submenu_anchor_rect"), parent_row_rect));
        let sub_w = estimate_menu_width(&ctx, children).clamp(196.0, 320.0);
        let right_x = main_area.max.x + 3.0;
        let sub_x = if right_x + sub_w + 6.0 <= screen.max.x { right_x } else { (main_area.min.x - sub_w - 3.0).max(screen.min.x + 6.0) };
        let est_sub_h = estimate_menu_height(children);
        let sub_y = (parent_row_rect.min.y - 6.0).clamp(screen.min.y + 8.0, (screen.max.y - est_sub_h - 8.0).max(screen.min.y + 8.0));
        let sub_params =
            MenuCardParams { pos: Pos2::new(sub_x.round(), sub_y.round()), card_w: sub_w, items: children, palette, active_submenu: None };
        let sub_out = show_menu_card_inner(&ctx, ("textcraft_menubar_subpopup", active_idx, sub_idx), &sub_params);
        if let Some(val) = sub_out.chosen {
            chosen = Some(val);
        }
        sub_rect = Some(sub_out.rect);
    }

    if chosen.is_some() {
        close_menu_bar(&ctx);
        return chosen;
    }

    ctx.data_mut(|d| match open_submenu {
        Some(idx) => {
            d.insert_temp(temp_id(OPEN_SUBMENU_KEY), idx);
        }
        None => {
            d.remove_temp::<usize>(temp_id(OPEN_SUBMENU_KEY));
        }
    });

    if !just_opened
        && ctx.input(|i| i.pointer.any_pressed())
        && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
    {
        let in_bar = trigger_rects.iter().any(|r| r.contains(pos));
        let in_main = main_area.contains(pos);
        let in_sub = sub_rect.is_some_and(|r| r.contains(pos));
        if !in_bar && !in_main && !in_sub {
            close_menu_bar(&ctx);
        }
    }

    None
}

fn close_menu_bar(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.insert_temp::<Option<usize>>(temp_id(OPEN_MENUBAR_KEY), None);
        d.remove_temp::<usize>(temp_id(OPEN_SUBMENU_KEY));
    });
}

/// Soft pill hover fill for controls sitting on chrome surfaces (TitleBar & Status Bar),
/// providing clear contrast against `#F2F3F5` light chrome and dark chrome alike.
#[must_use]
pub fn chrome_bar_hover_bg(palette: &EditorPalette) -> Color32 {
    if palette.is_dark { blend_rgb(palette.chrome_bg, palette.text_normal, 0.11) } else { blend_rgb(palette.chrome_bg, palette.text_normal, 0.08) }
}

fn menu_soft_hover_bg(palette: &EditorPalette) -> Color32 {
    if palette.is_dark { blend_rgb(palette.raised_bg, palette.text_normal, 0.11) } else { Color32::from_rgb(239, 241, 245) }
}

fn estimate_menu_height<T>(items: &[MenuRow<T>]) -> f32 {
    let raw: f32 = items
        .iter()
        .map(|row| match row {
            MenuRow::Action { .. } | MenuRow::Submenu { .. } => ROW_HEIGHT + 1.0,
            MenuRow::Heading(_) => HEADING_HEIGHT + 1.0,
            MenuRow::Divider => DIVIDER_HEIGHT + 1.0,
        })
        .sum();
    raw.min(460.0) + 14.0
}

fn estimate_menu_width<T>(ctx: &egui::Context, items: &[MenuRow<T>]) -> f32 {
    let font = FontId::proportional(13.5);
    let key_font = FontId::proportional(12.0);
    let mut max_w = 196.0f32;
    ctx.fonts_mut(|fonts| {
        for item in items {
            match item {
                MenuRow::Action { label, shortcut, .. } => {
                    let lw = fonts.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE).size().x;
                    let sw = if shortcut.is_empty() {
                        22.0
                    } else {
                        fonts.layout_no_wrap((*shortcut).to_owned(), key_font.clone(), Color32::WHITE).size().x + 28.0
                    };
                    max_w = max_w.max(lw + sw + 34.0);
                }
                MenuRow::Submenu { label, .. } => {
                    let lw = fonts.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE).size().x;
                    max_w = max_w.max(lw + 52.0);
                }
                MenuRow::Heading(title) => {
                    let hw = fonts.layout_no_wrap(title.clone(), key_font.clone(), Color32::WHITE).size().x;
                    max_w = max_w.max(hw + 30.0);
                }
                MenuRow::Divider => {}
            }
        }
    });
    max_w
}

struct MenuCardParams<'a, T> {
    pos: Pos2,
    card_w: f32,
    items: &'a [MenuRow<T>],
    palette: &'a EditorPalette,
    active_submenu: Option<usize>,
}

struct MenuCardOutcome<T> {
    rect: Rect,
    chosen: Option<T>,
    /// `Some(Some((idx, rect)))` when hovering a submenu row, `Some(None)` when hovering a non-submenu row.
    hovered_submenu: Option<Option<(usize, Rect)>>,
}

fn show_menu_card_inner<T: Clone>(
    ctx: &egui::Context,
    area_salt: impl std::hash::Hash + std::fmt::Debug,
    p: &MenuCardParams<'_, T>,
) -> MenuCardOutcome<T> {
    let palette = p.palette;
    let card_bg =
        if palette.is_dark { Color32::from_rgb(palette.raised_bg.r(), palette.raised_bg.g(), palette.raised_bg.b()) } else { Color32::WHITE };
    let card_border = if palette.is_dark { blend_rgb(palette.raised_bg, palette.text_normal, 0.14) } else { Color32::from_rgb(225, 228, 234) };
    let shadow_alpha = if palette.is_dark { 130 } else { 36 };
    let est_h = estimate_menu_height(p.items);
    let needs_scroll = est_h >= 470.0;
    let gutter = if needs_scroll { 12.0 } else { 0.0 };
    let mut chosen: Option<T> = None;
    let mut hovered_submenu: Option<Option<(usize, Rect)>> = None;

    let area = Area::new(Id::NULL.with(area_salt)).order(Order::Tooltip).fade_in(false).fixed_pos(p.pos).show(ctx, |ui| {
        let frame = Frame::NONE
            .fill(card_bg)
            .stroke(Stroke::new(1.0, card_border))
            .corner_radius(CornerRadius::same(CARD_RADIUS))
            .shadow(Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(shadow_alpha) })
            .inner_margin(Margin::same(6));
        frame.show(ui, |ui| {
            ui.set_width(p.card_w - 12.0);
            ScrollArea::vertical()
                .id_salt(("textcraft_menu_card_scroll", p.pos.x.to_bits(), p.pos.y.to_bits()))
                .max_height(460.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
                    let row_w = (ui.available_width() - gutter).max(140.0);
                    for (row_idx, item) in p.items.iter().enumerate() {
                        match item {
                            MenuRow::Heading(title) => {
                                let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, HEADING_HEIGHT), Sense::hover());
                                ui.painter().text(
                                    Pos2::new(rect.min.x + 10.0, rect.center().y + 1.0),
                                    Align2::LEFT_CENTER,
                                    title,
                                    FontId::proportional(12.0),
                                    palette.text_muted,
                                );
                            }
                            MenuRow::Divider => {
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
                            MenuRow::Action { label, shortcut, checked, enabled, value } => {
                                let sense = if *enabled { Sense::click() } else { Sense::hover() };
                                let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, ROW_HEIGHT), sense);
                                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, *enabled, *checked, label.as_str()));
                                if resp.hovered() {
                                    hovered_submenu = Some(None);
                                    if *enabled {
                                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                        ui.painter().rect_filled(rect, CornerRadius::same(ROW_RADIUS), menu_soft_hover_bg(palette));
                                    }
                                }
                                let ink = if *enabled {
                                    palette.text_normal
                                } else {
                                    Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 110)
                                };
                                ui.painter().text(
                                    Pos2::new(rect.min.x + 10.0, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    label,
                                    FontId::proportional(13.5),
                                    ink,
                                );
                                if *checked {
                                    paint_checkmark(ui.painter(), Pos2::new(rect.max.x - 16.0, rect.center().y), ink);
                                } else if !shortcut.is_empty() {
                                    ui.painter().text(
                                        Pos2::new(rect.max.x - 10.0, rect.center().y),
                                        Align2::RIGHT_CENTER,
                                        *shortcut,
                                        FontId::proportional(12.0),
                                        palette.text_muted,
                                    );
                                }
                                if *enabled && resp.clicked() {
                                    chosen = Some(value.clone());
                                }
                            }
                            MenuRow::Submenu { label, enabled, .. } => {
                                let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, ROW_HEIGHT), Sense::hover());
                                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, *enabled, label.as_str()));
                                let active = p.active_submenu == Some(row_idx);
                                if *enabled && resp.hovered() {
                                    hovered_submenu = Some(Some((row_idx, rect)));
                                }
                                if *enabled && (resp.hovered() || active) {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    ui.painter().rect_filled(rect, CornerRadius::same(ROW_RADIUS), menu_soft_hover_bg(palette));
                                }
                                let ink = if *enabled {
                                    palette.text_normal
                                } else {
                                    Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 110)
                                };
                                ui.painter().text(
                                    Pos2::new(rect.min.x + 10.0, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    label,
                                    FontId::proportional(13.5),
                                    ink,
                                );
                                paint_right_chevron(ui.painter(), Pos2::new(rect.max.x - 14.0, rect.center().y), palette.text_muted);
                            }
                        }
                    }
                });
        });
    });
    ctx.move_to_top(area.response.layer_id);
    MenuCardOutcome { rect: area.response.rect, chosen, hovered_submenu }
}
