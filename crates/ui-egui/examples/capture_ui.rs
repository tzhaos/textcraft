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
use textcraft_ui_egui::i18n::{LanguagePref, set_language_pref};
use textcraft_ui_egui::markdown::MarkdownViewMode;
use textcraft_ui_egui::notifications::{NotificationAction, NotificationActionId, NotificationSpec, NotificationTone};
use textcraft_ui_egui::panels::SearchStudioTab;
use textcraft_ui_egui::storage::MarkdownStylePreset;

fn main() -> ExitCode {
    let _ = textcraft_syntax::syntax_set();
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
    set_language_pref(LanguagePref::En);

    // 1. Dark theme (ArtCraft Pro default) with Rust code open + multi-tab.
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Dark, ContrastChoice::Standard);
    let dark_report = match driver.capture_png(&out_dir.join("01_dark_rust.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture dark failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 2. Light theme (Pro Light) with Find & Replace bar open + CJK sample tab + pinned first tab.
    driver.execute_command(Command::SwitchTab { index: 0 });
    driver.app_mut().set_active_tab_pinned_for_automation(true);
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

    // 5. Minimal Mode Markdown Split Preview (Dark).
    driver.execute_command(Command::SwitchTab { index: 0 });
    driver.app_mut().set_markdown_mode_for_automation(MarkdownViewMode::Split, false);
    driver.settle(2);
    let split_report = match driver.capture_png(&out_dir.join("05_markdown_split_dark.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture markdown split failed: {err}");
            return ExitCode::FAILURE;
        }
    };
    driver.app_mut().set_markdown_mode_for_automation(MarkdownViewMode::Source, false);

    // 6. Stage B: Built-in Side-by-Side Diff Viewer with inline character-level highlights.
    let diff_left = "pub struct EngineConfig {\n    pub tab_width: usize,\n    pub large_file_mb: usize,\n    pub sync_scroll: bool,\n    pub theme: &'static str,\n}\n\nfn default_config() -> EngineConfig {\n    EngineConfig {\n        tab_width: 4,\n        large_file_mb: 16,\n        sync_scroll: false,\n        theme: \"craft.artcraft\",\n    }\n}\n";
    let diff_right = "pub struct EngineConfig {\n    pub tab_width: usize,\n    pub large_file_mb: usize,\n    pub sync_scroll: bool,\n    pub word_wrap: bool,\n    pub theme: &'static str,\n}\n\nfn default_config() -> EngineConfig {\n    EngineConfig {\n        tab_width: 4,\n        large_file_mb: 16,\n        sync_scroll: true,\n        word_wrap: false,\n        theme: \"craft.pro\",\n    }\n}\n";
    driver.app_mut().open_diff_for_automation("config.rs (Disk)", diff_left, "config.rs (Buffer)", diff_right);
    let diff_report = match driver.capture_png(&out_dir.join("06_diff_side_by_side.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture diff view failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 7. Stage B: Fuzzy Command Palette overlay over pure editor workspace.
    driver.app_mut().close_diff_for_automation();
    driver.app_mut().open_command_palette_for_automation("split");
    let palette_report = match driver.capture_png(&out_dir.join("07_command_palette.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture palette failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 8. Settings tab (Dark, Appearance section with Select dropdowns & Switch).
    driver.app_mut().open_settings_for_automation();
    let settings_report = match driver.capture_png(&out_dir.join("08_settings_tab.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture settings tab failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 9. Settings tab (Light, Editor section + Read-Only status bar chip verification).
    driver.app_mut().set_settings_section_for_automation(textcraft_ui_egui::settings_view::SettingsSection::Editor);
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Light, ContrastChoice::Standard);
    driver.execute_command(Command::SetReadOnly { read_only: true });
    let settings_editor_report = match driver.capture_png(&out_dir.join("09_settings_editor_light.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture settings editor light failed: {err}");
            return ExitCode::FAILURE;
        }
    };
    let _ = settings_editor_report;

    // 10. Simplified Chinese (`zh`) i18n verification: Appearance settings + Chinese MenuBar & Status Bar.
    set_language_pref(LanguagePref::Zh);
    driver.app_mut().set_settings_section_for_automation(textcraft_ui_egui::settings_view::SettingsSection::Appearance);
    let settings_zh_report = match driver.capture_png(&out_dir.join("10_settings_zh_light.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture settings zh light failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 11. Popup regression check: open below-tabs `文件` dropdown menu and hover a row to verify unified accent hover.
    driver.click_at(34.0, 52.0);
    let _ = driver.hover_at(90.0, 96.0);
    let menu_popup_report = match driver.capture_png(&out_dir.join("11_menu_popup_zh_light.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture menu popup failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 12. Status bar hover & bottom-right edge-aware context menu verification on editor canvas.
    driver.press_key(egui::Key::Escape, egui::Modifiers::NONE);
    driver.execute_command(Command::SwitchTab { index: 0 });
    driver.execute_command(Command::SetReadOnly { read_only: false });
    let _ = driver.hover_at(1035.0, 776.0);
    let status_hover_report = match driver.capture_png(&out_dir.join("12_status_bar_hover_zh_light.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture status bar hover failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // Right-click near bottom-right corner of the 1280x800 canvas so context menu flips up-and-left.
    driver.right_click_at(1210.0, 720.0);
    let _ = driver.hover_at(1080.0, 320.0);
    let ctx_menu_report = match driver.capture_png(&out_dir.join("13_context_menu_edge_zh_light.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture context menu edge failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 14. v0.8.0 Shortcuts Settings section (6th aligned sidebar icon + interactive keymap cards).
    driver.click_at(100.0, 200.0);
    driver.press_key(egui::Key::Escape, egui::Modifiers::NONE);
    driver.app_mut().open_settings_for_automation();
    driver.app_mut().set_settings_section_for_automation(textcraft_ui_egui::settings_view::SettingsSection::Shortcuts);
    let shortcuts_report = match driver.capture_png(&out_dir.join("14_settings_shortcuts_zh_light.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture shortcuts settings failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 15. v1.1.0 Centered Movable Search Studio (Replace + Compare) & Live Update Progress Toast (Dark, Deep Indigo).
    set_language_pref(LanguagePref::En);
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Dark, ContrastChoice::Standard);
    driver.execute_command(Command::SwitchTab { index: 1 });
    driver.execute_command(Command::SetReadOnly { read_only: false });
    driver.click_at(160.0, 240.0);
    driver.app_mut().open_find_tab_for_automation(SearchStudioTab::Replace, "TextBuffer");
    {
        let notifs = driver.app_mut().notifications_mut_for_automation();
        notifs.push_success("PDF exported", "Exported 4 page(s) to PDF");
        notifs.upsert(
            NotificationSpec::new(NotificationTone::Progress, "Downloading TextCraft v2.0.0", "Downloading and verifying release package…")
                .with_key("textcraft_updater")
                .with_progress(Some(0.47), "6.2 MB / 13.3 MB · 47%")
                .with_actions(vec![NotificationAction::secondary("Cancel", NotificationActionId::UpdateCancelDownload)]),
        );
    }
    driver.settle(2);
    let studio_toast_report = match driver.capture_png(&out_dir.join("15_search_studio_and_toast_dark.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture search studio + toast failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 16. v1.1.0 Notification Center Drawer open above status-bar bell + Compare tab (Chinese Light).
    set_language_pref(LanguagePref::Zh);
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Light, ContrastChoice::Standard);
    driver.app_mut().open_find_tab_for_automation(SearchStudioTab::Compare, "");
    {
        let notifs = driver.app_mut().notifications_mut_for_automation();
        notifs.upsert(
            NotificationSpec::new(NotificationTone::Success, "新版本 v2.0.0 已就绪", "已通过 SHA-256 完整性校验，重启 TextCraft 即可完成安装。")
                .with_key("textcraft_updater")
                .with_persistent(true)
                .with_actions(vec![
                    NotificationAction::primary("立即重启更新", NotificationActionId::UpdateRestartNow),
                    NotificationAction::secondary("退出时安装", NotificationActionId::Dismiss(0)),
                ]),
        );
        notifs.set_drawer_open(true);
    }
    driver.settle(2);
    let _ = driver.hover_at(1250.0, 776.0);
    driver.settle(2);
    let notif_drawer_report = match driver.capture_png(&out_dir.join("16_compare_and_notif_center_zh.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture notif center drawer failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // 17. Minimal Mode Markdown Split Preview QA (Chinese Light).
    driver.app_mut().notifications_mut_for_automation().set_drawer_open(false);
    driver.app_mut().notifications_mut_for_automation().clear_completed();
    driver.app_mut().close_find_for_automation();
    driver.execute_command(Command::SwitchTab { index: 0 });
    driver.app_mut().set_markdown_mode_for_automation(MarkdownViewMode::Split, false);
    driver.settle(3);
    let md_live_split_report = match driver.capture_png(&out_dir.join("17_markdown_split_zh_light.png")) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("capture markdown split failed: {err}");
            return ExitCode::FAILURE;
        }
    };
    let _ = md_live_split_report;

    println!(
        "Captured 16 scenarios to {} | violations: dark={}, light={}, hc={}, edit={}, split={}, diff={}, palette={}, settings={}, settings_ed={}, settings_zh={}, menu_popup={}, status_hover={}, ctx_menu={}, shortcuts={}, studio_toast={}, notif_drawer={}",
        out_dir.display(),
        dark_report.violations.len(),
        light_report.violations.len(),
        hc_report.violations.len(),
        edit_report.violations.len(),
        split_report.violations.len(),
        diff_report.violations.len(),
        palette_report.violations.len(),
        settings_report.violations.len(),
        settings_editor_report.violations.len(),
        settings_zh_report.violations.len(),
        menu_popup_report.violations.len(),
        status_hover_report.violations.len(),
        ctx_menu_report.violations.len(),
        shortcuts_report.violations.len(),
        studio_toast_report.violations.len(),
        notif_drawer_report.violations.len()
    );

    let combined = serde_json::json!({
        "scenarios": [
            dark_report,
            light_report,
            hc_report,
            edit_report,
            split_report,
            diff_report,
            palette_report,
            settings_report,
            settings_editor_report,
            settings_zh_report,
            menu_popup_report,
            status_hover_report,
            ctx_menu_report,
            shortcuts_report,
            studio_toast_report,
            notif_drawer_report
        ],
    });
    if let Ok(json_text) = serde_json::to_string_pretty(&combined) {
        let _ = std::fs::write(out_dir.join("report.json"), json_text);
    }

    if let Err(err) = capture_readme_github_qa(&out_dir) {
        eprintln!("readme github qa capture failed: {err}");
        return ExitCode::FAILURE;
    }

    if let Err(err) = capture_bilingual_readme_gallery(&out_dir) {
        eprintln!("bilingual gallery capture failed: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn capture_readme_github_qa(out_dir: &std::path::Path) -> Result<(), String> {
    let readme = PathBuf::from("README.md");
    if !readme.is_file() {
        return Ok(());
    }
    set_language_pref(LanguagePref::Zh);
    let mut driver = UiDriver::new(vec![readme], 1440.0, 900.0);
    set_language_pref(LanguagePref::Zh);
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Light, ContrastChoice::Standard);
    driver.app_mut().set_markdown_style_for_automation(MarkdownStylePreset::GitHub);
    driver.app_mut().set_markdown_mode_for_automation(MarkdownViewMode::Live, false);
    driver.settle(3);
    std::thread::sleep(std::time::Duration::from_millis(350));
    driver.settle(3);
    driver.capture_png(&out_dir.join("18_readme_github_hero_light.png")).map_err(|e| e.to_string())?;

    driver.app_mut().scroll_markdown_to_line_for_automation(35);
    driver.settle(3);
    std::thread::sleep(std::time::Duration::from_millis(450));
    driver.app_mut().scroll_markdown_to_line_for_automation(35);
    driver.settle(3);
    driver.capture_png(&out_dir.join("19_readme_github_tour_grid.png")).map_err(|e| e.to_string())?;

    // Minimal live mode with left margin line-rail TOC + hybrid right-click syntax toolbox.
    driver.app_mut().set_markdown_toc_for_automation(false, false);
    driver.app_mut().scroll_markdown_to_line_for_automation(0);
    driver.settle(3);
    driver.capture_png(&out_dir.join("20_minimal_live_zh_light.png")).map_err(|e| e.to_string())?;

    driver.right_click_at(720.0, 340.0);
    driver.settle(2);
    driver.capture_png(&out_dir.join("21_minimal_live_context_toolbox_zh_light.png")).map_err(|e| e.to_string())?;

    // Live WYSIWYG margin TOC swapped to the Right whitespace margin (scrolled to show active scroll-spy segment).
    driver.click_at(720.0, 88.0);
    driver.app_mut().set_markdown_toc_for_automation(true, false);
    driver.app_mut().scroll_markdown_to_line_for_automation(55);
    driver.settle(3);
    driver.capture_png(&out_dir.join("22_minimal_live_toc_right_zh_light.png")).map_err(|e| e.to_string())?;

    // Live WYSIWYG margin TOC collapsed to pure horizontal line-language minimap on the Left margin.
    driver.app_mut().set_markdown_toc_for_automation(false, true);
    driver.app_mut().scroll_markdown_to_line_for_automation(55);
    driver.settle(3);
    driver.capture_png(&out_dir.join("23_minimal_live_toc_lines_zh_light.png")).map_err(|e| e.to_string())?;

    // 1920x1080 wide-monitor check: TOC anchors cleanly beside the centered prose column (not stuck at far window edges).
    let readme_wide = PathBuf::from("README.md");
    let mut wide_driver = UiDriver::new(vec![readme_wide], 1920.0, 1080.0);
    set_language_pref(LanguagePref::Zh);
    wide_driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Light, ContrastChoice::Standard);
    wide_driver.app_mut().set_markdown_style_for_automation(MarkdownStylePreset::GitHub);
    wide_driver.app_mut().set_markdown_mode_for_automation(MarkdownViewMode::Live, false);
    wide_driver.app_mut().set_markdown_toc_for_automation(false, false);
    wide_driver.settle(3);
    wide_driver.capture_png(&out_dir.join("24_wide_1920_toc_left_zh_light.png")).map_err(|e| e.to_string())?;
    wide_driver.app_mut().set_markdown_toc_for_automation(true, false);
    wide_driver.settle(3);
    wide_driver.capture_png(&out_dir.join("25_wide_1920_toc_right_zh_light.png")).map_err(|e| e.to_string())?;
    Ok(())
}

fn capture_bilingual_readme_gallery(out_dir: &std::path::Path) -> Result<(), String> {
    for (lang_code, lang_pref) in [("en", LanguagePref::En), ("zh", LanguagePref::Zh)] {
        let dir = out_dir.join(lang_code);
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        capture_locale_gallery(&dir, lang_pref)?;
    }
    Ok(())
}

fn capture_locale_gallery(dir: &std::path::Path, lang: LanguagePref) -> Result<(), String> {
    let is_zh = lang == LanguagePref::Zh;
    set_language_pref(lang);

    let sample_md = PathBuf::from("README.md");
    let sample_rs = PathBuf::from("crates/buffer/src/lib.rs");
    let mut initial = Vec::new();
    if sample_md.is_file() {
        initial.push(sample_md);
    }
    if sample_rs.is_file() {
        initial.push(sample_rs);
    }

    let mut driver = UiDriver::new(initial, 1280.0, 800.0);
    // Apply locale AFTER UiDriver::new (which resets language pref to PersistedSettings::default = System).
    set_language_pref(lang);
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Dark, ContrastChoice::Standard);

    // 1. Hero: Dark Rust editor with Deep Indigo accent.
    driver.capture_png(&dir.join("hero.png")).map_err(|e| e.to_string())?;

    // 2. Centered Search Studio (Replace) + Live Download Progress Toast (Dark).
    driver.app_mut().open_find_tab_for_automation(SearchStudioTab::Replace, "TextBuffer");
    {
        let notifs = driver.app_mut().notifications_mut_for_automation();
        if is_zh {
            notifs.push_success("PDF 导出完成", "已导出 4 页到 PDF");
            notifs.upsert(
                NotificationSpec::new(NotificationTone::Progress, "正在下载 TextCraft v2.0.0", "正在下载并准备校验更新包…")
                    .with_key("textcraft_updater")
                    .with_progress(Some(0.47), "6.2 MB / 13.3 MB · 47%")
                    .with_actions(vec![NotificationAction::secondary("取消", NotificationActionId::UpdateCancelDownload)]),
            );
        } else {
            notifs.push_success("PDF exported", "Exported 4 page(s) to PDF");
            notifs.upsert(
                NotificationSpec::new(NotificationTone::Progress, "Downloading TextCraft v2.0.0", "Downloading and verifying release package…")
                    .with_key("textcraft_updater")
                    .with_progress(Some(0.47), "6.2 MB / 13.3 MB · 47%")
                    .with_actions(vec![NotificationAction::secondary("Cancel", NotificationActionId::UpdateCancelDownload)]),
            );
        }
    }
    driver.settle(2);
    driver.capture_png(&dir.join("tour-search-notifications.png")).map_err(|e| e.to_string())?;

    // 3. Compare Tab + Notification Center Drawer (Light).
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Light, ContrastChoice::Standard);
    driver.app_mut().open_find_tab_for_automation(SearchStudioTab::Compare, "");
    {
        let notifs = driver.app_mut().notifications_mut_for_automation();
        if is_zh {
            notifs.upsert(
                NotificationSpec::new(NotificationTone::Success, "新版本 v2.0.0 已就绪", "已通过 SHA-256 完整性校验，重启 TextCraft 即可完成安装。")
                    .with_key("textcraft_updater")
                    .with_persistent(true)
                    .with_actions(vec![
                        NotificationAction::primary("立即重启更新", NotificationActionId::UpdateRestartNow),
                        NotificationAction::secondary("退出时安装", NotificationActionId::Dismiss(0)),
                    ]),
            );
        } else {
            notifs.upsert(
                NotificationSpec::new(
                    NotificationTone::Success,
                    "Update v2.0.0 ready to install",
                    "Verified with SHA-256. Restart TextCraft to complete the update.",
                )
                .with_key("textcraft_updater")
                .with_persistent(true)
                .with_actions(vec![
                    NotificationAction::primary("Restart to Update", NotificationActionId::UpdateRestartNow),
                    NotificationAction::secondary("Install on Exit", NotificationActionId::Dismiss(0)),
                ]),
            );
        }
        notifs.set_drawer_open(true);
    }
    driver.settle(2);
    driver.capture_png(&dir.join("tour-compare-center.png")).map_err(|e| e.to_string())?;

    // 4. Side-by-Side Diff Viewer (Dark).
    driver.app_mut().notifications_mut_for_automation().set_drawer_open(false);
    driver.app_mut().notifications_mut_for_automation().clear_completed();
    driver.app_mut().close_find_for_automation();
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Dark, ContrastChoice::Standard);
    let diff_left = "pub struct EngineConfig {\n    pub tab_width: usize,\n    pub large_file_mb: usize,\n    pub sync_scroll: bool,\n    pub theme: &'static str,\n}\n\nfn default_config() -> EngineConfig {\n    EngineConfig {\n        tab_width: 4,\n        large_file_mb: 16,\n        sync_scroll: false,\n        theme: \"craft.artcraft\",\n    }\n}\n";
    let diff_right = "pub struct EngineConfig {\n    pub tab_width: usize,\n    pub large_file_mb: usize,\n    pub sync_scroll: bool,\n    pub word_wrap: bool,\n    pub theme: &'static str,\n}\n\nfn default_config() -> EngineConfig {\n    EngineConfig {\n        tab_width: 4,\n        large_file_mb: 16,\n        sync_scroll: true,\n        word_wrap: false,\n        theme: \"craft.pro\",\n    }\n}\n";
    let (left_title, right_title) =
        if is_zh { ("config.rs (磁盘)", "config.rs (当前缓冲)") } else { ("config.rs (Disk)", "config.rs (Buffer)") };
    driver.app_mut().open_diff_for_automation(left_title, diff_left, right_title, diff_right);
    driver.settle(2);
    driver.capture_png(&dir.join("tour-diff.png")).map_err(|e| e.to_string())?;

    // 5. Minimal Mode Rust Editor (Light).
    driver.app_mut().close_diff_for_automation();
    driver.execute_command(Command::SwitchTab { index: 1 });
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Light, ContrastChoice::Standard);
    driver.settle(2);
    driver.capture_png(&dir.join("tour-editor-light.png")).map_err(|e| e.to_string())?;

    // 6. Settings -> Appearance (Light, Deep Indigo default accent).
    driver.app_mut().open_settings_for_automation();
    driver.app_mut().set_settings_section_for_automation(textcraft_ui_egui::settings_view::SettingsSection::Appearance);
    driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Light, ContrastChoice::Standard);
    driver.capture_png(&dir.join("tour-settings.png")).map_err(|e| e.to_string())?;

    // 7. MarkCraft-in-TextCraft: Antigravity-Grade Markdown Split Preview + Alerts + Syntect Code (Light).
    let mut md_driver = UiDriver::new(Vec::new(), 1280.0, 800.0);
    set_language_pref(lang);
    md_driver.set_appearance(ThemeId::parse("craft.pro").ok(), ModeChoice::Light, ContrastChoice::Standard);
    let md_sample = if is_zh {
        "# TextCraft · 极简高性能文本与 Markdown 编辑器\n\n融合 **Antigravity 视觉美学** 与 *Typora 即时编辑体验*，零侧边栏、零 Electron、全工作区禁止 `unsafe`。\n\n> [!TIP]\n> 点击任意复选框即可直接写回源码（支持 `Ctrl+Z` 撤销），右键唤出上下文格式化工具箱。\n\n## 核心能力一览\n\n- [x] **极简无干扰界面**：顶栏标签无缝融入纯白菜单栏，零左右边栏与分屏负担\n- [x] **Typora 级单画布即时编辑**：光标落入自动展开语法符号，离开平滑还原\n- [x] **Syntect 多语言语法高亮代码卡** + 矢量复制按钮 + 5 种语义 Alerts 卡片\n- [ ] 打开 `.txt` / `.log` 时**零 Markdown 运行时开销**\n\n## 吞吐实测\n\n| 基准项 | 实测速度 | 架构说明 |\n| :--- | ---: | :--- |\n| 32 MiB 流式读盘 | `1,489 MiB/s` | 256 KiB 分块直写 Rope |\n| 脏草稿移交 | `6.6 µs` | O(1) Arc 共享后台落盘 |\n\n```rust\npub fn open_minimal_editor() -> &'static str {\n    \"Fast, pure-Rust, zero-bloat editing\"\n}\n```\n"
    } else {
        "# TextCraft · Minimal High-Speed Text & Markdown Editor\n\nFusing **Antigravity visual craft** with *Typora live WYSIWYG ergonomics* — zero sidebars, zero Electron, `#![forbid(unsafe_code)]`.\n\n> [!TIP]\n> Click any task checkbox to write back cleanly (`Ctrl+Z` undoable), or right-click for the context formatting toolbox.\n\n## Capabilities\n\n- [x] **Pure Minimal UI**: Win11 Notepad connected tabs, zero permanent sidebars or split clutter\n- [x] **Typora-Grade Live WYSIWYG**: caret-aware token folding with exact 2D cursor hit-testing\n- [x] **Syntect highlighted code cards** with vector Copy button & 5 GitHub/AGY Alert callouts\n- [ ] **Zero Markdown RAM** when opening `.txt` / `.log` / code files\n\n## Measured Throughput\n\n| Operation | Speed | Architecture |\n| :--- | ---: | :--- |\n| 32 MiB Stream Load | `1,489 MiB/s` | 256 KiB chunks into Rope |\n| Dirty Draft Handoff | `6.6 µs` | O(1) Arc clone to async actor |\n\n```rust\npub fn open_minimal_editor() -> &'static str {\n    \"Fast, pure-Rust, zero-bloat editing\"\n}\n```\n"
    };
    md_driver.execute_command(Command::InsertText { char_idx: 0, text: md_sample.to_owned() });
    md_driver.execute_command(Command::SetLanguage { language: "Markdown".to_owned() });
    md_driver.app_mut().set_word_wrap_for_automation(true);
    md_driver.app_mut().set_markdown_mode_for_automation(MarkdownViewMode::Split, false);
    md_driver.settle(3);
    md_driver.capture_png(&dir.join("tour-preview.png")).map_err(|e| e.to_string())?;

    // 8. Typora-Style Single-Canvas Live WYSIWYG Mode (Light).
    md_driver.app_mut().set_markdown_mode_for_automation(MarkdownViewMode::Live, true);
    md_driver.settle(3);
    md_driver.capture_png(&dir.join("tour-markdown-live.png")).map_err(|e| e.to_string())?;

    // 9. Two-Pane Markdown Export Studio (Live A4 Preview + PDF 1.7 / Standalone HTML5).
    md_driver.app_mut().open_export_studio_for_automation();
    md_driver.settle(3);
    md_driver.capture_png(&dir.join("tour-export-studio.png")).map_err(|e| e.to_string())?;
    if is_zh {
        // Click directly inside `**Antigravity 视觉美学**` to verify Typora caret-aware token folding live!
        md_driver.click_at(195.0, 158.0);
        md_driver.settle(2);
        md_driver.capture_png(&dir.join("typora-live-active.png")).map_err(|e| e.to_string())?;
    }

    Ok(())
}
