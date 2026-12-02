//! Fixed header Markdown view controls (`[Source | Split | Live]  [Focus]`)
//! anchored at the far right of the pure-white integrated MenuBar when editing Markdown,
//! aligned with FigCraft `M1 [v1.8]` / `P1 Design System`.

use egui::{Align2, Color32, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::markdown::MarkdownViewMode;
use crate::palette::EditorPalette;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// Markdown view controls anchored at the fixed far-right of the MenuBar.
#[derive(Clone, Copy, Debug)]
pub struct WorkbenchViewControlsSnapshot {
    pub show_md_modes: bool,
    pub md_mode: MarkdownViewMode,
    pub focus_mode: bool,
}

/// Event emitted by [`show_titlebar_workbench_controls`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkbenchViewControlEvent {
    SetMarkdownMode(MarkdownViewMode),
    ToggleFocusMode,
}

/// Renders FigCraft-aligned labeled Markdown view controls (`[Source | Split | Live] [Focus]`)
/// inside the MenuBar's trailing slot.
pub fn show_titlebar_workbench_controls(
    ui: &mut Ui,
    _bar_center_y: f32,
    snap: &WorkbenchViewControlsSnapshot,
    palette: &EditorPalette,
) -> Option<WorkbenchViewControlEvent> {
    if !snap.show_md_modes {
        return None;
    }

    let font = UiType::proportional(11.5);
    let modes: [(MarkdownViewMode, &str, &str, Option<&str>); 3] = [
        (MarkdownViewMode::Source, tr("Source"), tr("Source Mode"), None),
        (MarkdownViewMode::Split, tr("Split"), tr("Split Preview"), Some("Ctrl+Shift+V")),
        (MarkdownViewMode::Live, tr("Live WYSIWYG"), tr("Live WYSIWYG"), None),
    ];
    let seg_widths: [f32; 3] = ui.fonts_mut(|f| {
        let mut out = [0.0_f32; 3];
        for (idx, (_, lbl, _, _)) in modes.iter().enumerate() {
            let tw = f.layout_no_wrap((*lbl).to_owned(), font.clone(), palette.text_normal).size().x;
            out[idx] = (tw + 18.0).ceil().max(42.0);
        }
        out
    });
    let seg_gap = 2.0;
    let mode_w = seg_widths.iter().sum::<f32>() + seg_gap * 2.0 + 4.0;
    let show_focus = snap.md_mode == MarkdownViewMode::Live;
    let total_w = mode_w + if show_focus { 32.0 } else { 0.0 };

    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(total_w + 4.0, 24.0), Sense::hover());
    if ui.is_sizing_pass() {
        return None;
    }

    let mut event = None;
    let center_y = bar_rect.center().y.round();
    let ctrl_h = bar_rect.height().min(24.0);
    let mut cursor_right = bar_rect.max.x - 4.0;

    // 1. Optional Focus Mode icon button anchored on the far right (matching FigCraft M1).
    if show_focus {
        let rect = Rect::from_center_size(Pos2::new(cursor_right - 12.0, center_y), Vec2::new(24.0, ctrl_h));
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
        paint_lucide_icon(ui.ctx(), ui.painter(), rect.center(), 14.0, LucideIcon::Focus, color);
        show_codex_tooltip_placed(ui, &resp, tr("Focus Mode"), None, TooltipPlacement::Below, palette);
        if resp.clicked() {
            event = Some(WorkbenchViewControlEvent::ToggleFocusMode);
        }
        cursor_right = rect.min.x - 8.0;
    }

    // 2. Labeled 3-state segmented Markdown switcher (`Source | Split | Live`).
    let seg_rect = Rect::from_center_size(Pos2::new(cursor_right - mode_w * 0.5, center_y), Vec2::new(mode_w, ctrl_h));
    if let Some(next_mode) = show_mode_segmented_capsule(ui, seg_rect, &modes, &seg_widths, snap.md_mode, &font, palette) {
        event = Some(WorkbenchViewControlEvent::SetMarkdownMode(next_mode));
    }

    event
}

fn paint_header_floating_icon_btn_bg(painter: &egui::Painter, rect: Rect, active: bool, hovered: bool, palette: &EditorPalette) {
    if active {
        let stroke = Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(
                palette.accent_solid.r(),
                palette.accent_solid.g(),
                palette.accent_solid.b(),
                if palette.is_dark { 108 } else { 88 },
            ),
        );
        paint_smooth_rounded_rect(painter, rect, UiRadius::CONTROL, palette.accent_soft, stroke);
    } else if hovered {
        paint_smooth_rounded_rect(painter, rect, UiRadius::CONTROL, palette.chrome_hover_bg, Stroke::new(1.0, palette.control_border));
    } else {
        paint_smooth_rounded_rect(painter, rect, UiRadius::CONTROL, palette.stage_bg, Stroke::new(1.0, palette.card_divider));
    }
}

/// FigCraft-aligned labeled segmented pill switcher (`Source | Split | Live`) over cool-slate track.
fn show_mode_segmented_capsule(
    ui: &mut Ui,
    rect: Rect,
    modes: &[(MarkdownViewMode, &str, &str, Option<&str>); 3],
    widths: &[f32; 3],
    active_mode: MarkdownViewMode,
    font: &egui::FontId,
    palette: &EditorPalette,
) -> Option<MarkdownViewMode> {
    let mut picked = None;
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, palette.stage_bg, Stroke::new(1.0, palette.card_divider));
    let inner = rect.shrink(2.0);
    let mut x = inner.min.x;
    let active_stroke = Stroke::new(
        1.0,
        Color32::from_rgba_unmultiplied(
            palette.accent_solid.r(),
            palette.accent_solid.g(),
            palette.accent_solid.b(),
            if palette.is_dark { 116 } else { 92 },
        ),
    );
    for (idx, &(mode, label, tip, shortcut)) in modes.iter().enumerate() {
        let w = widths[idx];
        let seg_rect = Rect::from_min_size(Pos2::new(x, inner.min.y), Vec2::new(w, inner.height()));
        x += w + 2.0;
        let is_active = active_mode == mode;
        let resp = ui.interact(seg_rect, ui.make_persistent_id(("titlebar_md_mode", idx)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, is_active, tip));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if is_active {
            let active_fill = if palette.is_dark { palette.accent_soft } else { palette.card_bg };
            paint_smooth_rounded_rect(ui.painter(), seg_rect, UiRadius::SM, active_fill, active_stroke);
        } else if resp.hovered() {
            paint_smooth_rounded_rect(ui.painter(), seg_rect, UiRadius::SM, palette.card_row_hover_bg, Stroke::NONE);
        }
        let color = if is_active {
            palette.accent_text
        } else if resp.hovered() {
            palette.text_normal
        } else {
            palette.text_muted
        };
        ui.painter().text(seg_rect.center(), Align2::CENTER_CENTER, label, font.clone(), color);
        show_codex_tooltip_placed(ui, &resp, tip, shortcut, TooltipPlacement::Below, palette);
        if resp.clicked() {
            picked = Some(mode);
        }
    }
    picked
}
