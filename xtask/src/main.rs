//! Workspace quality & ArtCraft compliance gate runner (`cargo run -p xtask -- check`).

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod icon;

use std::path::Path;
use std::process::{Command, ExitCode};

const REQUIRED_GOVERNANCE_FILES: &[&str] = &[
    "AGENTS.md",
    "CLAUDE.md",
    "LICENSE-MIT",
    "LICENSE-APACHE",
    "NOTICE",
    "ATTRIBUTION.md",
    "deny.toml",
    "rustfmt.toml",
    "clippy.toml",
    "README.md",
    "ROADMAP.md",
];

const FORBIDDEN_PATTERNS: &[(&str, &str)] = &[
    ("egui::ComboBox", "use craft_ui controls/menus instead of egui::ComboBox (clippy.toml)"),
    ("allow(unsafe_code)", "unsafe_code is forbidden across TextCraft"),
    (".on_hover_text(", "use crate::tooltip::show_codex_tooltip* instead of raw egui hover tooltips"),
    (".tooltip(", "use crate::tooltip::show_codex_tooltip* instead of craft-ui legacy pill tooltips"),
];

fn run(program: &str, args: &[&str]) -> bool {
    eprintln!(">>> {program} {}", args.join(" "));
    match Command::new(program).args(args).status() {
        Ok(status) => status.success(),
        Err(error) => {
            eprintln!("failed to run {program}: {error}");
            false
        }
    }
}

fn check_governance_files() -> bool {
    let mut ok = true;
    for path in REQUIRED_GOVERNANCE_FILES {
        if !Path::new(path).is_file() {
            eprintln!("compliance error: missing required file `{path}`");
            ok = false;
        }
    }
    ok
}

fn scan_rust_dir(dir: &Path, ok: &mut bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_rust_dir(&path, ok);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            for (needle, reason) in FORBIDDEN_PATTERNS {
                if text.contains(needle) {
                    eprintln!("compliance error in {}: forbidden pattern `{needle}` ({reason})", path.display());
                    *ok = false;
                }
            }
        }
    }
}

fn has_cargo_nextest() -> bool {
    Command::new("cargo")
        .args(["nextest", "--version"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn run_workspace_tests() -> bool {
    if has_cargo_nextest() {
        run("cargo", &["nextest", "run", "--workspace"]) && run("cargo", &["test", "--workspace", "--doc"])
    } else {
        run("cargo", &["test", "--workspace"])
    }
}

fn run_audit() -> bool {
    eprintln!(">>> xtask audit (governance files & clean-room/safety patterns)");
    let mut ok = check_governance_files();
    scan_rust_dir(Path::new("crates"), &mut ok);
    scan_rust_dir(Path::new("apps"), &mut ok);
    ok
}

fn main() -> ExitCode {
    let task = std::env::args().nth(1).unwrap_or_else(|| "check".to_owned());
    match task.as_str() {
        "audit" => {
            if run_audit() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "check" | "ci" => {
            if !run_audit() {
                return ExitCode::FAILURE;
            }
            let steps: &[(&str, &[&str])] =
                &[("cargo", &["fmt", "--all", "--", "--check"]), ("cargo", &["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"])];
            for (prog, args) in steps {
                if !run(prog, args) {
                    return ExitCode::FAILURE;
                }
            }
            if !run_workspace_tests() {
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        "screenshot" => {
            let out_dir = std::env::args().nth(2).unwrap_or_else(|| "target/screenshots/latest".to_owned());
            let mut cmd = Command::new("cargo");
            cmd.args(["run", "-p", "textcraft-ui-egui", "--example", "capture_ui", "--features", "snapshot", "--", &out_dir]);
            #[cfg(windows)]
            if std::env::var_os("WGPU_BACKEND").is_none() {
                cmd.env("WGPU_BACKEND", "vulkan");
            }
            match cmd.status() {
                Ok(status) if status.success() => ExitCode::SUCCESS,
                Ok(_) => ExitCode::FAILURE,
                Err(error) => {
                    eprintln!("failed to run screenshot capture: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        "bench" => {
            if run("cargo", &["run", "--release", "-p", "textcraft-engine", "--example", "bench_suite"]) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "icon" => {
            if icon::run_icon_build() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "icon-preview" => {
            let svg = std::env::args().nth(2).unwrap_or_default();
            let png = std::env::args().nth(3).unwrap_or_default();
            let sheet = std::env::args().nth(4).unwrap_or_default();
            if !svg.is_empty() && !png.is_empty() && !sheet.is_empty() && icon::run_icon_preview(&svg, &png, &sheet) {
                ExitCode::SUCCESS
            } else {
                eprintln!("usage: cargo xtask icon-preview <in.svg> <out_256.png> <out_sheet.png>");
                ExitCode::FAILURE
            }
        }
        "version" => {
            let sub = std::env::args().nth(2).unwrap_or_default();
            let next_ver = std::env::args().nth(3).unwrap_or_default();
            if sub == "set" && !next_ver.is_empty() && set_workspace_version(next_ver.trim_start_matches('v')) {
                ExitCode::SUCCESS
            } else {
                eprintln!("usage: cargo xtask version set <semver>");
                ExitCode::FAILURE
            }
        }
        other => {
            eprintln!("unknown xtask command `{other}` (supported: check, ci, audit, screenshot, bench, icon, version)");
            ExitCode::FAILURE
        }
    }
}

fn set_workspace_version(new_version: &str) -> bool {
    let path = Path::new("Cargo.toml");
    let Ok(content) = std::fs::read_to_string(path) else {
        eprintln!("failed to read Cargo.toml");
        return false;
    };
    let mut in_workspace_pkg = false;
    let mut replaced = false;
    let mut out = String::with_capacity(content.len() + 16);
    for line in content.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_workspace_pkg = trimmed == "[workspace.package]";
        }
        if in_workspace_pkg && !replaced && trimmed.starts_with("version") && trimmed.contains('=') {
            let eol = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            out.push_str(&format!("version = \"{new_version}\"{eol}"));
            replaced = true;
            continue;
        }
        out.push_str(line);
    }
    if !replaced {
        eprintln!("could not locate [workspace.package] version in Cargo.toml");
        return false;
    }
    if let Err(err) = std::fs::write(path, out) {
        eprintln!("failed to write Cargo.toml: {err}");
        return false;
    }
    eprintln!(">>> Updated [workspace.package] version to {new_version}");
    true
}
