//! Zero-admin Windows Explorer context menu (`以 TextCraft 编辑`) & HKCU Open-With integration
//! scoped strictly to common plain-text, config, log, note, and source-code extensions.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Default context menu display text shown in Windows Explorer.
pub const DEFAULT_CONTEXT_MENU_LABEL: &str = "以 TextCraft 编辑";

/// Registry verb name under `HKCU\Software\Classes\SystemFileAssociations\<ext>\shell\`.
pub const SHELL_VERB_NAME: &str = "TextCraft.Edit";

/// User-scope ProgID registered for Open-With discovery without hijacking existing defaults.
pub const PROG_ID: &str = "TextCraft.Document";

/// Curated common text, note, log, config, data, and source-code extensions.
///
/// Binary/media/archive/executable types (`.exe`, `.dll`, `.zip`, `.png`, `.mp4`, `.pdf`, etc.)
/// are intentionally excluded so Explorer menus remain clean and focused.
pub const COMMON_TEXT_EXTENSIONS: &[&str] = &[
    ".txt",
    ".log",
    ".text",
    ".nfo",
    ".md",
    ".markdown",
    ".rst",
    ".adoc",
    ".csv",
    ".tsv",
    ".json",
    ".jsonc",
    ".toml",
    ".yaml",
    ".yml",
    ".ini",
    ".cfg",
    ".conf",
    ".env",
    ".properties",
    ".xml",
    ".rs",
    ".py",
    ".js",
    ".ts",
    ".jsx",
    ".tsx",
    ".html",
    ".htm",
    ".css",
    ".scss",
    ".sql",
    ".sh",
    ".ps1",
    ".bat",
    ".cmd",
    ".c",
    ".h",
    ".cpp",
    ".hpp",
    ".go",
    ".java",
    ".lua",
];

/// Current registration state of TextCraft's Windows Explorer context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellIntegrationStatus {
    /// Context menu verb is present in `HKCU\Software\Classes\SystemFileAssociations\.txt\shell\TextCraft.Edit`.
    Registered {
        /// Registered command string (e.g. `"\"C:\\...\\textcraft.exe\" \"%1\""`).
        command: String,
    },
    /// Context menu verb is not currently registered for the active user.
    NotRegistered,
    /// Host OS is not Windows.
    UnsupportedPlatform,
}

impl ShellIntegrationStatus {
    /// Returns `true` when the context menu is currently registered.
    #[must_use]
    pub fn is_registered(&self) -> bool {
        matches!(self, Self::Registered { .. })
    }
}

/// Escapes a Windows path or string for inclusion inside a `.reg` quoted value (`\` -> `\\`, `"` -> `\"`).
#[must_use]
pub fn escape_reg_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out
}

/// Strips Windows verbatim path prefix (`\\?\`) so Explorer shell verbs receive standard paths.
#[must_use]
pub fn normalize_windows_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{stripped}")
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.to_owned()
    } else {
        raw.into_owned()
    }
}

/// Resolves the `textcraft.exe` path for shell registration.
///
/// When called from `textcraft-cli.exe`, looks for sibling `textcraft.exe` in the same directory;
/// otherwise uses the current executable path.
pub fn resolve_gui_executable(override_exe: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(explicit) = override_exe {
        return Ok(explicit.to_path_buf());
    }
    let current = std::env::current_exe().map_err(|err| format!("failed to locate current executable: {err}"))?;
    let stem = current.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    if stem == "textcraft-cli"
        && let Some(parent) = current.parent()
    {
        let sibling = parent.join("textcraft.exe");
        if sibling.is_file() {
            return Ok(sibling);
        }
    }
    Ok(current)
}

/// Generates a zero-admin `HKCU` Windows Registry Editor 5.00 script that registers
/// `"以 TextCraft 编辑"` for [`COMMON_TEXT_EXTENSIONS`] plus clean Open-With discovery.
#[must_use]
pub fn generate_install_reg(exe_path: &Path, menu_label: &str) -> String {
    let normalized = normalize_windows_path(exe_path);
    let exe_escaped = escape_reg_string(&normalized);
    let label_escaped = escape_reg_string(menu_label);
    let command_escaped = format!("\\\"{exe_escaped}\\\" \\\"%1\\\"");
    let icon_escaped = format!("{exe_escaped},0");

    let mut script = String::with_capacity(COMMON_TEXT_EXTENSIONS.len() * 340 + 1024);
    script.push_str("Windows Registry Editor Version 5.00\n\n");

    // 1. User-scope ProgID for Open-With discovery (never overwrites UserChoice defaults).
    let _ = writeln!(script, "[HKEY_CURRENT_USER\\Software\\Classes\\{PROG_ID}]");
    script.push_str("@=\"TextCraft Text Document\"\n\n");
    let _ = writeln!(script, "[HKEY_CURRENT_USER\\Software\\Classes\\{PROG_ID}\\DefaultIcon]");
    let _ = writeln!(script, "@=\"{icon_escaped}\"\n");
    let _ = writeln!(script, "[HKEY_CURRENT_USER\\Software\\Classes\\{PROG_ID}\\shell\\open\\command]");
    let _ = writeln!(script, "@=\"{command_escaped}\"\n");

    // 2. Applications\textcraft.exe metadata & SupportedTypes for Windows Open-With dialog.
    script.push_str("[HKEY_CURRENT_USER\\Software\\Classes\\Applications\\textcraft.exe]\n");
    script.push_str("\"FriendlyAppName\"=\"TextCraft\"\n\n");
    script.push_str("[HKEY_CURRENT_USER\\Software\\Classes\\Applications\\textcraft.exe\\DefaultIcon]\n");
    let _ = writeln!(script, "@=\"{icon_escaped}\"\n");
    script.push_str("[HKEY_CURRENT_USER\\Software\\Classes\\Applications\\textcraft.exe\\shell\\open]\n");
    let _ = writeln!(script, "@=\"{label_escaped}\"\n");
    script.push_str("[HKEY_CURRENT_USER\\Software\\Classes\\Applications\\textcraft.exe\\shell\\open\\command]\n");
    let _ = writeln!(script, "@=\"{command_escaped}\"\n");
    script.push_str("[HKEY_CURRENT_USER\\Software\\Classes\\Applications\\textcraft.exe\\SupportedTypes]\n");
    for ext in COMMON_TEXT_EXTENSIONS {
        let _ = writeln!(script, "\"{ext}\"=\"\"");
    }
    script.push('\n');

    // 3. Scoped per-extension SystemFileAssociations right-click menu verb + OpenWithProgids.
    for ext in COMMON_TEXT_EXTENSIONS {
        let _ = writeln!(script, "[HKEY_CURRENT_USER\\Software\\Classes\\SystemFileAssociations\\{ext}\\shell\\{SHELL_VERB_NAME}]");
        let _ = writeln!(script, "@=\"{label_escaped}\"");
        let _ = writeln!(script, "\"Icon\"=\"{icon_escaped}\"\n");

        let _ = writeln!(script, "[HKEY_CURRENT_USER\\Software\\Classes\\SystemFileAssociations\\{ext}\\shell\\{SHELL_VERB_NAME}\\command]");
        let _ = writeln!(script, "@=\"{command_escaped}\"\n");

        let _ = writeln!(script, "[HKEY_CURRENT_USER\\Software\\Classes\\{ext}\\OpenWithProgids]");
        let _ = writeln!(script, "\"{PROG_ID}\"=hex(0):\n");
    }

    script
}

/// Generates a zero-admin `HKCU` Registry script that cleanly removes only TextCraft's keys and values.
#[must_use]
pub fn generate_uninstall_reg() -> String {
    let mut script = String::with_capacity(COMMON_TEXT_EXTENSIONS.len() * 200 + 256);
    script.push_str("Windows Registry Editor Version 5.00\n\n");

    let _ = writeln!(script, "[-HKEY_CURRENT_USER\\Software\\Classes\\{PROG_ID}]");
    script.push_str("[-HKEY_CURRENT_USER\\Software\\Classes\\Applications\\textcraft.exe]\n\n");

    for ext in COMMON_TEXT_EXTENSIONS {
        let _ = writeln!(script, "[-HKEY_CURRENT_USER\\Software\\Classes\\SystemFileAssociations\\{ext}\\shell\\{SHELL_VERB_NAME}]");
        let _ = writeln!(script, "[HKEY_CURRENT_USER\\Software\\Classes\\{ext}\\OpenWithProgids]");
        let _ = writeln!(script, "\"{PROG_ID}\"=-\n");
    }

    script
}

/// Encodes a `.reg` script as UTF-16LE with BOM (`0xFF 0xFE`) and CRLF line endings so
/// Windows `reg.exe import` handles Chinese labels and Unicode paths cleanly.
#[must_use]
pub fn encode_reg_utf16le(script: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(2 + script.len() * 2 + 64);
    bytes.extend_from_slice(&[0xFF, 0xFE]);
    let mut prev_cr = false;
    for ch in script.chars() {
        if ch == '\n' && !prev_cr {
            for unit in '\r'.encode_utf16(&mut [0; 2]) {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
        }
        prev_cr = ch == '\r';
        for unit in ch.encode_utf16(&mut [0; 2]) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes
}

/// Checks whether TextCraft's Windows Explorer context menu is currently registered under `HKCU`.
#[must_use]
pub fn query_shell_integration_status() -> ShellIntegrationStatus {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let key = format!(r"HKCU\Software\Classes\SystemFileAssociations\.txt\shell\{SHELL_VERB_NAME}\command");
        let output = Command::new("reg.exe").args(["query", &key, "/ve"]).creation_flags(CREATE_NO_WINDOW).output();
        match output {
            Ok(out) if out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let command = parse_reg_query_default_value(&stdout).unwrap_or_else(|| String::from("Registered"));
                ShellIntegrationStatus::Registered { command }
            }
            _ => ShellIntegrationStatus::NotRegistered,
        }
    }
    #[cfg(not(windows))]
    {
        ShellIntegrationStatus::UnsupportedPlatform
    }
}

/// Registers `"以 TextCraft 编辑"` under `HKCU` for [`COMMON_TEXT_EXTENSIONS`] (zero admin required).
pub fn install_windows_context_menu(exe_path: &Path, menu_label: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        let script = generate_install_reg(exe_path, menu_label);
        import_reg_script(&script, "textcraft-install-shell.reg")?;
        Ok(format!("Registered \"{menu_label}\" for {} text formats ({})", COMMON_TEXT_EXTENSIONS.len(), normalize_windows_path(exe_path)))
    }
    #[cfg(not(windows))]
    {
        let _ = (exe_path, menu_label);
        Err("Windows Explorer context menu integration is only available on Windows".to_owned())
    }
}

/// Unregisters TextCraft's `HKCU` context menu entries and Open-With metadata cleanly.
pub fn uninstall_windows_context_menu() -> Result<String, String> {
    #[cfg(windows)]
    {
        let script = generate_uninstall_reg();
        import_reg_script(&script, "textcraft-uninstall-shell.reg")?;
        Ok(format!("Removed TextCraft Explorer menu from {} text formats", COMMON_TEXT_EXTENSIONS.len()))
    }
    #[cfg(not(windows))]
    {
        Err("Windows Explorer context menu integration is only available on Windows".to_owned())
    }
}

#[cfg(windows)]
fn import_reg_script(script: &str, filename: &str) -> Result<(), String> {
    use std::fs;
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let unique = format!("{}-{filename}", std::process::id());
    let temp_path = std::env::temp_dir().join(unique);
    let bytes = encode_reg_utf16le(script);
    fs::write(&temp_path, bytes).map_err(|err| format!("failed to write temporary .reg file: {err}"))?;

    let output = Command::new("reg.exe").arg("import").arg(&temp_path).creation_flags(CREATE_NO_WINDOW).output();
    let _ = fs::remove_file(&temp_path);

    match output {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            Err(format!("reg.exe import failed: {detail}"))
        }
        Err(err) => Err(format!("failed to launch reg.exe: {err}")),
    }
}

/// Extracts the string value from `reg.exe query <key> /ve` output.
#[must_use]
pub fn parse_reg_query_default_value(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        if let Some((_, rhs)) = line.split_once("REG_SZ") {
            let trimmed = rhs.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        COMMON_TEXT_EXTENSIONS, DEFAULT_CONTEXT_MENU_LABEL, PROG_ID, SHELL_VERB_NAME, encode_reg_utf16le, escape_reg_string, generate_install_reg,
        generate_uninstall_reg, normalize_windows_path, parse_reg_query_default_value,
    };

    #[test]
    fn install_reg_scopes_strictly_to_hkcu_text_extensions() {
        let exe = Path::new(r"\\?\C:\Apps\TextCraft\textcraft.exe");
        let reg = generate_install_reg(exe, DEFAULT_CONTEXT_MENU_LABEL);

        assert!(reg.starts_with("Windows Registry Editor Version 5.00"));
        assert!(!reg.contains("HKEY_LOCAL_MACHINE"));
        assert!(!reg.contains("HKEY_CLASSES_ROOT"));
        assert!(!reg.contains(r"\\?\"));
        assert!(reg.contains(&format!(r"[HKEY_CURRENT_USER\Software\Classes\SystemFileAssociations\.txt\shell\{SHELL_VERB_NAME}]")));
        assert!(reg.contains(&format!("@=\"{DEFAULT_CONTEXT_MENU_LABEL}\"")));
        assert!(reg.contains(r#""Icon"="C:\\Apps\\TextCraft\\textcraft.exe,0""#));
        assert!(reg.contains(r#"@="\"C:\\Apps\\TextCraft\\textcraft.exe\" \"%1\"""#));
        assert!(reg.contains(r"[HKEY_CURRENT_USER\Software\Classes\.md\OpenWithProgids]"));
        assert!(reg.contains(&format!("\"{PROG_ID}\"=hex(0):")));
        assert!(!reg.contains(r"\*\shell"));
        assert!(!COMMON_TEXT_EXTENSIONS.contains(&".exe"));
        assert!(!COMMON_TEXT_EXTENSIONS.contains(&".zip"));
    }

    #[test]
    fn uninstall_reg_deletes_only_textcraft_keys_and_values() {
        let reg = generate_uninstall_reg();
        assert!(reg.contains(&format!(r"[-HKEY_CURRENT_USER\Software\Classes\{PROG_ID}]")));
        assert!(reg.contains(r"[-HKEY_CURRENT_USER\Software\Classes\Applications\textcraft.exe]"));
        assert!(reg.contains(&format!(r"[-HKEY_CURRENT_USER\Software\Classes\SystemFileAssociations\.txt\shell\{SHELL_VERB_NAME}]")));
        assert!(reg.contains(&format!("\"{PROG_ID}\"=-")));
    }

    #[test]
    fn utf16le_encoding_preserves_bom_crlf_and_chinese_label() {
        let raw = format!("Header\n@=\"{DEFAULT_CONTEXT_MENU_LABEL}\"\n");
        let encoded = encode_reg_utf16le(&raw);
        assert_eq!(&encoded[..2], &[0xFF, 0xFE]);
        let units: Vec<u16> = encoded[2..].as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        let decoded = String::from_utf16(&units).expect("valid UTF-16LE");
        assert!(decoded.contains("\r\n"));
        assert!(decoded.contains(DEFAULT_CONTEXT_MENU_LABEL));
    }

    #[test]
    fn path_normalization_and_query_parsing_work() {
        assert_eq!(normalize_windows_path(Path::new(r"\\?\F:\Workspace\textcraft.exe")), r"F:\Workspace\textcraft.exe");
        assert_eq!(escape_reg_string(r#"C:\a "b""#), r#"C:\\a \"b\""#);
        let sample = "\r\nHKEY_CURRENT_USER\\Software\\Classes\\SystemFileAssociations\\.txt\\shell\\TextCraft.Edit\\command\r\n    (默认)    REG_SZ    \"F:\\TextCraft\\textcraft.exe\" \"%1\"\r\n";
        assert_eq!(parse_reg_query_default_value(sample).as_deref(), Some("\"F:\\TextCraft\\textcraft.exe\" \"%1\""));
    }
}
