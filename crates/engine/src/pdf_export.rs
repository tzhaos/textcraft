//! Pure-Rust native PDF 1.7 export for plain text and source code, powered by `craft-pdf`.
//!
//! Renders clean paginated A4 documents with crisp headers (filename + page `X / Y`),
//! optional line-number gutter, automatic column wrapping, Standard-14 Courier for
//! ASCII/Latin code, and predefined Type0 CJK (`UniGB-UTF16-H`) runs for Chinese/CJK text.

use std::fmt::Write as _;
use std::path::Path;

use craft_pdf::classic::Writer as PdfWriter;
use craft_pdf::fonts::{UnicodeCMap, win_ansi_byte};
use thiserror::Error;

const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MARGIN_X: f32 = 42.0;
const MARGIN_TOP: f32 = 44.0;
const MARGIN_BOTTOM: f32 = 42.0;
const HEADER_GAP: f32 = 20.0;
const BODY_FONT_SIZE: f32 = 9.0;
const HEADER_FONT_SIZE: f32 = 8.5;
const LINE_HEIGHT: f32 = 12.6;
const CHAR_WIDTH_PT: f32 = BODY_FONT_SIZE * 0.60;

/// Options controlling plain-text PDF rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfExportOptions {
    /// Document title shown in the page header and PDF `/Info` dictionary.
    pub title: String,
    /// Render a right-aligned 1-based line-number gutter on the left.
    pub show_line_numbers: bool,
    /// Spaces per tab character (`1..=16`).
    pub tab_width: usize,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self { title: String::from("Untitled"), show_line_numbers: true, tab_width: 4 }
    }
}

/// Errors produced during native PDF export.
#[derive(Debug, Error)]
pub enum PdfExportError {
    /// Underlying `craft-pdf` classic writer error.
    #[error("PDF framing failed: {0}")]
    Pdf(#[from] craft_pdf::classic::Error),
    /// Filesystem I/O error while writing the PDF file.
    #[error("failed to write PDF file: {0}")]
    Io(#[from] std::io::Error),
}

struct VisualLine {
    line_num: Option<usize>,
    content: String,
}

/// Renders `text` into complete PDF 1.7 bytes using `craft-pdf`, returning `(bytes, page_count)`.
pub fn export_text_to_pdf_bytes(text: &str, opts: &PdfExportOptions) -> Result<(Vec<u8>, usize), PdfExportError> {
    let tab_width = opts.tab_width.clamp(1, 16);
    let raw_lines: Vec<&str> = if text.is_empty() { vec![""] } else { text.lines().collect() };
    let num_digits = raw_lines.len().max(1).to_string().len().max(3);
    let gutter_cols = if opts.show_line_numbers { num_digits + 3 } else { 0 };
    let usable_w = PAGE_W - MARGIN_X * 2.0;
    let total_cols = ((usable_w / CHAR_WIDTH_PT).floor() as usize).max(40);
    let body_cols = total_cols.saturating_sub(gutter_cols).max(24);

    let mut visual_lines = Vec::with_capacity(raw_lines.len());
    for (idx, raw) in raw_lines.iter().enumerate() {
        let wrapped = wrap_line(raw, body_cols, tab_width);
        for (wrap_idx, seg) in wrapped.into_iter().enumerate() {
            visual_lines.push(VisualLine { line_num: (wrap_idx == 0).then_some(idx + 1), content: seg });
        }
    }
    if visual_lines.is_empty() {
        visual_lines.push(VisualLine { line_num: Some(1), content: String::new() });
    }

    let body_top_y = PAGE_H - MARGIN_TOP - HEADER_GAP;
    let lines_per_page = (((body_top_y - MARGIN_BOTTOM) / LINE_HEIGHT).floor() as usize).max(1);
    let pages: Vec<&[VisualLine]> = visual_lines.chunks(lines_per_page).collect();
    let page_count = pages.len().max(1);

    let mut writer = PdfWriter::with_capacity(text.len().saturating_mul(2).max(4096))?;

    // Fixed low object IDs:
    // 1 = Catalog, 2 = Pages, 3 = Font F1 (Courier WinAnsi), 4 = Font F2 (Type0 CJK),
    // 5 = CIDFont descendant for F2, 6 = Info.
    // Page i (0-based): page_obj = 7 + i*2, content_obj = 8 + i*2.
    let mut kids_refs = String::new();
    for (page_idx, chunk) in pages.iter().enumerate() {
        let page_id = u32::try_from(7 + page_idx * 2).map_err(|_| craft_pdf::classic::Error::ObjectNumber)?;
        let content_id = page_id.checked_add(1).ok_or(craft_pdf::classic::Error::ObjectNumber)?;
        let _ = write!(kids_refs, "{page_id} 0 R ");

        let stream_bytes = build_page_stream(chunk, page_idx + 1, page_count, opts, num_digits, gutter_cols);
        writer.stream(content_id, "", &stream_bytes)?;

        let page_dict = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.2} {PAGE_H:.2}] \
             /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content_id} 0 R >>"
        );
        writer.object(page_id, &page_dict)?;
    }

    writer.object(1, "<< /Type /Catalog /Pages 2 0 R >>")?;
    writer.object(2, &format!("<< /Type /Pages /Kids [ {kids_refs}] /Count {page_count} >>"))?;
    writer.object(3, "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>")?;
    writer.object(4, "<< /Type /Font /Subtype /Type0 /BaseFont /STSong-Light /Encoding /UniGB-UTF16-H /DescendantFonts [5 0 R] >>")?;
    writer.object(
        5,
        "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /STSong-Light \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 4 >> /DW 1000 >>",
    )?;
    let title_hex = encode_pdf_utf16_hex_string(&opts.title);
    let creator_hex = encode_pdf_utf16_hex_string(&format!("TextCraft {}", env!("CARGO_PKG_VERSION")));
    writer.object(6, &format!("<< /Title {title_hex} /Creator {creator_hex} /Producer (TextCraft craft-pdf) >>"))?;

    let pdf_bytes = writer.finish(1, Some(6))?;
    Ok((pdf_bytes, page_count))
}

/// Renders `text` to PDF and atomically saves the resulting file to `path`, returning page count.
pub fn export_text_to_pdf_file(path: &Path, text: &str, opts: &PdfExportOptions) -> Result<usize, PdfExportError> {
    let (bytes, pages) = export_text_to_pdf_bytes(text, opts)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    craft_atomic::atomic_write(path, &bytes)?;
    Ok(pages)
}

fn build_page_stream(
    lines: &[VisualLine],
    page_no: usize,
    total_pages: usize,
    opts: &PdfExportOptions,
    num_digits: usize,
    gutter_cols: usize,
) -> Vec<u8> {
    let mut s = String::with_capacity(lines.len().saturating_mul(64) + 512);
    let header_y = PAGE_H - MARGIN_TOP;
    let rule_y = header_y - 6.0;

    // Header: document title on left, Page X / Y on right, subtle divider rule below.
    let _ = writeln!(s, "0.42 0.44 0.48 rg");
    emit_mixed_text_line(&mut s, MARGIN_X, header_y, HEADER_FONT_SIZE, &opts.title);
    let page_label = format!("Page {page_no} / {total_pages}");
    let page_label_w = (page_label.len() as f32) * (HEADER_FONT_SIZE * 0.60);
    let page_x = (PAGE_W - MARGIN_X - page_label_w).max(MARGIN_X);
    emit_win_ansi_run(&mut s, page_x, header_y, HEADER_FONT_SIZE, &page_label);

    let _ = writeln!(s, "0.84 0.85 0.88 RG 0.6 w {MARGIN_X:.2} {rule_y:.2} m {:.2} {rule_y:.2} l S", PAGE_W - MARGIN_X);

    let body_start_y = header_y - HEADER_GAP - BODY_FONT_SIZE;
    let body_x = MARGIN_X + (gutter_cols as f32) * CHAR_WIDTH_PT;

    for (row_idx, vline) in lines.iter().enumerate() {
        let y = body_start_y - (row_idx as f32) * LINE_HEIGHT;
        if opts.show_line_numbers {
            let gutter_text = match vline.line_num {
                Some(n) => format!("{n:>num_digits$} | "),
                None => format!("{:>num_digits$}   ", ""),
            };
            let _ = writeln!(s, "0.55 0.57 0.62 rg");
            emit_win_ansi_run(&mut s, MARGIN_X, y, BODY_FONT_SIZE, &gutter_text);
        }
        if !vline.content.is_empty() {
            let _ = writeln!(s, "0.10 0.11 0.14 rg");
            emit_mixed_text_line(&mut s, body_x, y, BODY_FONT_SIZE, &vline.content);
        }
    }

    s.into_bytes()
}

fn emit_win_ansi_run(out: &mut String, x: f32, y: f32, size: f32, text: &str) {
    let mut escaped = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        let b = if ch == '\t' { b' ' } else { win_ansi_byte(ch).unwrap_or(b'?') };
        match b {
            b'(' => escaped.push_str("\\("),
            b')' => escaped.push_str("\\)"),
            b'\\' => escaped.push_str("\\\\"),
            0x20..=0x7E => escaped.push(char::from(b)),
            other => {
                let _ = write!(escaped, "\\{other:03o}");
            }
        }
    }
    let _ = writeln!(out, "BT /F1 {size:.2} Tf 1 0 0 1 {x:.2} {y:.2} Tm ({escaped}) Tj ET");
}

fn emit_cjk_run(out: &mut String, x: f32, y: f32, size: f32, text: &str) {
    let bytes = UnicodeCMap::Utf16.encode(text);
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(hex, "{b:02X}");
    }
    let _ = writeln!(out, "BT /F2 {size:.2} Tf 1 0 0 1 {x:.2} {y:.2} Tm <{hex}> Tj ET");
}

fn emit_mixed_text_line(out: &mut String, start_x: f32, y: f32, size: f32, text: &str) {
    let latin_advance = size * 0.60;
    let wide_advance = size * 1.00;
    let mut cursor_x = start_x;
    let mut run = String::new();
    let mut run_is_wide: Option<bool> = None;

    let flush = |out: &mut String, cursor_x: &mut f32, run: &mut String, is_wide: bool| {
        if run.is_empty() {
            return;
        }
        if is_wide {
            emit_cjk_run(out, *cursor_x, y, size, run);
            *cursor_x += (run.chars().count() as f32) * wide_advance;
        } else {
            emit_win_ansi_run(out, *cursor_x, y, size, run);
            *cursor_x += (run.chars().count() as f32) * latin_advance;
        }
        run.clear();
    };

    for ch in text.chars() {
        let is_wide = win_ansi_byte(ch).is_none();
        if let Some(prev_wide) = run_is_wide
            && prev_wide != is_wide
        {
            flush(out, &mut cursor_x, &mut run, prev_wide);
        }
        run_is_wide = Some(is_wide);
        run.push(ch);
    }
    if let Some(wide) = run_is_wide {
        flush(out, &mut cursor_x, &mut run, wide);
    }
}

fn encode_pdf_utf16_hex_string(s: &str) -> String {
    let mut out = String::from("<FEFF");
    let mut buf = [0u16; 2];
    for ch in s.chars() {
        for unit in ch.encode_utf16(&mut buf) {
            let _ = write!(out, "{unit:04X}");
        }
    }
    out.push('>');
    out
}

fn wrap_line(line: &str, max_cols: usize, tab_width: usize) -> Vec<String> {
    if line.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let mut col = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let spaces = tab_width - (col % tab_width);
            if col + spaces > max_cols && !current.is_empty() {
                out.push(std::mem::take(&mut current));
                col = 0;
            }
            for _ in 0..spaces {
                current.push(' ');
            }
            col += spaces;
            continue;
        }
        let width = if win_ansi_byte(ch).is_none() { 2 } else { 1 };
        if col + width > max_cols && !current.is_empty() {
            out.push(std::mem::take(&mut current));
            col = 0;
        }
        current.push(ch);
        col += width;
    }
    if !current.is_empty() || out.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::{PdfExportOptions, export_text_to_pdf_bytes, export_text_to_pdf_file};

    #[test]
    fn exports_multipage_pdf_with_latin_and_cjk_via_craft_pdf() {
        let mut src = String::from("// TextCraft 中文 PDF 导出测试 (v0.9.0)\n");
        for i in 1..=140 {
            src.push_str(&format!("fn line_{i:03}() -> &'static str {{ \"hello (world) \\\\ ok\" }}\n"));
        }
        let opts = PdfExportOptions { title: "demo.rs".to_owned(), show_line_numbers: true, tab_width: 4 };
        let (bytes, pages) = export_text_to_pdf_bytes(&src, &opts).unwrap();
        assert!(pages >= 3, "expected at least 3 pages, got {pages}");
        assert!(bytes.starts_with(b"%PDF-1.7\n"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("%%EOF"));
        assert!(text.contains("/BaseFont /Courier"));
        assert!(text.contains("/BaseFont /STSong-Light"));
        // Verify CJK UTF-16 hex run for "中文" (4E2D 6587) was emitted cleanly.
        assert!(text.contains("4E2D6587"));

        let dir = tempdir().unwrap();
        let dest = dir.path().join("export.pdf");
        let written_pages = export_text_to_pdf_file(&dest, &src, &opts).unwrap();
        assert_eq!(written_pages, pages);
        assert!(std::fs::metadata(&dest).unwrap().len() > 2000);
    }
}
