//! Headless GUI automation driver, offscreen PNG screenshotter, AccessKit inspector and contract auditor.
//!
//! Enables closed-loop agent & CI visual/interactive QA: drive `TextCraftApp` with clicks/keys/commands,
//! capture offscreen PNGs via `craft_ui::testing::snapshot::Renderer`, inspect the AccessKit tree and
//! Craft contract violations, and export structured diagnostic logs.

use std::path::{Path, PathBuf};

use craft_theme::{ContrastChoice, ModeChoice, ThemeId};
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::access::{self, name as access_name};
use craft_ui::testing::snapshot::Renderer;
use craft_ui::testing::{Frames, pointer};
use egui::{Event, Key, Modifiers, Pos2, Vec2};
use serde::{Deserialize, Serialize};
use textcraft_engine::Command;

use crate::diagnostics::{DiagnosticEntry, LogCategory};
use crate::{LaunchOptions, TextCraftApp};

/// Summary of one visible AccessKit node in the rendered frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessNodeInfo {
    /// Accessibility role label.
    pub role: String,
    /// Accessible name, if present.
    pub name: Option<String>,
    /// Whether the node is interactive.
    pub interactive: bool,
}

/// Complete inspection report returned alongside every captured PNG screenshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaptureReport {
    /// Path where the PNG screenshot was written.
    pub screenshot_path: PathBuf,
    /// Pixel width of the rendered screenshot.
    pub width: u32,
    /// Pixel height of the rendered screenshot.
    pub height: u32,
    /// Active document title.
    pub active_title: Option<String>,
    /// Number of open tabs.
    pub tab_count: usize,
    /// Active theme identifier.
    pub theme_id: String,
    /// Active appearance mode (`System` / `Light` / `Dark`).
    pub mode: String,
    /// Automated accessibility & Craft design-contract violations detected in this frame.
    pub violations: Vec<String>,
    /// Visible AccessKit nodes captured in this frame.
    pub access_nodes: Vec<AccessNodeInfo>,
    /// Structured diagnostic log entries accumulated up to this capture.
    pub diagnostics: Vec<DiagnosticEntry>,
}

/// Headless GUI test driver operating a real [`TextCraftApp`] over `craft_ui::testing::Frames`.
pub struct UiDriver {
    frames: Frames,
    renderer: Renderer,
    app: TextCraftApp,
}

impl UiDriver {
    /// Creates an isolated headless UI driver opening `initial_files` at `width x height`.
    #[must_use]
    pub fn new(initial_files: Vec<PathBuf>, width: f32, height: f32) -> Self {
        let mut frames = Frames::new();
        frames.screen(Vec2::new(width, height));
        frames.record_paint();
        let app = TextCraftApp::open_with_options(LaunchOptions {
            initial_files,
            no_session: true,
            new_window: true,
            managed_by: Some("ArtCraft Launcher".to_owned()),
        });
        crate::fonts::preload_cjk_sync();
        let mut driver = Self { frames, renderer: Renderer::new(), app };
        driver.settle(3);
        driver
    }

    /// Mutable access to the underlying [`TextCraftApp`].
    pub fn app_mut(&mut self) -> &mut TextCraftApp {
        &mut self.app
    }

    /// Read-only access to the underlying [`TextCraftApp`].
    #[must_use]
    pub fn app(&self) -> &TextCraftApp {
        &self.app
    }

    /// Runs `count` idle frames to let layout, focus and fonts settle.
    pub fn settle(&mut self, count: usize) {
        for _ in 0..count {
            self.step(Vec::new());
        }
    }

    /// Runs a single frame with injected `egui::Event`s.
    pub fn step(&mut self, events: Vec<Event>) {
        self.frames.root(self.app.env_snapshot());
        let _ = self.frames.frame(events, |ui| self.app.ui(ui));
    }

    /// Executes a typed [`Command`] through the app and settles two frames.
    pub fn execute_command(&mut self, command: Command) {
        self.app.execute_automation_command(command);
        self.settle(2);
    }

    /// Switches theme, mode and contrast for visual verification across Craft Suite themes.
    pub fn set_appearance(&mut self, theme_id: Option<ThemeId>, mode: ModeChoice, contrast: ContrastChoice) {
        self.app.set_appearance_for_automation(theme_id, mode, contrast);
        self.settle(2);
    }

    /// Moves the pointer to logical coordinates `(x, y)` and returns the resulting resolved cursor icon.
    pub fn hover_at(&mut self, x: f32, y: f32) -> egui::CursorIcon {
        let pos = Pos2::new(x, y);
        self.step(vec![Event::PointerMoved(pos)]);
        self.step(vec![Event::PointerMoved(pos)]);
        self.frames.cursor_icon()
    }

    /// Clicks at logical screen coordinates `(x, y)`.
    pub fn click_at(&mut self, x: f32, y: f32) {
        self.app.record_diagnostic(LogCategory::UiAction, "automation.click", format!("({x:.1}, {y:.1})"));
        let pos = Pos2::new(x, y);
        self.step(vec![Event::PointerMoved(pos)]);
        self.step(vec![pointer::press(pos)]);
        self.step(vec![pointer::release(pos)]);
        self.settle(1);
    }

    /// Right-clicks at logical screen coordinates `(x, y)` to open unified edge-aware context menus.
    pub fn right_click_at(&mut self, x: f32, y: f32) {
        self.app.record_diagnostic(LogCategory::UiAction, "automation.right_click", format!("({x:.1}, {y:.1})"));
        let pos = Pos2::new(x, y);
        self.step(vec![Event::PointerMoved(pos)]);
        self.step(vec![Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE }]);
        self.step(vec![Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE }]);
        self.settle(2);
    }

    /// Sends committed text input to the currently focused widget.
    pub fn send_text(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.app.record_diagnostic(LogCategory::UiAction, "automation.text", format!("len={}", text.len()));
        self.step(vec![Event::Text(text)]);
        self.settle(1);
    }

    /// Sends a single key press event with optional modifiers.
    pub fn press_key(&mut self, key: Key, modifiers: Modifiers) {
        self.app.record_diagnostic(LogCategory::UiAction, "automation.key", format!("{modifiers:?}+{key:?}"));
        self.step(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
        self.settle(1);
    }

    /// Renders the current UI frame offscreen to a PNG file at `path` and returns full diagnostics.
    pub fn capture_png(&mut self, path: &Path) -> Result<CaptureReport, String> {
        self.settle(2);
        let paint = self.frames.take_paint().ok_or_else(|| "no recorded paint frame".to_owned())?;
        let image = self.renderer.render(&self.frames.ctx, paint)?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir failed: {err}"))?;
        }
        image.save(path).map_err(|err| format!("save PNG failed: {err}"))?;

        let tree = self.frames.tree();
        let violations = access::violations(&self.frames.ctx, &tree);
        let access_nodes = tree
            .keys()
            .into_iter()
            .filter(|&k| !tree.is_hidden(k))
            .map(|k| AccessNodeInfo {
                role: format!("{:?}", tree.role_of(k)),
                name: access_name(&tree, k).map(str::to_owned),
                interactive: access::is_interactive(&tree, k),
            })
            .collect();

        Ok(CaptureReport {
            screenshot_path: path.to_path_buf(),
            width: image.width(),
            height: image.height(),
            active_title: self.app.active_title(),
            tab_count: self.app.tab_count(),
            theme_id: self.app.env_snapshot().theme_id().as_str().to_owned(),
            mode: format!("{:?}", self.app.env_snapshot().mode),
            violations,
            access_nodes,
            diagnostics: self.app.diagnostics(),
        })
    }
}

impl Drop for UiDriver {
    fn drop(&mut self) {
        self.renderer.finish();
    }
}

#[cfg(test)]
mod tests {
    use craft_theme::{ContrastChoice, ModeChoice, ThemeId};
    use textcraft_engine::Command;

    use super::UiDriver;

    #[test]
    fn headless_driver_drives_gui_and_logs_diagnostics() {
        let mut driver = UiDriver::new(Vec::new(), 1024.0, 640.0);
        assert_eq!(driver.app().tab_count(), 1);

        // Initial auto-focus allows direct text input without manually clicking canvas.
        driver.send_text("Hello TextCraft 中文");

        // Verify authentic OS cursors: pointing hand over top menu item, arrow over empty title bar, I-beam over text body.
        assert_eq!(driver.hover_at(28.0, 16.0), egui::CursorIcon::PointingHand);
        assert_eq!(driver.hover_at(520.0, 16.0), egui::CursorIcon::Default);
        assert_eq!(driver.hover_at(320.0, 200.0), egui::CursorIcon::Text);

        // Regression check: clicking top-bar File menu and hovering across to Edit must open cleanly without deadlocking.
        driver.click_at(28.0, 16.0);
        let _ = driver.hover_at(82.0, 16.0);
        driver.press_key(egui::Key::Escape, egui::Modifiers::NONE);

        driver.execute_command(Command::NewTab);
        assert_eq!(driver.app().tab_count(), 2);

        driver.app_mut().open_find_for_automation("TextCraft", true);
        driver.app_mut().split_active_for_automation(crate::split::SplitDirection::Right);
        driver.app_mut().split_active_for_automation(crate::split::SplitDirection::Down);
        assert_eq!(driver.app().pane_count(), 3);
        driver.set_appearance(ThemeId::parse("craft.artcraft").ok(), ModeChoice::Light, ContrastChoice::Standard);
        driver.settle(2);

        let logs = driver.app().diagnostics();
        assert!(logs.iter().any(|e| e.event == "automation.text"));
        assert!(logs.iter().any(|e| e.event == "find.open"));
        assert!(logs.iter().any(|e| e.event == "appearance.set"));
    }
}
