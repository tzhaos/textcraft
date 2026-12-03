//! Fixed header Markdown icon controls (`</>  📖  |  ◫ / ◎`)
//! anchored at the far right of the pure-white integrated MenuBar when editing Markdown.
//!
//! Editing has two primary modes — **Source** and **Live** (default for Markdown).
//! Split Preview is a toggleable side pane belonging to **Source** mode (not a separate third mode),
//! while **Focus Mode** occupies the same trailing button slot in **Live** mode for zero layout shift.
//! All controls use a flat ghost chrome matching the left-side MenuBar items (no nested floating islands).

use egui::{CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::markdown::MarkdownViewMode;
use crate::palette::EditorPalette;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, paint_smooth_rounded_rect};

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

struct FlatHeaderIconBtn<'a> {
    icon: LucideIcon,
    active: bool,
    tip: &'a str,
    shortcut: Option<&'a str>,
    role: egui::Role,
}

/// Renders the flat 2-state icon Markdown mode switcher (`</>  📖`) plus the contextual
/// trailing icon toggle button (`◫` Split Preview in Source mode; `◎` Focus Mode in Live mode).
pub fn show_titlebar_workbench_controls(
    ui: &mut Ui,
    _bar_center_y: f32,
    snap: &WorkbenchViewControlsSnapshot,
    palette: &EditorPalette,
) -> Option<WorkbenchViewControlEvent> {
    if !snap.show_md_modes {
        return None;
    }

    let modes: [(bool, LucideIcon, &str, Option<&str>); 2] =
        [(false, LucideIcon::CodeXml, tr("Source Mode"), None), (true, LucideIcon::BookOpen, tr("Live"), Some("Ctrl+Shift+M"))];
    let btn_w = 24.0;
    let btn_h = 22.0;
    let pair_gap = 2.0;
    let divider_gap = 11.0;
    let total_w = btn_w * 3.0 + pair_gap + divider_gap;

    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(total_w + 4.0, 24.0), Sense::hover());
    if ui.is_sizing_pass() {
        return None;
    }

    let mut event = None;
    let center_y = bar_rect.center().y.round();
    let cursor_right = bar_rect.max.x - 4.0;

    // 1. Contextual trailing icon button (fixed 24x22 slot -> zero layout jump between Source & Live):
    //    - In Source mode: toggle side-by-side Preview pane (`Source` <-> `Split`).
    //    - In Live mode: toggle Focus Mode.
    let trailing_rect = Rect::from_center_size(Pos2::new(cursor_right - btn_w * 0.5, center_y), Vec2::new(btn_w, btn_h));
    let is_live = snap.md_mode == MarkdownViewMode::Live;
    if is_live {
        let spec =
            FlatHeaderIconBtn { icon: LucideIcon::Focus, active: snap.focus_mode, tip: tr("Focus Mode"), shortcut: None, role: egui::Role::Button };
        if paint_flat_header_icon_btn(ui, trailing_rect, "titlebar_focus_btn", &spec, palette) {
            event = Some(WorkbenchViewControlEvent::ToggleFocusMode);
        }
    } else {
        let preview_open = snap.md_mode == MarkdownViewMode::Split;
        let spec = FlatHeaderIconBtn {
            icon: LucideIcon::Columns2,
            active: preview_open,
            tip: tr("Split Preview"),
            shortcut: Some("Ctrl+Shift+V"),
            role: egui::Role::Button,
        };
        if paint_flat_header_icon_btn(ui, trailing_rect, "titlebar_md_preview_btn", &spec, palette) {
            let next = if preview_open { MarkdownViewMode::Source } else { MarkdownViewMode::Split };
            event = Some(WorkbenchViewControlEvent::SetMarkdownMode(next));
        }
    }

    // Subtle hairline separator between the mode switcher and contextual toggle.
    let div_x = (trailing_rect.min.x - divider_gap * 0.5).round() + 0.5;
    ui.painter().line_segment([Pos2::new(div_x, center_y - 6.0), Pos2::new(div_x, center_y + 6.0)], Stroke::new(1.0, palette.card_divider));

    // 2. Flat 2-state icon Markdown mode switcher (`</>` | `📖`).
    let pair_w = btn_w * 2.0 + pair_gap;
    let pair_min_x = trailing_rect.min.x - divider_gap - pair_w;
    for (idx, &(target_live, icon, tip, shortcut)) in modes.iter().enumerate() {
        let x = pair_min_x + (idx as f32) * (btn_w + pair_gap);
        let seg_rect = Rect::from_center_size(Pos2::new(x + btn_w * 0.5, center_y), Vec2::new(btn_w, btn_h));
        let spec = FlatHeaderIconBtn { icon, active: is_live == target_live, tip, shortcut, role: egui::Role::Tab };
        if paint_flat_header_icon_btn(ui, seg_rect, ("titlebar_md_mode", idx), &spec, palette) && target_live != is_live {
            let next = if target_live { MarkdownViewMode::Live } else { MarkdownViewMode::Source };
            event = Some(WorkbenchViewControlEvent::SetMarkdownMode(next));
        }
    }

    event
}

fn paint_flat_header_icon_btn(ui: &mut Ui, rect: Rect, id_salt: impl egui::AsIdSalt, spec: &FlatHeaderIconBtn<'_>, palette: &EditorPalette) -> bool {
    let resp = ui.interact(rect, ui.make_persistent_id(id_salt), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(spec.role, true, spec.active, spec.tip));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if spec.active {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.accent_soft, Stroke::NONE);
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.chrome_hover_bg, Stroke::NONE);
    }
    let color = if spec.active {
        palette.accent_text
    } else if resp.hovered() {
        palette.text_normal
    } else {
        palette.text_muted
    };
    paint_lucide_icon(ui.ctx(), ui.painter(), rect.center(), 14.0, spec.icon, color);
    show_codex_tooltip_placed(ui, &resp, spec.tip, spec.shortcut, TooltipPlacement::Below, palette);
    resp.clicked()
}
