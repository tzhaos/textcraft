//! TextCraft native desktop entrypoint.

#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::path::PathBuf;
use std::process::ExitCode;

use textcraft_ui_egui::single_instance::try_forward_to_running;
use textcraft_ui_egui::{LaunchOptions, MANAGED_BY_ENV, run_native_app};

fn main() -> ExitCode {
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let Some(result) = textcraft_ui_egui::updater::try_finish_self_update(&raw_args) {
        return if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }

    // Use args_os so non-UTF-8 paths passed by OS shells never panic.
    let mut initial_files = Vec::new();
    let mut no_session = false;
    let mut new_window = false;
    for arg in &raw_args {
        let lossy = arg.to_string_lossy();
        if lossy == "--no-session" {
            no_session = true;
        } else if lossy == "--new-window" {
            new_window = true;
        } else if !lossy.starts_with('-') {
            initial_files.push(PathBuf::from(arg));
        }
    }

    if !no_session && !new_window && try_forward_to_running(&initial_files) {
        return ExitCode::SUCCESS;
    }

    let managed_by = std::env::var(MANAGED_BY_ENV).ok().filter(|v| !v.trim().is_empty());
    let options = LaunchOptions { initial_files, no_session, new_window, managed_by };

    if let Err(error) = run_native_app(options) {
        eprintln!("TextCraft failed to start: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
