//! TextCraft native desktop entrypoint.

#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::path::PathBuf;
use std::process::ExitCode;

use textcraft_ui_egui::{LaunchOptions, MANAGED_BY_ENV, TextCraftApp, app_spec};

fn main() -> ExitCode {
    // Use args_os so non-UTF-8 paths passed by OS shells never panic.
    let mut initial_files = Vec::new();
    let mut no_session = false;
    for arg in std::env::args_os().skip(1) {
        let lossy = arg.to_string_lossy();
        if lossy == "--no-session" {
            no_session = true;
        } else if !lossy.starts_with('-') {
            initial_files.push(PathBuf::from(arg));
        }
    }

    let managed_by = std::env::var(MANAGED_BY_ENV).ok().filter(|v| !v.trim().is_empty());
    let options = LaunchOptions { initial_files, no_session, managed_by };

    if let Err(error) = craft_ui::shell::app::run(app_spec(), move |_| TextCraftApp::open_with_options(options)) {
        eprintln!("TextCraft failed to start: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
