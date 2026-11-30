//! Pure-Rust Markdown Live Split Preview rendered with ArtCraft `EditorPalette` tokens.
//!
//! Supports headings (`H1`–`H6`), paragraphs with inline `**bold**`, `*italic*`, `` `code` ``,
//! `~~strikethrough~~`, `[links](url)`, fenced code blocks, blockquotes, bullet/numbered/task
//! lists, GFM pipe tables, and horizontal rules without external parsing crates.

use egui::text::LayoutJob;
use egui::{Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, TextFormat, Ui, Vec2};
use textcraft_engine::DocumentId;

use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// Persistent UI state for the live Markdown side preview pane.
#[derive(Default)]
pub struct MarkdownPreviewState {
    /// Whether the split preview pane is currently visible.
    pub open: bool,
    /// Cached parsed blocks keyed by `(doc_id, revision)` so steady frames avoid re-parsing.
    cached_key: Option<(DocumentId, u64)>,
    blocks: Vec<MdBlock>,
}

/// Event emitted by the Markdown preview pane header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownPreviewEvent {
    /// Close the preview pane.
    Close,
}

/// Parsed top-level Markdown block element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    CodeBlock { lang: String, code: String },
    Quote(Vec<String>),
    ListItem { ordered_prefix: Option<String>, checked: Option<bool>, indent: u8, text: String },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    Rule,
}

const MAX_PREVIEW_CHARS: usize = 256_000;

/// Parses Markdown source text into renderable [`MdBlock`] items.
#[must_use]
pub fn parse_markdown_blocks(input: &str) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = input.lines().collect();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if let Some((fence_char, fence_len, lang)) = parse_fence_open(trimmed) {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                let cur = lines[i].trim_start();
                if cur.bytes().take_while(|&b| b == fence_char).count() >= fence_len && cur.trim().bytes().all(|b| b == fence_char) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock { lang, code: code_lines.join("\n") });
            continue;
        }
        if is_horizontal_rule(trimmed) {
            blocks.push(MdBlock::Rule);
            i += 1;
            continue;
        }
        if let Some((level, text)) = parse_heading(trimmed) {
            blocks.push(MdBlock::Heading { level, text });
            i += 1;
            continue;
        }
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let stripped = lines[i].trim_start().strip_prefix('>').unwrap_or("").trim_start();
                quote_lines.push(stripped.to_owned());
                i += 1;
            }
            blocks.push(MdBlock::Quote(quote_lines));
            continue;
        }
        if i + 1 < lines.len() && looks_like_table_row(trimmed) && is_table_separator(lines[i + 1].trim()) {
            let headers = split_table_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && looks_like_table_row(lines[i].trim()) {
                rows.push(split_table_row(lines[i].trim()));
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }
        if let Some(item) = parse_list_item(line) {
            blocks.push(item);
            i += 1;
            continue;
        }

        let mut para = Vec::new();
        while i < lines.len() {
            let cur = lines[i];
            let ct = cur.trim();
            if ct.is_empty()
                || parse_fence_open(ct).is_some()
                || parse_heading(ct).is_some()
                || is_horizontal_rule(ct)
                || ct.starts_with('>')
                || parse_list_item(cur).is_some()
            {
                break;
            }
            if i + 1 < lines.len() && looks_like_table_row(ct) && is_table_separator(lines[i + 1].trim()) {
                break;
            }
            para.push(ct);
            i += 1;
        }
        if !para.is_empty() {
            blocks.push(MdBlock::Paragraph(para.join(" ")));
        }
    }
    blocks
}

fn parse_fence_open(trimmed: &str) -> Option<(u8, usize, String)> {
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == first).count();
    if count < 3 {
        return None;
    }
    let lang = trimmed[count..].split_whitespace().next().unwrap_or("").to_owned();
    Some((first, count, lang))
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let bytes: Vec<u8> = trimmed.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    bytes.len() >= 3 && (bytes.iter().all(|&b| b == b'-') || bytes.iter().all(|&b| b == b'*') || bytes.iter().all(|&b| b == b'_'))
}

fn parse_heading(trimmed: &str) -> Option<(u8, String)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim().to_owned();
    if text.is_empty() { None } else { Some((hashes as u8, text)) }
}

fn looks_like_table_row(trimmed: &str) -> bool {
    trimmed.contains('|') && trimmed.len() >= 3
}

fn is_table_separator(trimmed: &str) -> bool {
    if !trimmed.contains('|') || !trimmed.contains('-') {
        return false;
    }
    trimmed.bytes().all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t'))
}

fn split_table_row(trimmed: &str) -> Vec<String> {
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner.split('|').map(|c| c.trim().to_owned()).collect()
}

fn parse_list_item(line: &str) -> Option<MdBlock> {
    let leading_spaces: usize = line.chars().take_while(|&c| c == ' ' || c == '\t').map(|c| if c == '\t' { 2 } else { 1 }).sum();
    let trimmed = line.trim_start();
    let indent = ((leading_spaces / 2) as u8).min(4);

    if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")).or_else(|| trimmed.strip_prefix("+ ")) {
        let (checked, text) = if let Some(t) = rest.strip_prefix("[x] ").or_else(|| rest.strip_prefix("[X] ")) {
            (Some(true), t)
        } else if let Some(t) = rest.strip_prefix("[ ] ") {
            (Some(false), t)
        } else {
            (None, rest)
        };
        return Some(MdBlock::ListItem { ordered_prefix: None, checked, indent, text: text.trim().to_owned() });
    }

    let digit_len = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len > 0 {
        let after_digits = &trimmed[digit_len..];
        if let Some(rest) = after_digits.strip_prefix(". ").or_else(|| after_digits.strip_prefix(") ")) {
            return Some(MdBlock::ListItem {
                ordered_prefix: Some(format!("{}.", &trimmed[..digit_len])),
                checked: None,
                indent,
                text: rest.trim().to_owned(),
            });
        }
    }
    None
}

/// Renders the live Markdown preview panel for `doc_id` / `revision` / `source_text`.
pub fn show_markdown_preview(
    ui: &mut Ui,
    state: &mut MarkdownPreviewState,
    doc_id: DocumentId,
    revision: u64,
    source_text: &str,
    palette: &EditorPalette,
) -> Option<MarkdownPreviewEvent> {
    if state.cached_key != Some((doc_id, revision)) {
        let capped = if source_text.len() > MAX_PREVIEW_CHARS {
            let mut end = MAX_PREVIEW_CHARS;
            while end > 0 && !source_text.is_char_boundary(end) {
                end -= 1;
            }
            &source_text[..end]
        } else {
            source_text
        };
        state.blocks = parse_markdown_blocks(capped);
        state.cached_key = Some((doc_id, revision));
    }

    let mut event = None;
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, palette.editor_bg);

    // Compact header bar matching ArtCraft surface rhythm.
    let header_h = 30.0;
    let (header_rect, _) = ui.allocate_exact_size(Vec2::new(rect.width(), header_h), Sense::hover());
    ui.painter().rect_filled(header_rect, 0.0, palette.chrome_bg);
    ui.painter().line_segment(
        [egui::pos2(header_rect.min.x, header_rect.max.y), egui::pos2(header_rect.max.x, header_rect.max.y)],
        Stroke::new(1.0, palette.gutter_divider),
    );

    let inner_header = header_rect.shrink2(Vec2::new(10.0, 3.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner_header), |ui| {
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new(tr("Markdown Preview")).size(12.0).strong().color(palette.text_normal));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close_resp = ui.add(
                    egui::Button::new(RichText::new("×").size(14.0).color(palette.text_muted))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(22.0, 22.0)),
                );
                if close_resp.clicked() {
                    event = Some(MarkdownPreviewEvent::Close);
                }
            });
        });
    });

    let preview_inner_w = (rect.width() - 44.0).clamp(160.0, 740.0);
    ScrollArea::vertical().id_salt(("textcraft_md_preview", doc_id)).auto_shrink([false, false]).show(ui, |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        Frame::NONE.inner_margin(Margin::symmetric(18, 14)).show(ui, |ui| {
            ui.set_max_width(preview_inner_w);
            if state.blocks.is_empty() {
                ui.label(RichText::new(tr("Nothing to preview yet.")).size(13.0).color(palette.text_muted));
                return;
            }
            for block in &state.blocks {
                render_block(ui, block, preview_inner_w, palette);
            }
        });
    });

    event
}

fn render_block(ui: &mut Ui, block: &MdBlock, content_w: f32, palette: &EditorPalette) {
    match block {
        MdBlock::Heading { level, text } => {
            let size = match level {
                1 => 22.0,
                2 => 18.0,
                3 => 15.5,
                4 => 14.0,
                _ => 13.0,
            };
            ui.add_space(if *level <= 2 { 10.0 } else { 6.0 });
            let job = build_inline_job(text, size, palette.text_normal, content_w, palette);
            ui.add(egui::Label::new(job).wrap());
            if *level <= 2 {
                let r = ui.available_rect_before_wrap();
                ui.painter().line_segment(
                    [egui::pos2(r.min.x, r.min.y + 3.0), egui::pos2(r.min.x + content_w, r.min.y + 3.0)],
                    Stroke::new(1.0, palette.gutter_divider),
                );
                ui.add_space(6.0);
            } else {
                ui.add_space(3.0);
            }
        }
        MdBlock::Paragraph(text) => {
            let job = build_inline_job(text, 13.5, palette.text_normal, content_w, palette);
            ui.add(egui::Label::new(job).wrap());
            ui.add_space(8.0);
        }
        MdBlock::CodeBlock { lang, code } => {
            let frame = Frame::NONE
                .fill(palette.gutter_bg)
                .stroke(Stroke::new(1.0, palette.card_border))
                .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
                .inner_margin(Margin::symmetric(12, 8));
            frame.show(ui, |ui| {
                let box_w = (content_w - 26.0).max(120.0);
                ui.set_min_width(box_w);
                ui.set_max_width(box_w);
                if !lang.is_empty() {
                    ui.label(RichText::new(lang).size(10.5).color(palette.text_muted));
                    ui.add_space(2.0);
                }
                ui.add(egui::Label::new(RichText::new(code).font(FontId::monospace(12.0)).color(palette.text_normal)).wrap());
            });
            ui.add_space(8.0);
        }
        MdBlock::Quote(lines) => {
            let text = lines.join("\n");
            let frame = Frame::NONE.fill(palette.accent_soft).corner_radius(CornerRadius::same(UiRadius::CONTROL as u8)).inner_margin(Margin {
                left: 12,
                right: 10,
                top: 6,
                bottom: 6,
            });
            let box_w = (content_w - 22.0).max(120.0);
            let resp = frame.show(ui, |ui| {
                ui.set_min_width(box_w);
                ui.set_max_width(box_w);
                let job = build_inline_job(&text, 13.0, palette.text_muted, box_w, palette);
                ui.add(egui::Label::new(job).wrap());
            });
            let bar = egui::Rect::from_min_size(resp.response.rect.min, Vec2::new(3.0, resp.response.rect.height()));
            ui.painter().rect_filled(bar, 1.5, palette.accent_solid);
            ui.add_space(8.0);
        }
        MdBlock::ListItem { ordered_prefix, checked, indent, text } => {
            let indent_px = f32::from(*indent) * 16.0;
            ui.horizontal_top(|ui| {
                ui.add_space(indent_px);
                let marker_w = if let Some(is_checked) = checked {
                    let glyph = if *is_checked { "[x]" } else { "[ ]" };
                    let color = if *is_checked { palette.accent_text } else { palette.text_muted };
                    ui.label(RichText::new(glyph).font(FontId::monospace(12.0)).color(color));
                    28.0
                } else if let Some(prefix) = ordered_prefix {
                    ui.label(RichText::new(prefix).size(13.0).color(palette.text_muted));
                    24.0
                } else {
                    ui.label(RichText::new("•").size(13.5).color(palette.accent_text));
                    14.0
                };
                let item_w = (content_w - indent_px - marker_w - 10.0).max(100.0);
                let job = build_inline_job(text, 13.5, palette.text_normal, item_w, palette);
                ui.add(egui::Label::new(job).wrap());
            });
            ui.add_space(3.0);
        }
        MdBlock::Table { headers, rows } => {
            let cols = headers.len().max(1);
            let col_w = ((content_w - 24.0) / cols as f32).max(60.0);
            let table_frame = Frame::NONE
                .fill(palette.card_bg)
                .stroke(Stroke::new(1.0, palette.card_border))
                .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
                .inner_margin(Margin::symmetric(8, 6));
            table_frame.show(ui, |ui| {
                ui.set_max_width((content_w - 16.0).max(120.0));
                egui::Grid::new(ui.next_auto_id()).num_columns(cols).spacing([12.0, 6.0]).striped(true).show(ui, |ui| {
                    for h in headers {
                        ui.label(RichText::new(h).size(12.5).strong().color(palette.text_normal));
                    }
                    ui.end_row();
                    for row in rows {
                        for col_idx in 0..cols {
                            let cell = row.get(col_idx).map_or("", String::as_str);
                            let job = build_inline_job(cell, 12.5, palette.text_normal, col_w, palette);
                            ui.add(egui::Label::new(job).wrap());
                        }
                        ui.end_row();
                    }
                });
            });
            ui.add_space(8.0);
        }
        MdBlock::Rule => {
            ui.add_space(6.0);
            let r = ui.available_rect_before_wrap();
            let line_rect = egui::Rect::from_min_size(r.min, Vec2::new(content_w, 1.0));
            paint_smooth_rounded_rect(ui.painter(), line_rect, 0.0, palette.gutter_divider, Stroke::NONE);
            ui.add_space(8.0);
        }
    }
}

fn build_inline_job(text: &str, font_size: f32, base_color: Color32, max_width: f32, palette: &EditorPalette) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = max_width.max(80.0);
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    let base_fmt = |color: Color32, mono: bool, underline: bool, strike: bool, bg: Color32| {
        let mut fmt = TextFormat::simple(if mono { FontId::monospace((font_size - 1.0).max(11.0)) } else { UiType::proportional(font_size) }, color);
        if underline {
            fmt.underline = Stroke::new(1.0, color);
        }
        if strike {
            fmt.strikethrough = Stroke::new(1.0, color);
        }
        if bg != Color32::TRANSPARENT {
            fmt.background = bg;
        }
        fmt
    };
    let flush = |job: &mut LayoutJob, start: usize, end: usize| {
        if end > start {
            job.append(&text[start..end], 0.0, base_fmt(base_color, false, false, false, Color32::TRANSPARENT));
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'`'
            && let Some(rel_end) = text[i + 1..].find('`')
        {
            flush(&mut job, plain_start, i);
            let inner = &text[i + 1..i + 1 + rel_end];
            job.append(inner, 0.0, base_fmt(palette.accent_text, true, false, false, palette.accent_soft));
            i = i + 2 + rel_end;
            plain_start = i;
            continue;
        }
        if text[i..].starts_with("**")
            && let Some(rel_end) = text[i + 2..].find("**")
        {
            flush(&mut job, plain_start, i);
            let inner = &text[i + 2..i + 2 + rel_end];
            job.append(inner, 0.0, base_fmt(palette.text_normal, false, false, false, Color32::TRANSPARENT));
            i = i + 4 + rel_end;
            plain_start = i;
            continue;
        }
        if text[i..].starts_with("~~")
            && let Some(rel_end) = text[i + 2..].find("~~")
        {
            flush(&mut job, plain_start, i);
            let inner = &text[i + 2..i + 2 + rel_end];
            job.append(inner, 0.0, base_fmt(palette.text_muted, false, false, true, Color32::TRANSPARENT));
            i = i + 4 + rel_end;
            plain_start = i;
            continue;
        }
        if bytes[i] == b'['
            && let Some(close_bracket) = text[i + 1..].find("](")
        {
            let url_start = i + 1 + close_bracket + 2;
            if let Some(close_paren) = text[url_start..].find(')') {
                flush(&mut job, plain_start, i);
                let label = &text[i + 1..i + 1 + close_bracket];
                job.append(label, 0.0, base_fmt(palette.accent_text, false, true, false, Color32::TRANSPARENT));
                i = url_start + close_paren + 1;
                plain_start = i;
                continue;
            }
        }
        let step = text[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
    }
    flush(&mut job, plain_start, text.len());
    job
}

#[cfg(test)]
mod tests {
    use super::{MdBlock, parse_markdown_blocks};

    #[test]
    fn parses_headings_code_tables_and_task_lists() {
        let md = "# Hello\n\nParagraph with `code` and **bold**.\n\n- [x] Done\n- [ ] Todo\n\n| Col A | Col B |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n";
        let blocks = parse_markdown_blocks(md);
        assert!(matches!(&blocks[0], MdBlock::Heading { level: 1, text } if text == "Hello"));
        assert!(matches!(&blocks[1], MdBlock::Paragraph(_)));
        assert!(matches!(&blocks[2], MdBlock::ListItem { checked: Some(true), .. }));
        assert!(matches!(&blocks[3], MdBlock::ListItem { checked: Some(false), .. }));
        assert!(matches!(&blocks[4], MdBlock::Table { headers, rows } if headers.len() == 2 && rows.len() == 1));
        assert!(matches!(&blocks[5], MdBlock::CodeBlock { lang, .. } if lang == "rust"));
    }
}
