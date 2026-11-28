//! Captures offscreen PNG screenshots + JSON diagnostic/AccessKit reports of TextCraft UI states.
//!
//! Run with:
//! `cargo run -p textcraft-ui-egui --example capture_ui --features snapshot -- target/screenshots/v0.2a`

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::path::PathBuf;
use std::process::ExitCode;

use craft_theme::{ContrastChoice, ModeChoice, ThemeId};
use textcraft_engine::Command;
use textcraft_ui_egui::automation::UiDriver;
use textcraft_ui_egui::split::SplitDirection;

fn main() -> ExitCode {
    let out_dir = std::env::args().nth(1).map_or_else(|| PathBuf::from("target/screenshots/v0.2a"), PathBuf::from);
    if let Err(err) = std::fs::create_dir_all(&out_dir) {
        eprintln!("failed to create {}: {err}", out_dir.display());
        return ExitCode::FAILURE;
    }

    let sample_rs = PathBuf::from("crates/buffer/src/lib.rs");
    let sample_md = PathBuf::from("README.md");
    let mut initial = Vec::new();
    if sample_md.is_file() {
        initial.push(sample_md);
    }
    if sample_rs.is_file() {
        initial.push(sample_rs);
    }

    let mut driver = UiDriver::new(initial, 1280.0, 800.0);

    // 1. Dark theme (ArtCraft Pro default) with Rust code open + multi-tab.
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Dark, ContrastChoice::Standard);
    let dark_report = match driver.capture_png(&out_dir.join("01_dark_rust.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture dark failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 2. Light theme (Pro Light) with Find & Replace bar open + CJK sample tab.
    driver.execute_command(Command::NewTab);
    driver.execute_command(Command::InsertText {
        char_idx: 0,
        text: "# TextCraft 自动化截图检验 (ArtCraft Native UI)\n\n支持任意纯文本、代码与中文混排编辑，遵循 ArtCraft Suite Themes 设计规范。\nfn craft_demo() -> &'static str {\n    \"ArtCraft Native UI · 零 WebView 纯 Rust\"\n}\n"
            .to_owned(),
    });
    driver.execute_command(Command::SetLanguage { language: "Rust".to_owned() });
    driver.app_mut().open_find_for_automation("TextCraft", true);
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Light, ContrastChoice::Standard);
    let light_report = match driver.capture_png(&out_dir.join("02_light_find_cjk.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture light failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 3. High-contrast Dark theme (Pro High Contrast) with Word Wrap enabled and long paragraph.
    driver.app_mut().close_find_for_automation();
    driver.app_mut().set_word_wrap_for_automation(true);
    driver.execute_command(Command::InsertText {
        char_idx: 0,
        text: "// High-Contrast + Word Wrap verification line: TextCraft renders long UTF-8 & 中文 lines smoothly inside authentic craft-ui AppShell slots without clipping or horizontal overflow.\n\n".to_owned(),
    });
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Dark, ContrastChoice::High);
    let hc_report = match driver.capture_png(&out_dir.join("03_high_contrast_wrap.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture high-contrast failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 4. v0.2-B Editing Features: Multi-Cursor + Bracket Matching + Bookmarks + Code Folding.
    driver.app_mut().set_word_wrap_for_automation(false);
    driver.execute_command(Command::NewTab);
    driver.execute_command(Command::InsertText {
        char_idx: 0,
        text: "fn folded_helper(items: &[&str]) -> usize {\n    let mut total = 0;\n    for item in items {\n        total += item.len();\n    }\n    total\n}\n\nfn main() {\n    let alpha = (1 + 2);\n    let beta = (3 + 4);\n    let gamma = (5 + 6);\n    println!(\"{alpha} {beta} {gamma}\");\n}\n"
            .to_owned(),
    });
    driver.execute_command(Command::SetLanguage { language: "Rust".to_owned() });
    driver.execute_command(Command::ToggleFold { line: 0 });
    driver.execute_command(Command::ToggleBookmark { line: 0 });
    driver.execute_command(Command::ToggleBookmark { line: 8 });
    // Place caret on `(` in `let alpha = (1 + 2);` and add two vertical cursors below.
    let alpha_paren_offset = "fn folded_helper(items: &[&str]) -> usize {\n    let mut total = 0;\n    for item in items {\n        total += item.len();\n    }\n    total\n}\n\nfn main() {\n    let alpha = ".chars().count();
    driver.execute_command(Command::SetSelection { selection: textcraft_buffer::Selection::caret(alpha_paren_offset) });
    driver.execute_command(Command::AddCursorVertical { up: false });
    driver.execute_command(Command::AddCursorVertical { up: false });
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Dark, ContrastChoice::Standard);
    let edit_report = match driver.capture_png(&out_dir.join("04_editing_features.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture editing features failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 5. Stage B: Flexible Multi-Directional Split View (Left + Top-Right different file + Bottom-Right same file).
    driver.execute_command(Command::SwitchTab { index: 1 });
    driver.app_mut().split_active_for_automation(SplitDirection::Right);
    driver.execute_command(Command::SwitchTab { index: 0 });
    driver.app_mut().split_active_for_automation(SplitDirection::Down);
    driver.execute_command(Command::SwitchTab { index: 1 });
    driver.app_mut().set_sync_scroll_for_automation(true);
    let split_report = match driver.capture_png(&out_dir.join("05_split_workspace.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture split workspace failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    println!(
        "Captured 5 scenarios to {} | violations: dark={}, light={}, hc={}, edit={}, split={}",
        out_dir.display(),
        dark_report.violations.len(),
        light_report.violations.len(),
        hc_report.violations.len(),
        edit_report.violations.len(),
        split_report.violations.len()
    );

    let combined = serde_json::json!({
        "scenarios": [dark_report, light_report, hc_report, edit_report, split_report],
    });
    if let Ok(json_text) = serde_json::to_string_pretty(&combined) {
        let _ = std::fs::write(out_dir.join("report.json"), json_text);
    }
    ExitCode::SUCCESS
}
