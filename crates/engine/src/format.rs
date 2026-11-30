//! Pragmatic pure-Rust structured text formatting, encoding transforms, and column alignment utilities:
//! - JSON and XML pretty-printing / minification with structured parse diagnostics.
//! - Base64, RFC 3986 URL percent-encoding, and `\uXXXX` Unicode escape transforms.
//! - Line deduplication, line reversal, and CJK-aware alignment by delimiter (`=`, `:`, `,`, `\t`, `|`).

use std::collections::HashSet;

use serde::Serialize;
use serde_json::ser::{PrettyFormatter, Serializer};
use thiserror::Error;

/// Structured error returned when JSON formatting fails to parse input.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("invalid JSON at line {line}, column {column}: {message}")]
pub struct JsonFormatError {
    /// 1-based line number of the syntax error.
    pub line: usize,
    /// 1-based column number of the syntax error.
    pub column: usize,
    /// Human-readable parser diagnostic.
    pub message: String,
}

/// Parses and formats `input` as pretty-printed or minified JSON.
pub fn format_json(input: &str, pretty: bool, indent_spaces: usize) -> Result<String, JsonFormatError> {
    let value: serde_json::Value =
        serde_json::from_str(input).map_err(|err| JsonFormatError { line: err.line(), column: err.column(), message: err.to_string() })?;
    if !pretty {
        return serde_json::to_string(&value).map_err(|err| JsonFormatError { line: 1, column: 1, message: err.to_string() });
    }
    let spaces = indent_spaces.clamp(1, 8);
    let indent = " ".repeat(spaces);
    let mut out = Vec::with_capacity(input.len() + 64);
    let mut ser = Serializer::with_formatter(&mut out, PrettyFormatter::with_indent(indent.as_bytes()));
    value.serialize(&mut ser).map_err(|err| JsonFormatError { line: 1, column: 1, message: err.to_string() })?;
    String::from_utf8(out).map_err(|err| JsonFormatError { line: 1, column: 1, message: err.to_string() })
}

/// Aligns lines in `text` by `delimiter`, preserving lines without the delimiter and using `eol`.
///
/// - For tabular delimiters (`,`, `\t`, `|`), aligns every column across participating lines.
/// - For assignment delimiters (`=`, `:`, etc.), aligns the first occurrence of `delimiter` vertically.
///
/// Returns `(aligned_text, aligned_line_count)`.
#[must_use]
pub fn align_by_delimiter(text: &str, delimiter: &str, eol: &str) -> (String, usize) {
    if delimiter.is_empty() || text.is_empty() {
        return (text.to_owned(), 0);
    }
    let has_trailing_eol = text.ends_with('\n') || text.ends_with('\r');
    let raw_lines: Vec<&str> = split_lines_preserving_empty(text);
    if raw_lines.is_empty() {
        return (text.to_owned(), 0);
    }

    let (aligned_lines, count) = match delimiter {
        "," | "\t" | "|" => align_multi_column(&raw_lines, delimiter),
        _ => align_first_anchor(&raw_lines, delimiter),
    };
    if count == 0 {
        return (text.to_owned(), 0);
    }

    let mut out = aligned_lines.join(eol);
    if has_trailing_eol {
        out.push_str(eol);
    }
    (out, count)
}

fn split_lines_preserving_empty(text: &str) -> Vec<&str> {
    let trimmed = text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n')).or_else(|| text.strip_suffix('\r')).unwrap_or(text);
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let bytes = trimmed.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            lines.push(&trimmed[start..i]);
            i += if i + 1 < bytes.len() && bytes[i + 1] == b'\n' { 2 } else { 1 };
            start = i;
        } else if bytes[i] == b'\n' {
            lines.push(&trimmed[start..i]);
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    lines.push(&trimmed[start..]);
    lines
}

fn align_first_anchor(lines: &[&str], delimiter: &str) -> (Vec<String>, usize) {
    let mut parts: Vec<Option<(&str, &str)>> = Vec::with_capacity(lines.len());
    let mut max_lhs_width = 0usize;
    let mut aligned_count = 0usize;

    for &line in lines {
        if let Some((lhs, rhs)) = line.split_once(delimiter) {
            let lhs_trimmed = lhs.trim_end_matches([' ', '\t']);
            max_lhs_width = max_lhs_width.max(display_width(lhs_trimmed));
            parts.push(Some((lhs_trimmed, rhs.trim_start_matches([' ', '\t']))));
            aligned_count += 1;
        } else {
            parts.push(None);
        }
    }
    if aligned_count < 2 {
        return (lines.iter().map(|s| (*s).to_owned()).collect(), 0);
    }

    let sep_pad_left = if delimiter == ":" { "" } else { " " };
    let mut out = Vec::with_capacity(lines.len());
    for (idx, part) in parts.into_iter().enumerate() {
        if let Some((lhs, rhs)) = part {
            let pad = max_lhs_width.saturating_sub(display_width(lhs));
            let mut row = String::with_capacity(lhs.len() + pad + delimiter.len() + rhs.len() + 3);
            row.push_str(lhs);
            for _ in 0..pad {
                row.push(' ');
            }
            row.push_str(sep_pad_left);
            row.push_str(delimiter);
            if !rhs.is_empty() {
                row.push(' ');
                row.push_str(rhs);
            }
            out.push(row);
        } else {
            out.push(lines[idx].to_owned());
        }
    }
    (out, aligned_count)
}

fn align_multi_column(lines: &[&str], delimiter: &str) -> (Vec<String>, usize) {
    let mut rows: Vec<Option<Vec<&str>>> = Vec::with_capacity(lines.len());
    let mut col_widths: Vec<usize> = Vec::new();
    let mut aligned_count = 0usize;

    for &line in lines {
        if line.contains(delimiter) {
            let cells: Vec<&str> = line.split(delimiter).map(str::trim).collect();
            if col_widths.len() < cells.len() {
                col_widths.resize(cells.len(), 0);
            }
            for (c_idx, cell) in cells.iter().enumerate() {
                col_widths[c_idx] = col_widths[c_idx].max(display_width(cell));
            }
            rows.push(Some(cells));
            aligned_count += 1;
        } else {
            rows.push(None);
        }
    }
    if aligned_count < 2 {
        return (lines.iter().map(|s| (*s).to_owned()).collect(), 0);
    }

    let joiner = match delimiter {
        "," => ", ",
        "|" => " | ",
        _ => "  ",
    };

    let mut out = Vec::with_capacity(lines.len());
    for (idx, row_opt) in rows.into_iter().enumerate() {
        if let Some(cells) = row_opt {
            let last_col = cells.len().saturating_sub(1);
            let mut built = String::new();
            for (c_idx, cell) in cells.iter().enumerate() {
                if c_idx > 0 {
                    built.push_str(joiner);
                }
                built.push_str(cell);
                if c_idx < last_col {
                    let pad = col_widths[c_idx].saturating_sub(display_width(cell));
                    for _ in 0..pad {
                        built.push(' ');
                    }
                }
            }
            out.push(built);
        } else {
            out.push(lines[idx].to_owned());
        }
    }
    (out, aligned_count)
}

/// Approximate terminal/monospace visual column width (CJK & fullwidth characters = 2, others = 1).
#[must_use]
fn display_width(s: &str) -> usize {
    s.chars().map(|ch| if is_wide_char(ch) { 2 } else { 1 }).sum()
}

#[must_use]
const fn is_wide_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
    )
}

/// Pretty-prints or minifies well-formed XML using a pure-Rust zero-unsafe tokenizer.
pub fn format_xml(input: &str, pretty: bool, indent_spaces: usize) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let tokens = tokenize_xml(trimmed)?;
    if !pretty {
        return Ok(minify_xml_tokens(&tokens));
    }
    pretty_xml_tokens(&tokens, indent_spaces.clamp(1, 8))
}

#[derive(Clone, Debug)]
enum XmlToken {
    Decl(String),
    Comment(String),
    Cdata(String),
    Open { raw: String, name: String },
    SelfClose(String),
    Close { raw: String, name: String },
    Text(String),
}

fn tokenize_xml(input: &str) -> Result<Vec<XmlToken>, String> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    while i < len {
        if bytes[i] == b'<' {
            let rest = &input[i..];
            if rest.starts_with("<!--") {
                let end = rest.find("-->").ok_or_else(|| "unterminated XML comment".to_owned())?;
                tokens.push(XmlToken::Comment(rest[..end + 3].to_owned()));
                i += end + 3;
            } else if rest.starts_with("<![CDATA[") {
                let end = rest.find("]]>").ok_or_else(|| "unterminated XML CDATA section".to_owned())?;
                tokens.push(XmlToken::Cdata(rest[..end + 3].to_owned()));
                i += end + 3;
            } else if rest.starts_with("<?") {
                let end = rest.find("?>").ok_or_else(|| "unterminated XML processing instruction".to_owned())?;
                tokens.push(XmlToken::Decl(rest[..end + 2].to_owned()));
                i += end + 2;
            } else if rest.starts_with("<!") {
                let end = find_tag_end(rest).ok_or_else(|| "unterminated XML declaration".to_owned())?;
                tokens.push(XmlToken::Decl(rest[..=end].to_owned()));
                i += end + 1;
            } else {
                let end = find_tag_end(rest).ok_or_else(|| "unterminated XML tag".to_owned())?;
                let raw = &rest[..=end];
                if let Some(inner) = raw.strip_prefix("</").and_then(|s| s.strip_suffix('>')) {
                    let name = inner.trim().to_owned();
                    if name.is_empty() {
                        return Err("empty closing XML tag".to_owned());
                    }
                    tokens.push(XmlToken::Close { raw: format!("</{name}>"), name });
                } else if raw.ends_with("/>") {
                    tokens.push(XmlToken::SelfClose(raw.to_owned()));
                } else {
                    let inner = raw.strip_prefix('<').and_then(|s| s.strip_suffix('>')).unwrap_or("");
                    let name = inner.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_owned();
                    if name.is_empty() {
                        return Err("empty opening XML tag".to_owned());
                    }
                    tokens.push(XmlToken::Open { raw: raw.to_owned(), name });
                }
                i += end + 1;
            }
        } else {
            let next_lt = input[i..].find('<').map_or(len, |off| i + off);
            let text = &input[i..next_lt];
            if !text.trim().is_empty() {
                tokens.push(XmlToken::Text(text.trim().to_owned()));
            }
            i = next_lt;
        }
    }
    Ok(tokens)
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, b) in s.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            None => {}
        }
    }
    None
}

fn minify_xml_tokens(tokens: &[XmlToken]) -> String {
    let mut out = String::new();
    for tok in tokens {
        match tok {
            XmlToken::Decl(s) | XmlToken::Comment(s) | XmlToken::Cdata(s) | XmlToken::SelfClose(s) | XmlToken::Text(s) => out.push_str(s),
            XmlToken::Open { raw, .. } | XmlToken::Close { raw, .. } => out.push_str(raw),
        }
    }
    out
}

fn pretty_xml_tokens(tokens: &[XmlToken], indent_spaces: usize) -> Result<String, String> {
    let unit = " ".repeat(indent_spaces);
    let mut stack: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut idx = 0usize;
    while idx < tokens.len() {
        match &tokens[idx] {
            XmlToken::Open { raw, name } => {
                // Keep leaf text nodes (`<tag>text</tag>`) compact on a single line.
                if let (Some(XmlToken::Text(txt)), Some(XmlToken::Close { raw: close_raw, name: close_name })) =
                    (tokens.get(idx + 1), tokens.get(idx + 2))
                    && close_name == name
                {
                    lines.push(format!("{}{raw}{txt}{close_raw}", unit.repeat(stack.len())));
                    idx += 3;
                    continue;
                }
                if let Some(XmlToken::Close { raw: close_raw, name: close_name }) = tokens.get(idx + 1)
                    && close_name == name
                {
                    lines.push(format!("{}{raw}{close_raw}", unit.repeat(stack.len())));
                    idx += 2;
                    continue;
                }
                lines.push(format!("{}{raw}", unit.repeat(stack.len())));
                stack.push(name.clone());
            }
            XmlToken::Close { raw, name } => {
                let expected = stack.pop().ok_or_else(|| format!("unexpected closing tag `</{name}>`"))?;
                if expected != *name {
                    return Err(format!("mismatched XML tag: expected `</{expected}>`, found `</{name}>`"));
                }
                lines.push(format!("{}{raw}", unit.repeat(stack.len())));
            }
            XmlToken::Decl(s) | XmlToken::Comment(s) | XmlToken::Cdata(s) | XmlToken::SelfClose(s) | XmlToken::Text(s) => {
                lines.push(format!("{}{s}", unit.repeat(stack.len())));
            }
        }
        idx += 1;
    }
    if let Some(unclosed) = stack.pop() {
        return Err(format!("unclosed XML tag `<{unclosed}>`"));
    }
    Ok(lines.join("\n"))
}

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encodes UTF-8 `input` into standard RFC 4648 Base64.
#[must_use]
pub fn base64_encode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(B64_ALPHABET[((triple >> 18) & 0x3F) as usize]));
        out.push(char::from(B64_ALPHABET[((triple >> 12) & 0x3F) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(B64_ALPHABET[((triple >> 6) & 0x3F) as usize]));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(B64_ALPHABET[(triple & 0x3F) as usize]));
        } else {
            out.push('=');
        }
    }
    out
}

/// Decodes standard RFC 4648 Base64 (ignoring ASCII whitespace) into a UTF-8 string.
pub fn base64_decode(input: &str) -> Result<String, String> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        return Err("invalid Base64 length (must be a multiple of 4)".to_owned());
    }
    let mut decoded = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        decoded.push((v0 << 2) | (v1 >> 4));
        if chunk[2] != b'=' {
            let v2 = b64_val(chunk[2])?;
            decoded.push((v1 << 4) | (v2 >> 2));
            if chunk[3] != b'=' {
                let v3 = b64_val(chunk[3])?;
                decoded.push((v2 << 6) | v3);
            }
        } else if chunk[3] != b'=' {
            return Err("invalid Base64 padding".to_owned());
        }
    }
    String::from_utf8(decoded).map_err(|err| format!("decoded Base64 bytes are not valid UTF-8: {err}"))
}

fn b64_val(b: u8) -> Result<u8, String> {
    match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        other => Err(format!("invalid Base64 byte `{}`", char::from(other))),
    }
}

/// Percent-encodes `input` using RFC 3986 unreserved characters (`A-Za-z0-9-_.~`).
#[must_use]
pub fn url_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[(b >> 4) as usize]));
            out.push(char::from(HEX[(b & 0x0F) as usize]));
        }
    }
    out
}

/// Decodes RFC 3986 percent-encoded UTF-8 sequences (`%XX`).
pub fn url_decode(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let (Some(&hi), Some(&lo)) = (bytes.get(i + 1), bytes.get(i + 2)) else {
                return Err("incomplete percent-escape sequence at end of input".to_owned());
            };
            let h = hex_nibble(hi).ok_or_else(|| "invalid hex digit in URL percent escape".to_owned())?;
            let l = hex_nibble(lo).ok_or_else(|| "invalid hex digit in URL percent escape".to_owned())?;
            out.push((h << 4) | l);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|err| format!("decoded URL bytes are not valid UTF-8: {err}"))
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Escapes all non-ASCII Unicode characters into `\uXXXX` (using UTF-16 surrogate pairs when > U+FFFF).
#[must_use]
pub fn unicode_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut utf16 = [0u16; 2];
    for ch in input.chars() {
        if ch.is_ascii() {
            out.push(ch);
        } else {
            for unit in ch.encode_utf16(&mut utf16) {
                out.push_str(&format!("\\u{unit:04X}"));
            }
        }
    }
    out
}

/// Unescapes `\uXXXX` sequences (including UTF-16 surrogate pairs) back into UTF-8 characters.
pub fn unicode_unescape(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'u') {
            let code = parse_hex4(bytes, i + 2).ok_or_else(|| "invalid \\uXXXX escape sequence".to_owned())?;
            i += 6;
            if (0xD800..=0xDBFF).contains(&code) {
                if bytes.get(i) == Some(&b'\\')
                    && bytes.get(i + 1) == Some(&b'u')
                    && let Some(low) = parse_hex4(bytes, i + 2)
                    && (0xDC00..=0xDFFF).contains(&low)
                {
                    let cp = 0x10000 + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                    let ch = char::from_u32(cp).ok_or_else(|| "invalid Unicode surrogate pair".to_owned())?;
                    out.push(ch);
                    i += 6;
                    continue;
                }
                return Err("unpaired high UTF-16 surrogate in \\uXXXX escape".to_owned());
            }
            let ch = char::from_u32(u32::from(code)).ok_or_else(|| format!("invalid Unicode scalar U+{code:04X}"))?;
            out.push(ch);
        } else {
            let Some(ch) = input[i..].chars().next() else {
                break;
            };
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Ok(out)
}

fn parse_hex4(bytes: &[u8], start: usize) -> Option<u16> {
    let b0 = u16::from(hex_nibble(*bytes.get(start)?)?);
    let b1 = u16::from(hex_nibble(*bytes.get(start + 1)?)?);
    let b2 = u16::from(hex_nibble(*bytes.get(start + 2)?)?);
    let b3 = u16::from(hex_nibble(*bytes.get(start + 3)?)?);
    Some((b0 << 12) | (b1 << 8) | (b2 << 4) | b3)
}

/// Removes duplicate lines from `text` while preserving first-occurrence order.
/// Returns `(deduplicated_text, removed_count)`.
#[must_use]
pub fn deduplicate_lines(text: &str, eol: &str) -> (String, usize) {
    if text.is_empty() {
        return (String::new(), 0);
    }
    let has_trailing_eol = text.ends_with('\n') || text.ends_with('\r');
    let lines = split_lines_preserving_empty(text);
    let mut seen: HashSet<&str> = HashSet::with_capacity(lines.len());
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    let mut removed = 0usize;
    for line in lines {
        if seen.insert(line) {
            kept.push(line);
        } else {
            removed += 1;
        }
    }
    let mut out = kept.join(eol);
    if has_trailing_eol && !out.is_empty() {
        out.push_str(eol);
    }
    (out, removed)
}

/// Reverses line order in `text` while preserving trailing newline semantics.
#[must_use]
pub fn reverse_lines(text: &str, eol: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let has_trailing_eol = text.ends_with('\n') || text.ends_with('\r');
    let mut lines = split_lines_preserving_empty(text);
    lines.reverse();
    let mut out = lines.join(eol);
    if has_trailing_eol && !out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Extracts the leading signed floating-point number of a line (ignoring leading whitespace).
fn leading_number(line: &str) -> Option<f64> {
    let trimmed = line.trim_start();
    let mut end = 0usize;
    let mut has_digit = false;
    let mut has_dot = false;
    for (idx, ch) in trimmed.char_indices() {
        if idx == 0 && (ch == '+' || ch == '-') {
            end = idx + ch.len_utf8();
        } else if ch.is_ascii_digit() {
            has_digit = true;
            end = idx + ch.len_utf8();
        } else if ch == '.' && !has_dot {
            has_dot = true;
            end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if !has_digit {
        return None;
    }
    trimmed[..end].parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Sorts lines numerically by their leading number (falling back to lexicographical order for
/// non-numeric lines or numeric ties).
#[must_use]
pub fn sort_lines_numeric(text: &str, eol: &str, descending: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let has_trailing_eol = text.ends_with('\n') || text.ends_with('\r');
    let mut lines = split_lines_preserving_empty(text);
    lines.sort_by(|a, b| {
        let ord = match (leading_number(a), leading_number(b)) {
            (Some(na), Some(nb)) => na.total_cmp(&nb).then_with(|| a.cmp(b)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.cmp(b),
        };
        if descending { ord.reverse() } else { ord }
    });
    let mut out = lines.join(eol);
    if has_trailing_eol && !out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Trims leading spaces and tabs from every line in `text`. Returns `(result, modified_lines)`.
#[must_use]
pub fn trim_leading_whitespace(text: &str, eol: &str) -> (String, usize) {
    if text.is_empty() {
        return (String::new(), 0);
    }
    let has_trailing_eol = text.ends_with('\n') || text.ends_with('\r');
    let lines = split_lines_preserving_empty(text);
    let mut changed = 0usize;
    let mut out_lines: Vec<&str> = Vec::with_capacity(lines.len());
    for line in lines {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed.len() != line.len() {
            changed += 1;
        }
        out_lines.push(trimmed);
    }
    let mut out = out_lines.join(eol);
    if has_trailing_eol && !out.is_empty() {
        out.push_str(eol);
    }
    (out, changed)
}

/// Joins all lines in `text` into a single line separated by `separator`, trimming redundant
/// whitespace around join boundaries while skipping blank separator lines.
#[must_use]
pub fn join_lines(text: &str, separator: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let has_trailing_eol = text.ends_with('\n') || text.ends_with('\r');
    let parts: Vec<&str> = split_lines_preserving_empty(text).into_iter().map(str::trim).filter(|s| !s.is_empty()).collect();
    let mut out = parts.join(separator);
    if has_trailing_eol && !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Prefixes each line in `text` with sequential numbers (`start`, `step`, optional zero-padding, `separator`).
#[must_use]
pub fn number_lines(text: &str, eol: &str, start: usize, step: usize, pad_width: usize, separator: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let has_trailing_eol = text.ends_with('\n') || text.ends_with('\r');
    let lines = split_lines_preserving_empty(text);
    let step = step.max(1);
    let max_val = start.saturating_add(lines.len().saturating_sub(1).saturating_mul(step));
    let auto_width = if pad_width == 0 { 0 } else { pad_width.max(max_val.to_string().len()) };
    let mut out_lines = Vec::with_capacity(lines.len());
    for (idx, line) in lines.into_iter().enumerate() {
        let num = start.saturating_add(idx.saturating_mul(step));
        let formatted = if auto_width > 0 { format!("{num:0auto_width$}{separator}{line}") } else { format!("{num}{separator}{line}") };
        out_lines.push(formatted);
    }
    let mut out = out_lines.join(eol);
    if has_trailing_eol && !out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Pretty-formats a TOML document using the workspace `toml` parser.
pub fn format_toml(input: &str) -> Result<String, String> {
    let value: toml::Value = toml::from_str(input).map_err(|e| format!("invalid TOML: {e}"))?;
    toml::to_string_pretty(&value).map_err(|e| format!("failed to format TOML: {e}"))
}

#[cfg(test)]
mod tests {
    use super::{
        align_by_delimiter, base64_decode, base64_encode, deduplicate_lines, format_json, format_toml, format_xml, join_lines, number_lines,
        reverse_lines, sort_lines_numeric, trim_leading_whitespace, unicode_escape, unicode_unescape, url_decode, url_encode,
    };

    #[test]
    fn formats_and_minifies_json_and_reports_syntax_errors() {
        let pretty = format_json("{\"b\":2,\"a\":[1,true]}", true, 2);
        assert!(pretty.is_ok());
        let pretty_s = pretty.unwrap_or_default();
        assert!(pretty_s.contains('\n'));
        assert!(pretty_s.contains("  \"a\""));

        let mini = format_json(&pretty_s, false, 2);
        assert_eq!(mini.as_deref(), Ok("{\"a\":[1,true],\"b\":2}"));

        let err = format_json("{\n  \"a\": [1, ]\n}", true, 2);
        assert!(err.is_err());
        if let Err(e) = err {
            assert_eq!(e.line, 2);
        }
    }

    #[test]
    fn formats_and_minifies_xml_and_catches_mismatched_tags() {
        let src = "<?xml version=\"1.0\"?><root><item id=\"1\">Hello</item><empty/></root>";
        let pretty = format_xml(src, true, 2).unwrap_or_default();
        assert!(pretty.contains("  <item id=\"1\">Hello</item>"));
        assert!(pretty.contains("  <empty/>"));
        let mini = format_xml(&pretty, false, 2).unwrap_or_default();
        assert_eq!(mini, src);
        assert!(format_xml("<root><child></other></root>", true, 2).is_err());
    }

    #[test]
    fn roundtrips_base64_url_unicode_dedupe_and_reverse() {
        let sample = "TextCraft 中文 🚀 & 100%";
        let b64 = base64_encode(sample);
        assert_eq!(base64_decode(&b64).as_deref(), Ok(sample));

        let enc = url_encode(sample);
        assert!(!enc.contains(' '));
        assert_eq!(url_decode(&enc).as_deref(), Ok(sample));

        let esc = unicode_escape(sample);
        assert!(esc.contains("\\u4E2D\\u6587"));
        assert!(esc.contains("\\uD83D\\uDE80"));
        assert_eq!(unicode_unescape(&esc).as_deref(), Ok(sample));

        let (deduped, removed) = deduplicate_lines("alpha\nbeta\nalpha\ngamma\nbeta\n", "\n");
        assert_eq!(removed, 2);
        assert_eq!(deduped, "alpha\nbeta\ngamma\n");
        assert_eq!(reverse_lines(&deduped, "\n"), "gamma\nbeta\nalpha\n");
    }

    #[test]
    fn aligns_assignments_and_csv_columns_with_cjk_widths() {
        let src = "host = 127.0.0.1\ntimeout_ms=500\n# comment\n名称 = 文本\n";
        let (aligned, count) = align_by_delimiter(src, "=", "\n");
        assert_eq!(count, 3);
        let lines: Vec<&str> = aligned.lines().collect();
        assert_eq!(lines[0], "host       = 127.0.0.1");
        assert_eq!(lines[1], "timeout_ms = 500");
        assert_eq!(lines[2], "# comment");
        assert_eq!(lines[3], "名称       = 文本");

        let csv = "name,role,port\napi,backend,8080\ndb,storage,5432";
        let (aligned_csv, csv_count) = align_by_delimiter(csv, ",", "\n");
        assert_eq!(csv_count, 3);
        assert_eq!(aligned_csv, "name, role   , port\napi , backend, 8080\ndb  , storage, 5432");
    }

    #[test]
    fn numeric_sort_trim_join_number_and_toml_work() {
        let sorted = sort_lines_numeric("10 items\n2 items\n-5 delta\n100 max\nalpha\n", "\n", false);
        assert_eq!(sorted, "-5 delta\n2 items\n10 items\n100 max\nalpha\n");

        let (trimmed, n) = trim_leading_whitespace("  a\n\tb\nc\n", "\n");
        assert_eq!(n, 2);
        assert_eq!(trimmed, "a\nb\nc\n");

        assert_eq!(join_lines("alpha\n  beta \n\ngamma\n", ", "), "alpha, beta, gamma\n");
        assert_eq!(number_lines("first\nsecond\n", "\n", 1, 1, 2, ". "), "01. first\n02. second\n");

        let pretty_toml = format_toml("b=2\n[sec]\na = 1\n").unwrap_or_default();
        assert!(pretty_toml.contains("[sec]"));
        assert!(format_toml("[broken").is_err());
    }
}
