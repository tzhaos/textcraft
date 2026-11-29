//! Headless CLI and path-confined MCP server entrypoint for TextCraft.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::io::{self, BufReader};
use std::path::PathBuf;
use std::process::ExitCode;

use textcraft_buffer::{LineEnding, TextBuffer, normalize_line_endings};
use textcraft_encoding::{TextEncoding, read_file_auto, write_file_atomic};
use textcraft_engine::shell_integration::{
    COMMON_TEXT_EXTENSIONS, DEFAULT_CONTEXT_MENU_LABEL, ShellIntegrationStatus, generate_install_reg, generate_uninstall_reg,
    install_windows_context_menu, query_shell_integration_status, resolve_gui_executable, uninstall_windows_context_menu,
};
use textcraft_mcp::{ConfinedRoots, serve_stdio};
use textcraft_search::{DirectorySearchOptions, SearchOptions, find_all, search_directory, unified_diff};

fn print_usage() {
    eprintln!(
        "Usage:\n  \
         textcraft-cli stats <file>\n  \
         textcraft-cli find <query> <file>\n  \
         textcraft-cli grep <query> <directory>\n  \
         textcraft-cli diff <old_file> <new_file>\n  \
         textcraft-cli convert <file> <encoding> [lf|crlf|cr] [output_file]\n  \
         textcraft-cli transform <json-pretty|json-minify|xml-pretty|xml-minify|base64-encode|base64-decode|url-encode|url-decode|unicode-escape|unicode-unescape|dedupe|reverse> <file> [output_file]\n  \
         textcraft-cli export-pdf <input_file> <output.pdf> [--no-line-numbers]\n  \
         textcraft-cli register-shell [--exe <path>] [--dry-run]\n  \
         textcraft-cli unregister-shell [--dry-run]\n  \
         textcraft-cli shell-status\n  \
         textcraft-cli mcp --automation-read-root <dir> --automation-write-root <dir>"
    );
}

fn parse_mcp_roots(args: &[String]) -> Result<ConfinedRoots, String> {
    let mut read_root: Option<PathBuf> = None;
    let mut write_root: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args.get(i).map(String::as_str) {
            Some("--automation-read-root") => {
                let value = args.get(i + 1).ok_or_else(|| "missing value for --automation-read-root".to_owned())?;
                read_root = Some(PathBuf::from(value));
                i += 2;
            }
            Some("--automation-write-root") => {
                let value = args.get(i + 1).ok_or_else(|| "missing value for --automation-write-root".to_owned())?;
                write_root = Some(PathBuf::from(value));
                i += 2;
            }
            Some(other) => return Err(format!("unknown mcp flag `{other}`")),
            None => break,
        }
    }
    let read = read_root.ok_or_else(|| "refusing to start mcp: --automation-read-root is required".to_owned())?;
    let write = write_root.ok_or_else(|| "refusing to start mcp: --automation-write-root is required".to_owned())?;
    ConfinedRoots::new(&read, &write).map_err(|err| err.to_string())
}

fn cmd_stats(path: &str) -> ExitCode {
    match read_file_auto(&PathBuf::from(path)) {
        Ok(decoded) => {
            let buf = TextBuffer::from_text(&decoded.text);
            let eol_stats = LineEnding::analyze(&decoded.text);
            println!(
                "{}",
                serde_json::json!({
                    "path": path,
                    "encoding": decoded.encoding.label(),
                    "had_decode_errors": decoded.had_errors,
                    "is_binary": decoded.is_binary,
                    "line_ending": buf.line_ending().label(),
                    "mixed_line_endings": eol_stats.is_mixed(),
                    "lines": buf.len_lines(),
                    "chars": buf.len_chars(),
                    "bytes": buf.len_bytes(),
                })
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_find(query: &str, path: &str) -> ExitCode {
    match read_file_auto(&PathBuf::from(path)) {
        Ok(decoded) => match find_all(&decoded.text, query, &SearchOptions::default()) {
            Ok(hits) => {
                println!("{}", serde_json::json!({ "count": hits.len(), "matches": hits }));
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_grep(query: &str, directory: &str) -> ExitCode {
    match search_directory(&PathBuf::from(directory), query, &DirectorySearchOptions::default()) {
        Ok(report) => match serde_json::to_string_pretty(&report) {
            Ok(json) => {
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_diff(old_path: &str, new_path: &str) -> ExitCode {
    let old_doc = match read_file_auto(&PathBuf::from(old_path)) {
        Ok(d) => d,
        Err(err) => {
            eprintln!("error reading `{old_path}`: {err}");
            return ExitCode::FAILURE;
        }
    };
    let new_doc = match read_file_auto(&PathBuf::from(new_path)) {
        Ok(d) => d,
        Err(err) => {
            eprintln!("error reading `{new_path}`: {err}");
            return ExitCode::FAILURE;
        }
    };
    print!("{}", unified_diff(old_path, new_path, &old_doc.text, &new_doc.text, 3));
    ExitCode::SUCCESS
}

fn cmd_convert(args: &[String]) -> ExitCode {
    let (Some(path), Some(enc_name)) = (args.first(), args.get(1)) else {
        print_usage();
        return ExitCode::FAILURE;
    };
    let Some(target_enc) = TextEncoding::from_name(enc_name) else {
        eprintln!("unknown encoding `{enc_name}`");
        return ExitCode::FAILURE;
    };
    let decoded = match read_file_auto(&PathBuf::from(path)) {
        Ok(d) => d,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    let text = match args.get(2).map(|s| s.to_ascii_lowercase()) {
        Some(ref e) if e == "lf" => normalize_line_endings(&decoded.text, LineEnding::Lf),
        Some(ref e) if e == "crlf" => normalize_line_endings(&decoded.text, LineEnding::CrLf),
        Some(ref e) if e == "cr" => normalize_line_endings(&decoded.text, LineEnding::Cr),
        _ => decoded.text,
    };
    let dest = args.get(3).map_or_else(|| PathBuf::from(path), PathBuf::from);
    match write_file_atomic(&dest, &text, target_enc) {
        Ok(had_unmappable) => {
            println!(
                "{}",
                serde_json::json!({
                    "destination": dest,
                    "encoding": target_enc.label(),
                    "had_unmappable": had_unmappable,
                })
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_transform(args: &[String]) -> ExitCode {
    let (Some(op), Some(path)) = (args.first().map(String::as_str), args.get(1)) else {
        print_usage();
        return ExitCode::FAILURE;
    };
    let decoded = match read_file_auto(&PathBuf::from(path)) {
        Ok(d) => d,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    let eol = LineEnding::detect(&decoded.text).as_str();
    let transformed: Result<String, String> = match op {
        "json-pretty" => textcraft_engine::format::format_json(&decoded.text, true, 2).map_err(|e| e.to_string()),
        "json-minify" => textcraft_engine::format::format_json(&decoded.text, false, 2).map_err(|e| e.to_string()),
        "xml-pretty" => textcraft_engine::format::format_xml(&decoded.text, true, 2),
        "xml-minify" => textcraft_engine::format::format_xml(&decoded.text, false, 2),
        "base64-encode" => Ok(textcraft_engine::format::base64_encode(&decoded.text)),
        "base64-decode" => textcraft_engine::format::base64_decode(&decoded.text),
        "url-encode" => Ok(textcraft_engine::format::url_encode(&decoded.text)),
        "url-decode" => textcraft_engine::format::url_decode(&decoded.text),
        "unicode-escape" => Ok(textcraft_engine::format::unicode_escape(&decoded.text)),
        "unicode-unescape" => textcraft_engine::format::unicode_unescape(&decoded.text),
        "dedupe" => Ok(textcraft_engine::format::deduplicate_lines(&decoded.text, eol).0),
        "reverse" => Ok(textcraft_engine::format::reverse_lines(&decoded.text, eol)),
        other => Err(format!("unknown transform `{other}`")),
    };
    match transformed {
        Ok(result) => {
            if let Some(dest) = args.get(2) {
                match write_file_atomic(&PathBuf::from(dest), &result, decoded.encoding) {
                    Ok(_) => ExitCode::SUCCESS,
                    Err(err) => {
                        eprintln!("error: {err}");
                        ExitCode::FAILURE
                    }
                }
            } else {
                print!("{result}");
                ExitCode::SUCCESS
            }
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_export_pdf(args: &[String]) -> ExitCode {
    let (Some(input), Some(output)) = (args.first(), args.get(1)) else {
        print_usage();
        return ExitCode::FAILURE;
    };
    let show_line_numbers = !args.iter().skip(2).any(|a| a == "--no-line-numbers");
    let decoded = match read_file_auto(&PathBuf::from(input)) {
        Ok(d) => d,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    let title = PathBuf::from(input).file_name().map_or_else(|| input.clone(), |n| n.to_string_lossy().into_owned());
    let opts = textcraft_engine::pdf_export::PdfExportOptions { title, show_line_numbers, tab_width: 4 };
    match textcraft_engine::pdf_export::export_text_to_pdf_file(&PathBuf::from(output), &decoded.text, &opts) {
        Ok(pages) => {
            println!("{}", serde_json::json!({ "destination": output, "pages": pages, "line_numbers": show_line_numbers }));
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_register_shell(args: &[String]) -> ExitCode {
    let mut exe_override: Option<PathBuf> = None;
    let mut dry_run = false;
    let mut i = 0usize;
    while i < args.len() {
        match args.get(i).map(String::as_str) {
            Some("--exe") => {
                let Some(path) = args.get(i + 1) else {
                    eprintln!("missing value for --exe");
                    return ExitCode::FAILURE;
                };
                exe_override = Some(PathBuf::from(path));
                i += 2;
            }
            Some("--dry-run") => {
                dry_run = true;
                i += 1;
            }
            Some(other) => {
                eprintln!("unknown flag `{other}`");
                return ExitCode::FAILURE;
            }
            None => break,
        }
    }
    let exe = match resolve_gui_executable(exe_override.as_deref()) {
        Ok(path) => path,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    if dry_run {
        print!("{}", generate_install_reg(&exe, DEFAULT_CONTEXT_MENU_LABEL));
        return ExitCode::SUCCESS;
    }
    match install_windows_context_menu(&exe, DEFAULT_CONTEXT_MENU_LABEL) {
        Ok(msg) => {
            println!("{msg}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_unregister_shell(args: &[String]) -> ExitCode {
    let dry_run = args.iter().any(|arg| arg == "--dry-run");
    if dry_run {
        print!("{}", generate_uninstall_reg());
        return ExitCode::SUCCESS;
    }
    match uninstall_windows_context_menu() {
        Ok(msg) => {
            println!("{msg}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_shell_status() -> ExitCode {
    let status = query_shell_integration_status();
    let payload = match status {
        ShellIntegrationStatus::Registered { command } => {
            serde_json::json!({
                "registered": true,
                "label": DEFAULT_CONTEXT_MENU_LABEL,
                "extensions": COMMON_TEXT_EXTENSIONS.len(),
                "command": command,
            })
        }
        ShellIntegrationStatus::NotRegistered => {
            serde_json::json!({
                "registered": false,
                "label": DEFAULT_CONTEXT_MENU_LABEL,
                "extensions": COMMON_TEXT_EXTENSIONS.len(),
            })
        }
        ShellIntegrationStatus::UnsupportedPlatform => {
            serde_json::json!({
                "registered": false,
                "unsupported_platform": true,
            })
        }
    };
    println!("{payload}");
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("stats") => args.get(1).map_or_else(
            || {
                print_usage();
                ExitCode::FAILURE
            },
            |p| cmd_stats(p),
        ),
        Some("find") => match (args.get(1), args.get(2)) {
            (Some(q), Some(p)) => cmd_find(q, p),
            _ => {
                print_usage();
                ExitCode::FAILURE
            }
        },
        Some("grep") => match (args.get(1), args.get(2)) {
            (Some(q), Some(d)) => cmd_grep(q, d),
            _ => {
                print_usage();
                ExitCode::FAILURE
            }
        },
        Some("diff") => match (args.get(1), args.get(2)) {
            (Some(a), Some(b)) => cmd_diff(a, b),
            _ => {
                print_usage();
                ExitCode::FAILURE
            }
        },
        Some("convert") => cmd_convert(args.get(1..).unwrap_or_default()),
        Some("transform") => cmd_transform(args.get(1..).unwrap_or_default()),
        Some("export-pdf") => cmd_export_pdf(args.get(1..).unwrap_or_default()),
        Some("register-shell") => cmd_register_shell(args.get(1..).unwrap_or_default()),
        Some("unregister-shell") => cmd_unregister_shell(args.get(1..).unwrap_or_default()),
        Some("shell-status") => cmd_shell_status(),
        Some("mcp") => match parse_mcp_roots(args.get(1..).unwrap_or_default()) {
            Ok(roots) => {
                let stdin = io::stdin();
                let stdout = io::stdout();
                if let Err(err) = serve_stdio(roots, BufReader::new(stdin.lock()), stdout.lock()) {
                    eprintln!("mcp server error: {err}");
                    return ExitCode::FAILURE;
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        },
        _ => {
            print_usage();
            ExitCode::FAILURE
        }
    }
}
