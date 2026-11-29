//! Non-blocking ArtCraft in-app self-update integration powered by `craft-update` and TextCraft's
//! unified [`NotificationCenter`].
//!
//! Surfaces real-time byte-accurate download progress (`MB / MB · %`), cancellation (`Stop`),
//! SHA-256 verification status, ready-to-restart action cards, and clear error/retry states without
//! ever blocking the editor with a modal dialog.

use std::ffi::OsString;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use craft_update::pins::{Choice, Pins};
use craft_update::protocol::JobPhase;
use craft_update::self_update::{self, Outcome, Restart};
use craft_update::{App, CheckError, Http, Paths, Platform, Release, Stop, check_for_update};
use egui::Context;

use crate::app_icon::APP_ICON_PNG_256;
use crate::i18n::{tr, tr_fmt};
use crate::notifications::{NotificationAction, NotificationActionId, NotificationCenter, NotificationSpec, NotificationTone};

const UPDATER_NOTIF_KEY: &str = "textcraft_updater";

/// Official `craft-update` application identity for TextCraft.
///
/// Uses `textcraft` as the canonical machine ID, binary name, and release asset stem
/// (`textcraft-<version>-windows-x64[-portable].<ext>`), bound to the live GitHub repository.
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

/// Actions requested by [`AppUpdater`] for the main shell loop to honor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateTickOutcome {
    /// Save all open documents before closing to apply a staged update.
    pub request_save_all: bool,
    /// Close the window cleanly so the staged update helper can replace the binary and relaunch.
    pub request_close: bool,
}

enum CheckWorkerMsg {
    Managed(Choice),
    Found { release: Release, can_self_update: bool },
    UpToDate,
    RateLimited,
    Failed(String),
}

enum DownloadWorkerMsg {
    Phase(JobPhase),
    Ready(Restart),
    Cancelled,
    Failed(String),
}

enum UpdaterState {
    Idle,
    Checking { interactive: bool, rx: Receiver<CheckWorkerMsg> },
    Available { release: Release },
    Downloading { release: Release, stop: Arc<Stop>, rx: Receiver<DownloadWorkerMsg> },
    Ready { restart: Option<Restart> },
    Failed { release: Option<Release>, can_retry_download: bool },
}

/// Owns background update checks, live download workers, and staged Windows post-exit updates.
pub struct AppUpdater {
    state: UpdaterState,
    disable_auto_check: bool,
    startup_check_started: bool,
    startup_notice_checked: bool,
}

impl AppUpdater {
    /// Creates a new updater. Pass `disable_auto_check = true` for `--no-session`, headless
    /// automation drivers, or launcher-managed instances (`TEXTCRAFT_MANAGED_BY`).
    #[must_use]
    pub fn new(disable_auto_check: bool) -> Self {
        Self { state: UpdaterState::Idle, disable_auto_check, startup_check_started: false, startup_notice_checked: false }
    }

    /// Starts a user-requested update check and surfaces live progress in [`NotificationCenter`].
    pub fn check_now_interactive(&mut self, ctx: &Context, notifications: &mut NotificationCenter) {
        if matches!(self.state, UpdaterState::Checking { .. } | UpdaterState::Downloading { .. }) {
            return;
        }
        notifications.upsert(
            NotificationSpec::new(NotificationTone::Progress, tr("Checking for updates"), tr("Contacting GitHub Releases for TextCraft…"))
                .with_key(UPDATER_NOTIF_KEY)
                .with_progress(None, tr("Checking latest release…")),
        );
        self.spawn_check(ctx, true);
    }

    /// Starts downloading the currently available (or previously failed) release in the background.
    pub fn start_download(&mut self, ctx: &Context, notifications: &mut NotificationCenter) {
        let release = match &self.state {
            UpdaterState::Available { release } => release.clone(),
            UpdaterState::Failed { release: Some(rel), can_retry_download: true } => rel.clone(),
            _ => return,
        };
        let Some(install) = self_update::current(&TEXTCRAFT_APP) else {
            let url = release.html_url.clone();
            notifications.upsert(
                NotificationSpec::new(
                    NotificationTone::Info,
                    tr("Manual download required"),
                    tr("This development or standalone build updates via GitHub Releases."),
                )
                .with_key(UPDATER_NOTIF_KEY)
                .with_persistent(true)
                .with_actions(vec![NotificationAction::primary(tr("Open Releases"), NotificationActionId::OpenUrl(url))]),
            );
            return;
        };

        let ver = display_release_version(&release);
        notifications.upsert(
            NotificationSpec::new(
                NotificationTone::Progress,
                tr_fmt("Downloading TextCraft {ver}", &[("ver", &ver)]),
                tr("Downloading release package in the background…"),
            )
            .with_key(UPDATER_NOTIF_KEY)
            .with_progress(Some(0.0), tr("Connecting…"))
            .with_actions(vec![NotificationAction::secondary(tr("Cancel"), NotificationActionId::UpdateCancelDownload)]),
        );

        let stop = Arc::new(Stop::default());
        let worker_stop = Arc::clone(&stop);
        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();
        let worker_release = release.clone();

        let _ = thread::Builder::new().name(String::from("textcraft-update-download")).spawn(move || {
            let result = (|| -> Result<Restart, String> {
                let http = Http::new(&format!("{}/Update", TEXTCRAFT_APP.name))?;
                let paths = Paths::for_app(&TEXTCRAFT_APP)?;
                let platform = Platform::current().ok_or_else(|| tr("Unsupported platform").to_owned())?;
                let mut report = |phase: JobPhase| {
                    let _ = tx.send(DownloadWorkerMsg::Phase(phase));
                    worker_ctx.request_repaint();
                };
                self_update::prepare_update(
                    &TEXTCRAFT_APP,
                    &install,
                    &worker_release,
                    platform,
                    &http,
                    &paths,
                    &worker_stop,
                    &mut report,
                    &|| Ok(()),
                    Some(CURRENT_VERSION),
                )
            })();

            match result {
                Ok(restart) => {
                    let _ = tx.send(DownloadWorkerMsg::Ready(restart));
                }
                Err(err) if err == craft_update::protocol::CANCELLED || worker_stop.check().is_err() => {
                    let _ = tx.send(DownloadWorkerMsg::Cancelled);
                }
                Err(err) => {
                    let _ = tx.send(DownloadWorkerMsg::Failed(err));
                }
            }
            worker_ctx.request_repaint();
        });

        self.state = UpdaterState::Downloading { release, stop, rx };
    }

    /// Cancels an active download if one is currently running.
    pub fn cancel_download(&mut self) {
        if let UpdaterState::Downloading { stop, .. } = &self.state {
            stop.cancel();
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
            NotificationActionId::UpdateStartDownload | NotificationActionId::UpdateRetryDownload => {
                self.start_download(ctx, notifications);
            }
            NotificationActionId::UpdateCancelDownload => {
                self.cancel_download();
            }
            NotificationActionId::UpdateRetryCheck => {
                self.check_now_interactive(ctx, notifications);
            }
            NotificationActionId::UpdateRestartNow => {
                if matches!(self.state, UpdaterState::Ready { .. }) {
                    if has_dirty_docs && can_save_all_dirty {
                        outcome.request_save_all = true;
                    }
                    outcome.request_close = true;
                }
            }
            _ => {}
        }
        outcome
    }

    /// Drives background update polling, startup update check, and live notification updates.
    pub fn tick(&mut self, ctx: &Context, has_dirty_docs: bool, notifications: &mut NotificationCenter) {
        if !self.startup_notice_checked {
            self.startup_notice_checked = true;
            self.surface_previous_update_outcome(notifications);
        }

        if !self.disable_auto_check && !self.startup_check_started {
            self.startup_check_started = true;
            self.spawn_check(ctx, false);
        }

        self.poll_check_worker(notifications);
        self.poll_download_worker(has_dirty_docs, notifications);
    }

    /// Starts any staged post-exit update helper when TextCraft is definitely closing.
    pub fn on_exit(&mut self) {
        if let UpdaterState::Ready { restart, .. } = &mut self.state
            && let Some(staged) = restart.take()
        {
            let _ = staged.start();
        }
    }

    fn surface_previous_update_outcome(&self, notifications: &mut NotificationCenter) {
        let Ok(paths) = Paths::for_app(&TEXTCRAFT_APP) else {
            return;
        };
        match self_update::take_outcome(&paths, CURRENT_VERSION) {
            Some(Outcome::Installed(ver)) => {
                let ver_s = format!("v{ver}");
                notifications
                    .push_success(tr_fmt("Updated to TextCraft {ver}", &[("ver", &ver_s)]), tr("TextCraft finished updating and is ready to use."));
            }
            Some(Outcome::Failed(err)) => {
                notifications.upsert(
                    NotificationSpec::new(NotificationTone::Error, tr("Previous update could not be installed"), err)
                        .with_key(UPDATER_NOTIF_KEY)
                        .with_persistent(true)
                        .with_actions(vec![NotificationAction::secondary(
                            tr("Open Releases"),
                            NotificationActionId::OpenUrl(TEXTCRAFT_APP.releases_url()),
                        )]),
                );
            }
            None => {}
        }
    }

    fn spawn_check(&mut self, ctx: &Context, interactive: bool) {
        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();
        let _ = thread::Builder::new().name(String::from("textcraft-update-check")).spawn(move || {
            let msg = run_check_blocking();
            let _ = tx.send(msg);
            worker_ctx.request_repaint();
        });
        self.state = UpdaterState::Checking { interactive, rx };
    }

    fn poll_check_worker(&mut self, notifications: &mut NotificationCenter) {
        let msg = match &self.state {
            UpdaterState::Checking { rx, .. } => match rx.try_recv() {
                Ok(m) => Some(m),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Some(CheckWorkerMsg::Failed(tr("Update check interrupted").to_owned())),
            },
            _ => return,
        };
        let interactive = matches!(self.state, UpdaterState::Checking { interactive: true, .. });
        let Some(msg) = msg else {
            return;
        };

        match msg {
            CheckWorkerMsg::Managed(choice) => {
                self.state = UpdaterState::Idle;
                if interactive {
                    notifications.upsert(
                        NotificationSpec::new(NotificationTone::Info, tr("Updates managed by ArtCraft Launcher"), format!("{choice:?}"))
                            .with_key(UPDATER_NOTIF_KEY),
                    );
                }
            }
            CheckWorkerMsg::UpToDate => {
                self.state = UpdaterState::Idle;
                if interactive {
                    notifications.upsert(
                        NotificationSpec::new(
                            NotificationTone::Success,
                            tr("TextCraft is up to date"),
                            tr_fmt("You are running the latest version (v{ver}).", &[("ver", CURRENT_VERSION)]),
                        )
                        .with_key(UPDATER_NOTIF_KEY),
                    );
                }
            }
            CheckWorkerMsg::Found { release, can_self_update } => {
                let ver = display_release_version(&release);
                let url = release.html_url.clone();
                let actions = if can_self_update {
                    vec![
                        NotificationAction::primary(tr("Download & Update"), NotificationActionId::UpdateStartDownload),
                        NotificationAction::secondary(tr("Release Notes"), NotificationActionId::OpenUrl(url)),
                    ]
                } else {
                    vec![NotificationAction::primary(tr("Download on GitHub"), NotificationActionId::OpenUrl(url))]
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
                self.state = UpdaterState::Available { release };
            }
            CheckWorkerMsg::RateLimited => {
                self.state = UpdaterState::Failed { release: None, can_retry_download: false };
                if interactive {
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
            }
            CheckWorkerMsg::Failed(err) => {
                self.state = UpdaterState::Failed { release: None, can_retry_download: false };
                if interactive {
                    notifications.upsert(
                        NotificationSpec::new(NotificationTone::Error, tr("Update check failed"), err)
                            .with_key(UPDATER_NOTIF_KEY)
                            .with_persistent(true)
                            .with_actions(vec![
                                NotificationAction::primary(tr("Retry"), NotificationActionId::UpdateRetryCheck),
                                NotificationAction::secondary(tr("Open Releases"), NotificationActionId::OpenUrl(TEXTCRAFT_APP.releases_url())),
                            ]),
                    );
                }
            }
        }
    }

    fn poll_download_worker(&mut self, has_dirty_docs: bool, notifications: &mut NotificationCenter) {
        let mut drained = Vec::new();
        let release = match &self.state {
            UpdaterState::Downloading { release, rx, .. } => {
                loop {
                    match rx.try_recv() {
                        Ok(msg) => drained.push(msg),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            drained.push(DownloadWorkerMsg::Failed(tr("Download worker exited unexpectedly").to_owned()));
                            break;
                        }
                    }
                }
                release.clone()
            }
            _ => return,
        };

        let ver = display_release_version(&release);
        for msg in drained {
            match msg {
                DownloadWorkerMsg::Phase(phase) => {
                    let (frac, detail) = format_job_phase(phase);
                    notifications.upsert(
                        NotificationSpec::new(
                            NotificationTone::Progress,
                            tr_fmt("Downloading TextCraft {ver}", &[("ver", &ver)]),
                            tr("Downloading and verifying release package…"),
                        )
                        .with_key(UPDATER_NOTIF_KEY)
                        .with_progress(frac, detail)
                        .with_actions(vec![NotificationAction::secondary(tr("Cancel"), NotificationActionId::UpdateCancelDownload)]),
                    );
                }
                DownloadWorkerMsg::Ready(restart) => {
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
                    self.state = UpdaterState::Ready { restart: Some(restart) };
                    return;
                }
                DownloadWorkerMsg::Cancelled => {
                    notifications.upsert(
                        NotificationSpec::new(
                            NotificationTone::Info,
                            tr("Update download cancelled"),
                            tr_fmt("Stopped downloading TextCraft {ver}.", &[("ver", &ver)]),
                        )
                        .with_key(UPDATER_NOTIF_KEY)
                        .with_actions(vec![NotificationAction::secondary(tr("Download Again"), NotificationActionId::UpdateRetryDownload)]),
                    );
                    self.state = UpdaterState::Available { release: release.clone() };
                    return;
                }
                DownloadWorkerMsg::Failed(err) => {
                    notifications.upsert(
                        NotificationSpec::new(NotificationTone::Error, tr("Update download failed"), err)
                            .with_key(UPDATER_NOTIF_KEY)
                            .with_persistent(true)
                            .with_actions(vec![
                                NotificationAction::primary(tr("Retry"), NotificationActionId::UpdateRetryDownload),
                                NotificationAction::secondary(tr("Open Releases"), NotificationActionId::OpenUrl(release.html_url.clone())),
                            ]),
                    );
                    self.state = UpdaterState::Failed { release: Some(release.clone()), can_retry_download: true };
                    return;
                }
            }
        }
    }
}

fn run_check_blocking() -> CheckWorkerMsg {
    let choice = Pins::load_default().choice(TEXTCRAFT_APP.id);
    if !matches!(choice, Choice::Stable) {
        return CheckWorkerMsg::Managed(choice);
    }
    let http = match Http::new(&format!("{}/Update", TEXTCRAFT_APP.name)) {
        Ok(client) => client,
        Err(err) => return CheckWorkerMsg::Failed(err),
    };
    match check_for_update(&TEXTCRAFT_APP, &http, CURRENT_VERSION) {
        Ok(Some(release)) => {
            let can_self_update = self_update::is_self_updating(&TEXTCRAFT_APP) && self_update::release_installs(&TEXTCRAFT_APP, &release);
            CheckWorkerMsg::Found { release, can_self_update }
        }
        Ok(None) => CheckWorkerMsg::UpToDate,
        Err(CheckError::RateLimited) => CheckWorkerMsg::RateLimited,
        Err(CheckError::Failed(err)) => CheckWorkerMsg::Failed(err),
    }
}

fn display_release_version(release: &Release) -> String {
    if release.tag.starts_with('v') { release.tag.clone() } else { format!("v{}", release.tag) }
}

fn format_job_phase(phase: JobPhase) -> (Option<f32>, String) {
    match phase {
        JobPhase::Downloading { done, total } => {
            if total > 0 {
                let frac = (done as f64 / total as f64).clamp(0.0, 1.0) as f32;
                let pct = (frac * 100.0).round() as u32;
                (Some(frac), format!("{} / {} · {pct}%", format_bytes(done), format_bytes(total)))
            } else {
                (None, format_bytes(done))
            }
        }
        JobPhase::Reconnecting { done, total } => {
            let frac = if total > 0 { Some((done as f64 / total as f64).clamp(0.0, 1.0) as f32) } else { None };
            let detail = tr_fmt("Connection interrupted, resuming… ({done})", &[("done", &format_bytes(done))]);
            (frac, detail)
        }
        JobPhase::Verifying => (Some(1.0), tr("Verifying SHA-256 checksum…").to_owned()),
        JobPhase::Waiting | JobPhase::Installing => (None, tr("Preparing installer…").to_owned()),
        JobPhase::Removing => (None, tr("Cleaning up temporary files…").to_owned()),
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::{TEXTCRAFT_APP, format_bytes};

    #[test]
    fn textcraft_app_identity_matches_official_craft_update_conventions() {
        assert_eq!(TEXTCRAFT_APP.id, "textcraft");
        assert_eq!(TEXTCRAFT_APP.name, "TextCraft");
        assert_eq!(TEXTCRAFT_APP.bundle_id(), "io.github.tzhaos.textcraft");
        assert!(TEXTCRAFT_APP.icon_png.is_some());
        assert_eq!(TEXTCRAFT_APP.releases_url(), "https://github.com/tzhaos/textcraft/releases");
    }

    #[test]
    fn byte_formatter_produces_readable_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024 + 256 * 1024), "5.2 MB");
    }
}
