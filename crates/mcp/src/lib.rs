//! Confined MCP server for TextCraft, built on `craft-mcp-server`.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};

use craft_mcp_server::{Effect, Info, Server, Tools, object, string, text_result, tool};
use serde_json::{Value, json};
use textcraft_buffer::LineEnding;
use textcraft_encoding::{TextEncoding, read_file_auto};
use textcraft_engine::{Command, Engine};
use textcraft_search::{DirectorySearchOptions, SearchMode, SearchOptions, find_all, search_directory, unified_diff};
use thiserror::Error;

/// Maximum JSON-RPC request line size accepted by the stdio MCP server (4 MiB).
const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;

/// Mandatory read and write directory confinement roots (Craft `app-agents.md` rule 18).
#[derive(Clone, Debug)]
pub struct ConfinedRoots {
    read_root: PathBuf,
    write_root: PathBuf,
}

/// Errors returned when validating or confining automation paths.
#[derive(Debug, Error)]
pub enum ConfinementError {
    /// One of the configured roots could not be canonicalized or is not a directory.
    #[error("invalid automation root `{path}`: {reason}")]
    InvalidRoot { path: PathBuf, reason: String },
    /// A requested path escapes the configured confinement root.
    #[error("path `{path}` is outside the allowed root `{root}`")]
    OutsideRoot { path: PathBuf, root: PathBuf },
    /// Underlying filesystem error while resolving a path.
    #[error("path resolution failed: {0}")]
    Io(#[from] std::io::Error),
}

impl ConfinedRoots {
    /// Creates verified canonical confinement roots. Both roots must exist and be directories.
    pub fn new(read_root: &Path, write_root: &Path) -> Result<Self, ConfinementError> {
        let read_canon = canonical_dir(read_root)?;
        let write_canon = canonical_dir(write_root)?;
        Ok(Self { read_root: read_canon, write_root: write_canon })
    }

    /// Resolves and verifies that an existing path lies within `read_root`.
    pub fn resolve_read(&self, candidate: &Path) -> Result<PathBuf, ConfinementError> {
        let joined = if candidate.is_absolute() { candidate.to_path_buf() } else { self.read_root.join(candidate) };
        let canonical = std::fs::canonicalize(&joined)?;
        if !canonical.starts_with(&self.read_root) {
            return Err(ConfinementError::OutsideRoot { path: canonical, root: self.read_root.clone() });
        }
        Ok(canonical)
    }

    /// Resolves and verifies that a target path (existing or to be created) lies within `write_root`.
    pub fn resolve_write(&self, candidate: &Path) -> Result<PathBuf, ConfinementError> {
        let joined = if candidate.is_absolute() { candidate.to_path_buf() } else { self.write_root.join(candidate) };
        let normalized = normalize_lexical(&joined);
        let parent = normalized.parent().ok_or_else(|| ConfinementError::OutsideRoot { path: normalized.clone(), root: self.write_root.clone() })?;
        let canonical_parent = std::fs::canonicalize(parent)?;
        if !canonical_parent.starts_with(&self.write_root) {
            return Err(ConfinementError::OutsideRoot { path: canonical_parent, root: self.write_root.clone() });
        }
        let file_name =
            normalized.file_name().ok_or_else(|| ConfinementError::OutsideRoot { path: normalized.clone(), root: self.write_root.clone() })?;
        Ok(canonical_parent.join(file_name))
    }
}

fn canonical_dir(path: &Path) -> Result<PathBuf, ConfinementError> {
    let canonical = std::fs::canonicalize(path).map_err(|err| ConfinementError::InvalidRoot { path: path.to_path_buf(), reason: err.to_string() })?;
    if !canonical.is_dir() {
        return Err(ConfinementError::InvalidRoot { path: canonical, reason: "not a directory".to_owned() });
    }
    Ok(canonical)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// TextCraft MCP tool provider backed by [`Engine`] and [`ConfinedRoots`].
pub struct TextCraftTools {
    engine: Engine,
    roots: ConfinedRoots,
}

impl TextCraftTools {
    /// Creates a new MCP tool handler bound to `roots`.
    #[must_use]
    pub fn new(roots: ConfinedRoots) -> Self {
        Self { engine: Engine::new(), roots }
    }

    fn handle_document_info(&self) -> Value {
        match self.engine.active_document() {
            Some(doc) => text_result(
                json!({
                    "title": doc.title,
                    "lines": doc.buffer.len_lines(),
                    "chars": doc.buffer.len_chars(),
                    "bytes": doc.buffer.len_bytes(),
                    "encoding": doc.encoding.label(),
                    "line_ending": doc.buffer.line_ending().label(),
                    "syntax": doc.syntax_name,
                    "read_only": doc.read_only,
                    "dirty": doc.is_dirty(),
                    "can_undo": doc.buffer.can_undo(),
                    "can_redo": doc.buffer.can_redo(),
                })
                .to_string(),
                false,
            ),
            None => text_result("no active document", true),
        }
    }

    fn handle_replace_all(&mut self, args: &Value) -> Value {
        let Some(query) = args.get("query").and_then(Value::as_str) else {
            return text_result("missing string argument `query`", true);
        };
        let Some(replacement) = args.get("replacement").and_then(Value::as_str) else {
            return text_result("missing string argument `replacement`", true);
        };
        let options = SearchOptions {
            mode: match args.get("mode").and_then(Value::as_str) {
                Some("regex") => SearchMode::Regex,
                Some("extended") => SearchMode::Extended,
                _ => SearchMode::Literal,
            },
            case_sensitive: args.get("case_sensitive").and_then(Value::as_bool).unwrap_or(false),
            whole_word: args.get("whole_word").and_then(Value::as_bool).unwrap_or(false),
        };
        match self.engine.execute(Command::ReplaceAll { query: query.to_owned(), replacement: replacement.to_owned(), options }) {
            Ok(outcome) => text_result(json!({ "summary": outcome.summary, "replacements": outcome.replacements }).to_string(), false),
            Err(err) => text_result(err.to_string(), true),
        }
    }

    fn handle_directory_search(&self, args: &Value) -> Value {
        let Some(raw_dir) = args.get("directory").and_then(Value::as_str) else {
            return text_result("missing string argument `directory`", true);
        };
        let Some(query) = args.get("query").and_then(Value::as_str) else {
            return text_result("missing string argument `query`", true);
        };
        match self.roots.resolve_read(Path::new(raw_dir)) {
            Ok(dir) => match search_directory(&dir, query, &DirectorySearchOptions::default()) {
                Ok(report) => text_result(serde_json::to_string(&report).unwrap_or_else(|err| format!("serialization error: {err}")), false),
                Err(err) => text_result(err.to_string(), true),
            },
            Err(err) => text_result(err.to_string(), true),
        }
    }

    fn handle_diff_files(&self, args: &Value) -> Value {
        let Some(old_raw) = args.get("old_path").and_then(Value::as_str) else {
            return text_result("missing string argument `old_path`", true);
        };
        let Some(new_raw) = args.get("new_path").and_then(Value::as_str) else {
            return text_result("missing string argument `new_path`", true);
        };
        let old_path = match self.roots.resolve_read(Path::new(old_raw)) {
            Ok(p) => p,
            Err(err) => return text_result(err.to_string(), true),
        };
        let new_path = match self.roots.resolve_read(Path::new(new_raw)) {
            Ok(p) => p,
            Err(err) => return text_result(err.to_string(), true),
        };
        let old_doc = match read_file_auto(&old_path) {
            Ok(d) => d,
            Err(err) => return text_result(err.to_string(), true),
        };
        let new_doc = match read_file_auto(&new_path) {
            Ok(d) => d,
            Err(err) => return text_result(err.to_string(), true),
        };
        let diff = unified_diff(old_raw, new_raw, &old_doc.text, &new_doc.text, 3);
        text_result(diff, false)
    }

    fn handle_document_transform(&mut self, args: &Value) -> Value {
        let Some(op) = args.get("operation").and_then(Value::as_str) else {
            return text_result("missing string argument `operation`", true);
        };
        let cmd = match op {
            "json_pretty" => Command::FormatJson { pretty: true, indent: 2 },
            "json_minify" => Command::FormatJson { pretty: false, indent: 2 },
            "xml_pretty" => Command::FormatXml { pretty: true, indent: 2 },
            "xml_minify" => Command::FormatXml { pretty: false, indent: 2 },
            "toml_pretty" => Command::FormatToml,
            "base64_encode" => Command::Base64Transform { encode: true },
            "base64_decode" => Command::Base64Transform { encode: false },
            "url_encode" => Command::UrlTransform { encode: true },
            "url_decode" => Command::UrlTransform { encode: false },
            "unicode_escape" => Command::UnicodeEscape { escape: true },
            "unicode_unescape" => Command::UnicodeEscape { escape: false },
            "sort_numeric_asc" => Command::SortLinesNumeric { descending: false },
            "sort_numeric_desc" => Command::SortLinesNumeric { descending: true },
            "trim_leading" => Command::TrimLeadingWhitespace,
            "join_lines" => Command::JoinLines { separator: " ".to_owned() },
            "number_lines" => Command::NumberLines { start: 1, step: 1, pad_width: 0, separator: ". ".to_owned() },
            "dedupe_lines" => Command::DeduplicateLines,
            "reverse_lines" => Command::ReverseLines,
            other => return text_result(format!("unknown operation `{other}`"), true),
        };
        match self.engine.execute(cmd) {
            Ok(outcome) => text_result(outcome.summary, false),
            Err(err) => text_result(err.to_string(), true),
        }
    }

    fn handle_export_pdf(&self, args: &Value) -> Value {
        let Some(raw_path) = args.get("path").and_then(Value::as_str) else {
            return text_result("missing string argument `path`", true);
        };
        let Some(doc) = self.engine.active_document() else {
            return text_result("no active document", true);
        };
        let show_line_numbers = args.get("line_numbers").and_then(Value::as_bool).unwrap_or(true);
        let dest = match self.roots.resolve_write(Path::new(raw_path)) {
            Ok(p) => p,
            Err(err) => return text_result(err.to_string(), true),
        };
        let opts = textcraft_engine::pdf_export::PdfExportOptions { title: doc.title.clone(), show_line_numbers, tab_width: 4 };
        match textcraft_engine::pdf_export::export_text_to_pdf_file(&dest, &doc.buffer.text(), &opts) {
            Ok(pages) => text_result(json!({ "destination": raw_path, "pages": pages }).to_string(), false),
            Err(err) => text_result(err.to_string(), true),
        }
    }
}

impl Tools for TextCraftTools {
    fn instructions(&self) -> String {
        "TextCraft headless text editor MCP server. File reads and writes are strictly confined to the configured roots.".to_owned()
    }

    fn list(&mut self) -> Vec<Value> {
        vec![
            tool(
                "document_info",
                "Document Info",
                "Inspect active document metadata (title, lines, chars, encoding, line ending, syntax, dirty flag).",
                object(json!({}), &[]),
                Effect::ReadOnly,
            ),
            tool(
                "document_open",
                "Open Document",
                "Open a text file inside the allowed read root with automatic encoding detection.",
                object(json!({ "path": string("Path to the file within the automation read root") }), &["path"]),
                Effect::Files,
            ),
            tool(
                "document_insert",
                "Insert Text",
                "Insert text at the end of the active document.",
                object(json!({ "text": string("Text to insert into the active document") }), &["text"]),
                Effect::Edits,
            ),
            tool("document_undo", "Undo", "Undo the most recent edit transaction on the active document.", object(json!({}), &[]), Effect::Edits),
            tool(
                "document_redo",
                "Redo",
                "Redo the most recently undone edit transaction on the active document.",
                object(json!({}), &[]),
                Effect::Edits,
            ),
            tool(
                "document_replace_all",
                "Replace All",
                "Replace all matches in the active document (literal, extended, or regex).",
                object(
                    json!({
                        "query": string("Pattern to search for"),
                        "replacement": string("Replacement text"),
                        "mode": string("Optional mode: literal | extended | regex")
                    }),
                    &["query", "replacement"],
                ),
                Effect::Edits,
            ),
            tool(
                "document_convert_eol",
                "Convert Line Endings",
                "Convert all line breaks in the active document to lf, crlf, or cr.",
                object(json!({ "line_ending": string("Target line ending: lf | crlf | cr") }), &["line_ending"]),
                Effect::Edits,
            ),
            tool(
                "document_set_encoding",
                "Set Encoding",
                "Change the active document's target save encoding (e.g. utf-8, utf-8-bom, utf-16le, gb18030).",
                object(json!({ "encoding": string("Target encoding name") }), &["encoding"]),
                Effect::Edits,
            ),
            tool(
                "document_transform",
                "Transform Document",
                "Apply a pure-Rust structured format or encoding transform (json_pretty, json_minify, xml_pretty, xml_minify, base64_encode, base64_decode, url_encode, url_decode, unicode_escape, unicode_unescape, dedupe_lines, reverse_lines).",
                object(json!({ "operation": string("Transform operation name") }), &["operation"]),
                Effect::Edits,
            ),
            tool(
                "document_save",
                "Save Document",
                "Atomically save the active document to a path inside the allowed write root.",
                object(json!({ "path": string("Destination path within the automation write root") }), &["path"]),
                Effect::Files,
            ),
            tool(
                "document_export_pdf",
                "Export Document as PDF",
                "Render the active document as a paginated PDF 1.7 file inside the allowed write root using craft-pdf.",
                object(json!({ "path": string("Destination .pdf path within the automation write root") }), &["path"]),
                Effect::Files,
            ),
            tool(
                "document_search",
                "Search Document",
                "Search the active document for literal text matches.",
                object(json!({ "query": string("Text pattern to search for") }), &["query"]),
                Effect::ReadOnly,
            ),
            tool(
                "directory_search",
                "Find in Files",
                "Search text files under a directory inside the allowed read root.",
                object(
                    json!({
                        "directory": string("Directory within the automation read root"),
                        "query": string("Text pattern to search for")
                    }),
                    &["directory", "query"],
                ),
                Effect::ReadOnly,
            ),
            tool(
                "diff_files",
                "Diff Files",
                "Compute a unified diff between two files inside the allowed read root.",
                object(
                    json!({
                        "old_path": string("Original file path inside read root"),
                        "new_path": string("Modified file path inside read root")
                    }),
                    &["old_path", "new_path"],
                ),
                Effect::ReadOnly,
            ),
        ]
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        match name {
            "document_info" => self.handle_document_info(),
            "document_open" => {
                let Some(raw) = args.get("path").and_then(Value::as_str) else {
                    return text_result("missing string argument `path`", true);
                };
                match self.roots.resolve_read(Path::new(raw)) {
                    Ok(path) => match self.engine.execute(Command::OpenFile { path }) {
                        Ok(outcome) => text_result(outcome.summary, false),
                        Err(err) => text_result(err.to_string(), true),
                    },
                    Err(err) => text_result(err.to_string(), true),
                }
            }
            "document_insert" => {
                let Some(text) = args.get("text").and_then(Value::as_str) else {
                    return text_result("missing string argument `text`", true);
                };
                let offset = self.engine.active_document().map_or(0, |doc| doc.buffer.len_chars());
                match self.engine.execute(Command::InsertText { char_idx: offset, text: text.to_owned() }) {
                    Ok(outcome) => text_result(outcome.summary, false),
                    Err(err) => text_result(err.to_string(), true),
                }
            }
            "document_undo" => match self.engine.execute(Command::Undo) {
                Ok(outcome) => text_result(outcome.summary, false),
                Err(err) => text_result(err.to_string(), true),
            },
            "document_redo" => match self.engine.execute(Command::Redo) {
                Ok(outcome) => text_result(outcome.summary, false),
                Err(err) => text_result(err.to_string(), true),
            },
            "document_replace_all" => self.handle_replace_all(args),
            "document_convert_eol" => {
                let Some(raw) = args.get("line_ending").and_then(Value::as_str) else {
                    return text_result("missing string argument `line_ending`", true);
                };
                let eol = match raw.to_ascii_lowercase().as_str() {
                    "lf" => LineEnding::Lf,
                    "crlf" => LineEnding::CrLf,
                    "cr" => LineEnding::Cr,
                    _ => return text_result(format!("unknown line ending `{raw}`"), true),
                };
                match self.engine.execute(Command::ConvertLineEnding { line_ending: eol }) {
                    Ok(outcome) => text_result(outcome.summary, false),
                    Err(err) => text_result(err.to_string(), true),
                }
            }
            "document_set_encoding" => {
                let Some(raw) = args.get("encoding").and_then(Value::as_str) else {
                    return text_result("missing string argument `encoding`", true);
                };
                let Some(encoding) = TextEncoding::from_name(raw) else {
                    return text_result(format!("unknown encoding `{raw}`"), true);
                };
                match self.engine.execute(Command::SetEncoding { encoding }) {
                    Ok(outcome) => text_result(outcome.summary, false),
                    Err(err) => text_result(err.to_string(), true),
                }
            }
            "document_transform" => self.handle_document_transform(args),
            "document_save" => {
                let Some(raw) = args.get("path").and_then(Value::as_str) else {
                    return text_result("missing string argument `path`", true);
                };
                match self.roots.resolve_write(Path::new(raw)) {
                    Ok(path) => match self.engine.execute(Command::Save { path_override: Some(path) }) {
                        Ok(outcome) => text_result(outcome.summary, false),
                        Err(err) => text_result(err.to_string(), true),
                    },
                    Err(err) => text_result(err.to_string(), true),
                }
            }
            "document_export_pdf" => self.handle_export_pdf(args),
            "document_search" => {
                let Some(query) = args.get("query").and_then(Value::as_str) else {
                    return text_result("missing string argument `query`", true);
                };
                let Some(doc) = self.engine.active_document() else {
                    return text_result("no active document", true);
                };
                let text = doc.buffer.text();
                match find_all(&text, query, &SearchOptions::default()) {
                    Ok(matches) => text_result(json!({ "count": matches.len(), "matches": matches }).to_string(), false),
                    Err(err) => text_result(err.to_string(), true),
                }
            }
            "directory_search" => self.handle_directory_search(args),
            "diff_files" => self.handle_diff_files(args),
            other => text_result(format!("unknown tool `{other}`"), true),
        }
    }
}

/// Runs the TextCraft stdio MCP server until `input` closes.
pub fn serve_stdio(roots: ConfinedRoots, input: impl BufRead, output: impl Write) -> std::io::Result<()> {
    let info = Info { name: "textcraft", title: "TextCraft", version: env!("CARGO_PKG_VERSION"), max_line: MAX_LINE_BYTES };
    let mut server = Server::new(info, TextCraftTools::new(roots));
    server.serve(input, output)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::path::Path;

    use serde_json::{Value, json};
    use tempfile::tempdir;

    use super::{ConfinedRoots, serve_stdio};

    #[test]
    fn rejects_path_traversal_outside_roots() {
        let dir = tempdir().unwrap();
        let allowed = dir.path().join("allowed");
        let outside = dir.path().join("secret.txt");
        std::fs::create_dir(&allowed).unwrap();
        std::fs::write(&outside, "secret").unwrap();

        let roots = ConfinedRoots::new(&allowed, &allowed).unwrap();
        assert!(roots.resolve_read(Path::new("../secret.txt")).is_err());
        assert!(roots.resolve_write(Path::new("../escape.txt")).is_err());
        assert!(roots.resolve_write(Path::new("inside.txt")).is_ok());
    }

    #[test]
    fn end_to_end_stdio_mcp_protocol_and_confinement() {
        let dir = tempdir().unwrap();
        let workspace = dir.path().join("sandbox");
        let secret = dir.path().join("outside_secret.txt");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::write(&secret, "top-secret").unwrap();
        std::fs::write(workspace.join("a.txt"), "hello world\n").unwrap();
        std::fs::write(workspace.join("b.txt"), "hello TextCraft\n").unwrap();

        let requests = [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0.1"}}
            }),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {"name": "document_insert", "arguments": {"text": "alpha beta alpha"}}
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {"name": "document_replace_all", "arguments": {"query": "alpha", "replacement": "craft"}}
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {"name": "document_save", "arguments": {"path": "out.txt"}}
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {"name": "document_open", "arguments": {"path": "../outside_secret.txt"}}
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {"name": "diff_files", "arguments": {"old_path": "a.txt", "new_path": "b.txt"}}
            }),
        ];

        let mut wire = String::new();
        for req in &requests {
            wire.push_str(&req.to_string());
            wire.push('\n');
        }

        let roots = ConfinedRoots::new(&workspace, &workspace).unwrap();
        let mut output = Vec::new();
        serve_stdio(roots, Cursor::new(wire.into_bytes()), &mut output).unwrap();

        let responses: Vec<Value> = String::from_utf8(output).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();

        // 7 requests with ids (notification produces no reply).
        assert_eq!(responses.len(), 7);
        assert_eq!(responses[1]["result"]["tools"].as_array().unwrap().len(), 14);
        assert_eq!(std::fs::read_to_string(workspace.join("out.txt")).unwrap(), "craft beta craft");
        assert_eq!(responses[5]["result"]["isError"], Value::Bool(true));
        assert!(responses[6]["result"]["content"][0]["text"].as_str().unwrap().contains("+hello TextCraft"));
    }
}
