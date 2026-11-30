//! Pure data-driven bottom status bar for TextCraft.
//!
//! Takes an immutable [`StatusBarSnapshot`] and returns `Option<StatusBarEvent>`
//! without mutating application state or smuggling `Rc<RefCell<_>>` through
//! nested layout closures.

use egui::Ui;
use textcraft_buffer::{LineEnding, Position};
use textcraft_encoding::TextEncoding;
use textcraft_engine::Command;
use textcraft_syntax::available_languages;

use crate::display::{hairline_stroke_width, snap_to_pixel, snap_to_pixel_center};
use crate::dropdown::{DropdownConfig, DropdownEntry, PopupPlacement, RowHighlight, is_dropdown_open, show_dropdown_popup, toggle_dropdown};
use crate::i18n::{tr, tr_fmt};
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::storage::WorkbenchTier;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

const NOTIF_BELL_RECT_KEY: &str = "textcraft_status_notif_bell_rect";

/// Returns the last painted screen-space rect of the status-bar Notification Center bell button.
#[must_use]
pub fn notification_bell_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::NULL.with(NOTIF_BELL_RECT_KEY)))
}

const POPULAR_LANGUAGES: &[&str] = &[
    "Plain Text",
    "Log",
    "Rust",
    "Markdown",
    "JSON",
    "TOML",
    "YAML",
    "Python",
    "JavaScript",
    "HTML",
    "CSS",
    "XML",
    "C++",
    "SQL",
    "Bourne Again Shell (bash)",
];

const REOPEN_ENCODINGS: &[TextEncoding] = &[
    TextEncoding::Utf8,
    TextEncoding::Utf8Bom,
    TextEncoding::Utf16Le,
    TextEncoding::Gb18030,
    TextEncoding::Big5,
    TextEncoding::ShiftJis,
    TextEncoding::Windows1252,
];

/// Read-only view model rendered by the bottom status bar.
pub struct StatusBarSnapshot<'a> {
    /// Active caret position (0-based line and column).
    pub caret: Position,
    /// Total active cursors.
    pub cursor_count: usize,
    /// Character count in the primary selection (`0` when collapsed).
    pub selection_len: usize,
    /// Total lines in the active document.
    pub lines: usize,
    /// Total characters in the active document.
    pub chars: usize,
    /// Active document text encoding.
    pub encoding: TextEncoding,
    /// Active document line ending style.
    pub line_ending: LineEnding,
    /// Active syntax language display name.
    pub language: &'a str,
    /// Whether the active document is backed by an on-disk path (enables "Reopen with Encoding").
    pub has_path: bool,
    /// Whether the active document is read-only.
    pub read_only: bool,
    /// Whether Live Log Tail (`Tail -f`) is enabled on the active document.
    pub follow_tail: bool,
    /// Whether Large File Protection Mode is active.
    pub large_file: bool,
    /// Whether word wrap is currently enabled.
    pub word_wrap: bool,
    /// Active editor zoom percentage (e.g. `100`).
    pub zoom_pct: u32,
    /// Number of bookmarks in the active document.
    pub bookmark_count: usize,
    /// Whether macro recording is currently active.
    pub macro_recording: bool,
    /// Transient status notification text (may be empty).
    pub status_note: &'a str,
    /// Number of unread notifications in [`crate::notifications::NotificationCenter`].
    pub unread_notifications: usize,
    /// Whether the Notification Center drawer is currently open.
    pub notification_drawer_open: bool,
    /// Active background task progress (`Some(0.0..=1.0)` or `Some(-1.0)` indeterminate).
    pub active_task_progress: Option<f32>,
    /// Active progressive workbench mode (`Minimal`, `Standard`, or `Workspace`).
    pub workbench_tier: WorkbenchTier,
    /// Optional Markdown `(words, reading_minutes)` stats surfaced in breathing-room Minimal mode.
    pub markdown_stats: Option<(usize, usize)>,
}

/// User interaction emitted by the bottom status bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusBarEvent {
    /// Dispatch a document/editor [`Command`] through the engine.
    RunCommand(Command),
    /// Toggle editor word wrap.
    ToggleWordWrap,
    /// Toggle Live Log Tail (`Tail -f`) on the active document.
    ToggleFollowTail,
    /// Open or close the Notification Center drawer.
    ToggleNotificationCenter,
    /// Switch active workbench capability tier (`Minimal`, `Standard`, or `Workspace`).
    SetWorkbenchTier(WorkbenchTier),
}

const STATUS_BAR_HEIGHT: f32 = 30.0;
const STATUS_PILL_HEIGHT: f32 = 21.0;
const STATUS_PILL_PAD_X: f32 = 8.0;

/// Render the integrated footer status strip inside the bottom of the unified 12px rounded sheet.
pub fn show_status_bar(ui: &mut Ui, snap: &StatusBarSnapshot<'_>, palette: &EditorPalette) -> Option<StatusBarEvent> {
    let slot_rect = ui.available_rect_before_wrap();
    if ui.is_sizing_pass() {
        let _ = ui.allocate_exact_size(egui::Vec2::new(slot_rect.width().max(120.0), STATUS_BAR_HEIGHT), egui::Sense::hover());
        return None;
    }

    // Integrated rounded footer band inside the unified 12px master sheet: bottom corners hug the
    // sheet's `UiRadius::CARD` radius, with a crisp 1px internal divider above.
    let footer_rounding = egui::CornerRadius { nw: 0, ne: 0, sw: UiRadius::CARD as u8, se: UiRadius::CARD as u8 };
    ui.painter().rect_filled(slot_rect, footer_rounding, palette.island_header_bg);
    ui.painter().line_segment(
        [egui::Pos2::new(slot_rect.min.x, slot_rect.min.y + 0.5), egui::Pos2::new(slot_rect.max.x, slot_rect.min.y + 0.5)],
        egui::Stroke::new(1.0, palette.card_divider),
    );

    // Center all status-bar micro-pills symmetrically with crisp 10px inner margins inside the sheet.
    let inner_rect = egui::Rect::from_min_max(
        egui::Pos2::new(slot_rect.min.x + 10.0, slot_rect.min.y),
        egui::Pos2::new((slot_rect.max.x - 10.0).max(slot_rect.min.x + 10.0), slot_rect.max.y),
    );
    let center_y = inner_rect.center().y.round();
    let mut right_x = inner_rect.max.x.round();
    let mut event: Option<StatusBarEvent> = None;

    // Right-aligned Search-Studio micro-pills (no heavy `|` pipes; airy 6px gaps between pills).
    if show_notification_bell_button(ui, &mut right_x, center_y, snap, palette) {
        event = Some(StatusBarEvent::ToggleNotificationCenter);
    }

    if snap.workbench_tier != WorkbenchTier::Minimal {
        right_x -= 6.0;
        let zoom_label = format!("{}%", snap.zoom_pct);
        paint_right_pill_chip(ui, &mut right_x, center_y, &zoom_label, 42.0, palette);

        right_x -= 5.0;
        let wrap_label = if snap.word_wrap { tr("Wrap: On") } else { tr("Wrap: Off") };
        let wrap_min_w = ui.fonts_mut(|f| {
            let font = UiType::proportional(UiType::STATUS);
            let a = f.layout_no_wrap(tr("Wrap: On").to_owned(), font.clone(), palette.text_normal).size().x;
            let b = f.layout_no_wrap(tr("Wrap: Off").to_owned(), font, palette.text_normal).size().x;
            (a.max(b) + STATUS_PILL_PAD_X * 2.0).round()
        });
        let wrap_btn = show_pill_button(
            ui,
            &mut right_x,
            center_y,
            &PillBtnSpec { id_salt: "status_wrap_btn", text: wrap_label, min_w: wrap_min_w, active: snap.word_wrap },
            palette,
        );
        if wrap_btn.clicked() {
            event = Some(StatusBarEvent::ToggleWordWrap);
        }

        right_x -= 5.0;
        if let Some(cmd) = show_language_picker(ui, &mut right_x, center_y, snap.language, palette) {
            event = Some(StatusBarEvent::RunCommand(cmd));
        }

        right_x -= 5.0;
        if let Some(cmd) = show_eol_picker(ui, &mut right_x, center_y, snap.line_ending, palette) {
            event = Some(StatusBarEvent::RunCommand(cmd));
        }

        right_x -= 5.0;
        if let Some(cmd) = show_encoding_picker(ui, &mut right_x, center_y, snap.encoding, snap.has_path, palette) {
            event = Some(StatusBarEvent::RunCommand(cmd));
        }

        right_x -= 12.0;
        let lines_s = snap.lines.to_string();
        let chars_s = snap.chars.to_string();
        let stats_label = tr_fmt("{lines} lines · {chars} chars", &[("lines", &lines_s), ("chars", &chars_s)]);
        paint_right_text(ui, &mut right_x, center_y, &stats_label, 0.0, palette.text_muted);

        right_x -= 10.0;
        let caret_label = format_caret_label(snap);
        paint_right_text(ui, &mut right_x, center_y, &caret_label, 0.0, palette.text_normal);
    }

    // Left-aligned status badges & transient notifications, cleanly clipped before trailing items.
    let left_limit = (right_x - 16.0).max(inner_rect.min.x);
    if let Some(left_ev) = show_leading_items(ui, inner_rect, left_limit, center_y, snap, palette) {
        event = Some(left_ev);
    }

    let _ = ui.allocate_exact_size(egui::Vec2::new(slot_rect.width(), slot_rect.height()), egui::Sense::hover());
    event
}

fn format_caret_label(snap: &StatusBarSnapshot<'_>) -> String {
    let line_s = (snap.caret.line + 1).to_string();
    let col_s = (snap.caret.col + 1).to_string();
    if snap.cursor_count > 1 {
        let cursors_s = snap.cursor_count.to_string();
        tr_fmt("{cursors} cursors · Ln {line}, Col {col}", &[("cursors", &cursors_s), ("line", &line_s), ("col", &col_s)])
    } else if snap.selection_len == 0 {
        tr_fmt("Ln {line}, Col {col}", &[("line", &line_s), ("col", &col_s)])
    } else {
        let sel_s = snap.selection_len.to_string();
        tr_fmt("Ln {line}, Col {col} ({sel} sel)", &[("line", &line_s), ("col", &col_s), ("sel", &sel_s)])
    }
}

fn paint_right_pill_chip(ui: &Ui, right_x: &mut f32, center_y: f32, text: &str, min_w: f32, palette: &EditorPalette) {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), UiType::proportional(UiType::CHIP), palette.text_muted));
    let w = ((galley.size().x + STATUS_PILL_PAD_X * 2.0).round()).max(min_w.round());
    let rect = egui::Rect::from_min_size(
        egui::Pos2::new((*right_x - w).round(), (center_y - STATUS_PILL_HEIGHT * 0.5).round()),
        egui::Vec2::new(w, STATUS_PILL_HEIGHT),
    );
    *right_x = rect.min.x;
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.card_bg, egui::Stroke::new(1.0, palette.card_border));
    let text_pos = egui::Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, palette.text_muted);
}

struct PillBtnSpec<'a> {
    id_salt: &'a str,
    text: &'a str,
    min_w: f32,
    active: bool,
}

/// Crisp Search-Studio-matched floating micro-pill button on the stage bottom bar.
fn show_pill_button(ui: &mut Ui, right_x: &mut f32, center_y: f32, spec: &PillBtnSpec<'_>, palette: &EditorPalette) -> egui::Response {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(spec.text.to_owned(), UiType::proportional(UiType::CHIP), palette.text_normal));
    let w = ((galley.size().x + STATUS_PILL_PAD_X * 2.0).round()).max(spec.min_w.round());
    let h = STATUS_PILL_HEIGHT;
    let rect = egui::Rect::from_min_size(egui::Pos2::new((*right_x - w).round(), (center_y - h * 0.5).round()), egui::Vec2::new(w, h));
    *right_x = rect.min.x;
    let resp = ui.interact(rect, ui.make_persistent_id(spec.id_salt), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, spec.text));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if spec.active {
        let border = egui::Color32::from_rgba_unmultiplied(
            palette.accent_solid.r(),
            palette.accent_solid.g(),
            palette.accent_solid.b(),
            if palette.is_dark { 96 } else { 72 },
        );
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.accent_soft, egui::Stroke::new(1.0, border));
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.card_row_hover_bg, egui::Stroke::new(1.0, palette.control_border));
    } else {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.card_bg, egui::Stroke::new(1.0, palette.card_border));
    }
    let ink = if spec.active { palette.accent_text } else { palette.text_normal };
    let text_pos = egui::Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, ink);
    resp
}

fn paint_right_text(ui: &Ui, right_x: &mut f32, center_y: f32, text: &str, min_w: f32, color: egui::Color32) {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), UiType::proportional(UiType::STATUS), color));
    let w = galley.size().x.max(min_w);
    let x = *right_x - w;
    *right_x = x;
    let text_pos = egui::Pos2::new(x + (w - galley.size().x) * 0.5, center_y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, color);
}

fn show_notification_bell_button(ui: &mut Ui, right_x: &mut f32, center_y: f32, snap: &StatusBarSnapshot<'_>, palette: &EditorPalette) -> bool {
    let pct_text = snap.active_task_progress.map(|p| if p >= 0.0 { format!("{}%", (p * 100.0).round() as u32) } else { String::from("…") });
    let pct_galley =
        pct_text.as_ref().map(|t| ui.fonts_mut(|f| f.layout_no_wrap(t.clone(), UiType::proportional(UiType::CHIP), palette.accent_text)));
    let w = pct_galley.as_ref().map_or(26.0, |g| (26.0 + g.size().x + 4.0).round());
    let h = STATUS_PILL_HEIGHT;
    let rect = egui::Rect::from_min_size(egui::Pos2::new((*right_x - w).round(), (center_y - h * 0.5).round()), egui::Vec2::new(w, h));
    *right_x = rect.min.x;

    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with(NOTIF_BELL_RECT_KEY), rect));
    let resp = ui.interact(rect, ui.make_persistent_id("status_notif_bell_btn"), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Notifications")));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if snap.notification_drawer_open || snap.active_task_progress.is_some() {
        let border = egui::Color32::from_rgba_unmultiplied(
            palette.accent_solid.r(),
            palette.accent_solid.g(),
            palette.accent_solid.b(),
            if palette.is_dark { 96 } else { 72 },
        );
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.accent_soft, egui::Stroke::new(1.0, border));
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.card_row_hover_bg, egui::Stroke::new(1.0, palette.control_border));
    } else {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.card_bg, egui::Stroke::new(1.0, palette.card_border));
    }

    let bell_center = egui::Pos2::new(rect.min.x + 13.0, rect.center().y);
    let bell_ink = if snap.notification_drawer_open || snap.active_task_progress.is_some() {
        palette.accent_solid
    } else if resp.hovered() {
        palette.text_normal
    } else {
        palette.text_muted
    };
    paint_lucide_icon(ui.ctx(), ui.painter(), bell_center, 14.0, LucideIcon::Bell, bell_ink);

    if snap.unread_notifications > 0 && snap.active_task_progress.is_none() {
        ui.painter().circle_filled(egui::Pos2::new(bell_center.x + 4.5, bell_center.y - 4.5), 3.0, palette.accent_solid);
    }
    if let Some(galley) = pct_galley {
        let pos = egui::Pos2::new(rect.min.x + 23.0, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(pos, galley, palette.accent_text);
    }

    if !snap.notification_drawer_open {
        show_codex_tooltip_placed(ui, &resp, tr("Notifications"), None, TooltipPlacement::Above, palette);
    }
    resp.clicked()
}

fn show_language_picker(ui: &mut Ui, right_x: &mut f32, center_y: f32, lang: &str, palette: &EditorPalette) -> Option<Command> {
    let is_open = is_dropdown_open(ui.ctx(), "status_syntax_language");
    let btn = show_pill_button(ui, right_x, center_y, &PillBtnSpec { id_salt: "status_lang_btn", text: lang, min_w: 0.0, active: is_open }, palette);
    if btn.clicked() {
        toggle_dropdown(ui.ctx(), "status_syntax_language");
    }
    if !is_dropdown_open(ui.ctx(), "status_syntax_language") {
        return None;
    }

    let mut entries = Vec::new();
    entries.push(DropdownEntry::Heading(tr("Popular Languages").to_owned()));
    for &popular in POPULAR_LANGUAGES {
        entries.push(DropdownEntry::Item {
            label: popular.to_owned(),
            value: Command::SetLanguage { language: popular.to_owned() },
            checked: lang == popular,
        });
    }
    entries.push(DropdownEntry::Divider);
    entries.push(DropdownEntry::Heading(tr("All Languages").to_owned()));
    for name in available_languages() {
        if POPULAR_LANGUAGES.contains(&name) {
            continue;
        }
        entries.push(DropdownEntry::Item {
            label: name.to_owned(),
            value: Command::SetLanguage { language: name.to_owned() },
            checked: lang == name,
        });
    }
    let cfg = DropdownConfig {
        id_salt: "status_syntax_language",
        anchor_rect: btn.rect,
        placement: PopupPlacement::Above,
        highlight: RowHighlight::Accent,
        min_width: 248.0,
        searchable: true,
        search_placeholder: tr("Search languages…"),
    };
    show_dropdown_popup(ui.ctx(), &cfg, &entries, palette)
}

fn show_eol_picker(ui: &mut Ui, right_x: &mut f32, center_y: f32, eol: LineEnding, palette: &EditorPalette) -> Option<Command> {
    let is_open = is_dropdown_open(ui.ctx(), "status_line_ending");
    let btn =
        show_pill_button(ui, right_x, center_y, &PillBtnSpec { id_salt: "status_eol_btn", text: eol.label(), min_w: 0.0, active: is_open }, palette);
    if btn.clicked() {
        toggle_dropdown(ui.ctx(), "status_line_ending");
    }
    if !is_dropdown_open(ui.ctx(), "status_line_ending") {
        return None;
    }

    let entries: Vec<DropdownEntry<Command>> = [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr]
        .into_iter()
        .map(|target| DropdownEntry::Item {
            label: target.label().to_owned(),
            value: Command::ConvertLineEnding { line_ending: target },
            checked: target == eol,
        })
        .collect();
    let cfg = DropdownConfig {
        id_salt: "status_line_ending",
        anchor_rect: btn.rect,
        placement: PopupPlacement::Above,
        highlight: RowHighlight::Accent,
        min_width: 150.0,
        searchable: false,
        search_placeholder: "",
    };
    show_dropdown_popup(ui.ctx(), &cfg, &entries, palette)
}

fn show_encoding_picker(
    ui: &mut Ui,
    right_x: &mut f32,
    center_y: f32,
    enc: TextEncoding,
    has_path: bool,
    palette: &EditorPalette,
) -> Option<Command> {
    let is_open = is_dropdown_open(ui.ctx(), "status_encoding");
    let btn =
        show_pill_button(ui, right_x, center_y, &PillBtnSpec { id_salt: "status_enc_btn", text: enc.label(), min_w: 0.0, active: is_open }, palette);
    if btn.clicked() {
        toggle_dropdown(ui.ctx(), "status_encoding");
    }
    if !is_dropdown_open(ui.ctx(), "status_encoding") {
        return None;
    }

    let mut entries = Vec::new();
    entries.push(DropdownEntry::Heading(tr("Save with Encoding").to_owned()));
    for &candidate in TextEncoding::ALL {
        entries.push(DropdownEntry::Item {
            label: candidate.label().to_owned(),
            value: Command::SetEncoding { encoding: candidate },
            checked: candidate == enc,
        });
    }
    if has_path {
        entries.push(DropdownEntry::Divider);
        entries.push(DropdownEntry::Heading(tr("Reopen with Encoding").to_owned()));
        for &candidate in REOPEN_ENCODINGS {
            entries.push(DropdownEntry::Item {
                label: tr_fmt("Reopen as {encoding}", &[("encoding", candidate.label())]),
                value: Command::ReopenWithEncoding { encoding: candidate },
                checked: false,
            });
        }
    }
    let cfg = DropdownConfig {
        id_salt: "status_encoding",
        anchor_rect: btn.rect,
        placement: PopupPlacement::Above,
        highlight: RowHighlight::Accent,
        min_width: 210.0,
        searchable: false,
        search_placeholder: "",
    };
    show_dropdown_popup(ui.ctx(), &cfg, &entries, palette)
}

fn show_leading_items(
    ui: &mut Ui,
    inner_rect: egui::Rect,
    left_limit: f32,
    center_y: f32,
    snap: &StatusBarSnapshot<'_>,
    palette: &EditorPalette,
) -> Option<StatusBarEvent> {
    let mut left_x = inner_rect.min.x;
    let mut event = None;

    let paint_chip = |ui: &mut Ui,
                      x: &mut f32,
                      id_salt: &str,
                      label: &str,
                      fill: egui::Color32,
                      stroke: egui::Color32,
                      fg: egui::Color32,
                      clickable: bool|
     -> Option<egui::Response> {
        let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), UiType::proportional(UiType::CHIP), fg));
        let w = galley.size().x + 14.0;
        if *x + w > left_limit {
            return None;
        }
        let h = 20.0;
        let rect = egui::Rect::from_min_size(egui::Pos2::new(*x, (center_y - h * 0.5).round()), egui::Vec2::new(w, h));
        *x = rect.max.x + 8.0;
        let sense = if clickable { egui::Sense::click() } else { egui::Sense::hover() };
        let resp = ui.interact(rect, ui.make_persistent_id(id_salt), sense);
        if clickable {
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, fill, egui::Stroke::new(1.0, stroke));
        let text_pos = egui::Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(text_pos, galley, fg);
        Some(resp)
    };

    // Left-aligned workbench mode switcher pill (`Minimal` / `Standard` / `Workspace`).
    if let Some(next_tier) = show_workbench_tier_pill(ui, &mut left_x, center_y, left_limit, snap.workbench_tier, palette) {
        event = Some(StatusBarEvent::SetWorkbenchTier(next_tier));
    }

    if snap.workbench_tier == WorkbenchTier::Minimal && left_x + 48.0 < left_limit {
        let ppp = ui.ctx().pixels_per_point();
        let sep_x = snap_to_pixel_center(left_x + 1.0, ppp);
        ui.painter().line_segment(
            [egui::Pos2::new(sep_x, snap_to_pixel(center_y - 5.5, ppp)), egui::Pos2::new(sep_x, snap_to_pixel(center_y + 5.5, ppp))],
            egui::Stroke::new(hairline_stroke_width(ppp), palette.gutter_divider),
        );
        left_x += 10.0;
        let metric = if let Some((words, mins)) = snap.markdown_stats {
            let w_s = words.to_string();
            let m_s = mins.to_string();
            tr_fmt("{words} words · {min} min", &[("words", &w_s), ("min", &m_s)])
        } else {
            let lines_s = snap.lines.to_string();
            let chars_s = snap.chars.to_string();
            tr_fmt("{lines} lines · {chars} chars", &[("lines", &lines_s), ("chars", &chars_s)])
        };
        let galley = ui.fonts_mut(|f| f.layout_no_wrap(metric, UiType::proportional(UiType::STATUS), palette.text_muted));
        let metric_w = galley.size().x;
        let clip_rect = egui::Rect::from_min_max(egui::Pos2::new(left_x, inner_rect.min.y), egui::Pos2::new(left_limit, inner_rect.max.y));
        let pos = egui::Pos2::new(left_x, center_y - galley.size().y * 0.5);
        ui.painter().with_clip_rect(clip_rect).galley(pos, galley, palette.text_muted);
        left_x += metric_w + 12.0;
    }

    if snap.follow_tail {
        let (fill, stroke, fg) = if palette.is_dark {
            (egui::Color32::from_rgb(20, 62, 52), egui::Color32::from_rgb(56, 152, 124), egui::Color32::from_rgb(166, 240, 214))
        } else {
            (egui::Color32::from_rgb(220, 246, 236), egui::Color32::from_rgb(112, 198, 168), egui::Color32::from_rgb(15, 108, 82))
        };
        if let Some(resp) = paint_chip(ui, &mut left_x, "status_tail_chip", tr("TAIL"), fill, stroke, fg, true)
            && resp.clicked()
        {
            event = Some(StatusBarEvent::ToggleFollowTail);
        }
    }
    if snap.macro_recording {
        let (fill, stroke, fg) = if palette.is_dark {
            (egui::Color32::from_rgb(86, 28, 34), egui::Color32::from_rgb(198, 72, 82), egui::Color32::from_rgb(255, 178, 184))
        } else {
            (egui::Color32::from_rgb(254, 226, 226), egui::Color32::from_rgb(220, 92, 98), egui::Color32::from_rgb(168, 28, 36))
        };
        let _ = paint_chip(ui, &mut left_x, "status_macro_chip", tr("REC"), fill, stroke, fg, false);
    }
    if snap.workbench_tier != WorkbenchTier::Minimal && snap.large_file {
        let (fill, stroke, fg) = (palette.accent_soft, palette.caret, palette.accent_text);
        let _ = paint_chip(ui, &mut left_x, "status_lf_chip", tr("Large File"), fill, stroke, fg, false);
    }
    if snap.workbench_tier != WorkbenchTier::Minimal && snap.bookmark_count > 0 && left_x + 40.0 < left_limit {
        let bm_s = snap.bookmark_count.to_string();
        let text = tr_fmt("{count} bm", &[("count", &bm_s)]);
        let galley = ui.fonts_mut(|f| f.layout_no_wrap(text, UiType::proportional(UiType::STATUS), palette.text_muted));
        let pos = egui::Pos2::new(left_x, center_y - galley.size().y * 0.5);
        left_x += galley.size().x + 10.0;
        ui.painter().galley(pos, galley, palette.text_muted);
    }
    if !snap.status_note.is_empty() && left_x + 24.0 < left_limit {
        let clip_rect = egui::Rect::from_min_max(egui::Pos2::new(left_x, inner_rect.min.y), egui::Pos2::new(left_limit, inner_rect.max.y));
        let galley = ui.fonts_mut(|f| f.layout_no_wrap(snap.status_note.to_owned(), UiType::proportional(UiType::STATUS), palette.text_muted));
        let pos = egui::Pos2::new(left_x, center_y - galley.size().y * 0.5);
        ui.painter().with_clip_rect(clip_rect).galley(pos, galley, palette.text_muted);
    }
    event
}

fn show_workbench_tier_pill(
    ui: &mut Ui,
    left_x: &mut f32,
    center_y: f32,
    left_limit: f32,
    tier: WorkbenchTier,
    palette: &EditorPalette,
) -> Option<WorkbenchTier> {
    let label = match tier {
        WorkbenchTier::Minimal => tr("Minimal"),
        WorkbenchTier::Standard => tr("Standard"),
        WorkbenchTier::Workspace => tr("Workspace"),
    };
    let font = UiType::proportional(UiType::STATUS);
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font, palette.text_normal));
    let w = (galley.size().x + 28.0).round();
    if *left_x + w > left_limit {
        return None;
    }
    let rect =
        egui::Rect::from_min_size(egui::Pos2::new(*left_x, (center_y - STATUS_PILL_HEIGHT * 0.5).round()), egui::Vec2::new(w, STATUS_PILL_HEIGHT));
    *left_x = rect.max.x + 8.0;

    let id_salt = "status_tier_menu";
    let is_open = is_dropdown_open(ui.ctx(), id_salt);
    let resp = ui.interact(rect, ui.make_persistent_id("status_tier_pill_btn"), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if is_open {
        let border = egui::Color32::from_rgba_unmultiplied(
            palette.accent_solid.r(),
            palette.accent_solid.g(),
            palette.accent_solid.b(),
            if palette.is_dark { 96 } else { 72 },
        );
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.accent_soft, egui::Stroke::new(1.0, border));
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.card_row_hover_bg, egui::Stroke::new(1.0, palette.control_border));
    } else {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.card_bg, egui::Stroke::new(1.0, palette.card_border));
    }
    let icon_color = if is_open || resp.hovered() { palette.accent_text } else { palette.text_muted };
    let icon_c = egui::Pos2::new(rect.min.x + 11.0, center_y);
    let st = egui::Stroke::new(1.2, icon_color);
    let box_r = egui::Rect::from_center_size(icon_c, egui::Vec2::new(10.0, 9.0));
    ui.painter().rect_stroke(box_r, egui::CornerRadius::same(2), st, egui::StrokeKind::Inside);
    match tier {
        WorkbenchTier::Minimal => {}
        WorkbenchTier::Standard => {
            ui.painter().line_segment([egui::Pos2::new(icon_c.x + 1.5, box_r.min.y + 1.0), egui::Pos2::new(icon_c.x + 1.5, box_r.max.y - 1.0)], st);
        }
        WorkbenchTier::Workspace => {
            ui.painter().line_segment([egui::Pos2::new(icon_c.x - 1.8, box_r.min.y + 1.0), egui::Pos2::new(icon_c.x - 1.8, box_r.max.y - 1.0)], st);
            ui.painter().line_segment([egui::Pos2::new(icon_c.x + 2.0, box_r.min.y + 1.0), egui::Pos2::new(icon_c.x + 2.0, box_r.max.y - 1.0)], st);
        }
    }
    let text_color = if is_open || resp.hovered() { palette.text_normal } else { palette.text_muted };
    let text_pos = egui::Pos2::new(rect.min.x + 20.0, center_y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, text_color);
    if !is_open {
        show_codex_tooltip_placed(ui, &resp, tr("Switch Workbench Mode"), None, TooltipPlacement::Above, palette);
    }

    if resp.clicked() {
        toggle_dropdown(ui.ctx(), id_salt);
    }
    if is_dropdown_open(ui.ctx(), id_salt) {
        let entries = vec![
            DropdownEntry::Heading(tr("Workbench Mode").to_owned()),
            DropdownEntry::Item { label: tr("Minimal Mode").to_owned(), checked: tier == WorkbenchTier::Minimal, value: WorkbenchTier::Minimal },
            DropdownEntry::Item { label: tr("Standard Mode").to_owned(), checked: tier == WorkbenchTier::Standard, value: WorkbenchTier::Standard },
            DropdownEntry::Item {
                label: tr("Workspace Mode").to_owned(),
                checked: tier == WorkbenchTier::Workspace,
                value: WorkbenchTier::Workspace,
            },
        ];
        let cfg = DropdownConfig {
            id_salt,
            anchor_rect: rect,
            placement: PopupPlacement::Above,
            highlight: RowHighlight::Soft,
            min_width: 184.0,
            searchable: false,
            search_placeholder: "",
        };
        return show_dropdown_popup(ui.ctx(), &cfg, &entries, palette);
    }
    None
}
