//! Line-range-tracked CommonMark + GFM + GitHub HTML Markdown AST parser powered by
//! `pulldown-cmark` and `html-escape`.
//!
//! Every [`MdNode`] records its exact inclusive zero-based source line span (`start_line..=end_line`)
//! so both Antigravity/GitHub-grade rendering (interactive checkbox writeback, viewport culling)
//! and Live WYSIWYG block editing map cleanly back to the underlying `ropey::Rope` with zero loss.

use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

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

/// One parsed shields.io / status badge rendered natively offline with GitHub flat-square fidelity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadgeItem {
    /// Left-hand key segment (e.g. `"written in"`), may be empty for single-segment badges.
    pub label: String,
    /// Right-hand value segment (e.g. `"Rust"`).
    pub message: String,
    /// Right-hand accent RGB color.
    pub color: [u8; 3],
    /// Left-hand label RGB color (defaults to shields.io `#555555`).
    pub label_color: [u8; 3],
    /// Whether `style=flat-square` was requested.
    pub flat_square: bool,
    /// Optional click-through link URL (`[![...](badge)](link)`).
    pub link_url: Option<String>,
    /// Accessible fallback alt text.
    pub alt: String,
}

/// One cell inside an HTML layout/gallery `<table>` (e.g. GitHub `README.md` 2-column image+caption cards).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlGridCell {
    /// HTML `colspan` attribute (defaults to `1`).
    pub colspan: u8,
    /// Optional percentage width parsed from `width="50%"`.
    pub width_pct: Option<u8>,
    /// Parsed child blocks inside this `<td>` (images, formatted paragraphs, lists, etc.).
    pub children: Vec<MdNode>,
}

/// Parsed top-level Markdown block payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlockKind {
    /// YAML frontmatter (`--- ... ---`) at the very top of the document.
    Frontmatter(Vec<(String, String)>),
    /// ATX, Setext, or HTML Heading (`#`..`######` or `<h1>`..`<h6>`).
    Heading { level: u8, text: String },
    /// Normal paragraph text.
    Paragraph(String),
    /// Standalone image block (`![alt](src)` or `<img src="..." width="..." height="...">`).
    Image { alt: String, src: String, width: Option<u32>, height: Option<u32>, link: Option<String> },
    /// Horizontal row of shields.io / status badges (`[![alt](https://img.shields.io/badge/...)](url)`).
    BadgeRow(Vec<BadgeItem>),
    /// Fenced or indented code block (` ```lang ... ``` ` or `~~~`).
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
    /// Rich HTML `<table>` grid whose cells contain block elements such as images and captions.
    HtmlGrid(Vec<Vec<HtmlGridCell>>),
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

/// Parses Markdown source text into line-range-tracked [`MdNode`] blocks using `pulldown-cmark`
/// for CommonMark + GFM + Math + Alerts, paired with GitHub HTML block container framing.
#[must_use]
pub fn parse_markdown(input: &str) -> Vec<MdNode> {
    parse_markdown_with_offset(input, 0, true)
}

fn parse_markdown_with_offset(input: &str, base_line: usize, allow_frontmatter: bool) -> Vec<MdNode> {
    let lines: Vec<&str> = input.lines().collect();
    let mut nodes = Vec::new();
    let mut i = 0usize;

    if allow_frontmatter && let Some((fm_node, next_i)) = try_parse_frontmatter(&lines, base_line) {
        nodes.push(fm_node);
        i = next_i;
    }

    let mut chunk_start: Option<usize> = None;
    let mut in_fence: Option<(u8, usize)> = None;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if let Some((fc, flen)) = in_fence {
            let cur = line.trim_start();
            if cur.bytes().take_while(|&b| b == fc).count() >= flen && cur.trim().bytes().all(|b| b == fc) {
                in_fence = None;
            }
            i += 1;
            continue;
        }

        if let Some((fc, flen)) = detect_fence_open(trimmed) {
            if chunk_start.is_none() {
                chunk_start = Some(i);
            }
            in_fence = Some((fc, flen));
            i += 1;
            continue;
        }

        if is_github_html_container_start(trimmed)
            && let Some((html_node, next_i)) = try_parse_html_special(&lines, i, base_line)
        {
            if let Some(cs) = chunk_start.take() {
                flush_cmark_chunk(&lines[cs..i], base_line + cs, &mut nodes);
            }
            nodes.push(html_node);
            i = next_i;
            continue;
        }

        if chunk_start.is_none() && !trimmed.is_empty() {
            chunk_start = Some(i);
        }
        i += 1;
    }

    if let Some(cs) = chunk_start {
        flush_cmark_chunk(&lines[cs..], base_line + cs, &mut nodes);
    }
    nodes
}

fn detect_fence_open(trimmed: &str) -> Option<(u8, usize)> {
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == first).count();
    (count >= 3).then_some((first, count))
}

fn try_parse_frontmatter(lines: &[&str], base_line: usize) -> Option<(MdNode, usize)> {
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
            return Some((MdNode { start_line: base_line, end_line: base_line + idx, kind: MdBlockKind::Frontmatter(fields) }, idx + 1));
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

fn cmark_options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_MATH | Options::ENABLE_GFM
}

fn compute_line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn byte_to_line(offset: usize, line_starts: &[usize], base_line: usize) -> usize {
    let local = line_starts.partition_point(|&s| s <= offset).saturating_sub(1);
    base_line + local
}

fn range_to_lines(range: &std::ops::Range<usize>, line_starts: &[usize], base_line: usize) -> (usize, usize) {
    let start = byte_to_line(range.start, line_starts, base_line);
    let end_byte = range.end.saturating_sub(1).max(range.start);
    let end = byte_to_line(end_byte, line_starts, base_line);
    (start, end.max(start))
}

fn flush_cmark_chunk(slice: &[&str], base_line: usize, out: &mut Vec<MdNode>) {
    let chunk = slice.join("\n");
    if chunk.trim().is_empty() {
        return;
    }
    let line_starts = compute_line_starts(&chunk);
    let mut state = CmarkCollector::new(&chunk, &line_starts, base_line, out);
    for (event, range) in Parser::new_ext(&chunk, cmark_options()).into_offset_iter() {
        state.handle(event, range);
    }
}

enum ActiveContainer {
    Heading {
        level: u8,
        start_byte: usize,
        text: String,
    },
    Paragraph {
        start_byte: usize,
        raw_text: String,
        standalone_image: Option<StandaloneImgCandidate>,
        badges: Vec<BadgeItem>,
        has_extra_text: bool,
    },
    CodeBlock {
        lang: String,
        code: String,
        start_byte: usize,
    },
    Quote {
        alert: Option<AlertKind>,
        start_byte: usize,
        lines: Vec<String>,
        current: String,
    },
    List {
        start_byte: usize,
        depth: u8,
        ordered_counters: Vec<Option<u64>>,
        entries: Vec<ListEntry>,
        active_item: Option<ActiveListItem>,
    },
    Table {
        start_byte: usize,
        alignments: Vec<TableAlign>,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        current_row: Vec<String>,
        cell: String,
        in_head: bool,
    },
}

struct ActiveListItem {
    line: usize,
    ordered_prefix: Option<String>,
    checked: Option<bool>,
    indent: u8,
    text: String,
}

struct StandaloneImgCandidate {
    alt: String,
    src: String,
    link: Option<String>,
}

struct CmarkCollector<'a> {
    chunk: &'a str,
    line_starts: &'a [usize],
    base_line: usize,
    out: &'a mut Vec<MdNode>,
    active: Option<ActiveContainer>,
    active_link_url: Option<String>,
    active_image_src: Option<(String, String)>,
    inline_depth_stack: Vec<InlineWrap>,
    math_block_in_para: Option<(String, std::ops::Range<usize>)>,
}

#[derive(Clone, Copy)]
enum InlineWrap {
    Strong,
    Emphasis,
    Strike,
    Link,
}

impl<'a> CmarkCollector<'a> {
    fn new(chunk: &'a str, line_starts: &'a [usize], base_line: usize, out: &'a mut Vec<MdNode>) -> Self {
        Self {
            chunk,
            line_starts,
            base_line,
            out,
            active: None,
            active_link_url: None,
            active_image_src: None,
            inline_depth_stack: Vec::new(),
            math_block_in_para: None,
        }
    }

    fn handle(&mut self, event: Event<'_>, range: std::ops::Range<usize>) {
        match event {
            Event::Start(tag) => self.on_start(tag, range),
            Event::End(tag_end) => self.on_end(tag_end, range),
            Event::Text(text) => self.on_text(&text),
            Event::Code(code) => self.on_inline_code(&code),
            Event::InlineMath(math) => self.on_inline_math(&math),
            Event::DisplayMath(math) => self.on_display_math(&math, range),
            Event::SoftBreak => self.on_soft_break(),
            Event::HardBreak => self.on_hard_break(),
            Event::Rule => {
                let (start_line, end_line) = range_to_lines(&range, self.line_starts, self.base_line);
                self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::Rule });
            }
            Event::TaskListMarker(checked) => {
                if let Some(ActiveContainer::List { active_item: Some(item), .. }) = self.active.as_mut() {
                    item.checked = Some(checked);
                }
            }
            Event::InlineHtml(html) | Event::Html(html) => self.on_raw_html(&html, &range),
            Event::FootnoteReference(r) => self.on_text(&format!("[^{r}]")),
        }
    }

    fn on_start(&mut self, tag: Tag<'_>, range: std::ops::Range<usize>) {
        match tag {
            Tag::Heading { level, .. } => {
                let lvl = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.active = Some(ActiveContainer::Heading { level: lvl, start_byte: range.start, text: String::new() });
            }
            Tag::Paragraph => {
                if self.active.is_none() {
                    self.active = Some(ActiveContainer::Paragraph {
                        start_byte: range.start,
                        raw_text: String::new(),
                        standalone_image: None,
                        badges: Vec::new(),
                        has_extra_text: false,
                    });
                }
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("").to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                if self.active.is_none() {
                    self.active = Some(ActiveContainer::CodeBlock { lang, code: String::new(), start_byte: range.start });
                }
            }
            Tag::BlockQuote(kind) => {
                if self.active.is_none() {
                    let alert = kind.map(map_cmark_alert);
                    self.active = Some(ActiveContainer::Quote { alert, start_byte: range.start, lines: Vec::new(), current: String::new() });
                }
            }
            Tag::List(first_num) => {
                if let Some(ActiveContainer::List { depth, ordered_counters, active_item, entries, .. }) = self.active.as_mut() {
                    if let Some(item) = active_item.take() {
                        entries.push(finish_list_item(item));
                    }
                    *depth = depth.saturating_add(1);
                    ordered_counters.push(first_num);
                } else {
                    self.active = Some(ActiveContainer::List {
                        start_byte: range.start,
                        depth: 0,
                        ordered_counters: vec![first_num],
                        entries: Vec::new(),
                        active_item: None,
                    });
                }
            }
            Tag::Item => {
                if let Some(ActiveContainer::List { depth, ordered_counters, active_item, entries, .. }) = self.active.as_mut() {
                    if let Some(prev) = active_item.take() {
                        entries.push(finish_list_item(prev));
                    }
                    let line = byte_to_line(range.start, self.line_starts, self.base_line);
                    let ordered_prefix = ordered_counters.last_mut().and_then(|opt| {
                        let n = (*opt)?;
                        *opt = Some(n.saturating_add(1));
                        Some(format!("{n}."))
                    });
                    *active_item = Some(ActiveListItem { line, ordered_prefix, checked: None, indent: (*depth).min(4), text: String::new() });
                }
            }
            Tag::Table(aligns) => {
                let alignments = aligns
                    .into_iter()
                    .map(|a| match a {
                        Alignment::Center => TableAlign::Center,
                        Alignment::Right => TableAlign::Right,
                        Alignment::Left | Alignment::None => TableAlign::Left,
                    })
                    .collect();
                self.active = Some(ActiveContainer::Table {
                    start_byte: range.start,
                    alignments,
                    headers: Vec::new(),
                    rows: Vec::new(),
                    current_row: Vec::new(),
                    cell: String::new(),
                    in_head: false,
                });
            }
            Tag::TableHead => {
                if let Some(ActiveContainer::Table { in_head, current_row, .. }) = self.active.as_mut() {
                    *in_head = true;
                    current_row.clear();
                }
            }
            Tag::TableRow => {
                if let Some(ActiveContainer::Table { current_row, .. }) = self.active.as_mut() {
                    current_row.clear();
                }
            }
            Tag::TableCell => {
                if let Some(ActiveContainer::Table { cell, .. }) = self.active.as_mut() {
                    cell.clear();
                }
            }
            Tag::Strong => {
                self.inline_depth_stack.push(InlineWrap::Strong);
                self.append_inline_str("**");
            }
            Tag::Emphasis => {
                self.inline_depth_stack.push(InlineWrap::Emphasis);
                self.append_inline_str("*");
            }
            Tag::Strikethrough => {
                self.inline_depth_stack.push(InlineWrap::Strike);
                self.append_inline_str("~~");
            }
            Tag::Link { dest_url, .. } => {
                self.inline_depth_stack.push(InlineWrap::Link);
                self.active_link_url = Some(dest_url.into_string());
                self.append_inline_str("[");
            }
            Tag::Image { dest_url, .. } => {
                self.active_image_src = Some((dest_url.into_string(), String::new()));
            }
            _ => {}
        }
    }

    fn on_end(&mut self, tag_end: TagEnd, range: std::ops::Range<usize>) {
        match tag_end {
            TagEnd::Heading(_) => {
                if let Some(ActiveContainer::Heading { level, start_byte, text }) = self.active.take() {
                    let (start_line, end_line) = range_to_lines(&(start_byte..range.end), self.line_starts, self.base_line);
                    self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::Heading { level, text: text.trim().to_owned() } });
                }
            }
            TagEnd::Paragraph => {
                if let Some((formula, math_range)) = self.math_block_in_para.take() {
                    let (start_line, end_line) = range_to_lines(&math_range, self.line_starts, self.base_line);
                    self.active = None;
                    self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::MathBlock(formula) });
                    return;
                }
                match self.active.as_mut() {
                    Some(ActiveContainer::Quote { lines, current, .. }) => {
                        let line_text = std::mem::take(current);
                        if !line_text.trim().is_empty() {
                            lines.push(line_text.trim().to_owned());
                        }
                    }
                    Some(ActiveContainer::Paragraph { .. }) => {
                        if let Some(ActiveContainer::Paragraph { start_byte, raw_text, standalone_image, badges, has_extra_text }) =
                            self.active.take()
                        {
                            let (start_line, end_line) = range_to_lines(&(start_byte..range.end), self.line_starts, self.base_line);
                            if !has_extra_text && !badges.is_empty() && standalone_image.is_none() {
                                self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::BadgeRow(badges) });
                            } else if !has_extra_text && let Some(img) = standalone_image {
                                self.out.push(MdNode {
                                    start_line,
                                    end_line,
                                    kind: MdBlockKind::Image { alt: img.alt, src: img.src, width: None, height: None, link: img.link },
                                });
                            } else if !raw_text.trim().is_empty() {
                                self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::Paragraph(raw_text.trim().to_owned()) });
                            }
                        }
                    }
                    _ => {}
                }
            }
            TagEnd::CodeBlock => {
                if let Some(ActiveContainer::CodeBlock { lang, mut code, start_byte }) = self.active.take() {
                    if code.ends_with('\n') {
                        code.pop();
                    }
                    let (start_line, end_line) = range_to_lines(&(start_byte..range.end), self.line_starts, self.base_line);
                    self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::CodeBlock { lang, code } });
                }
            }
            TagEnd::BlockQuote(_) => {
                if let Some(ActiveContainer::Quote { alert, start_byte, mut lines, current }) = self.active.take() {
                    if !current.trim().is_empty() {
                        lines.push(current.trim().to_owned());
                    }
                    let (start_line, end_line) = range_to_lines(&(start_byte..range.end), self.line_starts, self.base_line);
                    let kind = match alert {
                        Some(kind) => MdBlockKind::Alert { kind, lines },
                        None => MdBlockKind::Quote(lines),
                    };
                    self.out.push(MdNode { start_line, end_line, kind });
                }
            }
            TagEnd::Item => {
                if let Some(ActiveContainer::List { entries, active_item, .. }) = self.active.as_mut()
                    && let Some(item) = active_item.take()
                {
                    entries.push(finish_list_item(item));
                }
            }
            TagEnd::List(_) => {
                let mut finish_list = false;
                if let Some(ActiveContainer::List { depth, ordered_counters, entries, active_item, .. }) = self.active.as_mut() {
                    if let Some(item) = active_item.take() {
                        entries.push(finish_list_item(item));
                    }
                    let _ = ordered_counters.pop();
                    if *depth == 0 {
                        finish_list = true;
                    } else {
                        *depth -= 1;
                    }
                }
                if finish_list && let Some(ActiveContainer::List { start_byte, entries, .. }) = self.active.take() {
                    let (start_line, end_line) = range_to_lines(&(start_byte..range.end), self.line_starts, self.base_line);
                    if !entries.is_empty() {
                        self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::List(entries) });
                    }
                }
            }
            TagEnd::TableCell => {
                if let Some(ActiveContainer::Table { current_row, cell, .. }) = self.active.as_mut() {
                    current_row.push(std::mem::take(cell).trim().to_owned());
                }
            }
            TagEnd::TableHead => {
                if let Some(ActiveContainer::Table { headers, current_row, in_head, .. }) = self.active.as_mut() {
                    *headers = std::mem::take(current_row);
                    *in_head = false;
                }
            }
            TagEnd::TableRow => {
                if let Some(ActiveContainer::Table { rows, current_row, in_head, .. }) = self.active.as_mut()
                    && !*in_head
                {
                    rows.push(std::mem::take(current_row));
                }
            }
            TagEnd::Table => {
                if let Some(ActiveContainer::Table { start_byte, alignments, headers, rows, .. }) = self.active.take() {
                    let (start_line, end_line) = range_to_lines(&(start_byte..range.end), self.line_starts, self.base_line);
                    self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::Table { headers, alignments, rows } });
                }
            }
            TagEnd::Strong => {
                let _ = self.inline_depth_stack.pop();
                self.append_inline_str("**");
            }
            TagEnd::Emphasis => {
                let _ = self.inline_depth_stack.pop();
                self.append_inline_str("*");
            }
            TagEnd::Strikethrough => {
                let _ = self.inline_depth_stack.pop();
                self.append_inline_str("~~");
            }
            TagEnd::Link => {
                let _ = self.inline_depth_stack.pop();
                let url = self.active_link_url.take().unwrap_or_default();
                self.append_inline_str(&format!("]({url})"));
            }
            TagEnd::Image => {
                if let Some((src, alt)) = self.active_image_src.take() {
                    let link = self.active_link_url.clone();
                    if let Some(ActiveContainer::Paragraph { standalone_image, badges, raw_text, has_extra_text, .. }) = self.active.as_mut() {
                        if let Some(badge) = parse_shields_badge(&src, &alt, link.clone()) {
                            badges.push(badge);
                        } else if standalone_image.is_none() && badges.is_empty() && raw_text.trim().is_empty() && !*has_extra_text {
                            *standalone_image = Some(StandaloneImgCandidate { alt: alt.clone(), src: src.clone(), link });
                        } else {
                            *has_extra_text = true;
                        }
                    }
                    self.append_inline_str(&format!("![{alt}]({src})"));
                }
            }
            _ => {}
        }
        let _ = self.chunk;
    }

    fn on_text(&mut self, text: &str) {
        if let Some((_, ref mut alt)) = self.active_image_src {
            alt.push_str(text);
            return;
        }
        if let Some(ActiveContainer::Paragraph { has_extra_text, .. }) = self.active.as_mut()
            && !text.trim().is_empty()
        {
            *has_extra_text = true;
        }
        if let Some(ActiveContainer::CodeBlock { code, .. }) = self.active.as_mut() {
            code.push_str(text);
            return;
        }
        self.append_inline_str(text);
    }

    fn on_inline_code(&mut self, code: &str) {
        if let Some(ActiveContainer::Paragraph { has_extra_text, .. }) = self.active.as_mut() {
            *has_extra_text = true;
        }
        self.append_inline_str(&format!("`{code}`"));
    }

    fn on_inline_math(&mut self, math: &str) {
        if let Some(ActiveContainer::Paragraph { has_extra_text, .. }) = self.active.as_mut() {
            *has_extra_text = true;
        }
        self.append_inline_str(&format!("${math}$"));
    }

    fn on_display_math(&mut self, math: &str, range: std::ops::Range<usize>) {
        let trimmed = math.trim().to_owned();
        if matches!(self.active, Some(ActiveContainer::Paragraph { ref raw_text, .. }) if raw_text.trim().is_empty()) {
            self.math_block_in_para = Some((trimmed, range));
        } else if self.active.is_none() {
            let (start_line, end_line) = range_to_lines(&range, self.line_starts, self.base_line);
            self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::MathBlock(trimmed) });
        } else {
            self.append_inline_str(&format!("${trimmed}$"));
        }
    }

    fn on_soft_break(&mut self) {
        match self.active.as_mut() {
            Some(ActiveContainer::Quote { lines, current, .. }) => {
                let prev = std::mem::take(current);
                if !prev.trim().is_empty() {
                    lines.push(prev.trim().to_owned());
                }
            }
            Some(ActiveContainer::CodeBlock { code, .. }) => code.push('\n'),
            _ => self.append_inline_str(" "),
        }
    }

    fn on_hard_break(&mut self) {
        self.append_inline_str("<br/>");
    }

    fn on_raw_html(&mut self, html: &str, range: &std::ops::Range<usize>) {
        if self.active.is_none() {
            let trimmed = html.trim();
            if !trimmed.is_empty() && !trimmed.starts_with("<!--") {
                let collapsed = collapse_html_paragraph_lines(trimmed);
                if !parse_inlines(&collapsed).is_empty() {
                    let (start_line, end_line) = range_to_lines(range, self.line_starts, self.base_line);
                    self.out.push(MdNode { start_line, end_line, kind: MdBlockKind::Paragraph(collapsed) });
                }
            }
            return;
        }
        if let Some(ActiveContainer::Paragraph { has_extra_text, .. }) = self.active.as_mut()
            && !html.trim().is_empty()
        {
            *has_extra_text = true;
        }
        self.append_inline_str(html);
    }

    fn append_inline_str(&mut self, s: &str) {
        match self.active.as_mut() {
            Some(ActiveContainer::Heading { text, .. }) | Some(ActiveContainer::Paragraph { raw_text: text, .. }) => text.push_str(s),
            Some(ActiveContainer::Quote { current, .. }) => current.push_str(s),
            Some(ActiveContainer::List { active_item: Some(item), .. }) => item.text.push_str(s),
            Some(ActiveContainer::Table { cell, .. }) => cell.push_str(s),
            _ => {}
        }
    }
}

fn finish_list_item(item: ActiveListItem) -> ListEntry {
    ListEntry { line: item.line, ordered_prefix: item.ordered_prefix, checked: item.checked, indent: item.indent, text: item.text.trim().to_owned() }
}

const fn map_cmark_alert(kind: BlockQuoteKind) -> AlertKind {
    match kind {
        BlockQuoteKind::Note => AlertKind::Note,
        BlockQuoteKind::Tip => AlertKind::Tip,
        BlockQuoteKind::Important => AlertKind::Important,
        BlockQuoteKind::Warning => AlertKind::Warning,
        BlockQuoteKind::Caution => AlertKind::Caution,
    }
}

fn is_github_html_container_start(trimmed: &str) -> bool {
    if !trimmed.starts_with('<') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("<!--")
        || lower.starts_with("<details")
        || lower.starts_with("<div")
        || lower.starts_with("<center")
        || lower == "<p>"
        || lower.starts_with("<p>")
        || lower.starts_with("<p ")
        || lower.starts_with("<table")
        || lower.starts_with("<blockquote")
        || lower.starts_with("<ul")
        || lower.starts_with("<ol")
        || lower.starts_with("<img ")
        || (lower.starts_with("<a ") && lower.contains("<img "))
        || matches!(lower.as_str(), "<hr>" | "<hr/>" | "<hr />")
        || (lower.starts_with("<h") && lower.as_bytes().get(2).is_some_and(|b| (b'1'..=b'6').contains(b)))
}

fn try_parse_html_special(lines: &[&str], i: usize, base_line: usize) -> Option<(MdNode, usize)> {
    let trimmed = lines[i].trim();
    let lower = trimmed.to_ascii_lowercase();

    if matches!(lower.as_str(), "<hr>" | "<hr/>" | "<hr />") {
        return Some((MdNode { start_line: base_line + i, end_line: base_line + i, kind: MdBlockKind::Rule }, i + 1));
    }

    if let Some((level, text)) = parse_html_heading(trimmed) {
        return Some((MdNode { start_line: base_line + i, end_line: base_line + i, kind: MdBlockKind::Heading { level, text } }, i + 1));
    }

    if let Some(img) = parse_html_standalone_image(trimmed) {
        return Some((
            MdNode {
                start_line: base_line + i,
                end_line: base_line + i,
                kind: MdBlockKind::Image { alt: img.alt, src: img.src, width: img.width, height: img.height, link: img.link },
            },
            i + 1,
        ));
    }

    if lower.starts_with("<!--") {
        let mut idx = i;
        while idx < lines.len() {
            if lines[idx].contains("-->") {
                return Some((MdNode { start_line: base_line + i, end_line: base_line + idx, kind: MdBlockKind::HtmlComment }, idx + 1));
            }
            idx += 1;
        }
        return Some((
            MdNode { start_line: base_line + i, end_line: base_line + lines.len().saturating_sub(1), kind: MdBlockKind::HtmlComment },
            lines.len(),
        ));
    }

    if lower.starts_with("<details") {
        return parse_html_details(lines, i, base_line);
    }

    if lower == "<p>" || lower.starts_with("<p>") || lower.starts_with("<p ") {
        return parse_html_paragraph(lines, i, base_line);
    }

    if lower.starts_with("<div") || lower.starts_with("<center") {
        return parse_html_aligned_container(lines, i, base_line);
    }

    if lower.starts_with("<table") {
        return parse_html_table(lines, i, base_line);
    }

    if lower.starts_with("<blockquote") {
        let (inner, end_i) = collect_html_tag_block(lines, i, "blockquote");
        let quote_lines: Vec<String> = inner.lines().map(|l| strip_simple_block_wrappers(l.trim())).filter(|l| !l.is_empty()).collect();
        return Some((
            MdNode { start_line: base_line + i, end_line: base_line + end_i.saturating_sub(1), kind: MdBlockKind::Quote(quote_lines) },
            end_i,
        ));
    }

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
                    line: base_line + i + idx,
                    ordered_prefix: ordered.then(|| format!("{}.", idx + 1)),
                    checked: None,
                    indent: 0,
                    text: decode_html_entities(text.trim()),
                })
                .collect();
            return Some((
                MdNode { start_line: base_line + i, end_line: base_line + end_i.saturating_sub(1), kind: MdBlockKind::List(entries) },
                end_i,
            ));
        }
    }

    None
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

fn parse_html_standalone_image(trimmed: &str) -> Option<ParsedImage> {
    let lower = trimmed.to_ascii_lowercase();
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

fn parse_html_details(lines: &[&str], start: usize, base_line: usize) -> Option<(MdNode, usize)> {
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
    let children = parse_markdown_with_offset(&body, base_line + start, false);
    Some((
        MdNode {
            start_line: base_line + start,
            end_line: base_line + end_i.saturating_sub(1),
            kind: MdBlockKind::Details { summary, default_open, children },
        },
        end_i,
    ))
}

fn parse_html_paragraph(lines: &[&str], start: usize, base_line: usize) -> Option<(MdNode, usize)> {
    let first = lines[start].trim();
    let explicit_align = extract_html_attr(first, "align").and_then(|v| match v.to_ascii_lowercase().as_str() {
        "center" => Some(HtmlAlign::Center),
        "right" => Some(HtmlAlign::Right),
        "left" => Some(HtmlAlign::Left),
        _ => None,
    });
    let (inner, end_i) = collect_html_tag_block(lines, start, "p");
    let collapsed = collapse_html_paragraph_lines(&inner);
    let start_line = base_line + start;
    let end_line = base_line + end_i.saturating_sub(1);
    if collapsed.is_empty() {
        return Some((MdNode { start_line, end_line, kind: MdBlockKind::HtmlComment }, end_i));
    }
    let para = MdNode { start_line, end_line, kind: MdBlockKind::Paragraph(collapsed) };
    let node = match explicit_align {
        Some(align) => MdNode { start_line, end_line, kind: MdBlockKind::Aligned { align, children: vec![para] } },
        None => para,
    };
    Some((node, end_i))
}

fn collapse_html_paragraph_lines(raw: &str) -> String {
    raw.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Parses a shields.io badge image URL (`https://img.shields.io/badge/<label>-<msg>-<color>?...`)
/// into a pure-Rust [`BadgeItem`] rendered offline with GitHub flat-square fidelity.
#[must_use]
pub fn parse_shields_badge(img_url: &str, alt: &str, link_url: Option<String>) -> Option<BadgeItem> {
    let lower = img_url.to_ascii_lowercase();
    let badge_pos = lower.find("shields.io/badge/")?;
    let rest = &img_url[badge_pos + "shields.io/badge/".len()..];
    let (spec_raw, query) = rest.split_once('?').unwrap_or((rest, ""));

    let mut flat_square = false;
    let mut query_color: Option<[u8; 3]> = None;
    let mut label_color: [u8; 3] = [0x55, 0x55, 0x55];
    let mut query_label: Option<String> = None;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k.to_ascii_lowercase().as_str() {
                "style" if v.eq_ignore_ascii_case("flat-square") => flat_square = true,
                "color" => query_color = parse_shields_color(v),
                "labelcolor" => {
                    if let Some(c) = parse_shields_color(v) {
                        label_color = c;
                    }
                }
                "label" => query_label = Some(percent_decode_utf8(v)),
                _ => {}
            }
        }
    }

    // Shields.io escapes literal `-` as `--` and literal `_` as `__`, while single `_` becomes space.
    let masked = spec_raw.replace("--", "\x01").replace("__", "\x02");
    let parts: Vec<&str> = masked.split('-').collect();
    let unmask = |s: &str| percent_decode_utf8(&s.replace('\x01', "-").replace('_', " ").replace('\x02', "_"));

    let (label, message, path_color) = match parts.as_slice() {
        [only] => (String::new(), unmask(only), None),
        [a, b] => {
            if let Some(c) = parse_shields_color(b) {
                (String::new(), unmask(a), Some(c))
            } else {
                (unmask(a), unmask(b), None)
            }
        }
        many => {
            let last = many[many.len() - 1];
            let msg = many[many.len() - 2];
            let lbl = many[..many.len() - 2].join("-");
            (unmask(&lbl), unmask(msg), parse_shields_color(last))
        }
    };

    let final_label = query_label.unwrap_or(label);
    let final_color = query_color.or(path_color).unwrap_or([0x2B, 0x45, 0x8F]);
    if final_label.is_empty() && message.is_empty() {
        return None;
    }
    Some(BadgeItem { label: final_label, message, color: final_color, label_color, flat_square, link_url, alt: alt.to_owned() })
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_shields_color(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() == 6
        && let (Some(r), Some(g), Some(b)) =
            (u8::from_str_radix(&s[0..2], 16).ok(), u8::from_str_radix(&s[2..4], 16).ok(), u8::from_str_radix(&s[4..6], 16).ok())
    {
        return Some([r, g, b]);
    }
    if s.len() == 3
        && let (Some(r), Some(g), Some(b)) = (hex_nibble(s.as_bytes()[0]), hex_nibble(s.as_bytes()[1]), hex_nibble(s.as_bytes()[2]))
    {
        return Some([r * 17, g * 17, b * 17]);
    }
    match s.to_ascii_lowercase().as_str() {
        "brightgreen" | "success" => Some([0x4C, 0xC6, 0x1E]),
        "green" => Some([0x97, 0xCA, 0x00]),
        "yellowgreen" => Some([0xA4, 0xA6, 0x1D]),
        "yellow" => Some([0xDF, 0xB3, 0x17]),
        "orange" | "important" => Some([0xFE, 0x7D, 0x37]),
        "red" | "critical" => Some([0xE0, 0x5D, 0x44]),
        "blue" | "informational" => Some([0x00, 0x7E, 0xC6]),
        "lightgrey" | "lightgray" | "inactive" => Some([0x9F, 0x9F, 0x9F]),
        "blueviolet" => Some([0x8A, 0x2B, 0xE2]),
        _ => None,
    }
}

fn parse_html_aligned_container(lines: &[&str], start: usize, base_line: usize) -> Option<(MdNode, usize)> {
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
    let children = parse_markdown_with_offset(&inner, base_line + start, false);
    if children.is_empty() && align == HtmlAlign::Left {
        return Some((
            MdNode { start_line: base_line + start, end_line: base_line + end_i.saturating_sub(1), kind: MdBlockKind::HtmlComment },
            end_i,
        ));
    }
    Some((
        MdNode { start_line: base_line + start, end_line: base_line + end_i.saturating_sub(1), kind: MdBlockKind::Aligned { align, children } },
        end_i,
    ))
}

fn parse_html_table(lines: &[&str], start: usize, base_line: usize) -> Option<(MdNode, usize)> {
    let (inner, end_i) = collect_html_tag_block(lines, start, "table");
    let tr_blocks = extract_html_tag_contents(&inner, "tr");
    if tr_blocks.is_empty() {
        return None;
    }
    let has_th = tr_blocks.iter().any(|tr| !extract_html_tag_contents(tr, "th").is_empty());
    let has_rich_td = !has_th && tr_blocks.iter().any(|tr| html_contains_rich_cell_block(tr));
    if has_rich_td {
        let mut grid_rows = Vec::new();
        for tr in &tr_blocks {
            let td_tags = extract_html_tags_with_open(tr, "td");
            if td_tags.is_empty() {
                continue;
            }
            let cells: Vec<HtmlGridCell> = td_tags
                .into_iter()
                .map(|(open_tag, body)| {
                    let colspan = extract_html_attr(&open_tag, "colspan").and_then(|v| v.parse::<u8>().ok()).unwrap_or(1).clamp(1, 6);
                    let width_pct = extract_html_attr(&open_tag, "width")
                        .and_then(|v| v.trim().strip_suffix('%').and_then(|n| n.parse::<u8>().ok()))
                        .filter(|&n| (1..=100).contains(&n));
                    let normalized = normalize_html_cell_body(&body);
                    let children = parse_markdown_with_offset(&normalized, base_line + start, false);
                    HtmlGridCell { colspan, width_pct, children }
                })
                .collect();
            grid_rows.push(cells);
        }
        if !grid_rows.is_empty() {
            return Some((
                MdNode { start_line: base_line + start, end_line: base_line + end_i.saturating_sub(1), kind: MdBlockKind::HtmlGrid(grid_rows) },
                end_i,
            ));
        }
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
    Some((
        MdNode {
            start_line: base_line + start,
            end_line: base_line + end_i.saturating_sub(1),
            kind: MdBlockKind::Table { headers, alignments, rows },
        },
        end_i,
    ))
}

fn html_contains_rich_cell_block(tr: &str) -> bool {
    let lower = tr.to_ascii_lowercase();
    lower.contains("<img ")
        || lower.contains("<p>")
        || lower.contains("<p ")
        || lower.contains("<div")
        || lower.contains("<ul")
        || lower.contains("<ol")
        || lower.contains("<blockquote")
        || lower.contains("<pre")
}

fn normalize_html_cell_body(raw: &str) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if matches!(lower.as_str(), "<br>" | "<br/>" | "<br />") {
            out_lines.push(String::new());
            continue;
        }
        if lower.contains("<img ") && (lower.contains("<br>") || lower.contains("<br/>") || lower.contains("<br />")) {
            let split = trimmed.replace("<br>", "\n\n").replace("<br/>", "\n\n").replace("<br />", "\n\n");
            for part in split.lines() {
                out_lines.push(part.trim().to_owned());
            }
        } else {
            out_lines.push(trimmed.to_owned());
        }
    }
    out_lines.join("\n")
}

fn extract_html_tags_with_open(html: &str, tag: &str) -> Vec<(String, String)> {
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
        let open_tag = html[pos..=pos + gt_rel].to_owned();
        let content_start = pos + gt_rel + 1;
        let Some(close_rel) = lower[content_start..].find(&close) else {
            break;
        };
        out.push((open_tag, html[content_start..content_start + close_rel].to_owned()));
        cursor = content_start + close_rel + close.len();
    }
    out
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

/// Decodes all standard HTML5 named and numeric character references via `html-escape`.
#[must_use]
pub fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    html_escape::decode_html_entities(input).into_owned()
}

/// Parses inline Markdown & GitHub HTML spans via `pulldown-cmark` (`**bold**`, `*italic*`,
/// `***bold italic***`, `~~strike~~`, `` `code` ``, `$math$`, `[links](url)`, `<kbd>`, `<u>`,
/// `<mark>`, `<sup>`, `<sub>`, `<br>`, `[![badge](img)](url)`).
#[must_use]
pub fn parse_inlines(text: &str) -> Vec<InlineSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    let opts = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH | Options::ENABLE_FOOTNOTES;
    let mut state = InlineCollector::default();
    for event in Parser::new_ext(text, opts) {
        state.handle(event);
    }
    state.finish()
}

#[derive(Default)]
struct InlineCollector {
    out: Vec<InlineSpan>,
    bold: u8,
    italic: u8,
    strike: u8,
    underline: u8,
    kbd: u8,
    highlight: u8,
    sup: u8,
    sub: u8,
    html_code: u8,
    link: Option<(String, String)>,
    image_alt: Option<String>,
}

impl InlineCollector {
    fn handle(&mut self, event: Event<'_>) {
        match event {
            Event::Start(Tag::Strong) => self.bold = self.bold.saturating_add(1),
            Event::End(TagEnd::Strong) => self.bold = self.bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => self.italic = self.italic.saturating_add(1),
            Event::End(TagEnd::Emphasis) => self.italic = self.italic.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => self.strike = self.strike.saturating_add(1),
            Event::End(TagEnd::Strikethrough) => self.strike = self.strike.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => {
                self.link = Some((dest_url.into_string(), String::new()));
            }
            Event::End(TagEnd::Link) => {
                if let Some((url, label)) = self.link.take() {
                    let final_label = if label.trim().is_empty() { url.clone() } else { label };
                    self.out.push(InlineSpan::Link { label: final_label, url });
                }
            }
            Event::Start(Tag::Image { .. }) => {
                self.image_alt = Some(String::new());
            }
            Event::End(TagEnd::Image) => {
                if let Some(alt) = self.image_alt.take() {
                    if let Some((_, ref mut link_label)) = self.link {
                        link_label.push_str(&alt);
                    } else if !alt.is_empty() {
                        self.out.push(InlineSpan::Code(alt));
                    }
                }
            }
            Event::Text(t) => self.push_text(&t),
            Event::Code(c) => {
                if let Some((_, ref mut link_label)) = self.link {
                    link_label.push_str(&c);
                } else {
                    self.out.push(InlineSpan::Code(c.into_string()));
                }
            }
            Event::InlineMath(m) | Event::DisplayMath(m) => {
                self.out.push(InlineSpan::Math(beautify_math(&m)));
            }
            Event::SoftBreak => self.push_text(" "),
            Event::HardBreak => self.out.push(InlineSpan::LineBreak),
            Event::InlineHtml(html) | Event::Html(html) => self.handle_inline_html(&html),
            Event::FootnoteReference(r) => self.out.push(InlineSpan::Sup(format!("[{r}]"))),
            _ => {}
        }
    }

    fn push_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if let Some(ref mut alt) = self.image_alt {
            alt.push_str(s);
            return;
        }
        if let Some((_, ref mut link_label)) = self.link {
            link_label.push_str(s);
            return;
        }
        let owned = s.to_owned();
        let span = if self.kbd > 0 {
            InlineSpan::Kbd(owned)
        } else if self.html_code > 0 {
            InlineSpan::Code(owned)
        } else if self.highlight > 0 {
            InlineSpan::Highlight(owned)
        } else if self.underline > 0 {
            InlineSpan::Underline(owned)
        } else if self.sup > 0 {
            InlineSpan::Sup(owned)
        } else if self.sub > 0 {
            InlineSpan::Sub(owned)
        } else if self.strike > 0 {
            InlineSpan::Strike(owned)
        } else if self.bold > 0 && self.italic > 0 {
            InlineSpan::BoldItalic(owned)
        } else if self.bold > 0 {
            InlineSpan::Bold(owned)
        } else if self.italic > 0 {
            InlineSpan::Italic(owned)
        } else {
            InlineSpan::Text(owned)
        };
        self.out.push(span);
    }

    fn handle_inline_html(&mut self, raw: &str) {
        let mut cursor = 0usize;
        while cursor < raw.len() {
            if let Some(lt_rel) = raw[cursor..].find('<') {
                let lt = cursor + lt_rel;
                if lt > cursor {
                    let decoded = decode_html_entities(&raw[cursor..lt]);
                    self.push_text(&decoded);
                }
                if let Some(gt_rel) = raw[lt..].find('>') {
                    let tag = &raw[lt..=lt + gt_rel];
                    self.handle_single_html_tag(tag);
                    cursor = lt + gt_rel + 1;
                } else {
                    let decoded = decode_html_entities(&raw[lt..]);
                    self.push_text(&decoded);
                    break;
                }
            } else {
                let decoded = decode_html_entities(&raw[cursor..]);
                self.push_text(&decoded);
                break;
            }
        }
    }

    fn handle_single_html_tag(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.starts_with("<!--") {
            return;
        }
        let inner = trimmed.trim_start_matches('<').trim_end_matches('>').trim();
        if inner.is_empty() {
            return;
        }
        let closing = inner.starts_with('/');
        let tag_name = inner.trim_start_matches('/').split(|c: char| c.is_ascii_whitespace() || c == '/').next().unwrap_or("").to_ascii_lowercase();
        match (closing, tag_name.as_str()) {
            (false, "br") => self.out.push(InlineSpan::LineBreak),
            (false, "img") => {
                if let Some(alt) = extract_html_attr(trimmed, "alt").filter(|a| !a.is_empty()) {
                    let decoded = decode_html_entities(&alt);
                    if let Some((_, ref mut link_label)) = self.link {
                        link_label.push_str(&decoded);
                    } else {
                        self.out.push(InlineSpan::Code(decoded));
                    }
                }
            }
            (false, "a") => {
                let url = extract_html_attr(trimmed, "href").unwrap_or_default();
                self.link = Some((url, String::new()));
            }
            (true, "a") => {
                if let Some((url, label)) = self.link.take() {
                    let final_label = if label.trim().is_empty() { url.clone() } else { label };
                    self.out.push(InlineSpan::Link { label: final_label, url });
                }
            }
            (false, "b" | "strong") => self.bold = self.bold.saturating_add(1),
            (true, "b" | "strong") => self.bold = self.bold.saturating_sub(1),
            (false, "i" | "em") => self.italic = self.italic.saturating_add(1),
            (true, "i" | "em") => self.italic = self.italic.saturating_sub(1),
            (false, "del" | "s" | "strike") => self.strike = self.strike.saturating_add(1),
            (true, "del" | "s" | "strike") => self.strike = self.strike.saturating_sub(1),
            (false, "u" | "ins") => self.underline = self.underline.saturating_add(1),
            (true, "u" | "ins") => self.underline = self.underline.saturating_sub(1),
            (false, "kbd") => self.kbd = self.kbd.saturating_add(1),
            (true, "kbd") => self.kbd = self.kbd.saturating_sub(1),
            (false, "mark") => self.highlight = self.highlight.saturating_add(1),
            (true, "mark") => self.highlight = self.highlight.saturating_sub(1),
            (false, "sup") => self.sup = self.sup.saturating_add(1),
            (true, "sup") => self.sup = self.sup.saturating_sub(1),
            (false, "sub") => self.sub = self.sub.saturating_add(1),
            (true, "sub") => self.sub = self.sub.saturating_sub(1),
            (false, "code") => self.html_code = self.html_code.saturating_add(1),
            (true, "code") => self.html_code = self.html_code.saturating_sub(1),
            _ => {}
        }
    }

    fn finish(mut self) -> Vec<InlineSpan> {
        if let Some((url, label)) = self.link.take() {
            let final_label = if label.trim().is_empty() { url.clone() } else { label };
            self.out.push(InlineSpan::Link { label: final_label, url });
        }
        self.out
    }
}

/// Converts common LaTeX math commands into clean Unicode typography for pure-Rust rendering.
#[must_use]
pub fn beautify_math(raw: &str) -> String {
    let mut s = raw.trim().to_owned();
    s = replace_tex_frac(&s);
    s = replace_tex_sqrt_braced(&s);
    for (tex, uni) in [
        (r"\mathbb{R}", "ℝ"),
        (r"\mathbb{N}", "ℕ"),
        (r"\mathbb{Z}", "ℤ"),
        (r"\mathbb{C}", "ℂ"),
        (r"\qquad", "    "),
        (r"\quad", "  "),
        (r"\,", " "),
        (r"\;", " "),
        (r"\alpha", "α"),
        (r"\beta", "β"),
        (r"\gamma", "γ"),
        (r"\delta", "δ"),
        (r"\Delta", "Δ"),
        (r"\epsilon", "ε"),
        (r"\varphi", "φ"),
        (r"\phi", "ϕ"),
        (r"\theta", "θ"),
        (r"\lambda", "λ"),
        (r"\mu", "μ"),
        (r"\pi", "π"),
        (r"\rho", "ρ"),
        (r"\sigma", "σ"),
        (r"\Sigma", "Σ"),
        (r"\tau", "τ"),
        (r"\omega", "ω"),
        (r"\Omega", "Ω"),
        (r"\infty", "∞"),
        (r"\partial", "∂"),
        (r"\nabla", "∇"),
        (r"\sum", "∑"),
        (r"\prod", "∏"),
        (r"\int", "∫"),
        (r"\sqrt", "√"),
        (r"\pm", "±"),
        (r"\times", "×"),
        (r"\cdot", "·"),
        (r"\div", "÷"),
        (r"\leq", "≤"),
        (r"\geq", "≥"),
        (r"\le", "≤"),
        (r"\ge", "≥"),
        (r"\neq", "≠"),
        (r"\ne", "≠"),
        (r"\approx", "≈"),
        (r"\equiv", "≡"),
        (r"\rightarrow", "→"),
        (r"\leftarrow", "←"),
        (r"\Rightarrow", "⇒"),
        (r"\Leftrightarrow", "⇔"),
        (r"\iff", "⇔"),
        (r"\to", "→"),
        (r"\notin", "∉"),
        (r"\in", "∈"),
        (r"\subset", "⊂"),
        (r"\subseteq", "⊆"),
        (r"\cup", "∪"),
        (r"\cap", "∩"),
        (r"\emptyset", "∅"),
        (r"\forall", "∀"),
        (r"\exists", "∃"),
        (r"\ldots", "…"),
        (r"\cdots", "⋯"),
        (r"\dots", "…"),
    ] {
        s = s.replace(tex, uni);
    }
    prettify_braced_scripts(&s)
}

fn read_braced_group(s: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    for (rel, ch) in s[start..].char_indices() {
        match ch {
            '{' => depth = depth.saturating_add(1),
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let end = start + rel;
                    return Some((&s[start + 1..end], end + 1));
                }
            }
            _ => {}
        }
    }
    None
}

fn replace_tex_frac(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut idx = 0usize;
    while let Some(rel) = input[idx..].find(r"\frac{") {
        let pos = idx + rel;
        out.push_str(&input[idx..pos]);
        if let Some((num, after_num)) = read_braced_group(input, pos + 5)
            && let Some((den, after_den)) = read_braced_group(input, after_num)
        {
            out.push_str(num.trim());
            out.push_str(" / ");
            out.push_str(den.trim());
            idx = after_den;
            continue;
        }
        out.push_str(r"\frac");
        idx = pos + 5;
    }
    out.push_str(&input[idx..]);
    out
}

fn replace_tex_sqrt_braced(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut idx = 0usize;
    while let Some(rel) = input[idx..].find(r"\sqrt{") {
        let pos = idx + rel;
        out.push_str(&input[idx..pos]);
        if let Some((inner, after)) = read_braced_group(input, pos + 5) {
            out.push('√');
            out.push('(');
            out.push_str(inner.trim());
            out.push(')');
            idx = after;
            continue;
        }
        out.push_str(r"\sqrt");
        idx = pos + 5;
    }
    out.push_str(&input[idx..]);
    out
}

fn to_superscript_char(ch: char) -> Option<char> {
    match ch {
        '0' => Some('⁰'),
        '1' => Some('¹'),
        '2' => Some('²'),
        '3' => Some('³'),
        '4' => Some('⁴'),
        '5' => Some('⁵'),
        '6' => Some('⁶'),
        '7' => Some('⁷'),
        '8' => Some('⁸'),
        '9' => Some('⁹'),
        '+' => Some('⁺'),
        '-' => Some('⁻'),
        '=' => Some('⁼'),
        '(' => Some('⁽'),
        ')' => Some('⁾'),
        'n' => Some('ⁿ'),
        'i' => Some('ⁱ'),
        ' ' => Some(' '),
        _ => None,
    }
}

fn to_subscript_char(ch: char) -> Option<char> {
    match ch {
        '0' => Some('₀'),
        '1' => Some('₁'),
        '2' => Some('₂'),
        '3' => Some('₃'),
        '4' => Some('₄'),
        '5' => Some('₅'),
        '6' => Some('₆'),
        '7' => Some('₇'),
        '8' => Some('₈'),
        '9' => Some('₉'),
        '+' => Some('₊'),
        '-' => Some('₋'),
        '=' => Some('₌'),
        '(' => Some('₍'),
        ')' => Some('₎'),
        'a' => Some('ₐ'),
        'e' => Some('ₑ'),
        'h' => Some('ₕ'),
        'i' => Some('ᵢ'),
        'j' => Some('ⱼ'),
        'k' => Some('ₖ'),
        'l' => Some('ₗ'),
        'm' => Some('ₘ'),
        'n' => Some('ₙ'),
        'o' => Some('ₒ'),
        'p' => Some('ₚ'),
        'r' => Some('ᵣ'),
        's' => Some('ₛ'),
        't' => Some('ₜ'),
        'u' => Some('ᵤ'),
        'v' => Some('ᵥ'),
        'x' => Some('ₓ'),
        ' ' => Some(' '),
        _ => None,
    }
}

fn prettify_braced_scripts(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut idx = 0usize;
    let bytes = input.as_bytes();
    while idx < input.len() {
        let marker = bytes[idx];
        if (marker == b'^' || marker == b'_')
            && let Some((inner, after)) = read_braced_group(input, idx + 1)
        {
            let trimmed = inner.trim();
            let mapped: Option<String> =
                if marker == b'^' { trimmed.chars().map(to_superscript_char).collect() } else { trimmed.chars().map(to_subscript_char).collect() };
            if let Some(pretty) = mapped
                && !pretty.is_empty()
            {
                out.push_str(&pretty);
            } else {
                out.push(char::from(marker));
                if trimmed.chars().count() == 1 {
                    out.push_str(trimmed);
                } else {
                    out.push('(');
                    out.push_str(trimmed);
                    out.push(')');
                }
            }
            idx = after;
            continue;
        }
        if let Some(ch) = input[idx..].chars().next() {
            out.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }
    out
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
        AlertKind, InlineSpan, MdBlockKind, TableAlign, beautify_math, compute_markdown_stats, decode_html_entities, parse_inlines, parse_markdown,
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
        assert_eq!(decode_html_entities("A &mdash; B &#x2713;"), "A — B ✓");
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
        assert_eq!(beautify_math(r"10^{-6}"), "10⁻⁶");
        assert_eq!(beautify_math(r"\sum_{i=1}^{n} \frac{1}{\lambda} \in \mathbb{R}"), "∑ᵢ₌₁ⁿ 1 / λ ∈ ℝ");

        let stats = compute_markdown_stats("Hello world 中文测试");
        assert_eq!(stats.words, 6);
        assert_eq!(toggle_task_checkbox_in_line("- [ ] Ship it"), Some("- [x] Ship it".to_owned()));
        assert_eq!(toggle_task_checkbox_in_line("- [x] Ship it"), Some("- [ ] Ship it".to_owned()));
    }

    #[test]
    fn parses_github_readme_hero_badges_and_nav() {
        let md = r##"<div align="center">

<img src="docs/images/icon.png" alt="TextCraft" width="128" height="128">

# TextCraft

**A fast plain text editor.**

<p><strong>English</strong> · <a href="README.zh-CN.md">简体中文</a></p>

[![written in Rust](https://img.shields.io/badge/written%20in-Rust-2B458F?style=flat-square)](Cargo.toml)
[![license MIT / Apache-2.0](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-2B458F?style=flat-square)](LICENSE-MIT)

<p>
  <a href="#a-tour">A tour</a> ·
  <a href="#why-textcraft">Why TextCraft</a>
</p>

<img src="docs/images/en/hero.png" alt="Hero" width="100%">

</div>
"##;
        let nodes = parse_markdown(md);
        assert_eq!(nodes.len(), 1);
        let MdBlockKind::Aligned { align: super::HtmlAlign::Center, children } = &nodes[0].kind else {
            panic!("expected centered hero container");
        };
        assert!(matches!(&children[0].kind, MdBlockKind::Image { src, width: Some(128), height: Some(128), .. } if src == "docs/images/icon.png"));
        assert!(matches!(&children[1].kind, MdBlockKind::Heading { level: 1, text } if text == "TextCraft"));
        assert!(matches!(&children[2].kind, MdBlockKind::Paragraph(_)));
        let MdBlockKind::Paragraph(lang_p) = &children[3].kind else {
            panic!("expected language switcher <p>");
        };
        let lang_spans = parse_inlines(lang_p);
        assert!(lang_spans.contains(&InlineSpan::Bold("English".to_owned())));
        assert!(lang_spans.contains(&InlineSpan::Link { label: "简体中文".to_owned(), url: "README.zh-CN.md".to_owned() }));
        let MdBlockKind::BadgeRow(badges) = &children[4].kind else {
            panic!("expected shields.io badge row");
        };
        assert_eq!(badges.len(), 2);
        assert_eq!(badges[0].label, "written in");
        assert_eq!(badges[0].message, "Rust");
        assert_eq!(badges[0].color, [0x2B, 0x45, 0x8F]);
        assert!(badges[0].flat_square);
        assert_eq!(badges[1].message, "MIT / Apache-2.0");

        let MdBlockKind::Paragraph(nav_p) = &children[5].kind else {
            panic!("expected navigation <p>");
        };
        let nav_spans = parse_inlines(nav_p);
        assert!(nav_spans.contains(&InlineSpan::Link { label: "A tour".to_owned(), url: "#a-tour".to_owned() }));
        assert!(nav_spans.contains(&InlineSpan::Link { label: "Why TextCraft".to_owned(), url: "#why-textcraft".to_owned() }));
        assert!(matches!(&children[6].kind, MdBlockKind::Image { src, .. } if src == "docs/images/en/hero.png"));
    }

    #[test]
    fn parses_github_readme_tour_html_grid() {
        let md = r##"<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-diff.png" alt="Diff" width="100%">
      <br>
      <strong>Side-by-Side Diff Viewer.</strong> Inline highlights with <code>F7</code>.
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/en/tour-split.png" alt="Split" width="100%">
      <br>
      <strong>Flexible Split Panes.</strong> Multi-pane editing.
    </td>
  </tr>
</table>
"##;
        let nodes = parse_markdown(md);
        assert_eq!(nodes.len(), 1);
        let MdBlockKind::HtmlGrid(rows) = &nodes[0].kind else {
            panic!("expected tour HtmlGrid");
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].len(), 2);
        assert_eq!(rows[0][0].width_pct, Some(50));
        assert!(matches!(&rows[0][0].children[0].kind, MdBlockKind::Image { src, .. } if src == "docs/images/en/tour-diff.png"));
        assert!(matches!(&rows[0][0].children[1].kind, MdBlockKind::Paragraph(p) if p.contains("Side-by-Side Diff Viewer")));
    }
}
