//! Pragmatic pure-Rust structured text formatting and column alignment utilities:
//! - JSON pretty-printing and minification with exact 1-based line/column parse diagnostics.
//! - CJK-aware alignment by delimiter (`=`, `:`, `,`, `\t`, `|`).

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

#[cfg(test)]
mod tests {
    use super::{align_by_delimiter, format_json};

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
}
