//! Non-blocking ArtCraft in-app self-update adapter for TextCraft built on shared `craft-updater`.
//!
//! Delegates multi-threaded resumable HTTPS downloads, mirror fallback, SHA-256 verification, and
//! transactional Windows Portable ZIP / MSI installation + rollback to [`craft_updater::UpdaterEngine`],
//! surfacing live progress, Pause/Resume/Cancel, release notes, and 1-click diagnostic logs through
//! TextCraft's [`NotificationCenter`].

use std::ffi::OsString;
use std::sync::Arc;

use craft_updater::{App, DownloadPhase, NotifyUi, UpdaterEngine, UpdaterEvent, display_release_version, format_bytes, format_eta};
use egui::Context;

pub use craft_updater::UpdatePrefs;

use crate::app_icon::APP_ICON_PNG_256;
use crate::i18n::{tr, tr_fmt};
use crate::notifications::{NotificationAction, NotificationActionId, NotificationCenter, NotificationSpec, NotificationTone};

const UPDATER_NOTIF_KEY: &str = "textcraft_updater";

/// Official `craft-update` application identity for TextCraft.
pub const TEXTCRAFT_APP: App = App {
    id: "textcraft",
    name: "TextCraft",
    tagline: "Fast plain text and code editor in pure Rust",
    repo: "tzhaos/textcraft",
    former_ids: &[],
    former_names: &[],
    icon_png: Some(APP_ICON_PNG_256),
    accent: Some([0x2B, 0x45, 0x8F]),
    developer: "tzhaos",
    bundle_id_override: Some("io.github.tzhaos.textcraft"),
};

/// Current TextCraft crate version compiled into the binary.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Executes the Windows post-exit self-update helper if launched with `--finish-update-v2`
/// (or legacy `--finish-update`).
///
/// Must be called at the very start of `main()` before single-instance forwarding.
#[must_use]
pub fn try_finish_self_update(args: &[OsString]) -> Option<Result<(), String>> {
    craft_updater::try_finish_self_update(&TEXTCRAFT_APP, args)
}

/// Actions requested by [`AppUpdater`] for the main shell loop to honor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateTickOutcome {
    /// Save all open documents before closing to apply a staged update.
    pub request_save_all: bool,
    /// Close the window cleanly so the staged update helper can replace the binary and relaunch.
    pub request_close: bool,
}

/// Owns background update checks, multi-threaded resumable downloads, and staged Windows updates.
pub struct AppUpdater {
    engine: UpdaterEngine,
}

impl AppUpdater {
    /// Creates a new updater. Pass `disable_auto_check = true` for `--no-session`, headless
    /// automation drivers, or launcher-managed instances (`TEXTCRAFT_MANAGED_BY`).
    #[must_use]
    pub fn new(disable_auto_check: bool) -> Self {
        Self { engine: UpdaterEngine::new(TEXTCRAFT_APP, CURRENT_VERSION, disable_auto_check) }
    }

    /// Updates live download concurrency, pre-release channel, and optional HTTPS mirror settings.
    pub fn set_prefs(&mut self, prefs: UpdatePrefs) {
        self.engine.set_prefs(prefs);
    }

    /// Starts a user-requested update check and surfaces live progress in [`NotificationCenter`].
    pub fn check_now_interactive(&mut self, ctx: &Context, notifications: &mut NotificationCenter) {
        self.engine.check_now_interactive(make_notify(ctx));
        self.drain_events(ctx, false, notifications);
    }

    /// Starts or resumes downloading the discovered release across multiple parallel connections.
    pub fn start_download(&mut self, ctx: &Context, notifications: &mut NotificationCenter) {
        self.engine.start_download(make_notify(ctx));
        self.drain_events(ctx, false, notifications);
    }

    /// Pauses an active multi-threaded download while preserving partial chunks on disk.
    pub fn pause_download(&mut self) {
        self.engine.pause_download();
    }

    /// Cancels an active or paused download and discards any saved partial chunk files.
    pub fn cancel_download(&mut self, notifications: &mut NotificationCenter) {
        self.engine.cancel_download();
        // Flush any synchronous cancel event (e.g. cancelling while paused).
        let noop: NotifyUi = Arc::new(|| {});
        for ev in self.engine.poll(noop) {
            surface_event(ev, false, notifications);
        }
    }

    /// Handles a notification action emitted from a toast or Notification Center item.
    pub fn handle_action(
        &mut self,
        ctx: &Context,
        action: &NotificationActionId,
        has_dirty_docs: bool,
        can_save_all_dirty: bool,
        notifications: &mut NotificationCenter,
    ) -> UpdateTickOutcome {
        let mut outcome = UpdateTickOutcome::default();
        match action {
            NotificationActionId::UpdateStartDownload | NotificationActionId::UpdateRetryDownload | NotificationActionId::UpdateResumeDownload => {
                self.start_download(ctx, notifications);
            }
            NotificationActionId::UpdatePauseDownload => {
                self.pause_download();
            }
            NotificationActionId::UpdateCancelDownload => {
                self.cancel_download(notifications);
            }
            NotificationActionId::UpdateRetryCheck => {
                self.check_now_interactive(ctx, notifications);
            }
            NotificationActionId::UpdateRestartNow if self.engine.is_ready_to_install() => {
                if has_dirty_docs && can_save_all_dirty {
                    outcome.request_save_all = true;
                }
                outcome.request_close = true;
            }
            _ => {}
        }
        outcome
    }

    /// Drives background update polling, startup update check, and live notification updates.
    pub fn tick(&mut self, ctx: &Context, has_dirty_docs: bool, notifications: &mut NotificationCenter) {
        self.drain_events(ctx, has_dirty_docs, notifications);
    }

    /// Starts any staged post-exit update helper when TextCraft is definitely closing.
    pub fn on_exit(&mut self) {
        self.engine.on_exit();
    }

    fn drain_events(&mut self, ctx: &Context, has_dirty_docs: bool, notifications: &mut NotificationCenter) {
        for ev in self.engine.poll(make_notify(ctx)) {
            surface_event(ev, has_dirty_docs, notifications);
        }
    }
}

fn make_notify(ctx: &Context) -> NotifyUi {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint())
}

fn surface_event(ev: UpdaterEvent, has_dirty_docs: bool, notifications: &mut NotificationCenter) {
    match ev {
        UpdaterEvent::StartupInstalled { version } => {
            let ver_s = if version.starts_with('v') { version } else { format!("v{version}") };
            notifications
                .push_success(tr_fmt("Updated to TextCraft {ver}", &[("ver", &ver_s)]), tr("TextCraft finished updating and is ready to use."));
        }
        UpdaterEvent::StartupFailed { reason, log_path } => {
            let mut actions = Vec::new();
            if log_path.is_file() {
                actions.push(NotificationAction::primary(tr("View Log"), NotificationActionId::OpenUpdateLog(log_path)));
            }
            actions.push(NotificationAction::secondary(tr("Open Releases"), NotificationActionId::OpenUrl(TEXTCRAFT_APP.releases_url())));
            notifications.upsert(
                NotificationSpec::new(NotificationTone::Error, tr("Previous update could not be installed"), reason)
                    .with_key(UPDATER_NOTIF_KEY)
                    .with_persistent(true)
                    .with_actions(actions),
            );
        }
        UpdaterEvent::CheckStarted { interactive: true } => {
            notifications.upsert(
                NotificationSpec::new(NotificationTone::Progress, tr("Checking for updates"), tr("Contacting GitHub Releases for TextCraft…"))
                    .with_key(UPDATER_NOTIF_KEY)
                    .with_progress(None, tr("Checking latest release…")),
            );
        }
        UpdaterEvent::Managed { choice, interactive: true } => {
            notifications.upsert(
                NotificationSpec::new(NotificationTone::Info, tr("Updates managed by ArtCraft Launcher"), format!("{choice:?}"))
                    .with_key(UPDATER_NOTIF_KEY),
            );
        }
        UpdaterEvent::UpToDate { interactive: true } => {
            notifications.upsert(
                NotificationSpec::new(
                    NotificationTone::Success,
                    tr("TextCraft is up to date"),
                    tr_fmt("You are running the latest version (v{ver}).", &[("ver", CURRENT_VERSION)]),
                )
                .with_key(UPDATER_NOTIF_KEY),
            );
        }
        UpdaterEvent::UpdateAvailable { release, can_self_update } => {
            let ver = display_release_version(&release);
            let url = release.html_url.clone();
            let notes_action = if release.notes.trim().is_empty() {
                NotificationAction::secondary(tr("Release Notes"), NotificationActionId::OpenUrl(url.clone()))
            } else {
                NotificationAction::secondary(
                    tr("Release Notes"),
                    NotificationActionId::OpenReleaseNotes { version: ver.clone(), notes: release.notes, html_url: url.clone() },
                )
            };
            let actions = if can_self_update {
                vec![NotificationAction::primary(tr("Download & Update"), NotificationActionId::UpdateStartDownload), notes_action]
            } else {
                vec![NotificationAction::primary(tr("Download on GitHub"), NotificationActionId::OpenUrl(url)), notes_action]
            };
            notifications.upsert(
                NotificationSpec::new(
                    NotificationTone::Info,
                    tr_fmt("Update available: {ver}", &[("ver", &ver)]),
                    tr("A newer TextCraft release is ready to install."),
                )
                .with_key(UPDATER_NOTIF_KEY)
                .with_persistent(true)
                .with_actions(actions),
            );
        }
        UpdaterEvent::RateLimited { interactive: true } => {
            notifications.upsert(
                NotificationSpec::new(
                    NotificationTone::Warning,
                    tr("GitHub rate limit reached"),
                    tr("Too many update requests right now. Try again shortly or open Releases."),
                )
                .with_key(UPDATER_NOTIF_KEY)
                .with_persistent(true)
                .with_actions(vec![
                    NotificationAction::primary(tr("Retry"), NotificationActionId::UpdateRetryCheck),
                    NotificationAction::secondary(tr("Open Releases"), NotificationActionId::OpenUrl(TEXTCRAFT_APP.releases_url())),
                ]),
            );
        }
        UpdaterEvent::CheckFailed { error, interactive: true } => {
            notifications.upsert(
                NotificationSpec::new(NotificationTone::Error, tr("Update check failed"), error)
                    .with_key(UPDATER_NOTIF_KEY)
                    .with_persistent(true)
                    .with_actions(vec![
                        NotificationAction::primary(tr("Retry"), NotificationActionId::UpdateRetryCheck),
                        NotificationAction::secondary(tr("Open Releases"), NotificationActionId::OpenUrl(TEXTCRAFT_APP.releases_url())),
                    ]),
            );
        }
        UpdaterEvent::ManualDownloadRequired { release } => {
            notifications.upsert(
                NotificationSpec::new(
                    NotificationTone::Info,
                    tr("Manual download required"),
                    tr("This development or standalone build updates via GitHub Releases."),
                )
                .with_key(UPDATER_NOTIF_KEY)
                .with_persistent(true)
                .with_actions(vec![NotificationAction::primary(tr("Open Releases"), NotificationActionId::OpenUrl(release.html_url))]),
            );
        }
        UpdaterEvent::DownloadStarted { release } => {
            let ver = display_release_version(&release);
            notifications.upsert(
                NotificationSpec::new(
                    NotificationTone::Progress,
                    tr_fmt("Downloading TextCraft {ver}", &[("ver", &ver)]),
                    tr("Downloading release package in the background…"),
                )
                .with_key(UPDATER_NOTIF_KEY)
                .with_progress(Some(0.0), tr("Connecting…"))
                .with_actions(vec![
                    NotificationAction::secondary(tr("Pause"), NotificationActionId::UpdatePauseDownload),
                    NotificationAction::secondary(tr("Cancel"), NotificationActionId::UpdateCancelDownload),
                ]),
            );
        }
        UpdaterEvent::DownloadProgress { release, phase } => {
            let ver = display_release_version(&release);
            let (frac, detail) = format_download_phase(phase);
            let actions = if matches!(phase, DownloadPhase::Verifying) {
                vec![NotificationAction::secondary(tr("Cancel"), NotificationActionId::UpdateCancelDownload)]
            } else {
                vec![
                    NotificationAction::secondary(tr("Pause"), NotificationActionId::UpdatePauseDownload),
                    NotificationAction::secondary(tr("Cancel"), NotificationActionId::UpdateCancelDownload),
                ]
            };
            notifications.upsert(
                NotificationSpec::new(
                    NotificationTone::Progress,
                    tr_fmt("Downloading TextCraft {ver}", &[("ver", &ver)]),
                    tr("Downloading and verifying release package…"),
                )
                .with_key(UPDATER_NOTIF_KEY)
                .with_progress(frac, detail)
                .with_actions(actions),
            );
        }
        UpdaterEvent::DownloadPaused { done, total, .. } => {
            let detail = format_paused_detail(done, total);
            let frac = if total > 0 { Some((done as f64 / total as f64).clamp(0.0, 1.0) as f32) } else { None };
            notifications.upsert(
                NotificationSpec::new(NotificationTone::Info, tr("Update download paused"), detail)
                    .with_key(UPDATER_NOTIF_KEY)
                    .with_progress(frac, tr("Progress saved on disk. Resume anytime."))
                    .with_persistent(true)
                    .with_actions(vec![
                        NotificationAction::primary(tr("Resume"), NotificationActionId::UpdateResumeDownload),
                        NotificationAction::secondary(tr("Cancel"), NotificationActionId::UpdateCancelDownload),
                    ]),
            );
        }
        UpdaterEvent::DownloadCancelled { release } => {
            let ver = display_release_version(&release);
            notifications.upsert(
                NotificationSpec::new(
                    NotificationTone::Info,
                    tr("Update download cancelled"),
                    tr_fmt("Stopped downloading TextCraft {ver}.", &[("ver", &ver)]),
                )
                .with_key(UPDATER_NOTIF_KEY)
                .with_actions(vec![NotificationAction::secondary(tr("Download Again"), NotificationActionId::UpdateRetryDownload)]),
            );
        }
        UpdaterEvent::DownloadFailed { release, error } => {
            notifications.upsert(
                NotificationSpec::new(NotificationTone::Error, tr("Update download failed"), error)
                    .with_key(UPDATER_NOTIF_KEY)
                    .with_persistent(true)
                    .with_actions(vec![
                        NotificationAction::primary(tr("Retry"), NotificationActionId::UpdateRetryDownload),
                        NotificationAction::secondary(tr("Open Releases"), NotificationActionId::OpenUrl(release.html_url)),
                    ]),
            );
        }
        UpdaterEvent::ReadyToInstall { release } => {
            let ver = display_release_version(&release);
            let primary_label = if has_dirty_docs { tr("Save & Restart") } else { tr("Restart to Update") };
            notifications.upsert(
                NotificationSpec::new(
                    NotificationTone::Success,
                    tr_fmt("Update {ver} ready to install", &[("ver", &ver)]),
                    tr("Verified with SHA-256. Restart TextCraft to complete the update."),
                )
                .with_key(UPDATER_NOTIF_KEY)
                .with_persistent(true)
                .with_actions(vec![
                    NotificationAction::primary(primary_label, NotificationActionId::UpdateRestartNow),
                    NotificationAction::secondary(tr("Install on Exit"), NotificationActionId::Dismiss(0)),
                ]),
            );
        }
        UpdaterEvent::CheckStarted { interactive: false }
        | UpdaterEvent::Managed { interactive: false, .. }
        | UpdaterEvent::UpToDate { interactive: false }
        | UpdaterEvent::RateLimited { interactive: false }
        | UpdaterEvent::CheckFailed { interactive: false, .. } => {}
    }
}

fn format_download_phase(phase: DownloadPhase) -> (Option<f32>, String) {
    match phase {
        DownloadPhase::Probing => (Some(0.0), tr("Connecting…").to_owned()),
        DownloadPhase::Downloading { done, total, speed_bps, eta_secs, threads } => {
            let mut parts = Vec::with_capacity(4);
            let frac = if total > 0 {
                let f = (done as f64 / total as f64).clamp(0.0, 1.0) as f32;
                let pct = (f * 100.0).round() as u32;
                parts.push(format!("{} / {} · {pct}%", format_bytes(done), format_bytes(total)));
                Some(f)
            } else {
                parts.push(format_bytes(done));
                None
            };
            if speed_bps >= 1024 {
                parts.push(format!("{}/s", format_bytes(speed_bps)));
            }
            if threads > 1 {
                let t_s = threads.to_string();
                parts.push(tr_fmt("{threads} threads", &[("threads", &t_s)]));
            }
            if let Some(secs) = eta_secs
                && secs > 0
            {
                parts.push(format_eta(secs));
            }
            (frac, parts.join(" · "))
        }
        DownloadPhase::Reconnecting { done, total } => {
            let frac = if total > 0 { Some((done as f64 / total as f64).clamp(0.0, 1.0) as f32) } else { None };
            let detail = tr_fmt("Connection interrupted, resuming… ({done})", &[("done", &format_bytes(done))]);
            (frac, detail)
        }
        DownloadPhase::Verifying => (Some(1.0), tr("Verifying SHA-256 checksum…").to_owned()),
    }
}

fn format_paused_detail(done: u64, total: u64) -> String {
    if total > 0 {
        let pct = ((done as f64 / total as f64).clamp(0.0, 1.0) * 100.0).round() as u32;
        let pct_s = pct.to_string();
        tr_fmt("Paused at {done} / {total} ({pct}%)", &[("done", &format_bytes(done)), ("total", &format_bytes(total)), ("pct", &pct_s)])
    } else {
        tr_fmt("Paused at {done}", &[("done", &format_bytes(done))])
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
