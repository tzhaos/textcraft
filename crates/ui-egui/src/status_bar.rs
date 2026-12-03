//! Pure data-driven bottom status bar for TextCraft.
//!
//! Takes an immutable [`StatusBarSnapshot`] and returns `Option<StatusBarEvent>`
//! without mutating application state or smuggling `Rc<RefCell<_>>` through
//! nested layout closures.

use craft_encoding::TextEncoding;
use craft_syntax::available_languages;
use egui::Ui;
use textcraft_buffer::{LineEnding, Position};
use textcraft_engine::Command;

use crate::dropdown::{DropdownConfig, DropdownEntry, PopupPlacement, RowHighlight, is_dropdown_open, show_dropdown_popup, toggle_dropdown};
use crate::i18n::{tr, tr_fmt, translate_status_note};
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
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
    /// Bookmarked `(zero_based_line, preview)` pairs in the active document (empty when none).
    pub bookmarks: &'a [(usize, String)],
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
    /// Optional Markdown word count surfaced in the footer.
    pub markdown_words: Option<usize>,
    /// Optional Git `(branch, added_lines, deleted_lines)` summary chip (`v2.0`).
    pub git_branch: Option<(&'a str, usize, usize)>,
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
    /// Jump directly to zero-based `line` from the status-bar Bookmarks popup.
    JumpToLine(usize),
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

    // Edge-to-edge cool-gray footer matching the tab strip and sidebars, hosting crisp white micro-pills.
    ui.painter().rect_filled(slot_rect, 0.0, palette.stage_bg);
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

    // Right-aligned flat controls: Bell, Zoom, EOL, Encoding, Language, Wrap.
    if show_notification_bell_button(ui, &mut right_x, center_y, snap, palette) {
        event = Some(StatusBarEvent::ToggleNotificationCenter);
    }

    right_x -= 4.0;
    let zoom_label = format!("{}%", snap.zoom_pct);
    paint_right_flat_readout(ui, &mut right_x, center_y, &zoom_label, 36.0, palette);

    right_x -= 2.0;
    if let Some(cmd) = show_eol_picker(ui, &mut right_x, center_y, snap.line_ending, palette) {
        event = Some(StatusBarEvent::RunCommand(cmd));
    }

    right_x -= 2.0;
    if let Some(cmd) = show_encoding_picker(ui, &mut right_x, center_y, snap.encoding, snap.has_path, palette) {
        event = Some(StatusBarEvent::RunCommand(cmd));
    }

    right_x -= 2.0;
    if let Some(cmd) = show_language_picker(ui, &mut right_x, center_y, snap.language, palette) {
        event = Some(StatusBarEvent::RunCommand(cmd));
    }

    right_x -= 2.0;
    let wrap_label = if snap.word_wrap { tr("Wrap: On") } else { tr("Wrap: Off") };
    let wrap_btn = show_icon_pill_button(
        ui,
        &mut right_x,
        center_y,
        &IconPillSpec {
            id_salt: "status_wrap_btn",
            icon: LucideIcon::WrapText,
            icon_size: 13.5,
            tooltip: wrap_label,
            shortcut: Some("Alt+Z"),
            active: snap.word_wrap,
            fill_when_active: false,
            suppress_tooltip: false,
        },
        palette,
    );
    if wrap_btn.clicked() {
        event = Some(StatusBarEvent::ToggleWordWrap);
    }

    // Left-aligned FigCraft semantic micro-pills + document telemetry (Git / Multi-cursor / Caret / Stats / Note).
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
    if snap.selection_len == 0 {
        tr_fmt("Ln {line}, Col {col}", &[("line", &line_s), ("col", &col_s)])
    } else {
        let sel_s = snap.selection_len.to_string();
        tr_fmt("Ln {line}, Col {col} ({sel} sel)", &[("line", &line_s), ("col", &col_s), ("sel", &sel_s)])
    }
}

fn format_stats_label(snap: &StatusBarSnapshot<'_>) -> String {
    let chars_s = snap.chars.to_string();
    if let Some(words) = snap.markdown_words {
        let w_s = words.to_string();
        tr_fmt("{words} words · {chars} chars", &[("words", &w_s), ("chars", &chars_s)])
    } else {
        let lines_s = snap.lines.to_string();
        tr_fmt("{lines} lines · {chars} chars", &[("lines", &lines_s), ("chars", &chars_s)])
    }
}

fn paint_right_flat_readout(ui: &Ui, right_x: &mut f32, center_y: f32, text: &str, min_w: f32, palette: &EditorPalette) {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), UiType::proportional(UiType::CHIP), palette.text_muted));
    let w = ((galley.size().x + STATUS_PILL_PAD_X * 1.5).round()).max(min_w.round());
    let rect = egui::Rect::from_min_size(
        egui::Pos2::new((*right_x - w).round(), (center_y - STATUS_PILL_HEIGHT * 0.5).round()),
        egui::Vec2::new(w, STATUS_PILL_HEIGHT),
    );
    *right_x = rect.min.x;
    let text_pos = egui::Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, palette.text_muted);
}

struct IconPillSpec<'a> {
    id_salt: &'a str,
    icon: LucideIcon,
    icon_size: f32,
    tooltip: &'a str,
    shortcut: Option<&'a str>,
    active: bool,
    fill_when_active: bool,
    suppress_tooltip: bool,
}

/// Flat 24×21 vector-icon button on the status bar (ghost at rest, soft hover/open fill).
fn show_icon_pill_button(ui: &mut Ui, right_x: &mut f32, center_y: f32, spec: &IconPillSpec<'_>, palette: &EditorPalette) -> egui::Response {
    let w = 24.0;
    let h = STATUS_PILL_HEIGHT;
    let rect = egui::Rect::from_min_size(egui::Pos2::new((*right_x - w).round(), (center_y - h * 0.5).round()), egui::Vec2::new(w, h));
    *right_x = rect.min.x;
    let resp = ui.interact(rect, ui.make_persistent_id(spec.id_salt), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, spec.active, spec.tooltip));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if spec.active && (spec.fill_when_active || resp.hovered()) {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.accent_soft, egui::Stroke::NONE);
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.chrome_hover_bg, egui::Stroke::NONE);
    }
    let ink = if spec.active {
        palette.accent_solid
    } else if resp.hovered() {
        palette.text_normal
    } else {
        palette.text_muted
    };
    paint_lucide_icon(ui.ctx(), ui.painter(), rect.center(), spec.icon_size, spec.icon, ink);
    if !spec.suppress_tooltip {
        show_codex_tooltip_placed(ui, &resp, spec.tooltip, spec.shortcut, TooltipPlacement::Above, palette);
    }
    resp
}

fn language_icon(lang: &str) -> Option<(LucideIcon, f32)> {
    match lang {
        "Markdown" => Some((LucideIcon::Markdown, 15.5)),
        "Plain Text" => Some((LucideIcon::FileText, 13.5)),
        "JSON" => Some((LucideIcon::Braces, 13.5)),
        "Log" => Some((LucideIcon::ScrollText, 13.5)),
        _ => None,
    }
}

struct PillBtnSpec<'a> {
    id_salt: &'a str,
    text: &'a str,
    min_w: f32,
    active: bool,
}

/// Flat ghost text button on the status bar (zero box at rest, soft hover/open fill).
fn show_pill_button(ui: &mut Ui, right_x: &mut f32, center_y: f32, spec: &PillBtnSpec<'_>, palette: &EditorPalette) -> egui::Response {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(spec.text.to_owned(), UiType::proportional(UiType::CHIP), palette.text_normal));
    let w = ((galley.size().x + STATUS_PILL_PAD_X * 1.5).round()).max(spec.min_w.round());
    let h = STATUS_PILL_HEIGHT;
    let rect = egui::Rect::from_min_size(egui::Pos2::new((*right_x - w).round(), (center_y - h * 0.5).round()), egui::Vec2::new(w, h));
    *right_x = rect.min.x;
    let resp = ui.interact(rect, ui.make_persistent_id(spec.id_salt), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, spec.text));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if spec.active {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.accent_soft, egui::Stroke::NONE);
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.chrome_hover_bg, egui::Stroke::NONE);
    }
    let ink = if spec.active {
        palette.accent_text
    } else if resp.hovered() {
        palette.text_normal
    } else {
        palette.text_muted
    };
    let text_pos = egui::Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, ink);
    resp
}

struct LeftTelemetryCursor {
    x: f32,
    limit: f32,
    center_y: f32,
}

fn paint_left_telemetry(ui: &Ui, cur: &mut LeftTelemetryCursor, text: &str, color: egui::Color32, add_divider: bool, palette: &EditorPalette) {
    if text.is_empty() || cur.x + 16.0 >= cur.limit {
        return;
    }
    if add_divider && cur.x + 14.0 < cur.limit {
        ui.painter().line_segment(
            [egui::Pos2::new(cur.x + 3.0, cur.center_y - 5.5), egui::Pos2::new(cur.x + 3.0, cur.center_y + 5.5)],
            egui::Stroke::new(1.0, palette.card_border),
        );
        cur.x += 12.0;
    }
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), UiType::proportional(UiType::STATUS), color));
    let w = galley.size().x;
    if cur.x + w > cur.limit {
        let clip = egui::Rect::from_min_max(egui::Pos2::new(cur.x, cur.center_y - 12.0), egui::Pos2::new(cur.limit, cur.center_y + 12.0));
        ui.painter().with_clip_rect(clip).galley(egui::Pos2::new(cur.x, cur.center_y - galley.size().y * 0.5), galley, color);
        cur.x = cur.limit;
    } else {
        ui.painter().galley(egui::Pos2::new(cur.x, cur.center_y - galley.size().y * 0.5), galley, color);
        cur.x += w + 8.0;
    }
}

fn show_notification_bell_button(ui: &mut Ui, right_x: &mut f32, center_y: f32, snap: &StatusBarSnapshot<'_>, palette: &EditorPalette) -> bool {
    let pct_text = snap.active_task_progress.map(|p| if p >= 0.0 { format!("{}%", (p * 100.0).round() as u32) } else { String::from("…") });
    let pct_galley =
        pct_text.as_ref().map(|t| ui.fonts_mut(|f| f.layout_no_wrap(t.clone(), UiType::proportional(UiType::CHIP), palette.accent_text)));
    let w = pct_galley.as_ref().map_or(24.0, |g| (24.0 + g.size().x + 4.0).round());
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
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.accent_soft, egui::Stroke::NONE);
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.chrome_hover_bg, egui::Stroke::NONE);
    }

    let bell_center = egui::Pos2::new(rect.min.x + 12.0, rect.center().y);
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
    let btn = if let Some((icon, icon_size)) = language_icon(lang) {
        show_icon_pill_button(
            ui,
            right_x,
            center_y,
            &IconPillSpec {
                id_salt: "status_lang_btn",
                icon,
                icon_size,
                tooltip: lang,
                shortcut: None,
                active: is_open,
                fill_when_active: true,
                suppress_tooltip: is_open,
            },
            palette,
        )
    } else {
        show_pill_button(ui, right_x, center_y, &PillBtnSpec { id_salt: "status_lang_btn", text: lang, min_w: 0.0, active: is_open }, palette)
    };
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

#[derive(Clone, Copy)]
enum BookmarkPopupChoice {
    Jump(usize),
    ClearAll,
}

fn show_bookmarks_status_pill(
    ui: &mut Ui,
    left_x: &mut f32,
    center_y: f32,
    left_limit: f32,
    bookmarks: &[(usize, String)],
    palette: &EditorPalette,
) -> Option<StatusBarEvent> {
    let bm_s = bookmarks.len().to_string();
    let label = tr_fmt("{count} bm", &[("count", &bm_s)]);
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.clone(), UiType::proportional(UiType::CHIP), palette.text_normal));
    let w = (galley.size().x + 26.0).round();
    if *left_x + w > left_limit {
        return None;
    }
    let rect =
        egui::Rect::from_min_size(egui::Pos2::new(*left_x, (center_y - STATUS_PILL_HEIGHT * 0.5).round()), egui::Vec2::new(w, STATUS_PILL_HEIGHT));
    *left_x = rect.max.x + 8.0;

    let id_salt = "status_bookmarks_menu";
    let is_open = is_dropdown_open(ui.ctx(), id_salt);
    let resp = ui.interact(rect, ui.make_persistent_id("status_bookmarks_pill_btn"), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if is_open {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.accent_soft, egui::Stroke::NONE);
    } else if resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.chrome_hover_bg, egui::Stroke::NONE);
    }
    let ink = if is_open {
        palette.accent_text
    } else if resp.hovered() {
        palette.text_normal
    } else {
        palette.text_muted
    };
    paint_lucide_icon(ui.ctx(), ui.painter(), egui::Pos2::new(rect.min.x + 10.0, rect.center().y), 11.5, LucideIcon::Bookmark, ink);
    let text_pos = egui::Pos2::new(rect.min.x + 19.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, ink);
    show_codex_tooltip_placed(ui, &resp, tr("Bookmarks"), Some("F2"), TooltipPlacement::Above, palette);
    if resp.clicked() {
        toggle_dropdown(ui.ctx(), id_salt);
    }
    if !is_dropdown_open(ui.ctx(), id_salt) {
        return None;
    }

    let mut entries = Vec::with_capacity(bookmarks.len() + 3);
    entries.push(DropdownEntry::Heading(tr("Bookmarks").to_owned()));
    for (line, preview) in bookmarks.iter().take(40) {
        let trimmed = preview.trim();
        let short: String = trimmed.chars().take(42).collect();
        let row_label = if short.is_empty() { format!("L{}", line + 1) } else { format!("L{}  {short}", line + 1) };
        entries.push(DropdownEntry::Item { label: row_label, value: BookmarkPopupChoice::Jump(*line), checked: false });
    }
    entries.push(DropdownEntry::Divider);
    entries.push(DropdownEntry::Item { label: tr("Clear All Bookmarks").to_owned(), value: BookmarkPopupChoice::ClearAll, checked: false });

    let cfg = DropdownConfig {
        id_salt,
        anchor_rect: rect,
        placement: PopupPlacement::Above,
        highlight: RowHighlight::Accent,
        min_width: 220.0,
        searchable: false,
        search_placeholder: "",
    };
    match show_dropdown_popup(ui.ctx(), &cfg, &entries, palette)? {
        BookmarkPopupChoice::Jump(line) => Some(StatusBarEvent::JumpToLine(line)),
        BookmarkPopupChoice::ClearAll => Some(StatusBarEvent::RunCommand(Command::ClearBookmarks)),
    }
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

    if let Some((branch, added, deleted)) = snap.git_branch {
        let label = if added > 0 || deleted > 0 { format!("{branch} +{added} -{deleted}") } else { branch.to_owned() };
        let border = egui::Color32::from_rgba_unmultiplied(
            palette.accent_solid.r(),
            palette.accent_solid.g(),
            palette.accent_solid.b(),
            if palette.is_dark { 86 } else { 64 },
        );
        let galley = ui.fonts_mut(|f| f.layout_no_wrap(label, UiType::proportional(UiType::CHIP), palette.accent_text));
        let w = (galley.size().x + 26.0).round();
        if left_x + w <= left_limit {
            let h = 20.0;
            let rect = egui::Rect::from_min_size(egui::Pos2::new(left_x, (center_y - h * 0.5).round()), egui::Vec2::new(w, h));
            left_x = rect.max.x + 8.0;
            paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.accent_soft, egui::Stroke::new(1.0, border));
            // Crisp pure-Rust vector git-branch glyph (zero font-fallback tofu box!)
            let ix = rect.min.x + 9.0;
            let iy = rect.center().y;
            let st = egui::Stroke::new(1.2, palette.accent_text);
            ui.painter().line_segment([egui::Pos2::new(ix, iy - 4.0), egui::Pos2::new(ix, iy + 4.0)], st);
            ui.painter().line_segment([egui::Pos2::new(ix, iy + 1.0), egui::Pos2::new(ix + 4.5, iy - 2.5)], st);
            ui.painter().circle_filled(egui::Pos2::new(ix, iy - 4.0), 1.6, palette.accent_text);
            ui.painter().circle_filled(egui::Pos2::new(ix, iy + 4.0), 1.6, palette.accent_text);
            ui.painter().circle_filled(egui::Pos2::new(ix + 4.5, iy - 2.5), 1.6, palette.accent_text);
            let text_pos = egui::Pos2::new(rect.min.x + 18.0, rect.center().y - galley.size().y * 0.5);
            ui.painter().galley(text_pos, galley, palette.accent_text);
        }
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
    if snap.large_file {
        let (fill, stroke, fg) = (palette.accent_soft, palette.caret, palette.accent_text);
        let _ = paint_chip(ui, &mut left_x, "status_lf_chip", tr("Large File"), fill, stroke, fg, false);
    }
    if snap.cursor_count > 1 {
        let cursors_s = snap.cursor_count.to_string();
        let label = tr_fmt("{cursors} cursors", &[("cursors", &cursors_s)]);
        let border = egui::Color32::from_rgba_unmultiplied(
            palette.accent_solid.r(),
            palette.accent_solid.g(),
            palette.accent_solid.b(),
            if palette.is_dark { 86 } else { 64 },
        );
        let _ = paint_chip(ui, &mut left_x, "status_multicursor_chip", &label, palette.accent_soft, border, palette.accent_text, false);
    }
    if !snap.bookmarks.is_empty()
        && left_x + 48.0 < left_limit
        && let Some(bm_ev) = show_bookmarks_status_pill(ui, &mut left_x, center_y, left_limit, snap.bookmarks, palette)
    {
        event = Some(bm_ev);
    }
    // FigCraft left-aligned document telemetry (`Ln X, Col Y  |  N lines · M chars  |  status`).
    let mut cur = LeftTelemetryCursor { x: left_x, limit: left_limit, center_y };
    let caret_label = format_caret_label(snap);
    paint_left_telemetry(ui, &mut cur, &caret_label, palette.text_normal, false, palette);
    let stats_label = format_stats_label(snap);
    paint_left_telemetry(ui, &mut cur, &stats_label, palette.text_muted, true, palette);
    if !snap.status_note.is_empty() && cur.x + 28.0 < cur.limit {
        let localized = translate_status_note(snap.status_note);
        paint_left_telemetry(ui, &mut cur, &localized, palette.text_muted, true, palette);
    }
    event
}
