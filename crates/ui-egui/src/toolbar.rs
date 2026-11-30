//! Modern customizable Floating/Docked Icon Toolbar with 100% pure-Rust pixel-snapped vector icons.
//!
//! Deliberately balances icon-only atomic actions (with crisp tooltips & shortcuts) against
//! icon+short-label segmented mode switches, configurable in `Settings -> Toolbar` across
//! visibility (`MarkdownOnly` / `Always` / `Hidden`), size, placement (`FloatingTop` /
//! `DockedTop` / `FloatingBottom`), color scheme, and granular feature-group toggles.

use egui::{Align2, Area, Color32, CornerRadius, FontId, Frame, Margin, Order, Pos2, Rect, Sense, Shadow, Stroke, Ui, Vec2};

use crate::display::snap_to_pixel;
use crate::i18n::tr;
use crate::markdown::parser::AlertKind;
use crate::markdown::{MarkdownFormatAction, MarkdownViewMode};
use crate::palette::{EditorPalette, blend_rgb};
use crate::storage::{ToolbarColorScheme, ToolbarConfig, ToolbarPosition, ToolbarVisibility};
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

/// Semantic icon glyph rendered with pixel-snapped 1.45px vector strokes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolIcon {
    Undo,
    Redo,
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
    Find,
    Filter,
    QuickSwitch,
    WordWrap,
    SplitRight,
    ModeSource,
    ModeSplit,
    ModeLive,
    FocusFrame,
    OutlineDrawer,
}

/// High-level editing/formatting action emitted by [`show_modern_toolbar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarEvent {
    Undo,
    Redo,
    MarkdownFormat(MarkdownFormatAction),
    OpenFind,
    ToggleLiveFilter,
    ToggleWordWrap,
}

/// Read-only frame state consumed by [`show_modern_toolbar`] (pure editing tools only).
#[derive(Clone, Copy, Debug)]
pub struct ToolbarStateSnapshot {
    pub config: ToolbarConfig,
    pub is_markdown: bool,
    pub word_wrap: bool,
    pub live_filter_open: bool,
    pub allow_filter: bool,
}

/// Document-level view controls anchored cleanly on the right edge of the active Tab Bar
/// (kept strictly separate from the editable-surface formatting toolbox).
#[derive(Clone, Copy, Debug)]
pub struct PaneViewControlsSnapshot {
    pub show_md_modes: bool,
    pub md_mode: MarkdownViewMode,
    pub focus_mode: bool,
    pub show_outline_btn: bool,
    pub outline_open: bool,
}

/// Event emitted by the right-aligned Tab Bar view controls ([`show_pane_view_controls`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneViewControlEvent {
    SetMarkdownMode(MarkdownViewMode),
    ToggleFocusMode,
    ToggleOutline,
}

const HEADING_POPUP_KEY: &str = "textcraft_tb_heading_popup";
const ALERT_POPUP_KEY: &str = "textcraft_tb_alert_popup";

/// Returns `true` when the formatting toolbox should be rendered for an editable document under `cfg`.
#[must_use]
pub const fn should_show_toolbar(cfg: ToolbarConfig, is_markdown: bool, explicit_md_open: bool) -> bool {
    match cfg.visibility {
        ToolbarVisibility::Hidden => false,
        ToolbarVisibility::Always => true,
        ToolbarVisibility::MarkdownOnly => is_markdown || explicit_md_open,
    }
}

/// Vertical height reserved inside the active editable canvas for [`show_modern_toolbar`].
#[must_use]
pub const fn toolbar_band_height(cfg: ToolbarConfig) -> f32 {
    let btn_px = cfg.size.button_px();
    match cfg.position {
        ToolbarPosition::DockedTop => btn_px + 10.0,
        ToolbarPosition::FloatingTop | ToolbarPosition::FloatingBottom => btn_px + 18.0,
    }
}

/// Renders the purified Floating or Docked Formatting Toolbox strictly inside the active editable canvas.
pub fn show_modern_toolbar(ui: &mut Ui, snap: &ToolbarStateSnapshot, palette: &EditorPalette) -> Option<ToolbarEvent> {
    let cfg = snap.config;
    let is_floating = cfg.position != ToolbarPosition::DockedTop;
    let band_h = toolbar_band_height(cfg);
    let tooltip_place = if cfg.position == ToolbarPosition::FloatingBottom { TooltipPlacement::Above } else { TooltipPlacement::Below };

    let (band_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), band_h), Sense::hover());
    if is_floating {
        ui.painter().rect_filled(band_rect, 0.0, palette.editor_bg);
    } else {
        ui.painter().rect_filled(band_rect, 0.0, palette.chrome_bg);
        ui.painter().line_segment(
            [Pos2::new(band_rect.min.x, band_rect.max.y), Pos2::new(band_rect.max.x, band_rect.max.y)],
            Stroke::new(1.0, palette.gutter_divider),
        );
    }

    let items = build_toolbar_layout(snap);
    if items.is_empty() {
        return None;
    }

    let base_btn_px = cfg.size.button_px();
    let avail_inner = (band_rect.width() - 16.0).max(140.0);
    let natural_w = measure_toolbar_width(&items, base_btn_px, 2.0);
    let (btn_px, gap, icon_px) = if natural_w > avail_inner {
        let ratio = (avail_inner / natural_w).clamp(0.76, 1.0);
        let scaled_btn = (base_btn_px * ratio).clamp(21.0, base_btn_px);
        let scaled_icon = (cfg.size.icon_px() * ratio).clamp(11.5, cfg.size.icon_px());
        (scaled_btn, 1.0, scaled_icon)
    } else {
        (base_btn_px, 2.0, cfg.size.icon_px())
    };
    let total_pill_w = measure_toolbar_width(&items, btn_px, gap);

    let mut event: Option<ToolbarEvent> = None;
    let mut heading_anchor: Option<Rect> = None;
    let mut alert_anchor: Option<Rect> = None;

    let ctx = ui.ctx().clone();
    let heading_open = ctx.data(|d| d.get_temp::<bool>(egui::Id::NULL.with(HEADING_POPUP_KEY)).unwrap_or(false));
    let alert_open = ctx.data(|d| d.get_temp::<bool>(egui::Id::NULL.with(ALERT_POPUP_KEY)).unwrap_or(false));

    let pill_rect = if is_floating {
        let clamped_w = total_pill_w.min((band_rect.width() - 12.0).max(140.0));
        let pill_h = base_btn_px + 8.0;
        Rect::from_center_size(band_rect.center(), Vec2::new(clamped_w, pill_h))
    } else {
        band_rect.shrink2(Vec2::new(8.0, 2.0))
    };

    if is_floating {
        let shadow = Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 84 } else { 22 }) };
        ui.painter().add(shadow.as_shape(pill_rect, CornerRadius::same(11)));
        let pill_fill = match cfg.color_scheme {
            ToolbarColorScheme::AccentTinted => blend_rgb(palette.card_bg, palette.accent_solid, if palette.is_dark { 0.07 } else { 0.03 }),
            _ => palette.card_bg,
        };
        let pill_border = match cfg.color_scheme {
            ToolbarColorScheme::AccentTinted => blend_rgb(palette.card_border, palette.accent_solid, 0.25),
            _ => palette.card_border,
        };
        paint_smooth_rounded_rect(ui.painter(), pill_rect, 11.0, pill_fill, Stroke::new(1.0, pill_border));
    }

    let inner = pill_rect.shrink2(Vec2::new(7.0, 0.0));
    let mut cursor_x = inner.min.x;
    let mid_y = pill_rect.center().y;
    let max_x = inner.max.x;

    for slot in &items {
        match *slot {
            ToolSlot::Divider => {
                if cursor_x + 7.0 > max_x {
                    break;
                }
                let x = snap_to_pixel(cursor_x + 3.5, ui.ctx().pixels_per_point());
                ui.painter().line_segment([Pos2::new(x, mid_y - 7.0), Pos2::new(x, mid_y + 7.0)], Stroke::new(1.0, palette.card_divider));
                cursor_x += 8.0;
            }
            ToolSlot::IconBtn { icon, tooltip, active, has_chevron, group, action } => {
                let w = if has_chevron { btn_px + 7.0 } else { btn_px };
                if cursor_x + w > max_x + 1.0 {
                    break;
                }
                let rect = Rect::from_center_size(Pos2::new(cursor_x + w * 0.5, mid_y), Vec2::new(w, btn_px));
                let is_active = active || (icon == ToolIcon::HeadingMenu && heading_open) || (icon == ToolIcon::AlertMenu && alert_open);
                let resp = ui.interact(rect, ui.make_persistent_id(("tb_icon", icon as u8)), Sense::click());
                paint_tool_button_bg(ui.painter(), rect, is_active, resp.hovered(), cfg.color_scheme, palette);
                let icon_color = resolve_icon_color(group, is_active, resp.hovered(), cfg.color_scheme, palette);
                let icon_center = Pos2::new(if has_chevron { rect.center().x - 3.0 } else { rect.center().x }, rect.center().y);
                paint_tool_icon(ui.painter(), icon_center, icon_px, icon, icon_color);
                if has_chevron {
                    paint_mini_chevron(ui.painter(), Pos2::new(rect.max.x - 5.5, mid_y + 0.5), palette.text_muted);
                }
                show_codex_tooltip_placed(ui, &resp, tooltip, None, tooltip_place, palette);
                if resp.clicked() {
                    if icon == ToolIcon::HeadingMenu {
                        let next = !heading_open;
                        ctx.data_mut(|d| {
                            d.insert_temp(egui::Id::NULL.with(HEADING_POPUP_KEY), next);
                            d.insert_temp(egui::Id::NULL.with(ALERT_POPUP_KEY), false);
                        });
                    } else if icon == ToolIcon::AlertMenu {
                        let next = !alert_open;
                        ctx.data_mut(|d| {
                            d.insert_temp(egui::Id::NULL.with(ALERT_POPUP_KEY), next);
                            d.insert_temp(egui::Id::NULL.with(HEADING_POPUP_KEY), false);
                        });
                    } else {
                        event = Some(action);
                    }
                }
                if icon == ToolIcon::HeadingMenu {
                    heading_anchor = Some(rect);
                } else if icon == ToolIcon::AlertMenu {
                    alert_anchor = Some(rect);
                }
                cursor_x += w + gap;
            }
        }
    }

    if heading_open
        && let Some(anchor) = heading_anchor
        && let Some(level) = show_heading_popup(&ctx, anchor, cfg.position == ToolbarPosition::FloatingBottom, palette)
    {
        event = Some(ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Heading(level)));
        ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with(HEADING_POPUP_KEY), false));
    }
    if alert_open
        && let Some(anchor) = alert_anchor
        && let Some(kind) = show_alert_popup(&ctx, anchor, cfg.position == ToolbarPosition::FloatingBottom, palette)
    {
        event = Some(ToolbarEvent::MarkdownFormat(MarkdownFormatAction::Alert(kind)));
        ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with(ALERT_POPUP_KEY), false));
    }

    event
}

/// Computes horizontal width required on the right side of the Tab Bar for [`show_pane_view_controls`].
#[must_use]
pub fn measure_pane_view_controls_width(snap: &PaneViewControlsSnapshot) -> f32 {
    let mut w = 0.0f32;
    if snap.show_md_modes {
        w += 164.0;
        if snap.md_mode == MarkdownViewMode::Live {
            w += 28.0;
        }
    }
    if snap.show_outline_btn {
        w += 28.0;
    }
    w
}

/// Renders document-level view controls (`Source | Split | Live`, `Focus`, `Outline`) cleanly on
/// the right edge of the active Tab Bar, returning any triggered [`PaneViewControlEvent`].
pub fn show_pane_view_controls(
    ui: &mut Ui,
    right_edge_x: f32,
    center_y: f32,
    snap: &PaneViewControlsSnapshot,
    palette: &EditorPalette,
) -> Option<PaneViewControlEvent> {
    let mut event = None;
    let mut cursor_right = right_edge_x;

    if snap.show_outline_btn {
        let rect = Rect::from_center_size(Pos2::new(cursor_right - 12.0, center_y), Vec2::splat(24.0));
        let resp = ui.interact(rect, ui.make_persistent_id("tabbar_outline_btn"), Sense::click());
        paint_tool_button_bg(ui.painter(), rect, snap.outline_open, resp.hovered(), ToolbarColorScheme::Monochrome, palette);
        let color = if snap.outline_open {
            palette.accent_text
        } else if resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        paint_tool_icon(ui.painter(), rect.center(), 13.0, ToolIcon::OutlineDrawer, color);
        show_codex_tooltip_placed(ui, &resp, tr("Document Outline (Ctrl+Shift+O)"), None, TooltipPlacement::Below, palette);
        if resp.clicked() {
            event = Some(PaneViewControlEvent::ToggleOutline);
        }
        cursor_right = rect.min.x - 4.0;
    }

    if snap.show_md_modes && snap.md_mode == MarkdownViewMode::Live {
        let rect = Rect::from_center_size(Pos2::new(cursor_right - 12.0, center_y), Vec2::splat(24.0));
        let resp = ui.interact(rect, ui.make_persistent_id("tabbar_focus_btn"), Sense::click());
        paint_tool_button_bg(ui.painter(), rect, snap.focus_mode, resp.hovered(), ToolbarColorScheme::Monochrome, palette);
        let color = if snap.focus_mode {
            palette.accent_text
        } else if resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        paint_tool_icon(ui.painter(), rect.center(), 13.0, ToolIcon::FocusFrame, color);
        show_codex_tooltip_placed(ui, &resp, tr("Focus Mode"), None, TooltipPlacement::Below, palette);
        if resp.clicked() {
            event = Some(PaneViewControlEvent::ToggleFocusMode);
        }
        cursor_right = rect.min.x - 4.0;
    }

    if snap.show_md_modes {
        let seg_w = 160.0;
        let seg_rect = Rect::from_center_size(Pos2::new(cursor_right - seg_w * 0.5, center_y), Vec2::new(seg_w, 24.0));
        if let Some(next_mode) = show_mode_segmented(ui, seg_rect, snap.md_mode, 11.5, palette) {
            event = Some(PaneViewControlEvent::SetMarkdownMode(next_mode));
        }
    }

    event
}

#[derive(Clone, Copy)]
enum ToolGroup {
    History,
    Heading,
    Inline,
    Insert,
    Alert,
    Task,
    View,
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
    let cfg = snap.config;
    let mut slots = Vec::with_capacity(22);

    if cfg.show_history {
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Undo,
            tooltip: tr("Undo (Ctrl+Z)"),
            active: false,
            has_chevron: false,
            group: ToolGroup::History,
            action: ToolbarEvent::Undo,
        });
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Redo,
            tooltip: tr("Redo (Ctrl+Y)"),
            active: false,
            has_chevron: false,
            group: ToolGroup::History,
            action: ToolbarEvent::Redo,
        });
        if snap.is_markdown {
            slots.push(ToolSlot::IconBtn {
                icon: ToolIcon::ClearFormat,
                tooltip: tr("Clear Formatting"),
                active: false,
                has_chevron: false,
                group: ToolGroup::History,
                action: ToolbarEvent::MarkdownFormat(MarkdownFormatAction::ClearFormatting),
            });
        }
    }

    if snap.is_markdown {
        append_markdown_slots(&mut slots, cfg);
    } else {
        append_plain_text_slots(&mut slots, snap);
    }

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

fn append_plain_text_slots(slots: &mut Vec<ToolSlot>, snap: &ToolbarStateSnapshot) {
    push_divider_if_needed(slots);
    slots.push(ToolSlot::IconBtn {
        icon: ToolIcon::Find,
        tooltip: tr("Find (Ctrl+F)"),
        active: false,
        has_chevron: false,
        group: ToolGroup::Insert,
        action: ToolbarEvent::OpenFind,
    });
    if snap.allow_filter {
        slots.push(ToolSlot::IconBtn {
            icon: ToolIcon::Filter,
            tooltip: tr("Live Line Filter (Ctrl+Alt+F)"),
            active: snap.live_filter_open,
            has_chevron: false,
            group: ToolGroup::Insert,
            action: ToolbarEvent::ToggleLiveFilter,
        });
    }
    push_divider_if_needed(slots);
    slots.push(ToolSlot::IconBtn {
        icon: ToolIcon::WordWrap,
        tooltip: tr("Toggle Word Wrap (Alt+Z)"),
        active: snap.word_wrap,
        has_chevron: false,
        group: ToolGroup::View,
        action: ToolbarEvent::ToggleWordWrap,
    });
}

fn measure_toolbar_width(slots: &[ToolSlot], btn_px: f32, gap: f32) -> f32 {
    let mut w = 14.0f32;
    for slot in slots {
        match *slot {
            ToolSlot::Divider => w += 8.0,
            ToolSlot::IconBtn { has_chevron, .. } => w += if has_chevron { btn_px + 7.0 + gap } else { btn_px + gap },
        }
    }
    w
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
            ToolGroup::History | ToolGroup::View => palette.text_normal,
            ToolGroup::Heading => palette.accent_text,
            ToolGroup::Inline => palette.syntax_color(textcraft_syntax::HighlightRole::Function),
            ToolGroup::Insert => palette.syntax_color(textcraft_syntax::HighlightRole::Type),
            ToolGroup::Task => palette.diff_add_fg,
            ToolGroup::Alert => palette.warn_fg,
        },
    }
}

fn show_mode_segmented(ui: &mut Ui, rect: Rect, active_mode: MarkdownViewMode, icon_sz: f32, palette: &EditorPalette) -> Option<MarkdownViewMode> {
    let mut picked = None;
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, palette.gutter_bg, Stroke::new(1.0, palette.card_divider));
    let inner = rect.shrink(2.0);
    let modes = [
        (MarkdownViewMode::Source, ToolIcon::ModeSource, tr("Source")),
        (MarkdownViewMode::Split, ToolIcon::ModeSplit, tr("Split")),
        (MarkdownViewMode::Live, ToolIcon::ModeLive, tr("Live")),
    ];
    let seg_w = inner.width() / 3.0;
    for (idx, (mode, icon, label)) in modes.into_iter().enumerate() {
        let seg_rect = Rect::from_min_size(Pos2::new(inner.min.x + idx as f32 * seg_w, inner.min.y), Vec2::new(seg_w, inner.height()));
        let is_active = active_mode == mode;
        let resp = ui.interact(seg_rect, ui.make_persistent_id(("tb_md_mode", idx)), Sense::click());
        if is_active {
            paint_smooth_rounded_rect(ui.painter(), seg_rect, UiRadius::SM, palette.card_bg, Stroke::new(1.0, palette.card_border));
        } else if resp.hovered() {
            paint_smooth_rounded_rect(ui.painter(), seg_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
        }
        let color = if is_active { palette.accent_text } else { palette.text_muted };
        let icon_pos = Pos2::new(seg_rect.min.x + 11.0, seg_rect.center().y);
        paint_tool_icon(ui.painter(), icon_pos, icon_sz, icon, color);
        ui.painter().text(Pos2::new(seg_rect.min.x + 21.0, seg_rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(11.0), color);
        if resp.clicked() {
            picked = Some(mode);
        }
    }
    picked
}

fn show_heading_popup(ctx: &egui::Context, anchor: Rect, open_above: bool, palette: &EditorPalette) -> Option<u8> {
    let mut picked = None;
    let pos = if open_above { Pos2::new(anchor.min.x, anchor.min.y - 196.0) } else { Pos2::new(anchor.min.x, anchor.max.y + 6.0) };
    let area = Area::new(egui::Id::NULL.with("textcraft_tb_heading_menu")).order(Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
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

fn show_alert_popup(ctx: &egui::Context, anchor: Rect, open_above: bool, palette: &EditorPalette) -> Option<AlertKind> {
    let mut picked = None;
    let pos = if open_above { Pos2::new(anchor.min.x, anchor.min.y - 148.0) } else { Pos2::new(anchor.min.x, anchor.max.y + 6.0) };
    let area = Area::new(egui::Id::NULL.with("textcraft_tb_alert_menu")).order(Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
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

/// Paints crisp pixel-snapped vector toolbar icons scaled cleanly to `sz`.
pub fn paint_tool_icon(painter: &egui::Painter, c: Pos2, sz: f32, icon: ToolIcon, color: Color32) {
    let r = sz * 0.44;
    let st = Stroke::new((sz * 0.10).clamp(1.25, 1.65), color);
    match icon {
        ToolIcon::Undo => {
            painter.line_segment([Pos2::new(c.x - r, c.y - r * 0.18), Pos2::new(c.x + r * 0.45, c.y - r * 0.18)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.45, c.y - r * 0.18), Pos2::new(c.x + r * 0.85, c.y + r * 0.25)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.85, c.y + r * 0.25), Pos2::new(c.x + r * 0.45, c.y + r * 0.72)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.45, c.y + r * 0.72), Pos2::new(c.x - r * 0.35, c.y + r * 0.72)], st);
            painter.line_segment([Pos2::new(c.x - r, c.y - r * 0.18), Pos2::new(c.x - r * 0.38, c.y - r * 0.75)], st);
            painter.line_segment([Pos2::new(c.x - r, c.y - r * 0.18), Pos2::new(c.x - r * 0.38, c.y + r * 0.38)], st);
        }
        ToolIcon::Redo => {
            painter.line_segment([Pos2::new(c.x + r, c.y - r * 0.18), Pos2::new(c.x - r * 0.45, c.y - r * 0.18)], st);
            painter.line_segment([Pos2::new(c.x - r * 0.45, c.y - r * 0.18), Pos2::new(c.x - r * 0.85, c.y + r * 0.25)], st);
            painter.line_segment([Pos2::new(c.x - r * 0.85, c.y + r * 0.25), Pos2::new(c.x - r * 0.45, c.y + r * 0.72)], st);
            painter.line_segment([Pos2::new(c.x - r * 0.45, c.y + r * 0.72), Pos2::new(c.x + r * 0.35, c.y + r * 0.72)], st);
            painter.line_segment([Pos2::new(c.x + r, c.y - r * 0.18), Pos2::new(c.x + r * 0.38, c.y - r * 0.75)], st);
            painter.line_segment([Pos2::new(c.x + r, c.y - r * 0.18), Pos2::new(c.x + r * 0.38, c.y + r * 0.38)], st);
        }
        ToolIcon::ClearFormat => {
            let poly = vec![
                Pos2::new(c.x - r * 0.2, c.y - r * 0.85),
                Pos2::new(c.x + r * 0.9, c.y - r * 0.05),
                Pos2::new(c.x + r * 0.1, c.y + r * 0.8),
                Pos2::new(c.x - r * 0.85, c.y + r * 0.8),
                Pos2::new(c.x - r * 0.95, c.y + r * 0.2),
            ];
            painter.add(egui::epaint::PathShape::closed_line(poly, st));
            painter.line_segment([Pos2::new(c.x - r * 0.55, c.y - r * 0.1), Pos2::new(c.x + r * 0.4, c.y + r * 0.5)], st);
        }
        ToolIcon::Heading2 => paint_typo_glyph(painter, c, sz, "H2", color, false),
        ToolIcon::Heading3 => paint_typo_glyph(painter, c, sz, "H3", color, false),
        ToolIcon::HeadingMenu => paint_typo_glyph(painter, c, sz, "Hn", color, false),
        ToolIcon::Bold => paint_typo_glyph(painter, c, sz + 1.0, "B", color, true),
        ToolIcon::Italic => {
            let h = r * 0.82;
            let lean = r * 0.25;
            painter.line_segment([Pos2::new(c.x - r * 0.25 + lean, c.y - h), Pos2::new(c.x + r * 0.45 + lean, c.y - h)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.1 + lean, c.y - h), Pos2::new(c.x - r * 0.1 - lean, c.y + h)], st);
            painter.line_segment([Pos2::new(c.x - r * 0.45 - lean, c.y + h), Pos2::new(c.x + r * 0.25 - lean, c.y + h)], st);
        }
        ToolIcon::Strike => {
            paint_typo_glyph(painter, c, sz, "S", color, false);
            painter.line_segment([Pos2::new(c.x - r * 0.95, c.y + 0.5), Pos2::new(c.x + r * 0.95, c.y + 0.5)], st);
        }
        ToolIcon::InlineCode | ToolIcon::ModeSource => {
            painter.line_segment([Pos2::new(c.x - r * 0.35, c.y - r * 0.6), Pos2::new(c.x - r * 0.95, c.y)], st);
            painter.line_segment([Pos2::new(c.x - r * 0.95, c.y), Pos2::new(c.x - r * 0.35, c.y + r * 0.6)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.18, c.y - r * 0.72), Pos2::new(c.x - r * 0.18, c.y + r * 0.72)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.35, c.y - r * 0.6), Pos2::new(c.x + r * 0.95, c.y)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.95, c.y), Pos2::new(c.x + r * 0.35, c.y + r * 0.6)], st);
        }
        ToolIcon::Link => {
            let b1 = Rect::from_center_size(Pos2::new(c.x - r * 0.28, c.y + r * 0.2), Vec2::new(r * 1.15, r * 0.68));
            let b2 = Rect::from_center_size(Pos2::new(c.x + r * 0.28, c.y - r * 0.2), Vec2::new(r * 1.15, r * 0.68));
            painter.rect_stroke(b1, CornerRadius::same(4), st, egui::StrokeKind::Inside);
            painter.rect_stroke(b2, CornerRadius::same(4), st, egui::StrokeKind::Inside);
        }
        ToolIcon::Table => {
            let box_r = Rect::from_center_size(c, Vec2::splat(r * 1.85));
            painter.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            let y1 = box_r.min.y + box_r.height() * 0.36;
            let y2 = box_r.min.y + box_r.height() * 0.68;
            let x1 = box_r.min.x + box_r.width() * 0.36;
            let x2 = box_r.min.x + box_r.width() * 0.68;
            painter.line_segment([Pos2::new(box_r.min.x + 1.0, y1), Pos2::new(box_r.max.x - 1.0, y1)], st);
            painter.line_segment([Pos2::new(box_r.min.x + 1.0, y2), Pos2::new(box_r.max.x - 1.0, y2)], st);
            painter.line_segment([Pos2::new(x1, box_r.min.y + 1.0), Pos2::new(x1, box_r.max.y - 1.0)], st);
            painter.line_segment([Pos2::new(x2, box_r.min.y + 1.0), Pos2::new(x2, box_r.max.y - 1.0)], st);
        }
        ToolIcon::TaskCheck => {
            painter.circle_stroke(c, r * 0.92, st);
            painter.line_segment([Pos2::new(c.x - r * 0.42, c.y + r * 0.04), Pos2::new(c.x - r * 0.08, c.y + r * 0.38)], st);
            painter.line_segment([Pos2::new(c.x - r * 0.08, c.y + r * 0.38), Pos2::new(c.x + r * 0.48, c.y - r * 0.32)], st);
        }
        ToolIcon::AlertMenu => {
            let box_r = Rect::from_center_size(Pos2::new(c.x, c.y - r * 0.1), Vec2::new(r * 1.85, r * 1.5));
            painter.rect_stroke(box_r, CornerRadius::same(3), st, egui::StrokeKind::Inside);
            painter.line_segment([Pos2::new(c.x, box_r.min.y + 2.5), Pos2::new(c.x, box_r.center().y + 0.8)], st);
            painter.circle_filled(Pos2::new(c.x, box_r.max.y - 2.6), 0.95, color);
        }
        ToolIcon::CodeBlock => {
            let box_r = Rect::from_center_size(c, Vec2::splat(r * 1.85));
            painter.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            painter.line_segment([Pos2::new(c.x - r * 0.15, c.y - r * 0.36), Pos2::new(c.x - r * 0.52, c.y)], st);
            painter.line_segment([Pos2::new(c.x - r * 0.52, c.y), Pos2::new(c.x - r * 0.15, c.y + r * 0.36)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.15, c.y - r * 0.36), Pos2::new(c.x + r * 0.52, c.y)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.52, c.y), Pos2::new(c.x + r * 0.15, c.y + r * 0.36)], st);
        }
        ToolIcon::BulletList => {
            for &dy in &[-r * 0.58, 0.0, r * 0.58] {
                painter.circle_filled(Pos2::new(c.x - r * 0.72, c.y + dy), 1.25, color);
                painter.line_segment([Pos2::new(c.x - r * 0.25, c.y + dy), Pos2::new(c.x + r * 0.92, c.y + dy)], st);
            }
        }
        ToolIcon::Quote => {
            painter.line_segment([Pos2::new(c.x - r * 0.75, c.y - r * 0.72), Pos2::new(c.x - r * 0.75, c.y + r * 0.72)], Stroke::new(2.2, color));
            for &dy in &[-r * 0.42, 0.0, r * 0.42] {
                painter.line_segment([Pos2::new(c.x - r * 0.2, c.y + dy), Pos2::new(c.x + r * 0.85, c.y + dy)], st);
            }
        }
        ToolIcon::Find => {
            let lens = Pos2::new(c.x - r * 0.18, c.y - r * 0.18);
            painter.circle_stroke(lens, r * 0.64, st);
            painter.line_segment([Pos2::new(lens.x + r * 0.46, lens.y + r * 0.46), Pos2::new(c.x + r * 0.88, c.y + r * 0.88)], st);
        }
        ToolIcon::Filter => {
            let pts = vec![
                Pos2::new(c.x - r * 0.9, c.y - r * 0.7),
                Pos2::new(c.x + r * 0.9, c.y - r * 0.7),
                Pos2::new(c.x + r * 0.2, c.y + r * 0.05),
                Pos2::new(c.x + r * 0.2, c.y + r * 0.82),
                Pos2::new(c.x - r * 0.2, c.y + r * 0.62),
                Pos2::new(c.x - r * 0.2, c.y + r * 0.05),
            ];
            painter.add(egui::epaint::PathShape::closed_line(pts, st));
        }
        ToolIcon::QuickSwitch => {
            let back = Rect::from_center_size(Pos2::new(c.x + r * 0.22, c.y - r * 0.22), Vec2::splat(r * 1.35));
            let front = Rect::from_center_size(Pos2::new(c.x - r * 0.22, c.y + r * 0.22), Vec2::splat(r * 1.35));
            painter.rect_stroke(back, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            painter.rect_stroke(front, CornerRadius::same(2), st, egui::StrokeKind::Inside);
        }
        ToolIcon::WordWrap => {
            painter.line_segment([Pos2::new(c.x - r * 0.85, c.y - r * 0.55), Pos2::new(c.x + r * 0.85, c.y - r * 0.55)], st);
            painter.line_segment([Pos2::new(c.x - r * 0.85, c.y), Pos2::new(c.x + r * 0.65, c.y)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.65, c.y), Pos2::new(c.x + r * 0.65, c.y + r * 0.55)], st);
            painter.line_segment([Pos2::new(c.x + r * 0.65, c.y + r * 0.55), Pos2::new(c.x + r * 0.1, c.y + r * 0.55)], st);
            painter.line_segment([Pos2::new(c.x - r * 0.85, c.y + r * 0.55), Pos2::new(c.x - r * 0.25, c.y + r * 0.55)], st);
        }
        ToolIcon::SplitRight | ToolIcon::ModeSplit => {
            let box_r = Rect::from_center_size(c, Vec2::new(r * 1.9, r * 1.65));
            painter.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            painter.line_segment([Pos2::new(c.x, box_r.min.y + 1.0), Pos2::new(c.x, box_r.max.y - 1.0)], st);
        }
        ToolIcon::ModeLive => {
            painter.circle_stroke(c, r * 0.88, st);
            painter.circle_filled(c, r * 0.34, color);
        }
        ToolIcon::FocusFrame => {
            let b = r * 0.82;
            let t = r * 0.42;
            for &(sx, sy) in &[(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = Pos2::new(c.x + sx * b, c.y + sy * b);
                painter.line_segment([corner, Pos2::new(corner.x - sx * t, corner.y)], st);
                painter.line_segment([corner, Pos2::new(corner.x, corner.y - sy * t)], st);
            }
        }
        ToolIcon::OutlineDrawer => {
            let box_r = Rect::from_center_size(c, Vec2::new(r * 1.9, r * 1.65));
            painter.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            let split_x = box_r.max.x - box_r.width() * 0.36;
            painter.line_segment([Pos2::new(split_x, box_r.min.y + 1.0), Pos2::new(split_x, box_r.max.y - 1.0)], st);
            painter.line_segment([Pos2::new(box_r.min.x + 2.5, c.y - r * 0.28), Pos2::new(split_x - 2.5, c.y - r * 0.28)], st);
            painter.line_segment([Pos2::new(box_r.min.x + 2.5, c.y + r * 0.28), Pos2::new(split_x - 2.5, c.y + r * 0.28)], st);
        }
    }
}

fn paint_typo_glyph(painter: &egui::Painter, c: Pos2, sz: f32, text: &str, color: Color32, bold: bool) {
    let font_size = (sz * 0.88).clamp(11.0, 14.5);
    painter.text(c, Align2::CENTER_CENTER, text, FontId::proportional(font_size), color);
    if bold {
        painter.text(Pos2::new(c.x + 0.55, c.y), Align2::CENTER_CENTER, text, FontId::proportional(font_size), color);
    }
}

#[cfg(test)]
mod tests {
    use crate::storage::{ToolbarConfig, ToolbarVisibility};

    use super::{ToolbarStateSnapshot, build_toolbar_layout, should_show_toolbar};

    #[test]
    fn visibility_and_group_toggles_adapt_cleanly_between_markdown_and_plain_text() {
        let mut cfg = ToolbarConfig::default();
        assert!(!should_show_toolbar(cfg, false, false));
        assert!(should_show_toolbar(cfg, true, false));

        cfg.visibility = ToolbarVisibility::Always;
        assert!(should_show_toolbar(cfg, false, false));

        let md_snap = ToolbarStateSnapshot { config: cfg, is_markdown: true, word_wrap: true, live_filter_open: false, allow_filter: true };
        let md_full = build_toolbar_layout(&md_snap).len();
        cfg.show_insert_blocks = false;
        let md_trimmed = build_toolbar_layout(&ToolbarStateSnapshot { config: cfg, ..md_snap }).len();
        assert!(md_trimmed < md_full);
    }
}
