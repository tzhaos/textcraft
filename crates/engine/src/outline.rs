//! Fast, pure-Rust single-file document outline extractor for Markdown, JSON, TOML/INI, logs, and code.

use textcraft_buffer::TextBuffer;

/// Structural category of a single-file outline entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineKind {
    /// Markdown heading (`#`..`######`).
    Heading,
    /// TOML / INI `[section]` header.
    Section,
    /// JSON object key.
    Key,
    /// Function or method definition.
    Function,
    /// Struct, enum, trait, class, or interface definition.
    Type,
    /// Module or namespace declaration.
    Module,
    /// Error / Fatal / Panic milestone inside a `.log` file.
    LogAlert,
}

impl OutlineKind {
    /// Short monochrome badge glyph shown next to the outline label.
    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Heading => "#",
            Self::Section => "§",
            Self::Key => "{ }",
            Self::Function => "fn",
            Self::Type => "T",
            Self::Module => "mod",
            Self::LogAlert => "!",
        }
    }
}

/// One navigable structural item within a single open document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    /// Zero-based line index inside the document.
    pub line: usize,
    /// Visual indentation depth (`0..=5`).
    pub depth: u8,
    /// Item kind badge.
    pub kind: OutlineKind,
    /// Concise display label extracted from the source line.
    pub label: String,
}

const MAX_SCAN_LINES: usize = 50_000;
const MAX_LINE_PREFIX_CHARS: usize = 200;

/// Extracts a structural outline for `buffer` using `syntax_name` (and optional `title` extension hint).
/// Scans at most 50,000 lines and caps results at `max_entries` so even huge files stay instantaneous.
#[must_use]
pub fn extract_outline(buffer: &TextBuffer, syntax_name: &str, title: &str, max_entries: usize) -> Vec<OutlineItem> {
    if max_entries == 0 || buffer.is_empty() {
        return Vec::new();
    }
    let total = buffer.len_lines().min(MAX_SCAN_LINES);
    let lower_syntax = syntax_name.to_ascii_lowercase();
    let lower_title = title.to_ascii_lowercase();

    if lower_syntax.contains("markdown") || lower_title.ends_with(".md") || lower_title.ends_with(".markdown") {
        extract_markdown_outline(buffer, total, max_entries)
    } else if lower_syntax.contains("json") || lower_title.ends_with(".json") || lower_title.ends_with(".jsonc") {
        extract_json_outline(buffer, total, max_entries)
    } else if lower_syntax.contains("toml")
        || lower_syntax.contains("ini")
        || lower_title.ends_with(".toml")
        || lower_title.ends_with(".ini")
        || lower_title.ends_with(".cfg")
    {
        extract_section_outline(buffer, total, max_entries)
    } else if lower_syntax == "log" || lower_title.ends_with(".log") {
        extract_log_outline(buffer, total, max_entries)
    } else {
        extract_code_outline(buffer, total, max_entries)
    }
}

fn line_prefix(buffer: &TextBuffer, line: usize) -> Option<String> {
    buffer.line_prefix_without_eol(line, MAX_LINE_PREFIX_CHARS).map(|(s, _)| s)
}

fn truncate_label(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_owned()
    } else {
        let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn extract_markdown_outline(buffer: &TextBuffer, total: usize, max_entries: usize) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    let mut in_fence = false;
    for line in 0..total {
        if items.len() >= max_entries {
            break;
        }
        let Some(text) = line_prefix(buffer, line) else {
            continue;
        };
        let trimmed = text.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || !trimmed.starts_with('#') {
            continue;
        }
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if !(1..=6).contains(&hashes) {
            continue;
        }
        let rest = &trimmed[hashes..];
        if !rest.starts_with(' ') && !rest.starts_with('\t') {
            continue;
        }
        let label = truncate_label(rest.trim_end_matches('#').trim(), 72);
        if !label.is_empty() {
            items.push(OutlineItem { line, depth: (hashes.saturating_sub(1) as u8).min(5), kind: OutlineKind::Heading, label });
        }
    }
    items
}

fn extract_json_outline(buffer: &TextBuffer, total: usize, max_entries: usize) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    for line in 0..total {
        if items.len() >= max_entries {
            break;
        }
        let Some(text) = line_prefix(buffer, line) else {
            continue;
        };
        let leading_ws: usize = text.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 2 } else { 1 }).sum();
        let depth = (leading_ws / 2).saturating_sub(1);
        if depth > 2 {
            continue;
        }
        let trimmed = text.trim_start();
        if !trimmed.starts_with('"') {
            continue;
        }
        if let Some(end_quote) = trimmed[1..].find('"') {
            let after = trimmed[end_quote + 2..].trim_start();
            if let Some(after_colon) = after.strip_prefix(':') {
                let key = &trimmed[1..=end_quote];
                if !key.is_empty() {
                    let is_container = after_colon.trim_start().starts_with(['{', '[']);
                    if depth == 0 || is_container {
                        items.push(OutlineItem { line, depth: (depth as u8).min(2), kind: OutlineKind::Key, label: truncate_label(key, 64) });
                    }
                }
            }
        }
    }
    items
}

fn extract_section_outline(buffer: &TextBuffer, total: usize, max_entries: usize) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    for line in 0..total {
        if items.len() >= max_entries {
            break;
        }
        let Some(text) = line_prefix(buffer, line) else {
            continue;
        };
        let trimmed = text.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() > 2 {
            let is_array = trimmed.starts_with("[[") && trimmed.ends_with("]]");
            let inner = if is_array { &trimmed[2..trimmed.len() - 2] } else { &trimmed[1..trimmed.len() - 1] };
            let depth = (inner.matches('.').count() as u8).min(4);
            items.push(OutlineItem { line, depth, kind: OutlineKind::Section, label: truncate_label(trimmed, 72) });
        }
    }
    items
}

fn extract_log_outline(buffer: &TextBuffer, total: usize, max_entries: usize) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    for line in 0..total {
        if items.len() >= max_entries {
            break;
        }
        let Some(text) = line_prefix(buffer, line) else {
            continue;
        };
        let upper = text.to_ascii_uppercase();
        if upper.contains("ERROR") || upper.contains("FATAL") || upper.contains("PANIC") || upper.contains("CRITICAL") {
            items.push(OutlineItem { line, depth: 0, kind: OutlineKind::LogAlert, label: truncate_label(&text, 72) });
        }
    }
    items
}

fn extract_code_outline(buffer: &TextBuffer, total: usize, max_entries: usize) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    for line in 0..total {
        if items.len() >= max_entries {
            break;
        }
        let Some(text) = line_prefix(buffer, line) else {
            continue;
        };
        if let Some(item) = classify_code_line(line, &text) {
            items.push(item);
        }
    }
    items
}

fn classify_code_line(line: usize, text: &str) -> Option<OutlineItem> {
    let leading_ws: usize = text.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum();
    let trimmed = text.trim_start();
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with("/*") || trimmed.starts_with('*') {
        return None;
    }
    let depth = ((leading_ws / 4) as u8).min(3);
    let stripped = strip_visibility_prefix(trimmed);

    let (kind, rest) = if let Some(r) = strip_keyword(stripped, "fn")
        .or_else(|| strip_keyword(stripped, "def"))
        .or_else(|| strip_keyword(stripped, "function"))
        .or_else(|| strip_keyword(stripped, "func"))
    {
        (OutlineKind::Function, r)
    } else if let Some(r) = strip_keyword(stripped, "struct")
        .or_else(|| strip_keyword(stripped, "enum"))
        .or_else(|| strip_keyword(stripped, "trait"))
        .or_else(|| strip_keyword(stripped, "class"))
        .or_else(|| strip_keyword(stripped, "interface"))
        .or_else(|| strip_keyword(stripped, "impl"))
    {
        (OutlineKind::Type, r)
    } else {
        let r = strip_keyword(stripped, "mod").or_else(|| strip_keyword(stripped, "namespace"))?;
        (OutlineKind::Module, r)
    };

    let sig = rest.split(['{', ';']).next().unwrap_or(rest).trim();
    if sig.is_empty() {
        return None;
    }
    Some(OutlineItem { line, depth, kind, label: truncate_label(sig, 68) })
}

fn strip_visibility_prefix(mut s: &str) -> &str {
    loop {
        let next = if let Some(r) = s.strip_prefix("pub(") {
            r.find(')').map_or(s, |idx| r[idx + 1..].trim_start())
        } else if let Some(r) = strip_keyword(s, "pub")
            .or_else(|| strip_keyword(s, "export"))
            .or_else(|| strip_keyword(s, "default"))
            .or_else(|| strip_keyword(s, "async"))
            .or_else(|| strip_keyword(s, "const"))
            .or_else(|| strip_keyword(s, "unsafe"))
            .or_else(|| strip_keyword(s, "static"))
        {
            r
        } else {
            break;
        };
        if next.len() == s.len() {
            break;
        }
        s = next;
    }
    s
}

fn strip_keyword<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(kw)?;
    if rest.starts_with([' ', '\t', '<']) { Some(rest.trim_start()) } else { None }
}

#[cfg(test)]
mod tests {
    use textcraft_buffer::TextBuffer;

    use super::{OutlineKind, extract_outline};

    #[test]
    fn extracts_markdown_headings_ignoring_code_fences() {
        let buf = TextBuffer::from_text("# Title\n```bash\n# not a heading\n```\n## Section A\n### Sub 1\n");
        let items = extract_outline(&buf, "Markdown", "README.md", 100);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].label, "Title");
        assert_eq!(items[0].depth, 0);
        assert_eq!(items[1].label, "Section A");
        assert_eq!(items[1].depth, 1);
        assert_eq!(items[2].label, "Sub 1");
        assert_eq!(items[2].depth, 2);
    }

    #[test]
    fn extracts_json_toml_log_and_rust_outlines() {
        let json =
            TextBuffer::from_text("{\n  \"server\": {\n    \"host\": \"127.0.0.1\",\n    \"tls\": {\n      \"enabled\": true\n    }\n  }\n}\n");
        let j_items = extract_outline(&json, "JSON", "cfg.json", 100);
        assert_eq!(j_items.len(), 2);
        assert_eq!(j_items[0].label, "server");
        assert_eq!(j_items[1].label, "tls");

        let toml = TextBuffer::from_text("[package]\nname = \"x\"\n[dependencies.foo]\nversion = \"1\"\n");
        let t_items = extract_outline(&toml, "TOML", "Cargo.toml", 100);
        assert_eq!(t_items.len(), 2);
        assert_eq!(t_items[1].depth, 1);

        let log = TextBuffer::from_text("INFO boot\nERROR disk full\nFATAL exit\n");
        let l_items = extract_outline(&log, "Log", "app.log", 100);
        assert_eq!(l_items.len(), 2);
        assert_eq!(l_items[0].kind, OutlineKind::LogAlert);

        let rs = TextBuffer::from_text("pub struct Engine {\n}\nimpl Engine {\n    pub async fn run(&self) {\n    }\n}\n");
        let r_items = extract_outline(&rs, "Rust", "lib.rs", 100);
        assert_eq!(r_items.len(), 3);
        assert_eq!(r_items[0].kind, OutlineKind::Type);
        assert_eq!(r_items[2].kind, OutlineKind::Function);
    }
}
