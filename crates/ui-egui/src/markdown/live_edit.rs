//! Typora-style inline, code-card, math-card, and visual table block editors for Live WYSIWYG mode.

use egui::text::{CCursor, CCursorRange};
use egui::{Align2, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Margin, Modifiers, Pos2, Rect, RichText, Sense, Stroke, TextEdit, Ui, Vec2};
use textcraft_engine::{Document, DocumentId};

use crate::fonts::{md_bold_font, md_italic_font};
use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::storage::MarkdownStylePreset;
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

pub(super) use super::live_layouter::map_rendered_char_to_raw;
use super::live_layouter::{TyporaLayoutSpec, build_typora_code_layout_job, build_typora_inline_layout_job};
use super::parser::{MdBlockKind, MdNode, TableAlign, beautify_math};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LiveCursorPos {
    Start,
    End,
    Exact(usize),
}

#[derive(Clone, Debug)]
pub(super) enum LiveBlockMode {
    Inline,
    Code { fence: String, lang: String },
    Math,
    Table { headers: Vec<String>, alignments: Vec<TableAlign>, rows: Vec<Vec<String>>, focused_cell: (usize, usize) },
}

pub(super) struct ActiveLiveEdit {
    pub(super) pane_id: u64,
    pub(super) doc_id: DocumentId,
    pub(super) start_line: usize,
    pub(super) end_line: usize,
    pub(super) text: String,
    pub(super) mode: LiveBlockMode,
    pub(super) cursor_req: Option<LiveCursorPos>,
    pub(super) selection: (usize, usize),
    /// Line range pending in-flight buffer sync; prevents stale frame re-matching.
    pub(super) is_virtual_blank: bool,
}

/// Action returned by an inline block editor during one frame of Live WYSIWYG rendering.
pub(super) enum InlineEditOutcome {
    None,
    Changed,
    SplitAtCaret { before: String, after: String },
    TransformToRule,
    TransformToCode { lang: String },
    TransformToMath,
    ExitListToParagraph { remaining_list: String },
    ExitBlockBelow,
    NavigatePrev,
    NavigateNext,
    BackspaceAtStart,
}

/// One ordered visual slot in the Live WYSIWYG document stream (either a parsed block or a real blank line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LiveItem {
    Node(usize),
    BlankLine(usize),
}

pub(super) fn collect_live_items(nodes: &[MdNode], total_lines: usize) -> Vec<LiveItem> {
    let mut items = Vec::with_capacity(nodes.len() + 4);
    if nodes.is_empty() {
        if total_lines > 1 {
            for line in 0..total_lines {
                items.push(LiveItem::BlankLine(line));
            }
        }
        return items;
    }

    // Leading blank lines before the first parsed block.
    for line in 0..nodes[0].start_line {
        items.push(LiveItem::BlankLine(line));
    }

    for (idx, node) in nodes.iter().enumerate() {
        if idx > 0 {
            let prev_end = nodes[idx - 1].end_line;
            // One blank line (`prev_end + 1`) is the standard Markdown paragraph separator;
            // every additional blank line renders as a real visible, editable blank row.
            for line in (prev_end + 2)..node.start_line {
                items.push(LiveItem::BlankLine(line));
            }
        }
        items.push(LiveItem::Node(idx));
    }

    // Trailing blank lines beyond a single POSIX trailing newline.
    let last_end = nodes[nodes.len() - 1].end_line;
    for line in (last_end + 2)..total_lines {
        items.push(LiveItem::BlankLine(line));
    }
    items
}

pub(super) fn open_edit_for_node(pane_id: u64, doc: &Document, node: &MdNode, cursor: LiveCursorPos) -> ActiveLiveEdit {
    match &node.kind {
        MdBlockKind::CodeBlock { lang, code } => {
            let open_line = doc.buffer.line_without_eol(node.start_line).unwrap_or_default();
            let fence = if open_line.trim_start().starts_with("~~~") { String::from("~~~") } else { String::from("```") };
            ActiveLiveEdit {
                pane_id,
                doc_id: doc.id,
                start_line: node.start_line,
                end_line: node.end_line,
                text: code.clone(),
                mode: LiveBlockMode::Code { fence, lang: lang.clone() },
                cursor_req: Some(cursor),
                selection: (0, 0),
                is_virtual_blank: false,
            }
        }
        MdBlockKind::MathBlock(formula) => ActiveLiveEdit {
            pane_id,
            doc_id: doc.id,
            start_line: node.start_line,
            end_line: node.end_line,
            text: formula.clone(),
            mode: LiveBlockMode::Math,
            cursor_req: Some(cursor),
            selection: (0, 0),
            is_virtual_blank: false,
        },
        MdBlockKind::Table { headers, alignments, rows } => ActiveLiveEdit {
            pane_id,
            doc_id: doc.id,
            start_line: node.start_line,
            end_line: node.end_line,
            text: String::new(),
            mode: LiveBlockMode::Table { headers: headers.clone(), alignments: alignments.clone(), rows: rows.clone(), focused_cell: (0, 0) },
            cursor_req: Some(cursor),
            selection: (0, 0),
            is_virtual_blank: false,
        },
        _ => {
            let raw = extract_line_range_text(doc, node.start_line, node.end_line);
            build_edit_from_raw(pane_id, doc.id, node.start_line, node.end_line, raw, Some(cursor))
        }
    }
}

pub(super) fn build_edit_from_raw(
    pane_id: u64,
    doc_id: DocumentId,
    start_line: usize,
    end_line: usize,
    raw: String,
    cursor: Option<LiveCursorPos>,
) -> ActiveLiveEdit {
    let is_blank = raw.trim().is_empty();
    ActiveLiveEdit {
        pane_id,
        doc_id,
        start_line,
        end_line,
        text: raw,
        mode: LiveBlockMode::Inline,
        cursor_req: cursor,
        selection: (0, 0),
        is_virtual_blank: is_blank,
    }
}

pub(super) fn serialize_live_edit(edit: &ActiveLiveEdit) -> String {
    match &edit.mode {
        LiveBlockMode::Inline => edit.text.clone(),
        LiveBlockMode::Code { fence, lang } => format!("{fence}{}\n{}\n{fence}", lang.trim(), edit.text),
        LiveBlockMode::Math => format!("$$\n{}\n$$", edit.text),
        LiveBlockMode::Table { headers, alignments, rows, .. } => serialize_gfm_table(headers, alignments, rows),
    }
}

pub(super) fn serialize_gfm_table(headers: &[String], alignments: &[TableAlign], rows: &[Vec<String>]) -> String {
    let cols = headers.len().max(1);
    let fmt_row = |cells: &[String]| -> String {
        let mut s = String::from("|");
        for idx in 0..cols {
            let cell = cells.get(idx).map_or("", String::as_str).trim().replace('|', "\\|");
            s.push(' ');
            s.push_str(&cell);
            s.push_str(" |");
        }
        s
    };
    let mut sep = String::from("|");
    for idx in 0..cols {
        let a = alignments.get(idx).copied().unwrap_or(TableAlign::Left);
        let tok = match a {
            TableAlign::Left => " :--- |",
            TableAlign::Center => " :---: |",
            TableAlign::Right => " ---: |",
        };
        sep.push_str(tok);
    }
    let mut lines = Vec::with_capacity(rows.len() + 2);
    lines.push(fmt_row(headers));
    lines.push(sep);
    for row in rows {
        lines.push(fmt_row(row));
    }
    lines.join("\n")
}

pub(super) fn show_active_live_block(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    style: MarkdownStylePreset,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    match edit.mode {
        LiveBlockMode::Inline => show_inline_live_editor(ui, edit, content_w, base_font_size, style, palette),
        LiveBlockMode::Code { .. } => show_code_live_editor(ui, edit, content_w, base_font_size, palette),
        LiveBlockMode::Math => show_math_live_editor(ui, edit, content_w, base_font_size, palette),
        LiveBlockMode::Table { .. } => show_table_live_editor(ui, edit, content_w, base_font_size, palette),
    }
}

fn show_inline_live_editor(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    style: MarkdownStylePreset,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    let edit_id = ui.make_persistent_id(("md_live_inline_edit", edit.pane_id, edit.doc_id, edit.start_line));
    let (caret_idx, sel_range) = read_text_edit_selection(ui.ctx(), edit_id, &edit.text);
    edit.selection = sel_range;

    let heading_lvl = detect_heading_level(&edit.text);
    let is_quote = edit.text.trim_start().starts_with('>');
    let is_list = detect_list_line_prefix(line_containing_char(&edit.text, caret_idx).0).is_some();

    let slash_query = super::slash_menu::detect_slash_query(&edit.text).map(str::to_owned);
    let had_cursor_req = edit.cursor_req.is_some();
    let mut outcome =
        if slash_query.is_some() { InlineEditOutcome::None } else { intercept_inline_keys(ui.ctx(), edit, edit_id, caret_idx, is_list, is_quote) };

    if let Some(lvl) = heading_lvl {
        let top_space = match (style, lvl) {
            (MarkdownStylePreset::Antigravity, 1 | 2) => 18.0,
            (MarkdownStylePreset::Antigravity, 3) => 14.0,
            (MarkdownStylePreset::MinimalProse, 1) => 18.0,
            (MarkdownStylePreset::MinimalProse, 2) => 16.0,
            (_, 1) => 14.0,
            (_, 2) => 16.0,
            _ => 10.0,
        };
        ui.add_space(top_space);
    }

    let start_pos = ui.cursor().min;
    let frame = if is_quote {
        Frame::NONE.fill(palette.gutter_bg).corner_radius(CornerRadius::same(UiRadius::SM as u8)).inner_margin(Margin {
            left: 14,
            right: 12,
            top: 8,
            bottom: 8,
        })
    } else {
        Frame::NONE.inner_margin(Margin::ZERO)
    };

    let inner_w = if is_quote { (content_w - 26.0).max(160.0) } else { content_w };
    let hint_text =
        if edit.text.is_empty() && edit.start_line == 0 { tr("Start writing Markdown… (# Heading, **bold**, - list, ```code)") } else { "" };

    let sel_bytes = (char_to_byte(&edit.text, edit.selection.0), char_to_byte(&edit.text, edit.selection.1));
    let ctx_clone = ui.ctx().clone();
    let palette_copy = *palette;
    let mut layouter = move |ui: &Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
        let job = build_typora_inline_layout_job(
            buf.as_str(),
            &TyporaLayoutSpec { ctx: &ctx_clone, base_font_size, wrap_width, sel_bytes, style, palette: &palette_copy },
        );
        ui.fonts_mut(|f| f.layout_job(job))
    };

    let frame_resp = frame.show(ui, |ui| {
        ui.set_min_width(inner_w);
        let rows = edit.text.split('\n').count().clamp(1, 24);
        let te = TextEdit::multiline(&mut edit.text)
            .id(edit_id)
            .layouter(&mut layouter)
            .desired_width(inner_w)
            .desired_rows(rows)
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .hint_text(RichText::new(hint_text).color(palette.gutter_text));
        let out = te.show(ui);
        apply_cursor_request(ui.ctx(), edit_id, &edit.text, &mut edit.cursor_req, &out.response);
        if let Some(cr) = out.cursor_range {
            let a = usize::from(cr.primary.index);
            let b = usize::from(cr.secondary.index);
            edit.selection = (a.min(b), a.max(b));
        }
        if out.response.changed() && matches!(outcome, InlineEditOutcome::None) {
            outcome = InlineEditOutcome::Changed;
        }
    });

    let block_rect = frame_resp.response.rect;
    if let Some(ref sq) = slash_query
        && let Some(snippet) = super::slash_menu::show_slash_command_menu(ui.ctx(), block_rect, sq, palette)
    {
        edit.text = snippet.to_owned();
        edit.cursor_req = Some(LiveCursorPos::End);
        outcome = InlineEditOutcome::Changed;
    }
    if is_quote {
        let bar = Rect::from_min_size(block_rect.min, Vec2::new(3.0, block_rect.height()));
        ui.painter().rect_filled(bar, 1.5, palette.accent_solid);
    } else if let Some(lvl) = heading_lvl {
        // Quiet Typora-style `H1`–`H6` margin badge without drawing any jarring box around paragraphs.
        ui.painter().text(
            Pos2::new(start_pos.x - 10.0, block_rect.center().y),
            Align2::RIGHT_CENTER,
            format!("H{lvl}"),
            FontId::monospace(10.5),
            palette.gutter_text,
        );
    }

    if let Some(lvl) = heading_lvl {
        if lvl <= 2 && style == MarkdownStylePreset::GitHub {
            ui.add_space(5.0);
            let r = ui.available_rect_before_wrap();
            ui.painter()
                .line_segment([Pos2::new(r.min.x, r.min.y), Pos2::new(r.min.x + content_w, r.min.y)], Stroke::new(1.0, palette.gutter_divider));
            ui.add_space(9.0);
        } else if lvl <= 2 {
            ui.add_space(8.0);
        } else {
            ui.add_space(6.0);
        }
    } else {
        ui.add_space(if style == MarkdownStylePreset::MinimalProse { 13.0 } else { 10.0 });
    }

    if had_cursor_req {
        ui.scroll_to_rect(block_rect.expand(24.0), None);
    }

    (block_rect, outcome)
}

fn intercept_inline_keys(
    ctx: &egui::Context,
    edit: &mut ActiveLiveEdit,
    edit_id: Id,
    caret_idx: usize,
    is_list: bool,
    is_quote: bool,
) -> InlineEditOutcome {
    if !ctx.memory(|m| m.has_focus(edit_id)) {
        return InlineEditOutcome::None;
    }

    let (line_text, line_start_char) = {
        let (line, start) = line_containing_char(&edit.text, caret_idx);
        (line.to_owned(), start)
    };
    let total_chars = edit.text.chars().count();
    let on_first_line = !char_slice(&edit.text, 0, caret_idx).contains('\n');
    let on_last_line = !char_slice(&edit.text, caret_idx, total_chars).contains('\n');
    let no_selection = edit.selection.0 == edit.selection.1;

    // 1. ArrowUp on first line OR ArrowLeft at char 0 -> seamlessly enter previous block at its end.
    if no_selection
        && ((on_first_line && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)))
            || (caret_idx == 0 && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowLeft))))
    {
        return InlineEditOutcome::NavigatePrev;
    }
    // 2. ArrowDown on last line OR ArrowRight at end -> seamlessly enter next block at its start.
    if no_selection
        && ((on_last_line && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)))
            || (caret_idx >= total_chars && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowRight))))
    {
        return InlineEditOutcome::NavigateNext;
    }
    // 3. Backspace at position 0 -> strip prefix / delete empty / merge with previous block.
    if caret_idx == 0 && no_selection && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace)) {
        return InlineEditOutcome::BackspaceAtStart;
    }
    // 4. Tab / Shift+Tab inside list -> indent / outdent current line by 2 spaces.
    if is_list {
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Tab)) {
            if outdent_line_at(&mut edit.text, line_start_char) {
                edit.cursor_req = Some(LiveCursorPos::Exact(caret_idx.saturating_sub(2)));
                return InlineEditOutcome::Changed;
            }
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
            indent_line_at(&mut edit.text, line_start_char, "  ");
            edit.cursor_req = Some(LiveCursorPos::Exact(caret_idx + 2));
            return InlineEditOutcome::Changed;
        }
    }

    // 5. Plain Enter (Shift+Enter stays as soft newline inside TextEdit).
    let ctrl_enter = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
    if ctrl_enter {
        return InlineEditOutcome::ExitBlockBelow;
    }
    let plain_enter = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if !plain_enter {
        return InlineEditOutcome::None;
    }

    let trimmed = edit.text.trim();
    if trimmed == "---" || trimmed == "***" || trimmed == "___" {
        return InlineEditOutcome::TransformToRule;
    }
    if let Some(rest) = trimmed.strip_prefix("```")
        && !trimmed.contains('\n')
        && !rest.contains('`')
    {
        return InlineEditOutcome::TransformToCode { lang: rest.trim().to_owned() };
    }
    if trimmed == "$$" {
        return InlineEditOutcome::TransformToMath;
    }

    if is_list && let Some(next_marker) = next_list_continuation(&line_text) {
        if next_marker.is_empty() {
            // Empty list item -> exit list cleanly into a new paragraph below.
            let remaining = remove_line_at(&edit.text, line_start_char);
            return InlineEditOutcome::ExitListToParagraph { remaining_list: remaining };
        }
        let insertion = format!("\n{next_marker}");
        insert_at_char(&mut edit.text, caret_idx, &insertion);
        let next_pos = caret_idx + insertion.chars().count();
        edit.cursor_req = Some(LiveCursorPos::Exact(next_pos));
        return InlineEditOutcome::Changed;
    }

    if is_quote {
        let stripped = line_text.trim_start().strip_prefix('>').unwrap_or("").trim();
        if stripped.is_empty() {
            let remaining = remove_line_at(&edit.text, line_start_char);
            return InlineEditOutcome::ExitListToParagraph { remaining_list: remaining };
        }
        let insertion = "\n> ";
        insert_at_char(&mut edit.text, caret_idx, insertion);
        edit.cursor_req = Some(LiveCursorPos::Exact(caret_idx + insertion.chars().count()));
        return InlineEditOutcome::Changed;
    }

    // Standard Paragraph / Heading -> split cleanly into two paragraphs and focus the new one!
    let before = char_slice(&edit.text, 0, caret_idx).to_owned();
    let after = char_slice(&edit.text, caret_idx, edit.text.chars().count()).to_owned();
    InlineEditOutcome::SplitAtCaret { before, after }
}

fn show_code_live_editor(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    let edit_id = ui.make_persistent_id(("md_live_code_edit", edit.pane_id, edit.doc_id, edit.start_line));
    let (caret_idx, sel_range) = read_text_edit_selection(ui.ctx(), edit_id, &edit.text);
    edit.selection = sel_range;

    let had_cursor_req = edit.cursor_req.is_some();
    let mut outcome = InlineEditOutcome::None;
    if ui.ctx().memory(|m| m.has_focus(edit_id)) {
        if ui.ctx().input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) {
            outcome = InlineEditOutcome::ExitBlockBelow;
        } else {
            let on_first = !char_slice(&edit.text, 0, caret_idx).contains('\n');
            let on_last = !char_slice(&edit.text, caret_idx, edit.text.chars().count()).contains('\n');
            if on_first && sel_range.0 == sel_range.1 && ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
                outcome = InlineEditOutcome::NavigatePrev;
            } else if on_last && sel_range.0 == sel_range.1 && ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
                outcome = InlineEditOutcome::NavigateNext;
            } else if ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
                insert_at_char(&mut edit.text, caret_idx, "    ");
                edit.cursor_req = Some(LiveCursorPos::Exact(caret_idx + 4));
                outcome = InlineEditOutcome::Changed;
            }
        }
    }

    let box_w = content_w.max(180.0);
    let card = Frame::NONE
        .fill(palette.gutter_bg)
        .stroke(Stroke::new(1.0, palette.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::ZERO);
    let frame_resp = card.show(ui, |ui| {
        ui.set_min_width(box_w);
        ui.set_max_width(box_w);

        let header_h = 30.0;
        let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(box_w, header_h), Sense::hover());
        ui.painter().rect_filled(
            hdr_rect,
            CornerRadius { nw: UiRadius::CONTROL as u8, ne: UiRadius::CONTROL as u8, sw: 0, se: 0 },
            palette.chrome_bg,
        );
        ui.painter().line_segment(
            [Pos2::new(hdr_rect.min.x, hdr_rect.max.y), Pos2::new(hdr_rect.max.x, hdr_rect.max.y)],
            Stroke::new(1.0, palette.card_border),
        );

        let inner_hdr = hdr_rect.shrink2(Vec2::new(10.0, 4.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner_hdr), |ui| {
            ui.horizontal_centered(|ui| {
                if let LiveBlockMode::Code { lang, .. } = &mut edit.mode {
                    let lang_resp = ui.add(
                        TextEdit::singleline(lang)
                            .font(FontId::monospace(11.5))
                            .desired_width(96.0)
                            .hint_text(RichText::new("language").color(palette.gutter_text))
                            .frame(Frame::NONE),
                    );
                    if lang_resp.changed() {
                        outcome = InlineEditOutcome::Changed;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(tr("Ctrl+Enter to exit")).size(11.0).color(palette.gutter_text));
                });
            });
        });

        let active_lang = match &edit.mode {
            LiveBlockMode::Code { lang, .. } => lang.clone(),
            _ => String::new(),
        };
        let code_font_sz = (base_font_size - 1.5).max(10.5);
        let palette_copy = *palette;
        let mut code_layouter = move |ui: &Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
            let job = build_typora_code_layout_job(&active_lang, buf.as_str(), wrap_width, code_font_sz, &palette_copy);
            ui.fonts_mut(|f| f.layout_job(job))
        };

        Frame::NONE.inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
            let code_w = (box_w - 24.0).max(120.0);
            let rows = edit.text.split('\n').count().clamp(2, 28);
            let out = TextEdit::multiline(&mut edit.text)
                .id(edit_id)
                .layouter(&mut code_layouter)
                .desired_width(code_w)
                .desired_rows(rows)
                .code_editor()
                .frame(Frame::NONE)
                .show(ui);
            apply_cursor_request(ui.ctx(), edit_id, &edit.text, &mut edit.cursor_req, &out.response);
            if out.response.changed() && matches!(outcome, InlineEditOutcome::None) {
                outcome = InlineEditOutcome::Changed;
            }
        });
    });
    if had_cursor_req {
        ui.scroll_to_rect(frame_resp.response.rect.expand(24.0), None);
    }
    ui.add_space(10.0);
    (frame_resp.response.rect, outcome)
}

fn show_math_live_editor(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    let edit_id = ui.make_persistent_id(("md_live_math_edit", edit.pane_id, edit.doc_id, edit.start_line));
    let had_cursor_req = edit.cursor_req.is_some();
    let mut outcome = InlineEditOutcome::None;
    if ui.ctx().memory(|m| m.has_focus(edit_id)) && ui.ctx().input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) {
        outcome = InlineEditOutcome::ExitBlockBelow;
    }
    let box_w = content_w.max(180.0);
    let card = Frame::NONE
        .fill(palette.gutter_bg)
        .stroke(Stroke::new(1.0, palette.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::symmetric(14, 10));
    let frame_resp = card.show(ui, |ui| {
        ui.set_min_width((box_w - 28.0).max(140.0));
        ui.horizontal(|ui| {
            ui.label(RichText::new("$$").font(FontId::monospace(11.5)).color(palette.accent_text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(tr("Ctrl+Enter to exit")).size(11.0).color(palette.gutter_text));
            });
        });
        ui.add_space(4.0);
        let rows = edit.text.split('\n').count().clamp(1, 10);
        let out = TextEdit::multiline(&mut edit.text)
            .id(edit_id)
            .font(FontId::monospace((base_font_size - 1.0).max(11.0)))
            .desired_width((box_w - 28.0).max(140.0))
            .desired_rows(rows)
            .frame(Frame::NONE)
            .hint_text(RichText::new("E = mc^2").color(palette.gutter_text))
            .show(ui);
        apply_cursor_request(ui.ctx(), edit_id, &edit.text, &mut edit.cursor_req, &out.response);
        if out.response.changed() && matches!(outcome, InlineEditOutcome::None) {
            outcome = InlineEditOutcome::Changed;
        }
        if !edit.text.trim().is_empty() {
            ui.add_space(8.0);
            let r = ui.available_rect_before_wrap();
            ui.painter().line_segment([Pos2::new(r.min.x, r.min.y), Pos2::new(r.max.x, r.min.y)], Stroke::new(1.0, palette.card_divider));
            ui.add_space(8.0);
            let pretty = beautify_math(&edit.text);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(pretty).font(md_italic_font(ui.ctx(), (base_font_size + 2.0).max(15.0))).color(palette.text_normal));
            });
        }
    });
    if had_cursor_req {
        ui.scroll_to_rect(frame_resp.response.rect.expand(24.0), None);
    }
    ui.add_space(10.0);
    (frame_resp.response.rect, outcome)
}

fn show_table_live_editor(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    let mut outcome = InlineEditOutcome::None;
    let table_w = content_w.max(220.0);

    let LiveBlockMode::Table { headers, alignments, rows, focused_cell } = &mut edit.mode else {
        return (Rect::NOTHING, InlineEditOutcome::None);
    };

    if ui.ctx().input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) {
        outcome = InlineEditOutcome::ExitBlockBelow;
    }

    let card = Frame::NONE
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::symmetric(8, 8));
    let frame_resp = card.show(ui, |ui| {
        ui.set_min_width((table_w - 16.0).max(200.0));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if paint_mini_table_action(ui, tr("+ Row"), palette) {
                rows.push(vec![String::new(); headers.len().max(1)]);
                outcome = InlineEditOutcome::Changed;
            }
            if paint_mini_table_action(ui, tr("+ Column"), palette) {
                headers.push(format!("Col {}", headers.len() + 1));
                alignments.push(TableAlign::Left);
                for row in rows.iter_mut() {
                    row.push(String::new());
                }
                outcome = InlineEditOutcome::Changed;
            }
            if rows.len() > 1 && paint_mini_table_action(ui, tr("- Row"), palette) {
                rows.pop();
                outcome = InlineEditOutcome::Changed;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(tr("Ctrl+Enter to exit")).size(11.0).color(palette.gutter_text));
            });
        });
        ui.add_space(6.0);

        let cols = headers.len().max(1);
        let cell_w = ((table_w - 24.0 - (cols.saturating_sub(1) as f32) * 6.0) / cols as f32).max(56.0);
        let cell_font = UiType::proportional((base_font_size - 1.0).max(11.5));

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (c_idx, h) in headers.iter_mut().enumerate() {
                let cid = ui.make_persistent_id(("md_live_tbl_h", edit.pane_id, edit.doc_id, edit.start_line, c_idx));
                let r = ui.add(TextEdit::singleline(h).id(cid).font(md_bold_font(ui.ctx(), cell_font.size)).desired_width(cell_w));
                if edit.cursor_req.is_some() && *focused_cell == (0, c_idx) {
                    r.request_focus();
                    edit.cursor_req = None;
                }
                if r.has_focus() {
                    *focused_cell = (0, c_idx);
                }
                if r.changed() {
                    outcome = InlineEditOutcome::Changed;
                }
            }
        });
        ui.add_space(4.0);

        for (r_idx, row) in rows.iter_mut().enumerate() {
            if row.len() < cols {
                row.resize(cols, String::new());
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (c_idx, cell) in row.iter_mut().take(cols).enumerate() {
                    let cid = ui.make_persistent_id(("md_live_tbl_c", edit.pane_id, edit.doc_id, edit.start_line, r_idx, c_idx));
                    let r = ui.add(TextEdit::singleline(cell).id(cid).font(cell_font.clone()).desired_width(cell_w));
                    if r.has_focus() {
                        *focused_cell = (r_idx + 1, c_idx);
                    }
                    if r.changed() {
                        outcome = InlineEditOutcome::Changed;
                    }
                }
            });
            ui.add_space(3.0);
        }
    });
    ui.add_space(12.0);
    (frame_resp.response.rect, outcome)
}

fn paint_mini_table_action(ui: &mut Ui, label: &str, palette: &EditorPalette) -> bool {
    let font = UiType::proportional(11.5);
    let tw = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), palette.text_normal).size().x);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new((tw + 14.0).round(), 22.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() { palette.control_hover_fill } else { palette.control_fill };
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, fill, Stroke::new(1.0, palette.control_border));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font, palette.text_normal);
    resp.clicked()
}

fn read_text_edit_selection(ctx: &egui::Context, id: Id, text: &str) -> (usize, (usize, usize)) {
    let len = text.chars().count();
    if let Some(state) = TextEdit::load_state(ctx, id)
        && let Some(cr) = state.cursor.char_range()
    {
        let p = usize::from(cr.primary.index).min(len);
        let s = usize::from(cr.secondary.index).min(len);
        return (p, (p.min(s), p.max(s)));
    }
    (len, (len, len))
}

fn apply_cursor_request(ctx: &egui::Context, id: Id, text: &str, req: &mut Option<LiveCursorPos>, resp: &egui::Response) {
    let Some(pos) = req.take() else {
        return;
    };
    resp.request_focus();
    let len = text.chars().count();
    let idx = match pos {
        LiveCursorPos::Start => 0,
        LiveCursorPos::End => len,
        LiveCursorPos::Exact(i) => i.min(len),
    };
    if let Some(mut state) = TextEdit::load_state(ctx, id) {
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(idx))));
        state.store(ctx, id);
    }
}

pub(super) fn detect_heading_level(text: &str) -> Option<u8> {
    if text.contains('\n') {
        return None;
    }
    let hashes = text.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && text.as_bytes().get(hashes) == Some(&b' ') { u8::try_from(hashes).ok() } else { None }
}

fn detect_list_line_prefix(line: &str) -> Option<&str> {
    let indent_len = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let rest = &line[indent_len..];
    for pfx in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ "] {
        if rest.starts_with(pfx) {
            return Some(&line[..indent_len + pfx.len()]);
        }
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && rest[digits..].starts_with(". ") {
        return Some(&line[..indent_len + digits + 2]);
    }
    None
}

/// Computes the next line's list continuation prefix, or `Some("")` when the current line is an empty
/// list item (signalling Typora-style list exit), or `None` when not a list line.
pub(super) fn next_list_continuation(line: &str) -> Option<String> {
    let prefix = detect_list_line_prefix(line)?;
    let content = &line[prefix.len()..];
    if content.trim().is_empty() {
        return Some(String::new());
    }
    let indent_len = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let indent = &line[..indent_len];
    let marker = &prefix[indent_len..];
    if marker.starts_with("- [") {
        Some(format!("{indent}- [ ] "))
    } else if let Some(num_str) = marker.strip_suffix(". ")
        && let Ok(n) = num_str.parse::<usize>()
    {
        Some(format!("{indent}{}. ", n.saturating_add(1)))
    } else {
        Some(prefix.to_owned())
    }
}

/// Strips a leading Markdown block syntax prefix (`# `..`###### `, `> `, `- [ ] `, `- `, `* `, `1. `)
/// for Typora-style `Backspace` at column 0.
pub(super) fn strip_leading_block_prefix(text: &str) -> Option<String> {
    if let Some(lvl) = detect_heading_level(text) {
        return Some(text[usize::from(lvl) + 1..].to_owned());
    }
    if let Some(rest) = text.strip_prefix("> ") {
        return Some(rest.to_owned());
    }
    if let Some(pfx) = detect_list_line_prefix(text) {
        return Some(text[pfx.len()..].to_owned());
    }
    None
}

fn line_containing_char(text: &str, char_idx: usize) -> (&str, usize) {
    let byte_idx = char_to_byte(text, char_idx);
    let line_start_byte = text[..byte_idx].rfind('\n').map_or(0, |i| i + 1);
    let line_end_byte = text[byte_idx..].find('\n').map_or(text.len(), |off| byte_idx + off);
    let line_start_char = text[..line_start_byte].chars().count();
    (&text[line_start_byte..line_end_byte], line_start_char)
}

fn remove_line_at(text: &str, line_start_char: usize) -> String {
    let start_byte = char_to_byte(text, line_start_char);
    let end_byte = text[start_byte..].find('\n').map_or(text.len(), |off| start_byte + off);
    let before = if start_byte > 0 && text.as_bytes().get(start_byte - 1) == Some(&b'\n') { &text[..start_byte - 1] } else { &text[..start_byte] };
    let after = if end_byte < text.len() && before.is_empty() { &text[end_byte + 1..] } else { &text[end_byte..] };
    format!("{before}{after}")
}

fn indent_line_at(text: &mut String, line_start_char: usize, pad: &str) {
    let byte_idx = char_to_byte(text, line_start_char);
    text.insert_str(byte_idx, pad);
}

fn outdent_line_at(text: &mut String, line_start_char: usize) -> bool {
    let byte_idx = char_to_byte(text, line_start_char);
    if text[byte_idx..].starts_with("  ") {
        text.drain(byte_idx..byte_idx + 2);
        true
    } else if text[byte_idx..].starts_with('\t') || text[byte_idx..].starts_with(' ') {
        text.drain(byte_idx..byte_idx + 1);
        true
    } else {
        false
    }
}

fn insert_at_char(text: &mut String, char_idx: usize, s: &str) {
    let byte_idx = char_to_byte(text, char_idx);
    text.insert_str(byte_idx, s);
}

fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices().nth(char_idx).map_or(text.len(), |(b, _)| b)
}

pub(super) fn char_slice(text: &str, start_char: usize, end_char: usize) -> &str {
    let s = char_to_byte(text, start_char);
    let e = char_to_byte(text, end_char.max(start_char));
    &text[s..e]
}

pub(super) fn clamped_char_range(text: &str, range: (usize, usize)) -> (usize, usize) {
    let len = text.chars().count();
    let a = range.0.min(len);
    let b = range.1.min(len);
    (a.min(b), a.max(b))
}

pub(super) fn extract_line_range_text(doc: &Document, start_line: usize, end_line: usize) -> String {
    let total = doc.buffer.len_lines();
    let end = end_line.min(total.saturating_sub(1));
    let mut lines = Vec::new();
    for line in start_line..=end {
        if let Some(s) = doc.buffer.line_without_eol(line) {
            lines.push(s);
        }
    }
    lines.join("\n")
}
