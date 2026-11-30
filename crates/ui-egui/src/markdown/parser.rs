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

/// Horizontal alignment parsed from HTML block containers (`<div align="...">`, `<p align="...">`, `<center>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HtmlAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Parsed top-level Markdown block payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlockKind {
    /// YAML frontmatter (`--- ... ---`) at the very top of the document.
    Frontmatter(Vec<(String, String)>),
    /// ATX or HTML Heading (`#`..`######` or `<h1>`..`<h6>`).
    Heading { level: u8, text: String },
    /// Normal paragraph text.
    Paragraph(String),
    /// Standalone image block (`![alt](src)` or `<img src="..." width="..." height="...">`).
    Image { alt: String, src: String, width: Option<u32>, height: Option<u32>, link: Option<String> },
    /// Fenced code block (` ```lang ... ``` ` or `~~~`).
    CodeBlock { lang: String, code: String },
    /// Display math block (`$$ ... $$`).
    MathBlock(String),
    /// Standard blockquote (`> ...` or `<blockquote>`).
    Quote(Vec<String>),
    /// GitHub / Antigravity Alert callout (`> [!NOTE]` .. `> [!CAUTION]`).
    Alert { kind: AlertKind, lines: Vec<String> },
    /// Contiguous list (bullet, ordered, or interactive task list).
    List(Vec<ListEntry>),
    /// GFM pipe table or HTML `<table>` with explicit column alignments.
    Table { headers: Vec<String>, alignments: Vec<TableAlign>, rows: Vec<Vec<String>> },
    /// Interactive GitHub `<details><summary>...</summary>...</details>` disclosure block.
    Details { summary: String, default_open: bool, children: Vec<MdNode> },
    /// Aligned HTML container (`<div align="center">`, `<p align="right">`, `<center>`).
    Aligned { align: HtmlAlign, children: Vec<MdNode> },
    /// Hidden HTML comment (`<!-- ... -->`) retained in AST for exact line-range tracking.
    HtmlComment,
    /// Thematic break (`---`, `***`, `___`, `<hr>`).
    Rule,
}

/// Structured inline Markdown & HTML token produced by [`parse_inlines`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Italic(String),
    BoldItalic(String),
    Strike(String),
    Underline(String),
    Code(String),
    Kbd(String),
    Highlight(String),
    Sup(String),
    Sub(String),
    Math(String),
    LineBreak,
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
        || starts_html_block(trimmed)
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

    if let Some(img) = parse_standalone_image(trimmed) {
        return Some((
            MdNode {
                start_line: i,
                end_line: i,
                kind: MdBlockKind::Image { alt: img.alt, src: img.src, width: img.width, height: img.height, link: img.link },
            },
            i + 1,
        ));
    }

    if let Some((html_node, next_i)) = try_parse_html_block(lines, i) {
        return Some((html_node, next_i));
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
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "<hr>" | "<hr/>" | "<hr />") {
        return true;
    }
    let bytes: Vec<u8> = trimmed.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    bytes.len() >= 3 && (bytes.iter().all(|&b| b == b'-') || bytes.iter().all(|&b| b == b'*') || bytes.iter().all(|&b| b == b'_'))
}

fn parse_heading(trimmed: &str) -> Option<(u8, String)> {
    if let Some((lvl, text)) = parse_html_heading(trimmed) {
        return Some((lvl, text));
    }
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

fn parse_html_heading(trimmed: &str) -> Option<(u8, String)> {
    let lower = trimmed.to_ascii_lowercase();
    for lvl in 1u8..=6 {
        let open = format!("<h{lvl}");
        let close = format!("</h{lvl}>");
        if lower.starts_with(&open)
            && lower.ends_with(&close)
            && let Some(gt) = trimmed.find('>')
        {
            let after_tag = trimmed.as_bytes().get(open.len()).copied().unwrap_or(b' ');
            if after_tag == b'>' || after_tag.is_ascii_whitespace() {
                let inner = trimmed[gt + 1..trimmed.len() - close.len()].trim();
                if !inner.is_empty() {
                    return Some((lvl, decode_html_entities(inner)));
                }
            }
        }
    }
    None
}

struct ParsedImage {
    alt: String,
    src: String,
    width: Option<u32>,
    height: Option<u32>,
    link: Option<String>,
}

fn parse_standalone_image(trimmed: &str) -> Option<ParsedImage> {
    if let Some(rest) = trimmed.strip_prefix("![")
        && let Some(mid) = rest.find("](")
    {
        let alt = &rest[..mid];
        let after = &rest[mid + 2..];
        if let Some(src) = after.strip_suffix(')') {
            let clean_src = src.split_whitespace().next().unwrap_or(src).trim_matches(['<', '>']);
            if !clean_src.is_empty() {
                return Some(ParsedImage { alt: alt.to_owned(), src: clean_src.to_owned(), width: None, height: None, link: None });
            }
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    // Linked HTML image: `<a href="..."><img src="..." alt="..." width="..."/></a>`.
    if lower.starts_with("<a ")
        && lower.ends_with("</a>")
        && let Some(gt) = trimmed.find('>')
    {
        let href = extract_html_attr(&trimmed[..=gt], "href");
        let inner = trimmed[gt + 1..trimmed.len() - 4].trim();
        if let Some(mut img) = parse_html_img_tag(inner) {
            img.link = href;
            return Some(img);
        }
    }
    parse_html_img_tag(trimmed)
}

fn parse_html_img_tag(trimmed: &str) -> Option<ParsedImage> {
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("<img ") && trimmed.ends_with('>') {
        let src = extract_html_attr(trimmed, "src")?;
        let alt = extract_html_attr(trimmed, "alt").unwrap_or_default();
        let width = extract_html_attr(trimmed, "width").and_then(|v| v.trim_end_matches("px").parse::<u32>().ok());
        let height = extract_html_attr(trimmed, "height").and_then(|v| v.trim_end_matches("px").parse::<u32>().ok());
        return Some(ParsedImage { alt: decode_html_entities(&alt), src, width, height, link: None });
    }
    None
}

fn extract_html_attr(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        if let Some(pos) = lower.find(&needle) {
            let start = pos + needle.len();
            if let Some(end) = tag[start..].find(quote) {
                return Some(tag[start..start + end].to_owned());
            }
        }
    }
    None
}

fn starts_html_block(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("<!--")
        || lower.starts_with("<details")
        || lower.starts_with("<div")
        || lower.starts_with("<center")
        || (lower.starts_with("<p ") && lower.contains("align="))
        || lower.starts_with("<table")
        || lower.starts_with("<blockquote")
        || lower.starts_with("<ul")
        || lower.starts_with("<ol")
}

fn try_parse_html_block(lines: &[&str], i: usize) -> Option<(MdNode, usize)> {
    let trimmed = lines[i].trim();
    let lower = trimmed.to_ascii_lowercase();

    // 1. HTML comment `<!-- ... -->` (hidden cleanly in rendered output).
    if lower.starts_with("<!--") {
        let mut idx = i;
        while idx < lines.len() {
            if lines[idx].contains("-->") {
                return Some((MdNode { start_line: i, end_line: idx, kind: MdBlockKind::HtmlComment }, idx + 1));
            }
            idx += 1;
        }
        return Some((MdNode { start_line: i, end_line: lines.len().saturating_sub(1), kind: MdBlockKind::HtmlComment }, lines.len()));
    }

    // 2. `<details [open]><summary>...</summary> ... </details>` interactive GitHub disclosure card.
    if lower.starts_with("<details") {
        return parse_html_details(lines, i);
    }

    // 3. `<div align="...">`, `<p align="...">`, `<center>` aligned container block.
    if lower.starts_with("<div") || lower.starts_with("<center") || (lower.starts_with("<p ") && lower.contains("align=")) {
        return parse_html_aligned_container(lines, i);
    }

    // 4. HTML `<table> ... </table>`.
    if lower.starts_with("<table") {
        return parse_html_table(lines, i);
    }

    // 5. HTML `<blockquote> ... </blockquote>`.
    if lower.starts_with("<blockquote") {
        let (inner, end_i) = collect_html_tag_block(lines, i, "blockquote");
        let quote_lines: Vec<String> = inner.lines().map(|l| strip_simple_block_wrappers(l.trim())).filter(|l| !l.is_empty()).collect();
        return Some((MdNode { start_line: i, end_line: end_i.saturating_sub(1), kind: MdBlockKind::Quote(quote_lines) }, end_i));
    }

    // 6. HTML `<ul>` / `<ol>` list.
    if lower.starts_with("<ul") || lower.starts_with("<ol") {
        let ordered = lower.starts_with("<ol");
        let tag = if ordered { "ol" } else { "ul" };
        let (inner, end_i) = collect_html_tag_block(lines, i, tag);
        let items = extract_html_tag_contents(&inner, "li");
        if !items.is_empty() {
            let entries: Vec<ListEntry> = items
                .into_iter()
                .enumerate()
                .map(|(idx, text)| ListEntry {
                    line: i + idx,
                    ordered_prefix: ordered.then(|| format!("{}.", idx + 1)),
                    checked: None,
                    indent: 0,
                    text: decode_html_entities(text.trim()),
                })
                .collect();
            return Some((MdNode { start_line: i, end_line: end_i.saturating_sub(1), kind: MdBlockKind::List(entries) }, end_i));
        }
    }

    None
}

fn collect_html_tag_block(lines: &[&str], start: usize, tag: &str) -> (String, usize) {
    let open_prefix = format!("<{tag}");
    let close_token = format!("</{tag}>");
    let mut depth = 0i32;
    let mut raw_lines = Vec::new();
    let mut idx = start;
    while idx < lines.len() {
        let line = lines[idx];
        let lower = line.to_ascii_lowercase();
        let opens = lower.matches(&open_prefix).count() as i32;
        let closes = lower.matches(&close_token).count() as i32;
        depth += opens - closes;
        raw_lines.push(line);
        idx += 1;
        if depth <= 0 {
            break;
        }
    }
    let joined = raw_lines.join("\n");
    let inner = strip_outer_html_tag(&joined, tag);
    (inner, idx)
}

fn strip_outer_html_tag(raw: &str, tag: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let after_open = if lower.starts_with(&format!("<{tag}"))
        && let Some(gt) = trimmed.find('>')
    {
        &trimmed[gt + 1..]
    } else {
        trimmed
    };
    let close = format!("</{tag}>");
    let after_lower = after_open.to_ascii_lowercase();
    let stripped = if let Some(pos) = after_lower.rfind(&close) { &after_open[..pos] } else { after_open };
    stripped.trim().to_owned()
}

fn parse_html_details(lines: &[&str], start: usize) -> Option<(MdNode, usize)> {
    let first_lower = lines[start].to_ascii_lowercase();
    let default_open = first_lower.contains(" open") || first_lower.contains("open>");
    let (inner, end_i) = collect_html_tag_block(lines, start, "details");
    let mut summary = String::from("Details");
    let mut body = inner.clone();
    let lower = inner.to_ascii_lowercase();
    if let Some(s_start) = lower.find("<summary")
        && let Some(gt_rel) = inner[s_start..].find('>')
    {
        let content_start = s_start + gt_rel + 1;
        if let Some(s_end_rel) = lower[content_start..].find("</summary>") {
            summary = decode_html_entities(inner[content_start..content_start + s_end_rel].trim());
            let after_summary = content_start + s_end_rel + "</summary>".len();
            body = format!("{}\n{}", inner[..s_start].trim(), inner[after_summary..].trim());
        }
    }
    let children = parse_markdown(&body);
    Some((MdNode { start_line: start, end_line: end_i.saturating_sub(1), kind: MdBlockKind::Details { summary, default_open, children } }, end_i))
}

fn parse_html_aligned_container(lines: &[&str], start: usize) -> Option<(MdNode, usize)> {
    let first = lines[start].trim();
    let lower = first.to_ascii_lowercase();
    let tag = if lower.starts_with("<center") {
        "center"
    } else if lower.starts_with("<p") {
        "p"
    } else {
        "div"
    };
    let align = if tag == "center" {
        HtmlAlign::Center
    } else {
        match extract_html_attr(first, "align").as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("center") => HtmlAlign::Center,
            Some("right") => HtmlAlign::Right,
            _ => HtmlAlign::Left,
        }
    };
    let (inner, end_i) = collect_html_tag_block(lines, start, tag);
    let children = parse_markdown(&inner);
    if children.is_empty() && align == HtmlAlign::Left {
        return Some((MdNode { start_line: start, end_line: end_i.saturating_sub(1), kind: MdBlockKind::HtmlComment }, end_i));
    }
    Some((MdNode { start_line: start, end_line: end_i.saturating_sub(1), kind: MdBlockKind::Aligned { align, children } }, end_i))
}

fn parse_html_table(lines: &[&str], start: usize) -> Option<(MdNode, usize)> {
    let (inner, end_i) = collect_html_tag_block(lines, start, "table");
    let tr_blocks = extract_html_tag_contents(&inner, "tr");
    if tr_blocks.is_empty() {
        return None;
    }
    let mut headers: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    for tr in tr_blocks {
        let ths = extract_html_tag_contents(&tr, "th");
        if !ths.is_empty() && headers.is_empty() {
            headers = ths.into_iter().map(|c| decode_html_entities(c.trim())).collect();
            continue;
        }
        let tds = extract_html_tag_contents(&tr, "td");
        if !tds.is_empty() {
            let cells: Vec<String> = tds.into_iter().map(|c| decode_html_entities(c.trim())).collect();
            if headers.is_empty() {
                headers = cells;
            } else {
                rows.push(cells);
            }
        }
    }
    if headers.is_empty() {
        return None;
    }
    let alignments = vec![TableAlign::Left; headers.len()];
    Some((MdNode { start_line: start, end_line: end_i.saturating_sub(1), kind: MdBlockKind::Table { headers, alignments, rows } }, end_i))
}

fn extract_html_tag_contents(html: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find(&open) {
        let pos = cursor + rel;
        let next_b = lower.as_bytes().get(pos + open.len()).copied().unwrap_or(b' ');
        if next_b != b'>' && !next_b.is_ascii_whitespace() {
            cursor = pos + open.len();
            continue;
        }
        let Some(gt_rel) = html[pos..].find('>') else {
            break;
        };
        let content_start = pos + gt_rel + 1;
        let Some(close_rel) = lower[content_start..].find(&close) else {
            break;
        };
        out.push(html[content_start..content_start + close_rel].to_owned());
        cursor = content_start + close_rel + close.len();
    }
    out
}

fn strip_simple_block_wrappers(s: &str) -> String {
    decode_html_entities(s.trim_start_matches("<p>").trim_end_matches("</p>").trim())
}

/// Decodes the common HTML character references encountered in GitHub Markdown documents.
#[must_use]
pub fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&copy;", "©")
        .replace("&rarr;", "→")
        .replace("&larr;", "←")
        .replace("&times;", "×")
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
            out.push(InlineSpan::Text(decode_html_entities(&text[start..end])));
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'<'
            && let Some((span_opt, next_i)) = try_parse_inline_html(text, i)
        {
            flush(&mut out, plain_start, i);
            if let Some(span) = span_opt {
                out.push(span);
            }
            i = next_i;
            plain_start = i;
            continue;
        }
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
        // Linked Markdown badge `[![alt](img_url)](link_url)` (common in GitHub READMEs).
        if text[i..].starts_with("[![")
            && let Some(img_mid) = text[i + 3..].find("](")
        {
            let img_url_start = i + 3 + img_mid + 2;
            if let Some(img_end) = text[img_url_start..].find(")](") {
                let link_start = img_url_start + img_end + 3;
                if let Some(link_end) = text[link_start..].find(')') {
                    flush(&mut out, plain_start, i);
                    let label = decode_html_entities(&text[i + 3..i + 3 + img_mid]);
                    let url = text[link_start..link_start + link_end].trim().to_owned();
                    out.push(InlineSpan::Link { label, url });
                    i = link_start + link_end + 1;
                    plain_start = i;
                    continue;
                }
            }
        }
        // Inline standalone image `![alt](img_url)` inside a paragraph.
        if text[i..].starts_with("![")
            && let Some(close_b) = text[i + 2..].find("](")
        {
            let url_start = i + 2 + close_b + 2;
            if let Some(close_p) = text[url_start..].find(')') {
                flush(&mut out, plain_start, i);
                let alt = decode_html_entities(&text[i + 2..i + 2 + close_b]);
                if !alt.is_empty() {
                    out.push(InlineSpan::Code(alt));
                }
                i = url_start + close_p + 1;
                plain_start = i;
                continue;
            }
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

fn try_parse_inline_html(text: &str, start: usize) -> Option<(Option<InlineSpan>, usize)> {
    let rest = &text[start..];
    // Inline HTML comment `<!-- ... -->`.
    if let Some(after_open) = rest.strip_prefix("<!--") {
        let end_rel = after_open.find("-->")?;
        return Some((None, start + 4 + end_rel + 3));
    }
    let gt_rel = rest.find('>')?;
    let tag_full = &rest[..=gt_rel];
    let tag_inner = tag_full[1..tag_full.len() - 1].trim();
    if tag_inner.is_empty() {
        return None;
    }
    let after_open_idx = start + gt_rel + 1;
    let is_closing = tag_inner.starts_with('/');
    let tag_name = tag_inner.trim_start_matches('/').split(|c: char| c.is_ascii_whitespace() || c == '/').next().unwrap_or("").to_ascii_lowercase();
    if tag_name.is_empty() || !tag_name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }

    if is_closing {
        // Gracefully strip stray closing wrapper tags (`</span>`, `</font>`, etc.).
        if matches!(
            tag_name.as_str(),
            "span"
                | "font"
                | "div"
                | "p"
                | "center"
                | "a"
                | "b"
                | "strong"
                | "i"
                | "em"
                | "u"
                | "ins"
                | "s"
                | "del"
                | "strike"
                | "mark"
                | "sup"
                | "sub"
                | "kbd"
                | "code"
        ) {
            return Some((None, after_open_idx));
        }
        return None;
    }

    if tag_name == "br" {
        return Some((Some(InlineSpan::LineBreak), after_open_idx));
    }
    if tag_name == "img" {
        let alt = extract_html_attr(tag_full, "alt").unwrap_or_default();
        let span = if alt.is_empty() { None } else { Some(InlineSpan::Code(decode_html_entities(&alt))) };
        return Some((span, after_open_idx));
    }

    // Paired inline HTML tags (`<b>`, `<i>`, `<u>`, `<del>`, `<code>`, `<kbd>`, `<mark>`, `<sup>`, `<sub>`, `<a>`).
    let close_tok = format!("</{tag_name}>");
    let rest_after = &text[after_open_idx..];
    let rest_lower = rest_after.to_ascii_lowercase();
    if let Some(close_rel) = rest_lower.find(&close_tok) {
        let inner_raw = &rest_after[..close_rel];
        let end_idx = after_open_idx + close_rel + close_tok.len();
        let inner_clean = decode_html_entities(&strip_inline_html_tags(inner_raw));
        let mapped = match tag_name.as_str() {
            "b" | "strong" => Some(InlineSpan::Bold(inner_clean)),
            "i" | "em" => Some(InlineSpan::Italic(inner_clean)),
            "del" | "s" | "strike" => Some(InlineSpan::Strike(inner_clean)),
            "u" | "ins" => Some(InlineSpan::Underline(inner_clean)),
            "code" => Some(InlineSpan::Code(inner_clean)),
            "kbd" => Some(InlineSpan::Kbd(inner_clean)),
            "mark" => Some(InlineSpan::Highlight(inner_clean)),
            "sup" => Some(InlineSpan::Sup(inner_clean)),
            "sub" => Some(InlineSpan::Sub(inner_clean)),
            "a" => {
                let url = extract_html_attr(tag_full, "href").unwrap_or_default();
                let label =
                    if inner_clean.trim().is_empty() { extract_html_attr(inner_raw, "alt").unwrap_or_else(|| url.clone()) } else { inner_clean };
                Some(InlineSpan::Link { label, url })
            }
            _ => None,
        };
        if mapped.is_some() {
            return Some((mapped, end_idx));
        }
    }

    // Strip benign opening wrapper tags (`<span ...>`, `<font ...>`, etc.) while preserving content.
    if matches!(tag_name.as_str(), "span" | "font" | "div" | "p" | "center") {
        return Some((None, after_open_idx));
    }
    None
}

fn strip_inline_html_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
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
        assert!(matches!(&nodes[5].kind, MdBlockKind::Image { alt, src, .. } if alt == "Hero" && src == "docs/images/en/hero.png"));
        assert!(matches!(&nodes[6].kind, MdBlockKind::List(items) if items.len() == 2 && items[0].checked == Some(false)));
    }

    #[test]
    fn parses_github_html_blocks_and_inline_tags() {
        let md = "<!-- hidden note -->\n\n<div align=\"center\">\n<h1>TextCraft</h1>\n<img src=\"logo.png\" alt=\"Logo\" width=\"120\" />\n</div>\n\n<details>\n<summary>Show details</summary>\n\nInside **bold** body.\n</details>\n\n<table><tr><th>Key</th><th>Action</th></tr><tr><td><kbd>Ctrl</kbd></td><td><u>Save</u></td></tr></table>\n";
        let nodes = parse_markdown(md);
        assert!(matches!(nodes[0].kind, MdBlockKind::HtmlComment));
        assert!(matches!(&nodes[1].kind, MdBlockKind::Aligned { align: super::HtmlAlign::Center, children } if children.len() == 2));
        assert!(
            matches!(&nodes[2].kind, MdBlockKind::Details { summary, default_open: false, children } if summary == "Show details" && !children.is_empty())
        );
        assert!(matches!(&nodes[3].kind, MdBlockKind::Table { headers, rows, .. } if headers == &["Key", "Action"] && rows.len() == 1));

        let spans = parse_inlines("Press <kbd>Ctrl</kbd> + <u>S</u> &amp; <mark>fast</mark><br/>x<sup>2</sup>");
        assert!(spans.contains(&InlineSpan::Kbd("Ctrl".to_owned())));
        assert!(spans.contains(&InlineSpan::Underline("S".to_owned())));
        assert!(spans.contains(&InlineSpan::Highlight("fast".to_owned())));
        assert!(spans.contains(&InlineSpan::LineBreak));
        assert!(spans.contains(&InlineSpan::Sup("2".to_owned())));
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
