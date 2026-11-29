//! Official ArtCraft in-app self-update integration powered by `craft-update` and `craft-ui`'s
//! [`DialogHost`].
//!
//! Checks GitHub Releases (`tzhaos/textcraft`), verifies `SHA256SUMS.txt` integrity, respects
//! ArtCraft Launcher version pins and `TEXTCRAFT_MANAGED_BY`, and supports seamless in-place
//! updates on Windows (MSI / portable zip), macOS (`.dmg`), and Linux (`.AppImage`).

use std::ffi::OsString;

use craft_host::{AppInfo, Host};
use craft_ui::dialog::{DialogHost, dialog_id};
use craft_update::stack_dialogs::{CheckChoice, UpdateCheckDialog};
use craft_update::updater::{Action, Status, Updater};
use craft_update::{App, self_update};
use egui::{Context, OpenUrl, Ui};

use crate::app_icon::APP_ICON_PNG_256;

const CHECK_DIALOG_KEY: &str = "updateDialog.check";

/// Official `craft-update` application identity for TextCraft.
///
/// Uses `textcraft` as the canonical machine ID, binary name, and release asset stem
/// (`textcraft-<version>-<os>-<arch>[-portable].<ext>`), bound to the live GitHub repository.
pub const TEXTCRAFT_APP: App = App {
    id: "textcraft",
    name: "TextCraft",
    tagline: "Fast plain text and code editor in pure Rust",
    repo: "tzhaos/textcraft",
    former_ids: &[],
    former_names: &[],
    icon_png: Some(APP_ICON_PNG_256),
    accent: Some([14, 138, 138]),
    developer: "tzhaos",
    bundle_id_override: Some("io.github.tzhaos.textcraft"),
};

/// Current TextCraft crate version compiled into the binary.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Executes the Windows post-exit self-update helper if launched with `--finish-update`.
///
/// Must be called at the very start of `main()` before single-instance forwarding.
#[must_use]
pub fn try_finish_self_update(args: &[OsString]) -> Option<Result<(), String>> {
    #[cfg(windows)]
    {
        self_update::finish(&TEXTCRAFT_APP, args)
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        None
    }
}

/// Actions requested by [`AppUpdater::tick_and_show`] for the main shell loop to honor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateTickOutcome {
    /// Save all open documents so a queued "Save and Update" can proceed.
    pub request_save_all: bool,
    /// Close the window cleanly so the staged update helper can replace the binary and relaunch.
    pub request_close: bool,
}

/// Owns TextCraft's official `craft-update` [`Updater`] and `craft-ui` [`DialogHost`].
pub struct AppUpdater {
    updater: Updater,
    dialogs: DialogHost,
    disable_auto_check: bool,
    host_installed: bool,
    startup_notice_shown: bool,
}

impl AppUpdater {
    /// Creates a new updater. Pass `disable_auto_check = true` for `--no-session`, headless
    /// automation drivers, or launcher-managed instances (`TEXTCRAFT_MANAGED_BY`).
    #[must_use]
    pub fn new(disable_auto_check: bool) -> Self {
        Self {
            updater: Updater::new(&TEXTCRAFT_APP, CURRENT_VERSION),
            dialogs: DialogHost::new(),
            disable_auto_check,
            host_installed: false,
            startup_notice_shown: false,
        }
    }

    /// Starts a user-requested update check and opens the official [`UpdateCheckDialog`].
    pub fn check_now_interactive(&mut self, ctx: &Context) {
        self.updater.check_now();
        self.open_check_dialog(ctx);
    }

    /// Drives background polling, startup check, official update dialogs, and self-update state.
    pub fn tick_and_show(&mut self, ui: &mut Ui, can_start_update: bool, can_save_all: bool) -> UpdateTickOutcome {
        let ctx = ui.ctx().clone();
        if !self.host_installed {
            Host::builder(AppInfo { id: TEXTCRAFT_APP.id, name: TEXTCRAFT_APP.name, version: CURRENT_VERSION })
                .icon_png(APP_ICON_PNG_256)
                .build()
                .install(&ctx);
            self.host_installed = true;
        }

        if !self.disable_auto_check {
            self.updater.check_at_start();
        }
        self.updater.tick(&ctx);

        // If the previous launch just completed (or failed) a self-update, surface the official notice once.
        if !self.startup_notice_shown && matches!(self.updater.status(), Status::Updated(_) | Status::InstallFailed(_)) {
            self.startup_notice_shown = true;
            self.open_check_dialog(&ctx);
        }

        // Sync open manual-check dialog with live updater state.
        let check_id = dialog_id(CHECK_DIALOG_KEY);
        if self.updater.prompt_open() && self.dialogs.is_open::<UpdateCheckDialog>() {
            // An available release opened the startup UpdatePromptDialog; close the checking spinner.
            self.dialogs.close_by_id(check_id);
        } else if let Some(dialog) = self.dialogs.get_mut_by_id::<UpdateCheckDialog>(check_id) {
            dialog.set_status(self.updater.status().clone());
            dialog.set_available(self.updater.available().cloned());
            dialog.set_installing(self.updater.is_installing());
            dialog.set_message(self.updater.status_message());
        }

        if let Some(result) = self.dialogs.take::<UpdateCheckDialog>() {
            let choice = result.ok().unwrap_or(CheckChoice::Close);
            match choice {
                CheckChoice::CheckNow | CheckChoice::CheckAgain => {
                    self.updater.check_now();
                    self.open_check_dialog(&ctx);
                }
                CheckChoice::Update => {
                    self.updater.request_install(can_start_update);
                }
                CheckChoice::Download => {
                    let url = self.updater.available().map_or_else(|| TEXTCRAFT_APP.releases_url(), |r| r.html_url.clone());
                    ctx.open_url(OpenUrl::new_tab(url));
                    self.updater.dismiss_status();
                }
                CheckChoice::RestartToUpdate => {
                    self.updater.restart_to_update();
                }
                CheckChoice::Close | _ => {
                    self.updater.dismiss_status();
                }
            }
        }

        let mut outcome = UpdateTickOutcome::default();
        match self.updater.run_with_save(&mut self.dialogs, can_start_update, can_save_all) {
            Action::None => {}
            Action::OpenUrl(url) => ctx.open_url(OpenUrl::new_tab(url)),
            Action::Close => outcome.request_close = true,
            _ => {}
        }
        if self.updater.take_save_request() {
            outcome.request_save_all = true;
        }

        self.dialogs.run(ui);
        outcome
    }

    /// Starts any staged post-exit update helper when TextCraft is definitely closing.
    pub fn on_exit(&mut self) {
        self.updater.start_pending_update();
    }

    fn open_check_dialog(&mut self, ctx: &Context) {
        let mut dialog = UpdateCheckDialog::new(CURRENT_VERSION).with_self_updating(self_update::is_self_updating(&TEXTCRAFT_APP));
        dialog.set_status(self.updater.status().clone());
        dialog.set_available(self.updater.available().cloned());
        dialog.set_installing(self.updater.is_installing());
        dialog.set_message(self.updater.status_message());
        let _ = self.dialogs.open_unless_open_in(ctx, dialog);
    }
}

#[cfg(test)]
mod tests {
    use super::TEXTCRAFT_APP;

    #[test]
    fn textcraft_app_identity_matches_official_craft_update_conventions() {
        assert_eq!(TEXTCRAFT_APP.id, "textcraft");
        assert_eq!(TEXTCRAFT_APP.name, "TextCraft");
        assert_eq!(TEXTCRAFT_APP.bundle_id(), "io.github.tzhaos.textcraft");
        assert!(TEXTCRAFT_APP.icon_png.is_some());
        assert_eq!(TEXTCRAFT_APP.releases_url(), "https://github.com/tzhaos/textcraft/releases");
    }
}
