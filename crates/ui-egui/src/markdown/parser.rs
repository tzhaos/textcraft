//! Line-range-tracked Pure-Rust Markdown AST parser for MarkCraft-in-TextCraft.
//!
//! Every [`MdNode`] records its exact inclusive zero-based source line span (`start_line..=end_line`)
//! so both Antigravity-grade rendering (sync scroll, interactive checkbox writeback) and Typora-style
//! Live WYSIWYG block editing map cleanly back to the underlying `ropey::Rope` with zero format loss.

/// GitHub / Antigravity semantic alert callout kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl AlertKind {
    /// Uppercase display label for the alert header.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Note => "NOTE",
            Self::Tip => "TIP",
            Self::Important => "IMPORTANT",
            Self::Warning => "WARNING",
            Self::Caution => "CAUTION",
        }
    }

    /// Clean geometric glyph icon prefixing the alert title.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Note => "ℹ",
            Self::Tip => "✦",
            Self::Important => "◆",
            Self::Warning => "▲",
            Self::Caution => "⊘",
        }
    }
}

/// Horizontal column alignment parsed from a GFM table separator row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAlign {
    Left,
    Center,
    Right,
}

/// One structured Markdown block with its exact inclusive zero-based source line range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdNode {
    /// First zero-based source line of this block.
    pub start_line: usize,
    /// Last inclusive zero-based source line of this block.
    pub end_line: usize,
    /// Parsed block payload.
    pub kind: MdBlockKind,
}

/// One item inside a contiguous bullet, ordered, or task list block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListEntry {
    /// Exact zero-based source line (used for interactive checkbox toggling!).
    pub line: usize,
    /// Optional ordered marker (e.g., `"1."`).
    pub ordered_prefix: Option<String>,
    /// Optional GFM task state (`Some(true)` = `[x]`, `Some(false)` = `[ ]`).
    pub checked: Option<bool>,
    /// Visual nesting level (`0..=4`).
    pub indent: u8,
    /// Item inline Markdown text.
    pub text: String,
}

/// Parsed top-level Markdown block payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlockKind {
    /// YAML frontmatter (`--- ... ---`) at the very top of the document.
    Frontmatter(Vec<(String, String)>),
    /// ATX Heading (`#`..`######`).
    Heading { level: u8, text: String },
    /// Normal paragraph text.
    Paragraph(String),
    /// Standalone image block (`![alt](src)`).
    Image { alt: String, src: String },
    /// Fenced code block (` ```lang ... ``` ` or `~~~`).
    CodeBlock { lang: String, code: String },
    /// Display math block (`$$ ... $$`).
    MathBlock(String),
    /// Standard blockquote (`> ...`).
    Quote(Vec<String>),
    /// GitHub / Antigravity Alert callout (`> [!NOTE]` .. `> [!CAUTION]`).
    Alert { kind: AlertKind, lines: Vec<String> },
    /// Contiguous list (bullet, ordered, or interactive task list).
    List(Vec<ListEntry>),
    /// GFM pipe table with explicit column alignments.
    Table { headers: Vec<String>, alignments: Vec<TableAlign>, rows: Vec<Vec<String>> },
    /// Thematic break (`---`, `***`, `___`).
    Rule,
}

/// Structured inline Markdown token produced by [`parse_inlines`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Italic(String),
    BoldItalic(String),
    Strike(String),
    Code(String),
    Math(String),
    Link { label: String, url: String },
}

/// Document statistics computed cheaply alongside Markdown parsing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkdownStats {
    /// Approximate word / CJK character count.
    pub words: usize,
    /// Estimated reading time in minutes (`>= 1` for non-empty documents).
    pub read_minutes: usize,
}

/// Computes word/CJK count and estimated reading time (`250 wpm` / `350 cjk/min`).
#[must_use]
pub fn compute_markdown_stats(source: &str) -> MarkdownStats {
    let mut cjk = 0usize;
    let mut latin_words = 0usize;
    let mut in_word = false;
    for ch in source.chars() {
        if is_cjk(ch) {
            cjk += 1;
            in_word = false;
        } else if ch.is_alphanumeric() {
            if !in_word {
                latin_words += 1;
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    let words = cjk.saturating_add(latin_words);
    let read_minutes = if words == 0 { 0 } else { (words / 240).max(1) };
    MarkdownStats { words, read_minutes }
}

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF)
}

/// Parses Markdown source text into line-range-tracked [`MdNode`] blocks.
#[must_use]
pub fn parse_markdown(input: &str) -> Vec<MdNode> {
    let lines: Vec<&str> = input.lines().collect();
    let mut nodes = Vec::new();
    let mut i = 0usize;

    // Optional YAML frontmatter at line 0 (`---` ... `---`).
    if let Some((fm_node, next_i)) = try_parse_frontmatter(&lines) {
        nodes.push(fm_node);
        i = next_i;
    }

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if let Some((node, next_i)) = try_parse_special_block(&lines, i) {
            nodes.push(node);
            i = next_i;
            continue;
        }
        // Accumulate contiguous paragraph lines.
        let start = i;
        let mut para = Vec::new();
        while i < lines.len() {
            let cur_trimmed = lines[i].trim();
            if cur_trimmed.is_empty() || starts_special_block(&lines, i) {
                break;
            }
            para.push(cur_trimmed);
            i += 1;
        }
        if !para.is_empty() {
            nodes.push(MdNode { start_line: start, end_line: i.saturating_sub(1), kind: MdBlockKind::Paragraph(para.join(" ")) });
        } else {
            i += 1;
        }
    }
    nodes
}

fn try_parse_frontmatter(lines: &[&str]) -> Option<(MdNode, usize)> {
    if lines.first()?.trim() != "---" {
        return None;
    }
    let mut fields = Vec::new();
    let mut idx = 1usize;
    while idx < lines.len() && idx <= 40 {
        let t = lines[idx].trim();
        if t == "---" || t == "..." {
            if fields.is_empty() {
                return None;
            }
            return Some((MdNode { start_line: 0, end_line: idx, kind: MdBlockKind::Frontmatter(fields) }, idx + 1));
        }
        if let Some((k, v)) = t.split_once(':') {
            let key = k.trim();
            let val = v.trim().trim_matches(['"', '\'']);
            if !key.is_empty() {
                fields.push((key.to_owned(), val.to_owned()));
            }
        }
        idx += 1;
    }
    None
}

fn starts_special_block(lines: &[&str], i: usize) -> bool {
    let line = lines[i];
    let trimmed = line.trim();
    parse_fence_open(trimmed).is_some()
        || trimmed.starts_with("$$")
        || is_horizontal_rule(trimmed)
        || parse_heading(trimmed).is_some()
        || parse_standalone_image(trimmed).is_some()
        || trimmed.starts_with('>')
        || parse_list_entry(line, i).is_some()
        || (i + 1 < lines.len() && looks_like_table_row(trimmed) && is_table_separator(lines[i + 1].trim()))
}

fn try_parse_special_block(lines: &[&str], i: usize) -> Option<(MdNode, usize)> {
    let line = lines[i];
    let trimmed = line.trim();

    if let Some((fence_char, fence_len, lang)) = parse_fence_open(trimmed) {
        let start = i;
        let mut idx = i + 1;
        let mut code_lines = Vec::new();
        while idx < lines.len() {
            let cur = lines[idx].trim_start();
            if cur.bytes().take_while(|&b| b == fence_char).count() >= fence_len && cur.trim().bytes().all(|b| b == fence_char) {
                idx += 1;
                break;
            }
            code_lines.push(lines[idx]);
            idx += 1;
        }
        return Some((
            MdNode { start_line: start, end_line: idx.saturating_sub(1), kind: MdBlockKind::CodeBlock { lang, code: code_lines.join("\n") } },
            idx,
        ));
    }

    if let Some(rest) = trimmed.strip_prefix("$$") {
        let start = i;
        if let Some(single) = rest.strip_suffix("$$")
            && !single.trim().is_empty()
        {
            return Some((MdNode { start_line: start, end_line: start, kind: MdBlockKind::MathBlock(single.trim().to_owned()) }, i + 1));
        }
        let mut idx = i + 1;
        let mut math_lines = Vec::new();
        if !rest.trim().is_empty() {
            math_lines.push(rest.trim());
        }
        while idx < lines.len() {
            let cur = lines[idx].trim();
            if cur == "$$" || cur.ends_with("$$") {
                let before = cur.strip_suffix("$$").unwrap_or("").trim();
                if !before.is_empty() {
                    math_lines.push(before);
                }
                idx += 1;
                break;
            }
            math_lines.push(cur);
            idx += 1;
        }
        return Some((MdNode { start_line: start, end_line: idx.saturating_sub(1), kind: MdBlockKind::MathBlock(math_lines.join("\n")) }, idx));
    }

    if is_horizontal_rule(trimmed) {
        return Some((MdNode { start_line: i, end_line: i, kind: MdBlockKind::Rule }, i + 1));
    }

    if let Some((level, text)) = parse_heading(trimmed) {
        return Some((MdNode { start_line: i, end_line: i, kind: MdBlockKind::Heading { level, text } }, i + 1));
    }

    if let Some((alt, src)) = parse_standalone_image(trimmed) {
        return Some((MdNode { start_line: i, end_line: i, kind: MdBlockKind::Image { alt, src } }, i + 1));
    }

    if trimmed.starts_with('>') {
        return Some(parse_quote_or_alert(lines, i));
    }

    if i + 1 < lines.len() && looks_like_table_row(trimmed) && is_table_separator(lines[i + 1].trim()) {
        let start = i;
        let headers = split_table_row(trimmed);
        let alignments = parse_table_alignments(lines[i + 1].trim(), headers.len());
        let mut idx = i + 2;
        let mut rows = Vec::new();
        while idx < lines.len() && looks_like_table_row(lines[idx].trim()) {
            rows.push(split_table_row(lines[idx].trim()));
            idx += 1;
        }
        return Some((MdNode { start_line: start, end_line: idx.saturating_sub(1), kind: MdBlockKind::Table { headers, alignments, rows } }, idx));
    }

    if parse_list_entry(line, i).is_some() {
        let start = i;
        let mut idx = i;
        let mut entries = Vec::new();
        while idx < lines.len() {
            if let Some(entry) = parse_list_entry(lines[idx], idx) {
                entries.push(entry);
                idx += 1;
            } else {
                break;
            }
        }
        return Some((MdNode { start_line: start, end_line: idx.saturating_sub(1), kind: MdBlockKind::List(entries) }, idx));
    }

    None
}

fn parse_quote_or_alert(lines: &[&str], start: usize) -> (MdNode, usize) {
    let mut idx = start;
    let mut raw_lines = Vec::new();
    while idx < lines.len() && lines[idx].trim_start().starts_with('>') {
        let stripped = lines[idx].trim_start().strip_prefix('>').unwrap_or("").trim_start();
        raw_lines.push(stripped.to_owned());
        idx += 1;
    }
    let end = idx.saturating_sub(1);
    if let Some(first) = raw_lines.first()
        && let Some((kind, remainder)) = parse_alert_marker(first)
    {
        let mut body = Vec::new();
        if !remainder.is_empty() {
            body.push(remainder.to_owned());
        }
        body.extend(raw_lines.into_iter().skip(1).filter(|l| !l.is_empty()));
        return (MdNode { start_line: start, end_line: end, kind: MdBlockKind::Alert { kind, lines: body } }, idx);
    }
    (MdNode { start_line: start, end_line: end, kind: MdBlockKind::Quote(raw_lines) }, idx)
}

fn parse_alert_marker(first: &str) -> Option<(AlertKind, &str)> {
    let trimmed = first.trim();
    for (tag, kind) in [
        ("[!NOTE]", AlertKind::Note),
        ("[!TIP]", AlertKind::Tip),
        ("[!IMPORTANT]", AlertKind::Important),
        ("[!WARNING]", AlertKind::Warning),
        ("[!CAUTION]", AlertKind::Caution),
    ] {
        if let Some(rest) = trimmed.strip_prefix(tag) {
            return Some((kind, rest.trim()));
        }
    }
    None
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

fn parse_standalone_image(trimmed: &str) -> Option<(String, String)> {
    if let Some(rest) = trimmed.strip_prefix("![")
        && let Some(mid) = rest.find("](")
    {
        let alt = &rest[..mid];
        let after = &rest[mid + 2..];
        if let Some(src) = after.strip_suffix(')') {
            let clean_src = src.split_whitespace().next().unwrap_or(src).trim_matches(['<', '>']);
            if !clean_src.is_empty() {
                return Some((alt.to_owned(), clean_src.to_owned()));
            }
        }
    }
    // Also recognize HTML `<img src="..." alt="...">` tags commonly used in ArtCraft READMEs.
    if trimmed.starts_with("<img ") && trimmed.ends_with('>') {
        let src = extract_html_attr(trimmed, "src")?;
        let alt = extract_html_attr(trimmed, "alt").unwrap_or_default();
        return Some((alt, src));
    }
    None
}

fn extract_html_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')?;
    Some(tag[start..start + end].to_owned())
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

fn parse_table_alignments(sep_row: &str, cols: usize) -> Vec<TableAlign> {
    let mut aligns: Vec<TableAlign> = split_table_row(sep_row)
        .into_iter()
        .map(|cell| {
            let left = cell.starts_with(':');
            let right = cell.ends_with(':');
            match (left, right) {
                (true, true) => TableAlign::Center,
                (false, true) => TableAlign::Right,
                _ => TableAlign::Left,
            }
        })
        .collect();
    aligns.resize(cols, TableAlign::Left);
    aligns
}

fn parse_list_entry(line: &str, line_idx: usize) -> Option<ListEntry> {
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
        return Some(ListEntry { line: line_idx, ordered_prefix: None, checked, indent, text: text.trim().to_owned() });
    }

    let digit_len = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len > 0 {
        let after_digits = &trimmed[digit_len..];
        if let Some(rest) = after_digits.strip_prefix(". ").or_else(|| after_digits.strip_prefix(") ")) {
            return Some(ListEntry {
                line: line_idx,
                ordered_prefix: Some(format!("{}.", &trimmed[..digit_len])),
                checked: None,
                indent,
                text: rest.trim().to_owned(),
            });
        }
    }
    None
}

/// Parses inline Markdown spans (`**bold**`, `*italic*`, `***bold italic***`, `~~strike~~`,
/// `` `code` ``, `$math$`, and `[links](url)`).
#[must_use]
pub fn parse_inlines(text: &str) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    let flush = |out: &mut Vec<InlineSpan>, start: usize, end: usize| {
        if end > start {
            out.push(InlineSpan::Text(text[start..end].to_owned()));
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'`'
            && let Some(rel_end) = text[i + 1..].find('`')
        {
            flush(&mut out, plain_start, i);
            out.push(InlineSpan::Code(text[i + 1..i + 1 + rel_end].to_owned()));
            i += 2 + rel_end;
            plain_start = i;
            continue;
        }
        if bytes[i] == b'$'
            && !text[i..].starts_with("$$")
            && let Some(rel_end) = text[i + 1..].find('$')
            && rel_end > 0
            && !text[i + 1..i + 1 + rel_end].starts_with(' ')
        {
            flush(&mut out, plain_start, i);
            out.push(InlineSpan::Math(beautify_math(&text[i + 1..i + 1 + rel_end])));
            i += 2 + rel_end;
            plain_start = i;
            continue;
        }
        if text[i..].starts_with("***")
            && let Some(rel_end) = text[i + 3..].find("***")
            && rel_end > 0
        {
            flush(&mut out, plain_start, i);
            out.push(InlineSpan::BoldItalic(text[i + 3..i + 3 + rel_end].to_owned()));
            i += 6 + rel_end;
            plain_start = i;
            continue;
        }
        if (text[i..].starts_with("**") || text[i..].starts_with("__"))
            && let Some(delim) = text.get(i..i + 2)
            && let Some(rel_end) = text[i + 2..].find(delim)
            && rel_end > 0
        {
            flush(&mut out, plain_start, i);
            out.push(InlineSpan::Bold(text[i + 2..i + 2 + rel_end].to_owned()));
            i += 4 + rel_end;
            plain_start = i;
            continue;
        }
        if text[i..].starts_with("~~")
            && let Some(rel_end) = text[i + 2..].find("~~")
            && rel_end > 0
        {
            flush(&mut out, plain_start, i);
            out.push(InlineSpan::Strike(text[i + 2..i + 2 + rel_end].to_owned()));
            i += 4 + rel_end;
            plain_start = i;
            continue;
        }
        if bytes[i] == b'*'
            && !text[i..].starts_with("**")
            && let Some(rel_end) = text[i + 1..].find('*')
            && rel_end > 0
            && !text[i + 1..i + 1 + rel_end].starts_with(' ')
        {
            flush(&mut out, plain_start, i);
            out.push(InlineSpan::Italic(text[i + 1..i + 1 + rel_end].to_owned()));
            i += 2 + rel_end;
            plain_start = i;
            continue;
        }
        if bytes[i] == b'['
            && let Some(close_b) = text[i + 1..].find("](")
        {
            let url_start = i + 1 + close_b + 2;
            if let Some(close_p) = text[url_start..].find(')') {
                flush(&mut out, plain_start, i);
                let label = text[i + 1..i + 1 + close_b].to_owned();
                let url = text[url_start..url_start + close_p].trim().to_owned();
                out.push(InlineSpan::Link { label, url });
                i = url_start + close_p + 1;
                plain_start = i;
                continue;
            }
        }
        let step = text[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
    }
    flush(&mut out, plain_start, text.len());
    out
}

/// Converts common LaTeX math commands into clean Unicode typography for pure-Rust rendering.
#[must_use]
pub fn beautify_math(raw: &str) -> String {
    let mut s = raw.trim().to_owned();
    for (tex, uni) in [
        (r"\alpha", "α"),
        (r"\beta", "β"),
        (r"\gamma", "γ"),
        (r"\delta", "δ"),
        (r"\Delta", "Δ"),
        (r"\epsilon", "ε"),
        (r"\theta", "θ"),
        (r"\lambda", "λ"),
        (r"\mu", "μ"),
        (r"\pi", "π"),
        (r"\sigma", "σ"),
        (r"\Sigma", "Σ"),
        (r"\omega", "ω"),
        (r"\Omega", "Ω"),
        (r"\infty", "∞"),
        (r"\sum", "∑"),
        (r"\prod", "∏"),
        (r"\int", "∫"),
        (r"\sqrt", "√"),
        (r"\pm", "±"),
        (r"\times", "×"),
        (r"\cdot", "·"),
        (r"\div", "÷"),
        (r"\le", "≤"),
        (r"\ge", "≥"),
        (r"\neq", "≠"),
        (r"\ne", "≠"),
        (r"\approx", "≈"),
        (r"\equiv", "≡"),
        (r"\to", "→"),
        (r"\rightarrow", "→"),
        (r"\leftarrow", "←"),
        (r"\Rightarrow", "⇒"),
        (r"\in", "∈"),
        (r"\forall", "∀"),
        (r"\exists", "∃"),
    ] {
        s = s.replace(tex, uni);
    }
    s
}

/// Toggles `- [ ]` ↔ `- [x]` on a single Markdown source line, returning the updated line text.
#[must_use]
pub fn toggle_task_checkbox_in_line(line: &str) -> Option<String> {
    if let Some(pos) = line.find("[ ] ") {
        let mut out = String::with_capacity(line.len());
        out.push_str(&line[..pos]);
        out.push_str("[x] ");
        out.push_str(&line[pos + 4..]);
        return Some(out);
    }
    if let Some(pos) = line.find("[x] ").or_else(|| line.find("[X] ")) {
        let mut out = String::with_capacity(line.len());
        out.push_str(&line[..pos]);
        out.push_str("[ ] ");
        out.push_str(&line[pos + 4..]);
        return Some(out);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{
        AlertKind, InlineSpan, MdBlockKind, TableAlign, beautify_math, compute_markdown_stats, parse_inlines, parse_markdown,
        toggle_task_checkbox_in_line,
    };

    #[test]
    fn parses_frontmatter_alerts_math_tables_images_and_line_ranges() {
        let md = "---\ntitle: Guide\nauthor: TextCraft\n---\n\n# Heading\n\n> [!TIP]\n> Use `Ctrl+P` for fast switching.\n\n$$\n\\sum_{i=1}^n x_i \\le \\infty\n$$\n\n| Name | Value |\n| :--- | ---: |\n| Speed | 1489 |\n\n![Hero](docs/images/en/hero.png)\n\n- [ ] Write docs\n- [x] Ship release\n";
        let nodes = parse_markdown(md);
        assert!(matches!(&nodes[0].kind, MdBlockKind::Frontmatter(f) if f.len() == 2));
        assert_eq!(nodes[0].start_line, 0);
        assert_eq!(nodes[0].end_line, 3);
        assert!(matches!(&nodes[1].kind, MdBlockKind::Heading { level: 1, text } if text == "Heading"));
        assert!(matches!(&nodes[2].kind, MdBlockKind::Alert { kind: AlertKind::Tip, .. }));
        assert!(matches!(&nodes[3].kind, MdBlockKind::MathBlock(_)));
        assert!(matches!(&nodes[4].kind, MdBlockKind::Table { alignments, .. } if alignments == &[TableAlign::Left, TableAlign::Right]));
        assert!(matches!(&nodes[5].kind, MdBlockKind::Image { alt, src } if alt == "Hero" && src == "docs/images/en/hero.png"));
        assert!(matches!(&nodes[6].kind, MdBlockKind::List(items) if items.len() == 2 && items[0].checked == Some(false)));
    }

    #[test]
    fn parses_inlines_math_stats_and_task_toggles() {
        let spans = parse_inlines("Hello **bold**, *italic*, `code`, ~~old~~, $\\alpha + \\beta$, [site](https://example.com)");
        assert!(spans.contains(&InlineSpan::Bold("bold".to_owned())));
        assert!(spans.contains(&InlineSpan::Italic("italic".to_owned())));
        assert!(spans.contains(&InlineSpan::Code("code".to_owned())));
        assert!(spans.contains(&InlineSpan::Strike("old".to_owned())));
        assert!(spans.contains(&InlineSpan::Math("α + β".to_owned())));
        assert!(spans.contains(&InlineSpan::Link { label: "site".to_owned(), url: "https://example.com".to_owned() }));
        assert_eq!(beautify_math(r"\int_0^\infty"), "∫_0^∞");

        let stats = compute_markdown_stats("Hello world 中文测试");
        assert_eq!(stats.words, 6);
        assert_eq!(toggle_task_checkbox_in_line("- [ ] Ship it"), Some("- [x] Ship it".to_owned()));
        assert_eq!(toggle_task_checkbox_in_line("- [x] Ship it"), Some("- [ ] Ship it".to_owned()));
    }
}
