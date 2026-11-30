//! Non-blocking ArtCraft in-app self-update integration for TextCraft.
//!
//! Combines `craft-update`'s GitHub Releases discovery, channel pins, and strict URL confinement
//! with TextCraft's own multi-threaded resumable HTTPS downloader ([`downloader`]) and crash-safe
//! transactional Windows installer/rollback helper ([`installer`]), surfaced through
//! [`NotificationCenter`] with live speed, ETA, thread count, Pause/Resume, and 1-click logs.

mod downloader;
mod installer;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use craft_update::http::Fetched;
use craft_update::install::check_download_link;
use craft_update::pins::{Choice, Pins};
use craft_update::platform::pick_asset;
use craft_update::release::{Asset, parse_github_release_list, parse_sha256sums, valid_file_name};
use craft_update::self_update;
use craft_update::version;
use craft_update::{App, CheckError, Http, Paths, Platform, Release, check_for_update};
use egui::Context;

use crate::app_icon::APP_ICON_PNG_256;
use crate::i18n::{tr, tr_fmt};
use crate::notifications::{NotificationAction, NotificationActionId, NotificationCenter, NotificationSpec, NotificationTone};

use self::downloader::{
    ChunkedDownloader, DownloadConfig, DownloadError, DownloadPhase, DownloadRequest, DownloadStop, clean_stale_downloads, discard_partial,
};
use self::installer::{
    InstallTarget, StagedUpdate, StartupUpdateOutcome, detect_current_install, preflight_check, stage_update, take_startup_outcome,
    try_finish_update_v2,
};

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

/// Executes the Windows post-exit self-update helper if launched with `--finish-update-v2`
/// (or legacy `--finish-update`).
///
/// Must be called at the very start of `main()` before single-instance forwarding.
#[must_use]
pub fn try_finish_self_update(args: &[OsString]) -> Option<Result<(), String>> {
    if let Some(res) = try_finish_update_v2(args) {
        return Some(res);
    }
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
    Phase(DownloadPhase),
    Ready(StagedUpdate),
    Paused { done: u64, total: u64 },
    Cancelled,
    Failed(String),
}

enum UpdaterState {
    Idle,
    Checking { interactive: bool, rx: Receiver<CheckWorkerMsg> },
    Available { release: Release },
    Downloading { release: Release, dest: Option<(PathBuf, u64)>, stop: Arc<DownloadStop>, rx: Receiver<DownloadWorkerMsg> },
    Paused { release: Release, dest: Option<(PathBuf, u64)> },
    Ready { staged: Option<StagedUpdate> },
    Failed { release: Option<Release>, can_retry_download: bool },
}

/// Runtime preferences controlling update checks and multi-threaded downloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePrefs {
    pub max_threads: usize,
    pub include_prereleases: bool,
    pub mirror_prefix: String,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self { max_threads: 6, include_prereleases: false, mirror_prefix: String::new() }
    }
}

/// Owns background update checks, multi-threaded resumable downloads, and staged Windows updates.
pub struct AppUpdater {
    state: UpdaterState,
    prefs: UpdatePrefs,
    disable_auto_check: bool,
    startup_check_started: bool,
    startup_notice_checked: bool,
}

impl AppUpdater {
    /// Creates a new updater. Pass `disable_auto_check = true` for `--no-session`, headless
    /// automation drivers, or launcher-managed instances (`TEXTCRAFT_MANAGED_BY`).
    #[must_use]
    pub fn new(disable_auto_check: bool) -> Self {
        Self {
            state: UpdaterState::Idle,
            prefs: UpdatePrefs::default(),
            disable_auto_check,
            startup_check_started: false,
            startup_notice_checked: false,
        }
    }

    /// Updates live download concurrency, pre-release channel, and optional HTTPS mirror settings.
    pub fn set_prefs(&mut self, prefs: UpdatePrefs) {
        self.prefs = UpdatePrefs { max_threads: prefs.max_threads.clamp(1, 8), ..prefs };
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

    /// Starts or resumes downloading the discovered release across multiple parallel connections.
    pub fn start_download(&mut self, ctx: &Context, notifications: &mut NotificationCenter) {
        let release = match &self.state {
            UpdaterState::Available { release } | UpdaterState::Paused { release, .. } => release.clone(),
            UpdaterState::Failed { release: Some(rel), can_retry_download: true } => rel.clone(),
            _ => return,
        };
        let Some(target) = detect_current_install(&TEXTCRAFT_APP) else {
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
            .with_actions(vec![
                NotificationAction::secondary(tr("Pause"), NotificationActionId::UpdatePauseDownload),
                NotificationAction::secondary(tr("Cancel"), NotificationActionId::UpdateCancelDownload),
            ]),
        );

        let stop = Arc::new(DownloadStop::default());
        let worker_stop = Arc::clone(&stop);
        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();
        let worker_release = release.clone();
        let worker_prefs = self.prefs.clone();
        let planned_dest = Paths::for_app(&TEXTCRAFT_APP).ok().and_then(|paths| {
            let platform = Platform::current()?;
            let (asset, _) = pick_asset(&release, &[TEXTCRAFT_APP.id], platform, &[target.kind.package_kind()])?;
            Some((paths.downloads().join(&asset.name), asset.size))
        });

        let _ = thread::Builder::new().name(String::from("textcraft-update-download")).spawn(move || {
            let outcome = run_download_and_stage(&worker_release, &target, &worker_prefs, &worker_stop, &tx, &worker_ctx);
            match outcome {
                Ok(staged) => {
                    let _ = tx.send(DownloadWorkerMsg::Ready(staged));
                }
                Err(DownloadError::Paused { done, total }) => {
                    let _ = tx.send(DownloadWorkerMsg::Paused { done, total });
                }
                Err(DownloadError::Cancelled) => {
                    let _ = tx.send(DownloadWorkerMsg::Cancelled);
                }
                Err(DownloadError::Failed(err)) => {
                    let _ = tx.send(DownloadWorkerMsg::Failed(err));
                }
            }
            worker_ctx.request_repaint();
        });

        self.state = UpdaterState::Downloading { release, dest: planned_dest, stop, rx };
    }

    /// Pauses an active multi-threaded download while preserving partial chunks on disk.
    pub fn pause_download(&mut self) {
        if let UpdaterState::Downloading { stop, .. } = &self.state {
            stop.pause();
        }
    }

    /// Cancels an active or paused download and discards any saved partial chunk files.
    pub fn cancel_download(&mut self, notifications: &mut NotificationCenter) {
        match &self.state {
            UpdaterState::Downloading { stop, .. } => {
                stop.cancel();
            }
            UpdaterState::Paused { release, dest, .. } => {
                if let Some((path, size)) = dest {
                    discard_partial(path, *size);
                }
                let ver = display_release_version(release);
                let rel = release.clone();
                notifications.upsert(
                    NotificationSpec::new(
                        NotificationTone::Info,
                        tr("Update download cancelled"),
                        tr_fmt("Stopped downloading TextCraft {ver}.", &[("ver", &ver)]),
                    )
                    .with_key(UPDATER_NOTIF_KEY)
                    .with_actions(vec![NotificationAction::secondary(tr("Download Again"), NotificationActionId::UpdateRetryDownload)]),
                );
                self.state = UpdaterState::Available { release: rel };
            }
            _ => {}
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
        if let UpdaterState::Ready { staged } = &mut self.state
            && let Some(mut helper) = staged.take()
        {
            let _ = helper.start_on_exit();
        }
    }

    fn surface_previous_update_outcome(&self, notifications: &mut NotificationCenter) {
        let Ok(paths) = Paths::for_app(&TEXTCRAFT_APP) else {
            return;
        };
        clean_stale_downloads(&paths.downloads());
        match take_startup_outcome(&paths, CURRENT_VERSION) {
            Some(StartupUpdateOutcome::Installed(ver)) => {
                let ver_s = format!("v{ver}");
                notifications
                    .push_success(tr_fmt("Updated to TextCraft {ver}", &[("ver", &ver_s)]), tr("TextCraft finished updating and is ready to use."));
            }
            Some(StartupUpdateOutcome::Failed { reason, log_path }) => {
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
            None => {}
        }
    }

    fn spawn_check(&mut self, ctx: &Context, interactive: bool) {
        let (tx, rx) = mpsc::channel();
        let worker_ctx = ctx.clone();
        let include_prereleases = self.prefs.include_prereleases;
        let _ = thread::Builder::new().name(String::from("textcraft-update-check")).spawn(move || {
            let msg = run_check_blocking(include_prereleases);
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
                let notes_action = if release.notes.trim().is_empty() {
                    NotificationAction::secondary(tr("Release Notes"), NotificationActionId::OpenUrl(url.clone()))
                } else {
                    NotificationAction::secondary(
                        tr("Release Notes"),
                        NotificationActionId::OpenReleaseNotes { version: ver.clone(), notes: release.notes.clone(), html_url: url.clone() },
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
        let (release, dest) = match &self.state {
            UpdaterState::Downloading { release, dest, rx, .. } => {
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
                (release.clone(), dest.clone())
            }
            _ => return,
        };

        let ver = display_release_version(&release);
        for msg in drained {
            match msg {
                DownloadWorkerMsg::Phase(phase) => {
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
                DownloadWorkerMsg::Ready(staged) => {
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
                    self.state = UpdaterState::Ready { staged: Some(staged) };
                    return;
                }
                DownloadWorkerMsg::Paused { done, total } => {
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
                    self.state = UpdaterState::Paused { release: release.clone(), dest: dest.clone() };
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

fn run_check_blocking(include_prereleases: bool) -> CheckWorkerMsg {
    let choice = Pins::load_default().choice(TEXTCRAFT_APP.id);
    if !matches!(choice, Choice::Stable) {
        return CheckWorkerMsg::Managed(choice);
    }
    let http = match Http::new(&format!("{}/Update", TEXTCRAFT_APP.name)) {
        Ok(client) => client,
        Err(err) => return CheckWorkerMsg::Failed(err),
    };
    let check_res = if include_prereleases {
        check_including_prereleases(&TEXTCRAFT_APP, &http, CURRENT_VERSION)
    } else {
        check_for_update(&TEXTCRAFT_APP, &http, CURRENT_VERSION)
    };
    match check_res {
        Ok(Some(release)) => {
            let can_self_update = detect_current_install(&TEXTCRAFT_APP).is_some_and(|target| {
                Platform::current().and_then(|plat| pick_asset(&release, &[TEXTCRAFT_APP.id], plat, &[target.kind.package_kind()])).is_some()
            });
            CheckWorkerMsg::Found { release, can_self_update }
        }
        Ok(None) => CheckWorkerMsg::UpToDate,
        Err(CheckError::RateLimited) => CheckWorkerMsg::RateLimited,
        Err(CheckError::Failed(err)) => CheckWorkerMsg::Failed(err),
    }
}

fn check_including_prereleases(app: &App, http: &Http, current: &str) -> Result<Option<Release>, CheckError> {
    let Some(running) = version::parse(current) else {
        return Ok(None);
    };
    let url = format!("https://api.github.com/repos/{}/releases?per_page=20", app.repo);
    match http.get_api(&url, None) {
        Ok(Fetched::Body { text, .. }) => {
            let best = parse_github_release_list(&text, app.repo, true).map_err(CheckError::Failed)?;
            let Some(release) = best else {
                return Ok(None);
            };
            let is_newer = release.version.as_ref().is_some_and(|latest| version::offers_update(latest, &running));
            Ok(is_newer.then_some(release))
        }
        Ok(Fetched::NotModified | Fetched::NotFound) => Ok(None),
        Ok(Fetched::RateLimited { .. }) => Err(CheckError::RateLimited),
        Err(err) => Err(CheckError::Failed(err)),
    }
}

fn build_mirrored_url(prefix: &str, original_url: &str) -> Option<String> {
    let trimmed = prefix.trim();
    if trimmed.is_empty() || !trimmed.starts_with("https://") {
        return None;
    }
    let without_trailing = trimmed.trim_end_matches('/');
    let host_and_path = without_trailing.strip_prefix("https://")?;
    if host_and_path.is_empty() || host_and_path.starts_with('/') {
        return None;
    }
    let all_safe = without_trailing.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'|' | b'<' | b'>' | b'"' | b'\'' | b'\\' | b'`'));
    if !all_safe {
        return None;
    }
    Some(format!("{without_trailing}/{original_url}"))
}

fn run_download_and_stage(
    release: &Release,
    target: &InstallTarget,
    prefs: &UpdatePrefs,
    stop: &DownloadStop,
    tx: &mpsc::Sender<DownloadWorkerMsg>,
    ctx: &Context,
) -> Result<StagedUpdate, DownloadError> {
    let paths = Paths::for_app(&TEXTCRAFT_APP).map_err(DownloadError::Failed)?;
    let platform = Platform::current().ok_or_else(|| DownloadError::Failed(tr("Unsupported platform").to_owned()))?;
    let (asset, _) = pick_asset(release, &[TEXTCRAFT_APP.id], platform, &[target.kind.package_kind()])
        .ok_or_else(|| DownloadError::Failed(format!("Release {} has no compatible Windows package.", release.version_label())))?;
    let asset = asset.clone();

    if !valid_file_name(&asset.name) {
        return Err(DownloadError::Failed("Release asset has an unexpected file name.".to_owned()));
    }
    check_download_link(&TEXTCRAFT_APP, release, &asset).map_err(DownloadError::Failed)?;
    preflight_check(target, &paths).map_err(DownloadError::Failed)?;

    // Always resolve SHA-256 directly from official GitHub metadata so a mirror can never forge a checksum.
    let http = Http::new(&format!("{}/Update", TEXTCRAFT_APP.name)).map_err(DownloadError::Failed)?;
    let expected_sha = resolve_asset_sha256(release, &asset, &http).map_err(DownloadError::Failed)?;

    let dest = paths.downloads().join(&asset.name);
    let cfg = DownloadConfig { max_threads: prefs.max_threads.clamp(1, 6), ..DownloadConfig::default() };
    let downloader = ChunkedDownloader::new(&format!("{}/Update", TEXTCRAFT_APP.name), cfg);

    let outcome = if let Some(mirrored_url) = build_mirrored_url(&prefs.mirror_prefix, &asset.url) {
        let mirror_req = DownloadRequest { url: &mirrored_url, dest: &dest, expected_size: asset.size, expected_sha256: &expected_sha };
        match downloader.download_verified(&mirror_req, stop, &mut |phase| {
            let _ = tx.send(DownloadWorkerMsg::Phase(phase));
            ctx.request_repaint();
        }) {
            Ok(done) => done,
            Err(err @ (DownloadError::Paused { .. } | DownloadError::Cancelled)) => return Err(err),
            Err(DownloadError::Failed(_)) => {
                // Automatic direct fallback to official GitHub URL when mirror is unreachable or fails.
                let direct_req = DownloadRequest { url: &asset.url, dest: &dest, expected_size: asset.size, expected_sha256: &expected_sha };
                downloader.download_verified(&direct_req, stop, &mut |phase| {
                    let _ = tx.send(DownloadWorkerMsg::Phase(phase));
                    ctx.request_repaint();
                })?
            }
        }
    } else {
        let req = DownloadRequest { url: &asset.url, dest: &dest, expected_size: asset.size, expected_sha256: &expected_sha };
        downloader.download_verified(&req, stop, &mut |phase| {
            let _ = tx.send(DownloadWorkerMsg::Phase(phase));
            ctx.request_repaint();
        })?
    };

    stage_update(target, &paths, &outcome.path, &expected_sha, &release.version_label(), CURRENT_VERSION).map_err(DownloadError::Failed)
}

fn resolve_asset_sha256(release: &Release, asset: &Asset, http: &Http) -> Result<String, String> {
    if let Some(hash) = &asset.sha256 {
        return Ok(hash.clone());
    }
    let sums = release
        .sums_asset()
        .ok_or_else(|| format!("Release publishes no SHA256SUMS.txt for {}; refusing to install unverified artifact.", asset.name))?;
    let text = http
        .get_text(&sums.url)
        .map_err(|e| format!("Couldn't fetch SHA256SUMS.txt ({e})."))?
        .ok_or_else(|| "SHA256SUMS.txt not found on release.".to_owned())?;
    parse_sha256sums(&text)
        .into_iter()
        .find(|(_, name)| name == &asset.name)
        .map(|(hash, _)| hash)
        .ok_or_else(|| format!("SHA256SUMS.txt does not list a checksum for {}.", asset.name))
}

fn display_release_version(release: &Release) -> String {
    if release.tag.starts_with('v') { release.tag.clone() } else { format!("v{}", release.tag) }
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

fn format_eta(secs: u64) -> String {
    if secs < 60 {
        format!("~{secs}s")
    } else {
        let mins = secs / 60;
        let rem = secs % 60;
        format!("~{mins}m {rem:02}s")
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
    use super::{TEXTCRAFT_APP, build_mirrored_url, format_bytes, format_eta};

    #[test]
    fn textcraft_app_identity_matches_official_craft_update_conventions() {
        assert_eq!(TEXTCRAFT_APP.id, "textcraft");
        assert_eq!(TEXTCRAFT_APP.name, "TextCraft");
        assert_eq!(TEXTCRAFT_APP.bundle_id(), "io.github.tzhaos.textcraft");
        assert!(TEXTCRAFT_APP.icon_png.is_some());
        assert_eq!(TEXTCRAFT_APP.releases_url(), "https://github.com/tzhaos/textcraft/releases");
    }

    #[test]
    fn byte_and_eta_formatters_produce_readable_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024 + 256 * 1024), "5.2 MB");
        assert_eq!(format_eta(12), "~12s");
        assert_eq!(format_eta(95), "~1m 35s");
    }

    #[test]
    fn mirror_url_builder_validates_https_and_rejects_unsafe_prefixes() {
        let gh = "https://github.com/tzhaos/textcraft/releases/download/v1.8.0/textcraft.zip";
        assert_eq!(
            build_mirrored_url("https://mirror.example.com", gh).as_deref(),
            Some("https://mirror.example.com/https://github.com/tzhaos/textcraft/releases/download/v1.8.0/textcraft.zip")
        );
        assert_eq!(
            build_mirrored_url("https://mirror.example.com/", gh).as_deref(),
            Some("https://mirror.example.com/https://github.com/tzhaos/textcraft/releases/download/v1.8.0/textcraft.zip")
        );
        assert_eq!(build_mirrored_url("", gh), None);
        assert_eq!(build_mirrored_url("http://insecure.example.com/", gh), None);
        assert_eq!(build_mirrored_url("https://bad host/", gh), None);
        assert_eq!(build_mirrored_url("https://bad.example/|calc", gh), None);
    }
}
