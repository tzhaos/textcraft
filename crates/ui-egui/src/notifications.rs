//! Unified desktop Notification System for TextCraft:
//!
//! - **Floating Toast Stack** (bottom-right above the status bar, max 3 live cards, hover pauses
//!   auto-dismiss, real-time determinate/indeterminate progress bars, inline action buttons).
//! - **Notification Center Drawer** (anchored above the status-bar bell button, preserves active
//!   tasks and history so dismissed or auto-hidden notifications can always be reviewed or retried).

use std::path::PathBuf;

use egui::{
    Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Margin, Order, Pos2, Rect, ScrollArea, Sense, Shadow, Stroke, Ui, Vec2,
};
use web_time::Instant;

use crate::display::{hairline_stroke_width, snap_rect_to_pixels, snap_to_pixel};
use crate::i18n::{tr, tr_fmt};
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::{EditorPalette, blend_rgb};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

const MAX_HISTORY_ITEMS: usize = 50;
const MAX_VISIBLE_TOASTS: usize = 3;
const TOAST_WIDTH: f32 = 356.0;
const DRAWER_WIDTH: f32 = 384.0;
const DRAWER_MAX_HEIGHT: f32 = 432.0;

/// Semantic tone of a notification card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationTone {
    /// Neutral informational notice.
    Info,
    /// Successful completion notice.
    Success,
    /// Non-fatal caution or attention notice.
    Warning,
    /// Actionable failure notice.
    Error,
    /// Ongoing asynchronous job (never auto-dismisses while active).
    Progress,
}

/// Interactive button callback emitted by a notification toast or center item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationActionId {
    /// Begin downloading the discovered TextCraft release.
    UpdateStartDownload,
    /// Pause an active multi-threaded update download while keeping partial chunks on disk.
    UpdatePauseDownload,
    /// Resume a paused update download from its saved chunk checkpoints.
    UpdateResumeDownload,
    /// Cancel an active or paused update download and discard partial files.
    UpdateCancelDownload,
    /// Save unsaved work if needed and restart TextCraft to finish installing a staged update.
    UpdateRestartNow,
    /// Re-run the GitHub/ArtCraft release check.
    UpdateRetryCheck,
    /// Retry downloading the previously discovered release.
    UpdateRetryDownload,
    /// Open the persistent self-update diagnostic log right inside a TextCraft tab.
    OpenUpdateLog(PathBuf),
    /// Open formatted Markdown release notes right inside a read-only TextCraft Live tab.
    OpenReleaseNotes { version: String, notes: String, html_url: String },
    /// Open an external HTTPS URL in the user's browser.
    OpenUrl(String),
    /// Reveal a file or folder in Windows Explorer.
    RevealPath(PathBuf),
    /// Cancel the active background file-open or processing job.
    CancelBackgroundTask,
    /// Dismiss the specified notification card.
    Dismiss(u64),
}

/// Action button displayed inside a notification card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationAction {
    /// Button label (already localized).
    pub label: String,
    /// Action emitted when clicked.
    pub action: NotificationActionId,
    /// Highlighted primary action styling (`palette.accent_solid`).
    pub primary: bool,
}

impl NotificationAction {
    /// Creates a primary accent-filled action button.
    #[must_use]
    pub fn primary(label: impl Into<String>, action: NotificationActionId) -> Self {
        Self { label: label.into(), action, primary: true }
    }

    /// Creates a secondary soft-filled action button.
    #[must_use]
    pub fn secondary(label: impl Into<String>, action: NotificationActionId) -> Self {
        Self { label: label.into(), action, primary: false }
    }
}

/// Live progress indicator attached to a [`NotificationTone::Progress`] card.
#[derive(Clone, Debug, PartialEq)]
pub struct NotificationProgress {
    /// `Some(0.0..=1.0)` for determinate byte progress; `None` for indeterminate activity.
    pub fraction: Option<f32>,
    /// Secondary detail line (e.g. `"4.8 MB / 13.3 MB · 36%"` or `"Verifying SHA-256…"`).
    pub detail: String,
}

/// Specification passed to [`NotificationCenter::upsert`].
#[derive(Clone, Debug)]
pub struct NotificationSpec {
    /// Optional deduplication key (e.g. `"updater"`). Matching items are updated in-place.
    pub key: Option<String>,
    /// Semantic tone.
    pub tone: NotificationTone,
    /// Concise bold heading.
    pub title: String,
    /// Optional supporting description.
    pub body: String,
    /// Optional progress bar state.
    pub progress: Option<NotificationProgress>,
    /// Optional action buttons rendered below the body/progress.
    pub actions: Vec<NotificationAction>,
    /// If `true`, the toast stays visible until dismissed or replaced.
    pub persistent: bool,
    /// Auto-dismiss duration in seconds when `persistent == false`.
    pub auto_dismiss_secs: f32,
}

impl NotificationSpec {
    /// Creates a standard specification with sensible tone defaults.
    #[must_use]
    pub fn new(tone: NotificationTone, title: impl Into<String>, body: impl Into<String>) -> Self {
        let persistent = matches!(tone, NotificationTone::Error | NotificationTone::Progress);
        let auto_dismiss_secs = match tone {
            NotificationTone::Warning => 6.0,
            _ => 4.5,
        };
        Self { key: None, tone, title: title.into(), body: body.into(), progress: None, actions: Vec::new(), persistent, auto_dismiss_secs }
    }

    /// Assigns an in-place deduplication key.
    #[must_use]
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Attaches a determinate or indeterminate progress indicator and forces persistence.
    #[must_use]
    pub fn with_progress(mut self, fraction: Option<f32>, detail: impl Into<String>) -> Self {
        self.progress = Some(NotificationProgress { fraction: fraction.map(|f| f.clamp(0.0, 1.0)), detail: detail.into() });
        self.persistent = true;
        self
    }

    /// Appends action buttons to the card.
    #[must_use]
    pub fn with_actions(mut self, actions: Vec<NotificationAction>) -> Self {
        self.actions = actions;
        self
    }

    /// Overrides whether the live toast stays visible until explicitly dismissed.
    #[must_use]
    pub fn with_persistent(mut self, persistent: bool) -> Self {
        self.persistent = persistent;
        self
    }
}

/// Stored notification entry shared by the live toast stack and Notification Center history.
#[derive(Clone, Debug)]
pub struct NotificationItem {
    /// Stable monotonic identifier.
    pub id: u64,
    /// Optional upsert key.
    pub key: Option<String>,
    /// Visual tone.
    pub tone: NotificationTone,
    /// Heading text.
    pub title: String,
    /// Detail text.
    pub body: String,
    /// Live progress bar state, if active.
    pub progress: Option<NotificationProgress>,
    /// Clickable buttons.
    pub actions: Vec<NotificationAction>,
    /// Whether this toast stays pinned until dismissed or superseded.
    pub persistent: bool,
    /// Whether this entry is currently shown in the bottom-right toast stack.
    pub toast_visible: bool,
    /// Whether the user has read/seen this entry in the center.
    pub read: bool,
    /// Elapsed unhovered toast display time in seconds.
    pub elapsed_secs: f32,
    /// Threshold at which a non-persistent toast fades out.
    pub auto_dismiss_secs: f32,
    /// Creation or last significant update timestamp.
    pub updated_at: Instant,
}

/// Application-wide Notification Center managing both live toasts and notification history.
pub struct NotificationCenter {
    items: Vec<NotificationItem>,
    drawer_open: bool,
    next_id: u64,
}

impl Default for NotificationCenter {
    fn default() -> Self {
        Self { items: Vec::new(), drawer_open: false, next_id: 1 }
    }
}

impl NotificationCenter {
    /// Inserts a new notification or updates an existing entry matching `spec.key` in-place.
    pub fn upsert(&mut self, spec: NotificationSpec) -> u64 {
        let now = Instant::now();
        if let Some(ref key) = spec.key
            && let Some(pos) = self.items.iter().position(|item| item.key.as_deref() == Some(key.as_str()))
        {
            let existing = &mut self.items[pos];
            let tone_changed = existing.tone != spec.tone || existing.title != spec.title;
            let id = existing.id;
            existing.tone = spec.tone;
            existing.title = spec.title;
            existing.body = spec.body;
            existing.progress = spec.progress;
            existing.actions = spec.actions;
            existing.persistent = spec.persistent;
            existing.auto_dismiss_secs = spec.auto_dismiss_secs;
            existing.updated_at = now;
            if tone_changed {
                existing.toast_visible = true;
                existing.elapsed_secs = 0.0;
                existing.read = self.drawer_open;
            }
            if pos > 0 {
                let item = self.items.remove(pos);
                self.items.insert(0, item);
            }
            return id;
        }

        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.items.insert(
            0,
            NotificationItem {
                id,
                key: spec.key,
                tone: spec.tone,
                title: spec.title,
                body: spec.body,
                progress: spec.progress,
                actions: spec.actions,
                persistent: spec.persistent,
                toast_visible: true,
                read: self.drawer_open,
                elapsed_secs: 0.0,
                auto_dismiss_secs: spec.auto_dismiss_secs,
                updated_at: now,
            },
        );
        self.items.truncate(MAX_HISTORY_ITEMS);
        id
    }

    /// Pushes a transient informational toast.
    pub fn push_info(&mut self, title: impl Into<String>, body: impl Into<String>) -> u64 {
        self.upsert(NotificationSpec::new(NotificationTone::Info, title, body))
    }

    /// Pushes a transient success toast.
    pub fn push_success(&mut self, title: impl Into<String>, body: impl Into<String>) -> u64 {
        self.upsert(NotificationSpec::new(NotificationTone::Success, title, body))
    }

    /// Pushes a warning toast.
    pub fn push_warning(&mut self, title: impl Into<String>, body: impl Into<String>) -> u64 {
        self.upsert(NotificationSpec::new(NotificationTone::Warning, title, body))
    }

    /// Pushes a persistent error toast.
    pub fn push_error(&mut self, title: impl Into<String>, body: impl Into<String>) -> u64 {
        self.upsert(NotificationSpec::new(NotificationTone::Error, title, body))
    }

    /// Hides the live toast for `id` while preserving the record in history.
    pub fn dismiss_toast(&mut self, id: u64) {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            item.toast_visible = false;
            item.read = true;
        }
    }

    /// Hides any live toast matching `key` while keeping history.
    pub fn dismiss_toast_by_key(&mut self, key: &str) {
        if let Some(item) = self.items.iter_mut().find(|item| item.key.as_deref() == Some(key)) {
            item.toast_visible = false;
            item.read = true;
        }
    }

    /// Removes a notification entry completely from both toasts and history.
    pub fn remove(&mut self, id: u64) {
        self.items.retain(|item| item.id != id);
    }

    /// Marks every stored notification as read.
    pub fn mark_all_read(&mut self) {
        for item in &mut self.items {
            item.read = true;
        }
    }

    /// Clears completed/non-progress notifications from history.
    pub fn clear_completed(&mut self) {
        self.items.retain(|item| item.tone == NotificationTone::Progress);
    }

    /// Returns the number of unread notifications.
    #[must_use]
    pub fn unread_count(&self) -> usize {
        self.items.iter().filter(|item| !item.read).count()
    }

    /// Returns the active progress fraction if any background progress notification is running.
    ///
    /// Returns `Some(0.0..=1.0)` for determinate progress, or `Some(-1.0)` for indeterminate progress.
    #[must_use]
    pub fn active_progress(&self) -> Option<f32> {
        self.items
            .iter()
            .find(|item| item.tone == NotificationTone::Progress)
            .map(|item| item.progress.as_ref().and_then(|p| p.fraction).unwrap_or(-1.0))
    }

    /// Whether the Notification Center drawer is currently open.
    #[must_use]
    pub const fn is_drawer_open(&self) -> bool {
        self.drawer_open
    }

    /// Opens or closes the Notification Center drawer.
    pub fn toggle_drawer(&mut self) {
        self.drawer_open = !self.drawer_open;
        if self.drawer_open {
            self.mark_all_read();
        }
    }

    /// Explicitly opens or closes the Notification Center drawer (used by automation snapshots).
    pub fn set_drawer_open(&mut self, open: bool) {
        self.drawer_open = open;
        if open {
            self.mark_all_read();
        }
    }

    /// Total stored notifications (live + history).
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the center has zero stored notifications.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Renders live floating toast cards at the bottom-right above the status bar.
    pub fn show_toasts(&mut self, ctx: &egui::Context, palette: &EditorPalette, status_bar_h: f32) -> Option<NotificationActionId> {
        if self.drawer_open {
            return None;
        }

        let visible_ids: Vec<u64> = self.items.iter().filter(|item| item.toast_visible).take(MAX_VISIBLE_TOASTS).map(|item| item.id).collect();
        if visible_ids.is_empty() {
            return None;
        }

        let dt = ctx.input(|i| i.stable_dt.clamp(0.0, 0.1));
        let screen = ctx.content_rect();
        let card_w = TOAST_WIDTH.min((screen.width() - 32.0).max(260.0));
        let mut emitted: Option<NotificationActionId> = None;
        let mut dismiss_ids: Vec<u64> = Vec::new();
        let mut hovered_ids: Vec<u64> = Vec::new();
        let mut needs_repaint = false;

        let anchor_offset = Vec2::new(-16.0, -(status_bar_h + 12.0));
        let area = Area::new(Id::NULL.with("textcraft_toast_stack"))
            .order(Order::Foreground)
            .fade_in(false)
            .anchor(Align2::RIGHT_BOTTOM, anchor_offset)
            .show(ctx, |ui| {
                ui.set_width(card_w);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    for &id in visible_ids.iter().rev() {
                        let Some(item) = self.items.iter().find(|entry| entry.id == id) else {
                            continue;
                        };
                        let outcome = render_notification_card(ui, item, card_w, false, palette);
                        if outcome.hovered {
                            hovered_ids.push(id);
                        }
                        if outcome.dismissed {
                            dismiss_ids.push(id);
                        }
                        if let Some(act) = outcome.action {
                            emitted = Some(act);
                        }
                        if item.tone == NotificationTone::Progress || (!item.persistent && !outcome.hovered) {
                            needs_repaint = true;
                        }
                    }
                });
            });
        ctx.move_to_top(area.response.layer_id);

        for id in dismiss_ids {
            self.dismiss_toast(id);
        }
        for id in visible_ids {
            if hovered_ids.contains(&id) {
                continue;
            }
            if let Some(item) = self.items.iter_mut().find(|entry| entry.id == id)
                && !item.persistent
                && item.toast_visible
            {
                item.elapsed_secs += dt;
                if item.elapsed_secs >= item.auto_dismiss_secs {
                    item.toast_visible = false;
                }
            }
        }
        if needs_repaint {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        emitted
    }

    /// Renders the edge-aware Notification Center drawer anchored above the status-bar bell.
    pub fn show_center_drawer(&mut self, ctx: &egui::Context, anchor_rect: Rect, palette: &EditorPalette) -> Option<NotificationActionId> {
        if !self.drawer_open {
            return None;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.drawer_open = false;
            return None;
        }

        let screen = ctx.content_rect();
        let width = DRAWER_WIDTH.min((screen.width() - 24.0).max(280.0));
        let max_h = DRAWER_MAX_HEIGHT.min((screen.height() - 96.0).max(220.0));
        let left_x = (anchor_rect.max.x - width).clamp(screen.min.x + 12.0, (screen.max.x - width - 12.0).max(screen.min.x + 12.0));
        let bottom_y = (anchor_rect.min.y - 8.0).clamp(screen.min.y + 80.0, screen.max.y - 40.0);

        let mut emitted: Option<NotificationActionId> = None;
        let mut remove_ids: Vec<u64> = Vec::new();
        let mut clear_clicked = false;
        let mut close_clicked = false;
        let mut has_progress = false;

        let shadow_alpha = if palette.is_dark { 150 } else { 44 };
        let area = Area::new(Id::NULL.with("textcraft_notification_drawer"))
            .order(Order::Tooltip)
            .fade_in(false)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(Pos2::new(snap_to_pixel(left_x, ctx.pixels_per_point()), snap_to_pixel(bottom_y, ctx.pixels_per_point())))
            .show(ctx, |ui| {
                let frame = Frame::NONE
                    .fill(palette.card_bg)
                    .stroke(Stroke::new(1.0, palette.card_border))
                    .corner_radius(CornerRadius::same(UiRadius::CARD as u8))
                    .shadow(Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(shadow_alpha) })
                    .inner_margin(Margin::same(0));
                frame.show(ui, |ui| {
                    ui.set_width(width);
                    render_drawer_header(ui, self.items.len(), palette, &mut clear_clicked, &mut close_clicked);
                    let mut out = DrawerBodyOutcome::default();
                    render_drawer_body(ui, &self.items, width, max_h, palette, &mut out);
                    emitted = out.emitted;
                    remove_ids = out.remove_ids;
                    has_progress = out.has_progress;
                });
            });
        ctx.move_to_top(area.response.layer_id);

        if clear_clicked {
            self.clear_completed();
        }
        for id in remove_ids {
            self.remove(id);
        }
        if close_clicked {
            self.drawer_open = false;
        } else {
            let clicked_outside = ctx.input(|i| {
                i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p) && !anchor_rect.contains(p))
            });
            if clicked_outside {
                self.drawer_open = false;
            }
        }
        if has_progress {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }

        emitted
    }
}

fn render_drawer_header(ui: &mut Ui, count: usize, palette: &EditorPalette, clear_clicked: &mut bool, close_clicked: &mut bool) {
    let ppp = ui.ctx().pixels_per_point();
    Frame::NONE.inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr("Notifications")).size(13.5).strong().color(palette.text_normal));
            if count > 0 {
                let badge_text = count.to_string();
                let galley = ui.fonts_mut(|f| f.layout_no_wrap(badge_text, UiType::proportional(UiType::CHIP), palette.accent_text));
                let (rect, _) = ui.allocate_exact_size(Vec2::new((galley.size().x + 12.0).max(20.0), 18.0), Sense::hover());
                paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::PILL, palette.accent_soft, Stroke::NONE);
                ui.painter().galley(rect.center() - galley.size() * 0.5, galley, palette.accent_text);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if paint_close_icon_button(ui, "notif_drawer_close", palette) {
                    *close_clicked = true;
                }
                if count > 0 && paint_compact_text_button(ui, "notif_drawer_clear", tr("Clear All"), false, palette) {
                    *clear_clicked = true;
                }
            });
        });
    });
    let sep_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 1.0));
    let y = snap_to_pixel(sep_rect.min.y, ppp);
    ui.painter()
        .line_segment([Pos2::new(sep_rect.min.x, y), Pos2::new(sep_rect.max.x, y)], Stroke::new(hairline_stroke_width(ppp), palette.card_divider));
    ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
}

#[derive(Default)]
struct DrawerBodyOutcome {
    emitted: Option<NotificationActionId>,
    remove_ids: Vec<u64>,
    has_progress: bool,
}

fn render_drawer_body(ui: &mut Ui, items: &[NotificationItem], width: f32, max_h: f32, palette: &EditorPalette, out: &mut DrawerBodyOutcome) {
    if items.is_empty() {
        Frame::NONE.inner_margin(Margin::symmetric(16, 28)).show(ui, |ui| {
            ui.set_width(width - 32.0);
            ui.vertical_centered(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                paint_lucide_icon(ui.ctx(), ui.painter(), icon_rect.center(), 18.0, LucideIcon::Bell, palette.text_muted);
                ui.add_space(6.0);
                ui.label(egui::RichText::new(tr("No notifications yet")).size(13.0).color(palette.text_muted));
            });
        });
        return;
    }

    ScrollArea::vertical().id_salt("textcraft_notif_drawer_scroll").max_height(max_h).show(ui, |ui| {
        Frame::NONE.inner_margin(Margin::symmetric(10, 10)).show(ui, |ui| {
            ui.set_width(width - 20.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for item in items {
                    let outcome = render_notification_card(ui, item, width - 20.0, true, palette);
                    if outcome.dismissed {
                        out.remove_ids.push(item.id);
                    }
                    if let Some(act) = outcome.action {
                        out.emitted = Some(act);
                    }
                    if item.tone == NotificationTone::Progress {
                        out.has_progress = true;
                    }
                }
            });
        });
    });
}

struct CardOutcome {
    hovered: bool,
    dismissed: bool,
    action: Option<NotificationActionId>,
}

fn render_notification_card(ui: &mut Ui, item: &NotificationItem, width: f32, in_drawer: bool, palette: &EditorPalette) -> CardOutcome {
    let mut dismissed = false;
    let mut action = None;
    let card_fill = if in_drawer {
        if palette.is_dark { blend_rgb(palette.card_bg, Color32::WHITE, 0.03) } else { Color32::from_rgb(249, 250, 252) }
    } else {
        palette.card_bg
    };
    let shadow = if in_drawer {
        Shadow::NONE
    } else {
        let alpha = if palette.is_dark { 130 } else { 36 };
        Shadow { offset: [0, 8], blur: 22, spread: 0, color: Color32::from_black_alpha(alpha) }
    };

    let resp = Frame::NONE
        .fill(card_fill)
        .stroke(Stroke::new(1.0, palette.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CARD as u8))
        .shadow(shadow)
        .inner_margin(Margin { left: if in_drawer { 12 } else { 15 }, right: 12, top: 10, bottom: 10 })
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::hover());
                paint_tone_icon(ui, icon_rect.center(), item.tone, palette);

                ui.vertical(|ui| {
                    ui.set_width((width - 24.0 - 28.0).max(160.0));
                    ui.spacing_mut().item_spacing.y = 4.0;

                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(egui::RichText::new(&item.title).size(13.0).strong().color(palette.text_normal)).wrap());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if paint_close_icon_button(ui, ("notif_close", item.id, in_drawer), palette) {
                                dismissed = true;
                            }
                            if in_drawer {
                                let age = format_relative_age(item.updated_at.elapsed().as_secs());
                                ui.label(egui::RichText::new(age).size(11.0).color(palette.text_muted));
                            }
                        });
                    });

                    if !item.body.is_empty() {
                        ui.add(egui::Label::new(egui::RichText::new(&item.body).size(12.2).color(palette.text_muted)).wrap());
                    }

                    if let Some(progress) = &item.progress {
                        ui.add_space(2.0);
                        paint_progress_bar(ui, progress.fraction, palette);
                        if !progress.detail.is_empty() {
                            ui.label(egui::RichText::new(&progress.detail).size(11.5).color(palette.text_muted));
                        }
                    }

                    if !item.actions.is_empty() {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                            for (idx, act) in item.actions.iter().enumerate() {
                                if paint_compact_text_button(ui, ("notif_act", item.id, idx, in_drawer), &act.label, act.primary, palette) {
                                    if matches!(act.action, NotificationActionId::Dismiss(_)) {
                                        dismissed = true;
                                    } else {
                                        action = Some(act.action.clone());
                                    }
                                }
                            }
                        });
                    }
                });
            });
        })
        .response;

    if !in_drawer {
        let rail_color = match item.tone {
            NotificationTone::Success => palette.diff_add_fg,
            NotificationTone::Warning => palette.warn_fg,
            NotificationTone::Error => palette.diff_del_fg,
            NotificationTone::Info | NotificationTone::Progress => palette.accent_solid,
        };
        let rail =
            Rect::from_min_max(Pos2::new(resp.rect.min.x + 1.0, resp.rect.min.y + 8.0), Pos2::new(resp.rect.min.x + 4.0, resp.rect.max.y - 8.0));
        ui.painter().rect_filled(rail, CornerRadius::same(2), rail_color);
    }

    CardOutcome { hovered: resp.hovered(), dismissed, action }
}

fn paint_progress_bar(ui: &mut Ui, fraction: Option<f32>, palette: &EditorPalette) {
    let ppp = ui.ctx().pixels_per_point();
    let (raw_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(80.0), 5.0), Sense::hover());
    let rect = snap_rect_to_pixels(raw_rect, ppp);
    let track = if palette.is_dark { blend_rgb(palette.card_bg, Color32::WHITE, 0.12) } else { Color32::from_rgb(228, 232, 240) };
    let painter = ui.painter();
    paint_smooth_rounded_rect(painter, rect, 2.5, track, Stroke::NONE);

    if let Some(frac) = fraction {
        let fill_w = (rect.width() * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 4.0 } else { 0.0 });
        if fill_w > 0.0 {
            let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
            paint_smooth_rounded_rect(painter, fill_rect, 2.5, palette.accent_solid, Stroke::NONE);
        }
    } else {
        let t = (ui.ctx().input(|i| i.time) as f32 * 0.85) % 1.0;
        let bar_w = (rect.width() * 0.34).max(24.0);
        let x0 = rect.min.x - bar_w + t * (rect.width() + bar_w);
        let fill_rect = Rect::from_min_max(Pos2::new(x0.max(rect.min.x), rect.min.y), Pos2::new((x0 + bar_w).min(rect.max.x), rect.max.y));
        if fill_rect.width() > 1.0 {
            paint_smooth_rounded_rect(painter, fill_rect, 2.5, palette.accent_solid, Stroke::NONE);
        }
    }
}

fn paint_tone_icon(ui: &Ui, center: Pos2, tone: NotificationTone, palette: &EditorPalette) {
    let painter = ui.painter();
    match tone {
        NotificationTone::Info => {
            let c = palette.accent_solid;
            painter.circle_stroke(center, 7.0, Stroke::new(1.4, c));
            painter.circle_filled(Pos2::new(center.x, center.y - 3.0), 1.0, c);
            painter.line_segment([Pos2::new(center.x, center.y - 0.5), Pos2::new(center.x, center.y + 3.5)], Stroke::new(1.5, c));
        }
        NotificationTone::Success => {
            let c = palette.diff_add_fg;
            painter.circle_stroke(center, 7.0, Stroke::new(1.4, c));
            painter.line_segment([Pos2::new(center.x - 3.2, center.y + 0.2), Pos2::new(center.x - 0.8, center.y + 2.8)], Stroke::new(1.6, c));
            painter.line_segment([Pos2::new(center.x - 0.8, center.y + 2.8), Pos2::new(center.x + 3.6, center.y - 2.6)], Stroke::new(1.6, c));
        }
        NotificationTone::Warning => {
            let c = palette.warn_fg;
            let pts = vec![Pos2::new(center.x, center.y - 6.5), Pos2::new(center.x + 6.8, center.y + 5.5), Pos2::new(center.x - 6.8, center.y + 5.5)];
            painter.add(egui::Shape::closed_line(pts, Stroke::new(1.4, c)));
            painter.line_segment([Pos2::new(center.x, center.y - 2.2), Pos2::new(center.x, center.y + 1.4)], Stroke::new(1.5, c));
            painter.circle_filled(Pos2::new(center.x, center.y + 3.4), 0.9, c);
        }
        NotificationTone::Error => {
            let c = palette.diff_del_fg;
            painter.circle_stroke(center, 7.0, Stroke::new(1.4, c));
            painter.line_segment([Pos2::new(center.x - 2.8, center.y - 2.8), Pos2::new(center.x + 2.8, center.y + 2.8)], Stroke::new(1.5, c));
            painter.line_segment([Pos2::new(center.x + 2.8, center.y - 2.8), Pos2::new(center.x - 2.8, center.y + 2.8)], Stroke::new(1.5, c));
        }
        NotificationTone::Progress => {
            let track = Color32::from_rgba_unmultiplied(palette.accent_solid.r(), palette.accent_solid.g(), palette.accent_solid.b(), 55);
            painter.circle_stroke(center, 6.8, Stroke::new(1.6, track));
            let angle = (ui.ctx().input(|i| i.time) as f32 * 4.5) % std::f32::consts::TAU;
            let mut pts = Vec::with_capacity(12);
            for step in 0..=10 {
                let a = angle + (step as f32 / 10.0) * (std::f32::consts::PI * 0.85);
                pts.push(Pos2::new(center.x + a.cos() * 6.8, center.y + a.sin() * 6.8));
            }
            painter.add(egui::Shape::line(pts, Stroke::new(1.8, palette.accent_solid)));
        }
    }
}

fn paint_close_icon_button(ui: &mut Ui, id_salt: impl std::hash::Hash, palette: &EditorPalette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Close")));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, palette.hover_bg, Stroke::NONE);
    }
    let c = rect.center();
    let ink = if resp.hovered() { palette.text_normal } else { palette.text_muted };
    let stroke = Stroke::new(1.3, ink);
    ui.painter().line_segment([Pos2::new(c.x - 3.5, c.y - 3.5), Pos2::new(c.x + 3.5, c.y + 3.5)], stroke);
    ui.painter().line_segment([Pos2::new(c.x + 3.5, c.y - 3.5), Pos2::new(c.x - 3.5, c.y + 3.5)], stroke);
    let _ = id_salt;
    resp.clicked()
}

fn paint_compact_text_button(ui: &mut Ui, id_salt: impl std::hash::Hash, label: &str, primary: bool, palette: &EditorPalette) -> bool {
    let fg = if primary { palette.accent_on_solid } else { palette.text_normal };
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), FontId::proportional(12.0), fg));
    let size = Vec2::new((galley.size().x + 18.0).max(48.0), 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if primary {
        if resp.hovered() { blend_rgb(palette.accent_solid, palette.accent_on_solid, 0.12) } else { palette.accent_solid }
    } else if resp.hovered() {
        palette.control_hover_fill
    } else {
        palette.control_fill
    };
    let stroke = if primary { Stroke::NONE } else { Stroke::new(1.0, palette.control_border) };
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, fill, stroke);
    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, fg);
    let _ = id_salt;
    resp.clicked()
}

fn format_relative_age(secs: u64) -> String {
    if secs < 15 {
        tr("Just now").to_owned()
    } else if secs < 60 {
        let s = secs.to_string();
        tr_fmt("{n}s ago", &[("n", &s)])
    } else if secs < 3600 {
        let m = (secs / 60).to_string();
        tr_fmt("{n}m ago", &[("n", &m)])
    } else {
        let h = (secs / 3600).to_string();
        tr_fmt("{n}h ago", &[("n", &h)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_deduplicates_by_key_and_preserves_id() {
        let mut center = NotificationCenter::default();
        let id1 = center.upsert(NotificationSpec::new(NotificationTone::Progress, "Checking", "").with_key("updater"));
        let id2 = center.upsert(NotificationSpec::new(NotificationTone::Success, "Up to date", "v1.1.0").with_key("updater"));
        assert_eq!(id1, id2);
        assert_eq!(center.len(), 1);
        assert_eq!(center.unread_count(), 1);
    }

    #[test]
    fn clear_completed_keeps_active_progress_items() {
        let mut center = NotificationCenter::default();
        center.push_success("Saved", "a.txt");
        center.upsert(NotificationSpec::new(NotificationTone::Progress, "Downloading", "").with_key("dl").with_progress(Some(0.4), "40%"));
        assert_eq!(center.len(), 2);
        assert_eq!(center.active_progress(), Some(0.4));
        center.clear_completed();
        assert_eq!(center.len(), 1);
        assert_eq!(center.active_progress(), Some(0.4));
    }
}
