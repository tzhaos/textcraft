//! Typora-grade caret-aware inline Markdown & live syntax-highlighted code layouters
//! for [`egui::TextEdit`] in Live WYSIWYG mode.
//!
//! Core invariant: every [`LayoutJob`] produced here preserves the exact bytes of `text`
//! (`job.text == text`) so cursor positioning, IME preedit (CJK), selection, and undo/redo
//! stay 100% lossless while syntax markers (`**`, `*`, `` ` ``, `~~`, `==`, `[`, `](url)`,
//! `# `, `> `) collapse visually whenever the caret is outside that specific token and softly
//! reveal in muted ghost ink the instant the caret touches or enters it.

use egui::text::LayoutJob;
use egui::{Color32, Context, FontId, Stroke, TextFormat};
use textcraft_syntax::LineHighlighter;

use crate::fonts::{md_bold_font, md_italic_font};
use crate::palette::EditorPalette;
use crate::storage::MarkdownStylePreset;
use crate::ui_kit::UiType;

/// Parameters controlling Typora-style caret-aware inline Markdown layout.
pub(super) struct TyporaLayoutSpec<'a> {
    pub(super) ctx: &'a Context,
    pub(super) base_font_size: f32,
    pub(super) wrap_width: f32,
    pub(super) sel_bytes: (usize, usize),
    pub(super) style: MarkdownStylePreset,
    pub(super) palette: &'a EditorPalette,
}

/// Builds a rich Typora-style [`LayoutJob`] where headings, bold, italic, bold-italic,
/// highlight, inline code, strikethrough, inline math, and links render live while typing,
/// and Markdown syntax delimiters fold cleanly whenever the caret is outside that token.
pub(super) fn build_typora_inline_layout_job(text: &str, spec: &TyporaLayoutSpec<'_>) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = spec.wrap_width.max(40.0);
    if text.is_empty() {
        return job;
    }

    let base_sz = spec.base_font_size.max(10.0);
    let mut line_offset = 0usize;
    let total_lines = text.split('\n').count();
    for (idx, line) in text.split('\n').enumerate() {
        layout_markdown_line(&mut job, line, line_offset, base_sz, spec);
        line_offset += line.len();
        if idx + 1 < total_lines {
            job.append("\n", 0.0, TextFormat::simple(UiType::proportional(base_sz), spec.palette.text_normal));
            line_offset += 1;
        }
    }
    job
}

/// Builds a live `syntect`-highlighted [`LayoutJob`] for an active code block editor,
/// preserving exact trailing newlines so `TextEdit` cursor geometry never drifts.
pub(super) fn build_typora_code_layout_job(lang: &str, text: &str, wrap_width: f32, font_sz: f32, palette: &EditorPalette) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width.max(40.0);
    let font_id = FontId::monospace(font_sz.max(10.0));
    let mut hl = map_fence_lang(lang).map(LineHighlighter::new);

    let total_lines = text.split('\n').count();
    for (idx, line) in text.split('\n').enumerate() {
        if let Some(highlighter) = hl.as_mut() {
            let with_nl = format!("{line}\n");
            let spans = highlighter.highlight_line(&with_nl);
            let mut covered = 0usize;
            for span in &spans {
                let s = span.start.min(line.len());
                let e = span.end.min(line.len());
                if s > covered && line.is_char_boundary(covered) && line.is_char_boundary(s) {
                    job.append(&line[covered..s], 0.0, TextFormat::simple(font_id.clone(), palette.text_normal));
                }
                if s < e && line.is_char_boundary(s) && line.is_char_boundary(e) {
                    job.append(&line[s..e], 0.0, TextFormat::simple(font_id.clone(), palette.syntax_color(span.role)));
                    covered = e;
                }
            }
            if covered < line.len() && line.is_char_boundary(covered) {
                job.append(&line[covered..], 0.0, TextFormat::simple(font_id.clone(), palette.text_normal));
            }
        } else {
            job.append(line, 0.0, TextFormat::simple(font_id.clone(), palette.text_normal));
        }
        if idx + 1 < total_lines {
            job.append("\n", 0.0, TextFormat::simple(font_id.clone(), palette.text_normal));
        }
    }
    job
}

/// Maps a visible rendered character index (from `Galley::cursor_from_pos`) back to the exact
/// character offset in the raw Markdown block source, skipping folded syntax delimiters so
/// clicking anywhere in a multi-line paragraph drops the caret right on the clicked character.
pub(super) fn map_rendered_char_to_raw(raw: &str, target_visible_char: usize) -> usize {
    let mut raw_char = 0usize;
    let mut vis_char = 0usize;
    let bytes = raw.as_bytes();
    let len = raw.len();
    let mut i = 0usize;

    // Skip leading heading `# ` or quote `> ` prefix on line 0 when present.
    let hashes = bytes.iter().take_while(|&&b| b == b'#').count();
    if (1..=6).contains(&hashes) && bytes.get(hashes) == Some(&b' ') {
        raw_char += hashes + 1;
        i = hashes + 1;
    } else if raw.starts_with("> ") {
        raw_char += 2;
        i = 2;
    } else if let Some(pfx_len) = detect_list_prefix_bytes(raw) {
        raw_char += raw[..pfx_len].chars().count();
        i = pfx_len;
    }

    while i < len {
        // Skip matched Markdown syntax tokens while advancing visible char count only over inner content.
        if let Some((open_len, inner_end, close_len)) = match_inline_token_bounds(raw, i) {
            let open_chars = raw[i..i + open_len].chars().count();
            let inner = &raw[i + open_len..inner_end];
            let inner_chars = inner.chars().count();
            if vis_char + inner_chars >= target_visible_char {
                return raw_char + open_chars + target_visible_char.saturating_sub(vis_char);
            }
            vis_char += inner_chars;
            raw_char += open_chars + inner_chars + raw[inner_end..inner_end + close_len].chars().count();
            i = inner_end + close_len;
            continue;
        }
        if vis_char >= target_visible_char {
            return raw_char;
        }

        let step = raw[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
        raw_char += 1;
        vis_char += 1;
    }
    raw_char
}

/// Computes heading typography size matching `renderer::render_heading` pixel-for-pixel so
/// activating a heading in Live mode produces zero layout jump.
pub(super) fn heading_font_size(style: MarkdownStylePreset, level: u8, base_font_size: f32) -> f32 {
    let scale = (base_font_size / 14.0).clamp(0.7, 3.5);
    match (style, level) {
        (MarkdownStylePreset::GitHub, 1) => 28.0 * scale,
        (MarkdownStylePreset::GitHub, 2) => 21.0 * scale,
        (MarkdownStylePreset::GitHub, 3) => 17.5 * scale,
        (MarkdownStylePreset::Antigravity, 1) => 24.0 * scale,
        (MarkdownStylePreset::Antigravity, 2) => 19.0 * scale,
        (MarkdownStylePreset::Antigravity, 3) => 15.5 * scale,
        (MarkdownStylePreset::Antigravity, 4) => 14.5 * scale,
        (_, 1) => 25.0 * scale,
        (_, 2) => 19.5 * scale,
        (_, 3) => 16.5 * scale,
        (_, 4) => 14.8 * scale,
        _ => 13.8 * scale,
    }
}

fn layout_markdown_line(job: &mut LayoutJob, line: &str, line_offset: usize, base_sz: f32, spec: &TyporaLayoutSpec<'_>) {
    if line.is_empty() {
        return;
    }
    let bytes = line.as_bytes();

    // 1. Heading prefix (`# `..`###### `): fold hashes when caret sits in heading text.
    let hashes = bytes.iter().take_while(|&&b| b == b'#').count();
    if (1..=6).contains(&hashes) && bytes.get(hashes) == Some(&b' ') {
        let pfx_end = hashes + 1;
        let level = hashes as u8;
        let heading_sz = heading_font_size(spec.style, level, base_sz);
        let bold_heading = spec.style != MarkdownStylePreset::Antigravity || level <= 2;
        let heading_font = if bold_heading { md_bold_font(spec.ctx, heading_sz) } else { UiType::proportional(heading_sz) };
        let pfx_active = range_touches(spec.sel_bytes, line_offset, line_offset + pfx_end);
        append_marker(job, &line[..pfx_end], pfx_active, (heading_sz * 0.65).max(11.0), spec.palette);
        layout_inline_spans(job, &line[pfx_end..], line_offset + pfx_end, heading_sz, heading_font, spec);
        return;
    }

    // 2. Blockquote prefix (`> `): fold `> ` when caret sits inside quote content.
    let lead_ws = bytes.iter().take_while(|&&b| b == b' ' || b == b'\t').count();
    if bytes.get(lead_ws) == Some(&b'>') {
        let after_gt = if bytes.get(lead_ws + 1) == Some(&b' ') { lead_ws + 2 } else { lead_ws + 1 };
        let pfx_active = range_touches(spec.sel_bytes, line_offset, line_offset + after_gt);
        append_marker(job, &line[..after_gt], pfx_active, base_sz * 0.88, spec.palette);
        layout_inline_spans(job, &line[after_gt..], line_offset + after_gt, base_sz, UiType::proportional(base_sz), spec);
        return;
    }

    // 3. List / Task marker prefix: highlight marker cleanly in subtle accent ink.
    if let Some(pfx_len) = detect_list_prefix_bytes(line) {
        let pfx_fmt = TextFormat::simple(FontId::monospace((base_sz - 1.0).max(10.5)), spec.palette.accent_text);
        job.append(&line[..pfx_len], 0.0, pfx_fmt);
        layout_inline_spans(job, &line[pfx_len..], line_offset + pfx_len, base_sz, UiType::proportional(base_sz), spec);
        return;
    }

    layout_inline_spans(job, line, line_offset, base_sz, UiType::proportional(base_sz), spec);
}

enum InlineTokenKind {
    Code,
    BoldItalic,
    Bold,
    Italic,
    Strike,
    Highlight,
    Link,
    Math,
}

fn match_inline_token(text: &str, i: usize) -> Option<(InlineTokenKind, usize, usize, usize)> {
    let bytes = text.as_bytes();
    let len = text.len();
    let b = bytes[i];

    // Inline code: `` `code` ``
    if b == b'`'
        && let Some(rel) = text[i + 1..].find('`')
        && rel > 0
    {
        return Some((InlineTokenKind::Code, 1, i + 1 + rel, 1));
    }
    // Bold-italic: `***text***`
    if b == b'*'
        && i + 5 < len
        && bytes[i + 1] == b'*'
        && bytes[i + 2] == b'*'
        && let Some(rel) = text[i + 3..].find("***")
        && rel > 0
    {
        return Some((InlineTokenKind::BoldItalic, 3, i + 3 + rel, 3));
    }
    // Bold: `**text**` or `__text__`
    if i + 3 < len && ((b == b'*' && bytes[i + 1] == b'*') || (b == b'_' && bytes[i + 1] == b'_')) {
        let delim = &text[i..i + 2];
        if let Some(rel) = text[i + 2..].find(delim)
            && rel > 0
        {
            return Some((InlineTokenKind::Bold, 2, i + 2 + rel, 2));
        }
    }
    // Strikethrough: `~~text~~`
    if b == b'~'
        && i + 3 < len
        && bytes[i + 1] == b'~'
        && let Some(rel) = text[i + 2..].find("~~")
        && rel > 0
    {
        return Some((InlineTokenKind::Strike, 2, i + 2 + rel, 2));
    }
    // Highlight: `==text==`
    if b == b'='
        && i + 3 < len
        && bytes[i + 1] == b'='
        && let Some(rel) = text[i + 2..].find("==")
        && rel > 0
    {
        return Some((InlineTokenKind::Highlight, 2, i + 2 + rel, 2));
    }
    // Italic: `*text*` or `_text_` (avoid mid-word underscores)
    if (b == b'*' || (b == b'_' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())))
        && bytes.get(i + 1).is_some_and(|&n| n != b && n != b' ')
        && let Some(rel) = text[i + 1..].find(b as char)
        && rel > 0
        && bytes.get(i + rel) != Some(&b' ')
    {
        return Some((InlineTokenKind::Italic, 1, i + 1 + rel, 1));
    }
    // Link: `[label](url)`
    if b == b'['
        && let Some(close_br) = text[i + 1..].find("](")
        && close_br > 0
        && let url_start = i + 1 + close_br + 2
        && let Some(rel_paren) = text[url_start..].find(')')
    {
        let label_end = i + 1 + close_br;
        let close_len = (url_start + rel_paren + 1) - label_end;
        return Some((InlineTokenKind::Link, 1, label_end, close_len));
    }
    // Inline math: `$expr$`
    if b == b'$'
        && bytes.get(i + 1).is_some_and(|&n| n != b'$' && n != b' ')
        && let Some(rel) = text[i + 1..].find('$')
        && rel > 0
    {
        return Some((InlineTokenKind::Math, 1, i + 1 + rel, 1));
    }
    None
}

fn match_inline_token_bounds(text: &str, i: usize) -> Option<(usize, usize, usize)> {
    match_inline_token(text, i).map(|(_, open_len, inner_end, close_len)| (open_len, inner_end, close_len))
}

fn layout_inline_spans(job: &mut LayoutJob, text: &str, base_offset: usize, font_sz: f32, base_font: FontId, spec: &TyporaLayoutSpec<'_>) {
    let p = spec.palette;
    let len = text.len();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    let flush_plain = |job: &mut LayoutJob, start: usize, end: usize| {
        if start < end {
            job.append(&text[start..end], 0.0, TextFormat::simple(base_font.clone(), p.text_normal));
        }
    };

    while i < len {
        if let Some((kind, open_len, inner_end, close_len)) = match_inline_token(text, i) {
            flush_plain(job, plain_start, i);
            let tok_end = inner_end + close_len;
            let active = range_touches(spec.sel_bytes, base_offset + i, base_offset + tok_end);
            let ghost_sz = font_sz * 0.86;
            append_marker(job, &text[i..i + open_len], active, ghost_sz, p);
            let inner = &text[i + open_len..inner_end];
            append_styled_inner(job, kind, inner, font_sz, &base_font, spec);
            append_marker(job, &text[inner_end..tok_end], active, ghost_sz, p);
            i = tok_end;
            plain_start = i;
            continue;
        }
        let step = text[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
    }

    flush_plain(job, plain_start, len);
}

fn append_styled_inner(job: &mut LayoutJob, kind: InlineTokenKind, inner: &str, font_sz: f32, base_font: &FontId, spec: &TyporaLayoutSpec<'_>) {
    let p = spec.palette;
    match kind {
        InlineTokenKind::Code => {
            let (fg, bg) =
                if spec.style == MarkdownStylePreset::MinimalProse { (p.accent_text, p.accent_soft) } else { (p.text_normal, p.gutter_bg) };
            let mut fmt = TextFormat::simple(FontId::monospace((font_sz - 1.5).max(11.0)), fg);
            fmt.background = bg;
            job.append(inner, 0.0, fmt);
        }
        InlineTokenKind::Bold | InlineTokenKind::BoldItalic => {
            job.append(inner, 0.0, TextFormat::simple(md_bold_font(spec.ctx, font_sz), p.text_normal));
        }
        InlineTokenKind::Italic => {
            job.append(inner, 0.0, TextFormat::simple(md_italic_font(spec.ctx, font_sz), p.text_normal));
        }
        InlineTokenKind::Strike => {
            let mut fmt = TextFormat::simple(base_font.clone(), p.text_muted);
            fmt.strikethrough = Stroke::new(1.0, p.text_muted);
            job.append(inner, 0.0, fmt);
        }
        InlineTokenKind::Highlight => {
            let mut fmt = TextFormat::simple(base_font.clone(), p.text_normal);
            fmt.background = p.warn_bg;
            job.append(inner, 0.0, fmt);
        }
        InlineTokenKind::Link => {
            let color = match spec.style {
                MarkdownStylePreset::GitHub => {
                    if p.is_dark {
                        Color32::from_rgb(68, 147, 248)
                    } else {
                        Color32::from_rgb(9, 105, 218)
                    }
                }
                MarkdownStylePreset::Antigravity | MarkdownStylePreset::MinimalProse => p.accent_text,
            };
            let mut fmt = TextFormat::simple(base_font.clone(), color);
            if spec.style != MarkdownStylePreset::Antigravity {
                fmt.underline = Stroke::new(1.0, color);
            }
            job.append(inner, 0.0, fmt);
        }
        InlineTokenKind::Math => {
            let mut fmt = TextFormat::simple(md_italic_font(spec.ctx, font_sz + 0.5), p.text_normal);
            if spec.style == MarkdownStylePreset::GitHub {
                fmt.background = p.gutter_bg;
            }
            job.append(inner, 0.0, fmt);
        }
    }
}

fn append_marker(job: &mut LayoutJob, marker: &str, active: bool, ghost_sz: f32, palette: &EditorPalette) {
    if marker.is_empty() {
        return;
    }
    if active {
        job.append(marker, 0.0, TextFormat::simple(FontId::monospace(ghost_sz.max(10.0)), palette.gutter_text));
    } else {
        // Visually collapsed syntax marker while keeping exact byte positions for egui::TextEdit.
        job.append(marker, 0.0, TextFormat::simple(FontId::proportional(0.01), Color32::TRANSPARENT));
    }
}

fn range_touches(sel: (usize, usize), tok_start: usize, tok_end: usize) -> bool {
    let (a, b) = if sel.0 <= sel.1 { sel } else { (sel.1, sel.0) };
    a <= tok_end && b >= tok_start
}

fn detect_list_prefix_bytes(line: &str) -> Option<usize> {
    let indent = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let rest = &line[indent..];
    for pfx in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ "] {
        if rest.starts_with(pfx) {
            return Some(indent + pfx.len());
        }
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && rest[digits..].starts_with(". ") {
        return Some(indent + digits + 2);
    }
    None
}

fn map_fence_lang(lang: &str) -> Option<&'static str> {
    match lang.trim().to_ascii_lowercase().as_str() {
        "rs" | "rust" => Some("Rust"),
        "py" | "python" => Some("Python"),
        "js" | "javascript" => Some("JavaScript"),
        "ts" | "typescript" => Some("TypeScript"),
        "json" => Some("JSON"),
        "toml" => Some("TOML"),
        "yaml" | "yml" => Some("YAML"),
        "html" | "htm" => Some("HTML"),
        "css" => Some("CSS"),
        "xml" | "svg" => Some("XML"),
        "sh" | "bash" | "zsh" | "shell" => Some("Bourne Again Shell (bash)"),
        "ps1" | "pwsh" | "powershell" => Some("PowerShell"),
        "sql" => Some("SQL"),
        "c" | "h" => Some("C"),
        "cpp" | "cc" | "cxx" | "hpp" => Some("C++"),
        "go" => Some("Go"),
        "java" => Some("Java"),
        "md" | "markdown" => Some("Markdown"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use craft_ui::runtime::env::RootEnv;
    use egui::{Color32, Context};

    use crate::palette::EditorPalette;
    use crate::storage::MarkdownStylePreset;

    use super::{TyporaLayoutSpec, build_typora_code_layout_job, build_typora_inline_layout_job, map_rendered_char_to_raw};

    #[test]
    fn typora_inline_layouter_preserves_exact_bytes_and_folds_inactive_markers() {
        let ctx = Context::default();
        let palette = EditorPalette::resolve_from_env(&RootEnv::default(), &ctx);
        let sample = "## 标题 **加粗** 与 `code` 以及 [链接](https://example.com) ~~删除~~\n- 列表项 *斜体*";

        // Caret parked at byte 0 (inside `## ` heading prefix): heading markers visible, `**` folded.
        let job_start = build_typora_inline_layout_job(
            sample,
            &TyporaLayoutSpec {
                ctx: &ctx,
                base_font_size: 14.0,
                wrap_width: 680.0,
                sel_bytes: (0, 0),
                style: MarkdownStylePreset::Antigravity,
                palette: &palette,
            },
        );
        assert_eq!(job_start.text, sample);
        let transparent_count = job_start.sections.iter().filter(|s| s.format.color == Color32::TRANSPARENT).count();
        assert!(transparent_count >= 6, "inactive bold/code/link/strike/italic delimiters should fold");

        // Move caret inside `**加粗**`: those two `**` markers reveal in ghost ink while others stay folded.
        let bold_pos = sample.find("加粗").unwrap_or(0);
        let job_bold = build_typora_inline_layout_job(
            sample,
            &TyporaLayoutSpec {
                ctx: &ctx,
                base_font_size: 14.0,
                wrap_width: 680.0,
                sel_bytes: (bold_pos, bold_pos),
                style: MarkdownStylePreset::Antigravity,
                palette: &palette,
            },
        );
        assert_eq!(job_bold.text, sample);
        let bold_revealed = job_bold.sections.iter().any(|s| {
            let start: usize = s.byte_range.start.into();
            let end: usize = s.byte_range.end.into();
            sample.get(start..end) == Some("**") && s.format.color != Color32::TRANSPARENT
        });
        assert!(bold_revealed, "active bold token delimiters must reveal cleanly");
    }

    #[test]
    fn map_rendered_char_to_raw_skips_markdown_markers_accurately() {
        let raw = "对标 **Antigravity** 与 *Typora*";
        // Visible string: "对标 Antigravity 与 Typora" -> index 3 is 'A', which sits after "对标 **" (char 5).
        assert_eq!(map_rendered_char_to_raw(raw, 3), 5);
        // Visible index 0 -> raw index 0.
        assert_eq!(map_rendered_char_to_raw(raw, 0), 0);
        // Heading skips `## ` (3 chars).
        assert_eq!(map_rendered_char_to_raw("## 标题", 1), 4);
    }

    #[test]
    fn typora_code_layouter_preserves_trailing_newlines_and_highlights_rust() {
        let ctx = Context::default();
        let palette = EditorPalette::resolve_from_env(&RootEnv::default(), &ctx);
        let code = "fn main() {\n    println!(\"hi\");\n}\n";
        let job = build_typora_code_layout_job("rust", code, 600.0, 13.0, &palette);
        assert_eq!(job.text, code);
        assert!(job.sections.len() >= 3);
    }
}
