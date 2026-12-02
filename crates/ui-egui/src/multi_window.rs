//! In-process multi-window manager & Chrome/Win11-Notepad-style seamless live tab tear-off/re-attach.
//!
//! All windows share one `Engine`, `wgpu::Device`, `egui::Context`, font atlas, and Markdown AST
//! cache, so tearing a tab out of a tab bar creates a real live OS window in a single frame (<16ms)
//! gliding 1:1 with the mouse cursor — and dragging any tab back over another window's tab bar
//! snaps the real tab live into place with zero placeholder boxes or process-spawn lag.

use std::sync::Arc;

use craft_window::system::{SystemWindows, WindowSystem};
use egui::{Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId};
use textcraft_engine::DocumentId;
use web_time::{Duration, Instant};

use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::split::{PaneId, SplitWorkspace};
use crate::{APP_TITLE, MIN_WINDOW};

/// Identifies either the primary OS window (`Root`) or one of the live detached OS windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowSlot {
    Root,
    Detached(u64),
}

impl WindowSlot {
    /// Returns the deterministic [`PaneId`] assigned to this window so every window has isolated
    /// scroll areas, active live-Markdown edits, and egui widget IDs.
    #[must_use]
    pub const fn pane_id(self) -> PaneId {
        match self {
            Self::Root => PaneId(1),
            Self::Detached(id) => PaneId(100 + id),
        }
    }

    /// Returns the [`ViewportId`] backing this window.
    #[must_use]
    pub fn viewport_id(self) -> ViewportId {
        match self {
            Self::Root => ViewportId::ROOT,
            Self::Detached(id) => ViewportId::from_hash_of(("textcraft_detached_window", id)),
        }
    }
}

/// Live secondary OS window sharing the main process's `Engine` and GPU context.
pub struct DetachedWindow {
    /// Monotonic identifier (`1, 2, ...`).
    pub id: u64,
    /// Stable egui viewport identifier.
    pub viewport_id: ViewportId,
    /// This window's own tab strip, pinned tabs, active document, and editor scroll state.
    pub split: SplitWorkspace,
    /// Initial outer screen position (egui logical points) used when creating the OS viewport.
    pub initial_pos: Pos2,
    /// Initial inner window size (egui logical points).
    pub initial_size: Vec2,
    /// Latest known outer window rect in desktop logical points (updated every rendered frame).
    pub last_screen_rect: Option<Rect>,
    /// Latest known screen-space bounding rect of this window's Top Tab Bar.
    pub last_tab_bar_screen_rect: Option<Rect>,
    /// Latest known screen-space bounding rect of every tab inside this window's Top Tab Bar.
    pub last_tab_screen_rects: Vec<(DocumentId, Rect)>,
    /// Latest known maximized state.
    pub maximized: bool,
    /// One-shot focus request applied once the window opens or finishes a drag.
    pub pending_focus: bool,
    /// Initial `with_active` flag captured at window creation time and kept immutable forever
    /// (changing `ViewportBuilder::active` in `egui` triggers `recreate_window = true`, which
    /// destroys the wgpu surface and causes a black window).
    pub initial_active: bool,
    /// `true` once this secondary viewport has completed its first rendered pass.
    pub opened: bool,
    /// True while this window is currently being moved live by a dragged tab (`AlwaysOnTop`).
    pub dragging_live: bool,
    /// True when this window's last tab was merged into another window while this viewport still
    /// holds OS mouse capture (`SetCapture`) until the user releases the mouse button.
    pub hidden_capture_holder: bool,
    /// Last observed primary mouse button state inside this viewport (updated every frame).
    pub last_primary_down: bool,
    /// Set to `true` when the user clicks the window's Close (`X`) caption button or OS close.
    pub close_requested: bool,
}

impl DetachedWindow {
    /// Constructs a new live detached window hosting `doc_id` at `initial_pos` with `initial_size`.
    #[must_use]
    pub fn new(id: u64, doc_id: DocumentId, initial_pos: Pos2, initial_size: Vec2, dragging_live: bool) -> Self {
        let slot = WindowSlot::Detached(id);
        let split = SplitWorkspace::new_for_pane(slot.pane_id(), vec![doc_id], doc_id);
        Self {
            id,
            viewport_id: slot.viewport_id(),
            split,
            initial_pos,
            initial_size: Vec2::new(initial_size.x.max(MIN_WINDOW[0]), initial_size.y.max(MIN_WINDOW[1])),
            last_screen_rect: Some(Rect::from_min_size(initial_pos, initial_size)),
            last_tab_bar_screen_rect: None,
            last_tab_screen_rects: Vec::new(),
            maximized: false,
            pending_focus: !dragging_live,
            initial_active: !dragging_live,
            opened: false,
            dragging_live,
            hidden_capture_holder: false,
            last_primary_down: false,
            close_requested: false,
        }
    }

    /// Builds the `egui::ViewportBuilder` for this secondary OS window.
    ///
    /// Keeps every window-creation-only attribute (`active`, `decorations`, `resizable`) strictly
    /// invariant across frames so `egui`'s `ViewportBuilder::patch()` never triggers a destructive
    /// `recreate_window = true` (which tears down the `wgpu` surface).
    #[must_use]
    pub fn viewport_builder(&self, title: String, icon: Option<Arc<egui::IconData>>) -> ViewportBuilder {
        let level = if self.dragging_live { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
        let mut builder = ViewportBuilder::default()
            .with_title(title)
            .with_min_inner_size(MIN_WINDOW)
            .with_decorations(false)
            .with_resizable(true)
            .with_active(self.initial_active)
            .with_window_level(level);
        if !self.opened {
            builder = builder.with_inner_size(self.initial_size).with_position(self.initial_pos);
            if let Some(ic) = icon {
                builder = builder.with_icon(ic);
            }
        }
        builder
    }
}

/// Current phase of an active seamless tab drag (smoothly transitions between tab bar and live window).
#[derive(Clone, Copy, Debug)]
pub enum LiveTabDragMode {
    /// The real tab currently lives inside `host`'s tab bar and reorders horizontally as the cursor moves.
    InStrip { host: WindowSlot },
    /// The real tab currently lives inside a real OS window (`window`) gliding 1:1 with the cursor.
    FloatingWindow { window: WindowSlot, detached_at: Instant },
}

/// Active pointer drag state driving seamless Chrome/Win11-Notepad tab detach and re-attach.
#[derive(Clone, Copy, Debug)]
pub struct LiveTabDrag {
    /// Document tab currently being dragged.
    pub doc_id: DocumentId,
    /// Horizontal offset from the dragged tab pill's left edge to the pointer grab point.
    pub grab_offset_x: f32,
    /// Horizontal & vertical offset from the floating window's top-left corner to the mouse grab point.
    pub grab_offset: Vec2,
    /// Viewport that originally received `pointer_down` and holds OS mouse capture until release.
    pub capture_window: WindowSlot,
    /// Current drag phase (`InStrip` or `FloatingWindow`).
    pub mode: LiveTabDragMode,
}

/// Off-screen park position for a capture-holding window whose final tab was live-merged mid-drag
/// (keeps Win32 `SetCapture` alive until mouse release without showing any ghost window).
pub const PARKED_CAPTURE_POS: Pos2 = Pos2::new(-32000.0, -32000.0);

/// Vertical tear-off hysteresis (in logical points) before a tab detaches out of its tab bar.
pub const TAB_DETACH_BELOW_PX: f32 = 28.0;
pub const TAB_DETACH_ABOVE_PX: f32 = 22.0;
/// Brief grace window preventing a freshly-detached window from instantly snapping back on the same frame.
pub const DETACH_REATTACH_COOLDOWN: Duration = Duration::from_millis(120);
/// Generous vertical expansion around a peer window's top tab bar for effortless magnetic re-attach.
pub const TAB_MERGE_ZONE_PAD_Y: f32 = 20.0;
pub const TAB_MERGE_ZONE_PAD_X: f32 = 24.0;

/// Reads the live OS global desktop pointer position converted into `egui` logical coordinates
/// matching `ViewportCommand::OuterPosition` across any Windows DPI and TextCraft UI zoom scale.
#[must_use]
pub fn desktop_cursor_in_egui_points(ctx: &egui::Context) -> Option<Pos2> {
    let raw = SystemWindows.desktop_pointer()?;
    let zoom = ctx.zoom_factor().max(0.1);
    Some(Pos2::new(raw[0] / zoom, raw[1] / zoom))
}

/// Returns `true` when `cursor` has been pulled vertically outside `tab_bar_screen_rect` past the tear-off threshold.
#[must_use]
pub fn is_cursor_outside_strip_band(cursor: Pos2, tab_bar_screen_rect: Rect) -> bool {
    cursor.y > tab_bar_screen_rect.max.y + TAB_DETACH_BELOW_PX || cursor.y < tab_bar_screen_rect.min.y - TAB_DETACH_ABOVE_PX
}

/// Returns the first window slot (excluding `exclude`) whose expanded Top Tab Bar drop zone contains `cursor`.
#[must_use]
pub fn find_merge_target_window(cursor: Pos2, candidates: &[(WindowSlot, Rect)], exclude: WindowSlot) -> Option<WindowSlot> {
    candidates.iter().find_map(|&(slot, bar_rect)| {
        if slot == exclude {
            return None;
        }
        let expanded = bar_rect.expand2(Vec2::new(TAB_MERGE_ZONE_PAD_X, TAB_MERGE_ZONE_PAD_Y));
        expanded.contains(cursor).then_some(slot)
    })
}

/// Computes the tab before which a dragged tab at `cursor_x` should be inserted/reordered (`None` = append at end).
#[must_use]
pub fn compute_tab_insertion_before(cursor_x: f32, tab_rects: &[(DocumentId, Rect)], exclude: DocumentId) -> Option<DocumentId> {
    for &(id, rect) in tab_rects {
        if id == exclude {
            continue;
        }
        if cursor_x < rect.center().x {
            return Some(id);
        }
    }
    None
}

/// Computes a safe initial size for a newly detached window (avoids spawning a huge maximized-sized sheet).
#[must_use]
pub fn detached_window_size_from_source(source_rect: Option<Rect>, source_maximized: bool) -> Vec2 {
    if source_maximized {
        return Vec2::new(1160.0, 740.0);
    }
    match source_rect {
        Some(r) if r.width() >= MIN_WINDOW[0] && r.height() >= MIN_WINDOW[1] => Vec2::new(r.width().min(1360.0), r.height().min(860.0)),
        _ => Vec2::new(1180.0, 760.0),
    }
}

/// Outcome of rendering the custom frameless Windows 11 caption buttons on a detached window.
#[derive(Clone, Copy, Debug, Default)]
pub struct DetachedCaptionOutcome {
    pub minimize: bool,
    pub toggle_maximize: bool,
    pub close: bool,
}

/// Paints native-styled Windows 11 Minimize / Maximize-Restore / Close caption buttons on the
/// right side of a borderless detached window's TitleBar.
pub fn paint_detached_caption_buttons(ui: &mut Ui, bar_rect: Rect, maximized: bool, palette: &EditorPalette) -> DetachedCaptionOutcome {
    let btn_w = 46.0_f32;
    let btn_h = bar_rect.height().max(32.0);
    let mut out = DetachedCaptionOutcome::default();

    let close_rect = Rect::from_min_size(Pos2::new(bar_rect.max.x - btn_w, bar_rect.min.y), Vec2::new(btn_w, btn_h));
    let max_rect = Rect::from_min_size(Pos2::new(close_rect.min.x - btn_w, bar_rect.min.y), Vec2::new(btn_w, btn_h));
    let min_rect = Rect::from_min_size(Pos2::new(max_rect.min.x - btn_w, bar_rect.min.y), Vec2::new(btn_w, btn_h));

    // Minimize (`─`)
    let min_resp = ui.interact(min_rect, ui.make_persistent_id("detached_cap_min"), Sense::click());
    if min_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter().rect_filled(min_rect, 0.0, palette.card_row_hover_bg);
    }
    let min_ink = if min_resp.hovered() { palette.text_normal } else { palette.text_muted };
    let mc = min_rect.center();
    ui.painter().line_segment([Pos2::new(mc.x - 5.0, mc.y), Pos2::new(mc.x + 5.0, mc.y)], Stroke::new(1.1, min_ink));
    if min_resp.clicked() {
        out.minimize = true;
    }

    // Maximize / Restore (`□`)
    let max_resp = ui.interact(max_rect, ui.make_persistent_id("detached_cap_max"), Sense::click());
    if max_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter().rect_filled(max_rect, 0.0, palette.card_row_hover_bg);
    }
    let max_ink = if max_resp.hovered() { palette.text_normal } else { palette.text_muted };
    let xc = max_rect.center();
    if maximized {
        let front = Rect::from_center_size(Pos2::new(xc.x - 1.0, xc.y + 1.0), Vec2::splat(8.0));
        let back = Rect::from_center_size(Pos2::new(xc.x + 1.5, xc.y - 1.5), Vec2::splat(8.0));
        ui.painter().rect_stroke(back, CornerRadius::same(1), Stroke::new(1.0, max_ink), egui::StrokeKind::Middle);
        ui.painter().rect_filled(front, CornerRadius::same(1), if max_resp.hovered() { palette.card_row_hover_bg } else { palette.stage_bg });
        ui.painter().rect_stroke(front, CornerRadius::same(1), Stroke::new(1.0, max_ink), egui::StrokeKind::Middle);
    } else {
        let sq = Rect::from_center_size(xc, Vec2::splat(9.5));
        ui.painter().rect_stroke(sq, CornerRadius::same(1), Stroke::new(1.0, max_ink), egui::StrokeKind::Middle);
    }
    if max_resp.clicked() {
        out.toggle_maximize = true;
    }

    // Close (`✕`, native Windows red hover)
    let close_resp = ui.interact(close_rect, ui.make_persistent_id("detached_cap_close"), Sense::click());
    let close_hot = close_resp.hovered();
    if close_hot {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter().rect_filled(close_rect, 0.0, Color32::from_rgb(196, 43, 28));
    }
    let close_ink = if close_hot { Color32::WHITE } else { palette.text_muted };
    paint_lucide_icon(ui.ctx(), ui.painter(), close_rect.center(), 13.5, LucideIcon::X, close_ink);
    if close_resp.clicked() {
        out.close = true;
    }

    out
}

/// Installs 8-edge invisible resize grips around a frameless borderless detached window so it
/// resizes identically to a native Windows 11 window.
pub fn handle_detached_window_resize_edges(ui: &mut Ui, screen: Rect, maximized: bool) {
    if maximized {
        return;
    }
    let edge = 5.0_f32;
    let corner = 10.0_f32;
    let zones: [(Rect, egui::ResizeDirection, CursorIcon, &str); 8] = [
        (
            Rect::from_min_max(screen.min, Pos2::new(screen.min.x + corner, screen.min.y + corner)),
            egui::ResizeDirection::NorthWest,
            CursorIcon::ResizeNwSe,
            "rsz_nw",
        ),
        (
            Rect::from_min_max(Pos2::new(screen.max.x - corner, screen.min.y), Pos2::new(screen.max.x, screen.min.y + corner)),
            egui::ResizeDirection::NorthEast,
            CursorIcon::ResizeNeSw,
            "rsz_ne",
        ),
        (
            Rect::from_min_max(Pos2::new(screen.min.x, screen.max.y - corner), Pos2::new(screen.min.x + corner, screen.max.y)),
            egui::ResizeDirection::SouthWest,
            CursorIcon::ResizeNeSw,
            "rsz_sw",
        ),
        (
            Rect::from_min_max(Pos2::new(screen.max.x - corner, screen.max.y - corner), screen.max),
            egui::ResizeDirection::SouthEast,
            CursorIcon::ResizeNwSe,
            "rsz_se",
        ),
        (
            Rect::from_min_max(Pos2::new(screen.min.x + corner, screen.min.y), Pos2::new(screen.max.x - corner, screen.min.y + edge)),
            egui::ResizeDirection::North,
            CursorIcon::ResizeVertical,
            "rsz_n",
        ),
        (
            Rect::from_min_max(Pos2::new(screen.min.x + corner, screen.max.y - edge), Pos2::new(screen.max.x - corner, screen.max.y)),
            egui::ResizeDirection::South,
            CursorIcon::ResizeVertical,
            "rsz_s",
        ),
        (
            Rect::from_min_max(Pos2::new(screen.min.x, screen.min.y + corner), Pos2::new(screen.min.x + edge, screen.max.y - corner)),
            egui::ResizeDirection::West,
            CursorIcon::ResizeHorizontal,
            "rsz_w",
        ),
        (
            Rect::from_min_max(Pos2::new(screen.max.x - edge, screen.min.y + corner), Pos2::new(screen.max.x, screen.max.y - corner)),
            egui::ResizeDirection::East,
            CursorIcon::ResizeHorizontal,
            "rsz_e",
        ),
    ];

    for (rect, dir, cursor, salt) in zones {
        let resp = ui.interact(rect, ui.make_persistent_id(salt), Sense::drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(cursor);
        }
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

/// Paints a crisp 1px outer border around a frameless detached window so it stands out cleanly
/// against overlapping windows on both Light and Dark desktops.
pub fn paint_detached_window_outer_border(painter: &egui::Painter, screen: Rect, maximized: bool, palette: &EditorPalette) {
    if !maximized {
        painter.rect_stroke(screen, 0.0, Stroke::new(1.0, palette.card_border), egui::StrokeKind::Inside);
    }
}

/// Formats the window title for a detached window based on its active document.
#[must_use]
pub fn format_window_title(active_doc: Option<&textcraft_engine::Document>) -> String {
    match active_doc {
        Some(doc) if doc.is_dirty() => format!("• {} — {APP_TITLE}", doc.title),
        Some(doc) => format!("{} — {APP_TITLE}", doc.title),
        None => APP_TITLE.to_owned(),
    }
}

impl crate::TextCraftApp {
    /// Returns the [`SplitWorkspace`] belonging to `slot`, if still open.
    #[must_use]
    pub(crate) fn workspace_for_slot(&self, slot: WindowSlot) -> Option<&SplitWorkspace> {
        match slot {
            WindowSlot::Root => Some(&self.split),
            WindowSlot::Detached(id) => self.detached_windows.iter().find(|w| w.id == id).map(|w| &w.split),
        }
    }

    /// Mutable access to the [`SplitWorkspace`] belonging to `slot`, if still open.
    pub(crate) fn workspace_for_slot_mut(&mut self, slot: WindowSlot) -> Option<&mut SplitWorkspace> {
        match slot {
            WindowSlot::Root => Some(&mut self.split),
            WindowSlot::Detached(id) => self.detached_windows.iter_mut().find(|w| w.id == id).map(|w| &mut w.split),
        }
    }

    /// Returns the currently focused window's [`SplitWorkspace`] (falling back to Root).
    #[must_use]
    pub(crate) fn focused_workspace(&self) -> &SplitWorkspace {
        self.workspace_for_slot(self.focused_window).unwrap_or(&self.split)
    }

    /// Mutable access to the currently focused window's [`SplitWorkspace`] (falling back to Root).
    pub(crate) fn focused_workspace_mut(&mut self) -> &mut SplitWorkspace {
        if let WindowSlot::Detached(id) = self.focused_window
            && let Some(idx) = self.detached_windows.iter().position(|w| w.id == id && !w.hidden_capture_holder)
        {
            return &mut self.detached_windows[idx].split;
        }
        &mut self.split
    }

    /// Resolves which window owns `pane`.
    #[must_use]
    pub(crate) fn slot_for_pane(&self, pane: PaneId) -> WindowSlot {
        self.detached_windows.iter().find(|w| w.split.active_pane() == pane).map_or(WindowSlot::Root, |w| WindowSlot::Detached(w.id))
    }

    /// Returns `true` when at least one other visible OS window exists besides `exclude`.
    #[must_use]
    pub(crate) fn has_other_visible_windows(&self, exclude: WindowSlot) -> bool {
        let root_visible = exclude != WindowSlot::Root && !self.root_parked_capture && self.split.tab_count() > 0;
        let det_visible =
            self.detached_windows.iter().any(|w| WindowSlot::Detached(w.id) != exclude && !w.hidden_capture_holder && w.tab_count_or_zero() > 0);
        root_visible || det_visible
    }

    /// Reconciles all open windows against the engine's current document list without pulling
    /// detached windows' tabs back into Root.
    pub(crate) fn reconcile_all_windows(&mut self, newly_active: DocumentId) {
        let valid_ids: Vec<DocumentId> = self.engine.documents().iter().map(|d| d.id).collect();
        self.split.retain_valid_documents(&valid_ids);
        for win in &mut self.detached_windows {
            if !win.hidden_capture_holder {
                win.split.retain_valid_documents(&valid_ids);
            }
        }
        self.detached_windows.retain(|w| w.hidden_capture_holder || w.split.tab_count() > 0);

        let mut hosted: std::collections::HashSet<DocumentId> = self.split.tabs().iter().copied().collect();
        for win in &self.detached_windows {
            hosted.extend(win.split.tabs().iter().copied());
        }
        for &id in &valid_ids {
            if !hosted.contains(&id) {
                self.focused_workspace_mut().open_doc_in_active_pane(id, id == newly_active);
            }
        }

        if self.split.tab_count() == 0 && !self.root_parked_capture {
            if let Some(idx) = self.detached_windows.iter().position(|w| !w.hidden_capture_holder && w.split.tab_count() > 0) {
                let _ = self.promote_detached_to_root(idx);
            } else {
                self.split.open_doc_in_active_pane(newly_active, true);
            }
        }
        if let WindowSlot::Detached(id) = self.focused_window
            && !self.detached_windows.iter().any(|w| w.id == id && !w.hidden_capture_holder)
        {
            self.focused_window = WindowSlot::Root;
        }
    }

    /// Copies the Markdown view mode of `doc_id` from `from_pane` to `to_pane` when moving a tab across windows.
    fn migrate_markdown_pane_mode(&mut self, from_pane: PaneId, to_pane: PaneId, doc_id: DocumentId) {
        if let Some(md) = self.markdown.as_mut() {
            md.copy_pane_mode(from_pane.0, to_pane.0, doc_id);
        }
    }

    /// Detaches `doc_id` out of `from_slot` into a brand-new live in-process OS window.
    pub(crate) fn spawn_detached_window(
        &mut self,
        from_slot: WindowSlot,
        doc_id: DocumentId,
        pos: Pos2,
        size: Vec2,
        dragging_live: bool,
    ) -> Option<u64> {
        if doc_id == crate::settings_view::SETTINGS_DOC_ID {
            return None;
        }
        let source_count = self.workspace_for_slot(from_slot).map_or(0, SplitWorkspace::tab_count);
        if source_count <= 1 {
            return None;
        }
        let was_pinned = self.workspace_for_slot(from_slot).is_some_and(|w| w.is_pinned(doc_id));
        if let Some(src) = self.workspace_for_slot_mut(from_slot) {
            let _ = src.remove_tab_only(doc_id);
        }
        let new_id = self.next_detached_id;
        self.next_detached_id = self.next_detached_id.saturating_add(1);
        let new_slot = WindowSlot::Detached(new_id);
        self.migrate_markdown_pane_mode(from_slot.pane_id(), new_slot.pane_id(), doc_id);

        let mut win = DetachedWindow::new(new_id, doc_id, pos, size, dragging_live);
        if was_pinned {
            win.split.set_pinned(doc_id, true);
        }
        self.detached_windows.push(win);
        if !dragging_live {
            self.focused_window = new_slot;
        }
        self.sync_engine_to_doc(doc_id);
        self.diagnostics.record(crate::diagnostics::LogCategory::UiAction, "window.detach", format!("doc={} det_id={new_id}", doc_id.0));
        Some(new_id)
    }

    /// Moves `doc_id` live from `from_slot` into `to_slot` right before `insert_before`.
    pub(crate) fn transfer_tab_between_windows(
        &mut self,
        from_slot: WindowSlot,
        to_slot: WindowSlot,
        doc_id: DocumentId,
        insert_before: Option<DocumentId>,
    ) -> bool {
        if from_slot == to_slot || doc_id == crate::settings_view::SETTINGS_DOC_ID {
            return false;
        }
        let was_pinned = self.workspace_for_slot(from_slot).is_some_and(|w| w.is_pinned(doc_id));
        let removed = self.workspace_for_slot_mut(from_slot).is_some_and(|w| w.remove_tab_only(doc_id));
        if !removed {
            return false;
        }
        self.migrate_markdown_pane_mode(from_slot.pane_id(), to_slot.pane_id(), doc_id);
        if let Some(dst) = self.workspace_for_slot_mut(to_slot) {
            dst.insert_tab_before(doc_id, insert_before, true);
            if was_pinned {
                dst.set_pinned(doc_id, true);
            }
        }
        self.sync_engine_to_doc(doc_id);
        true
    }

    /// Promotes `detached_windows[idx]` into the Root OS window (used when closing Root while
    /// secondary windows remain open, or after merging a 1-tab Root into a detached window).
    pub(crate) fn promote_detached_to_root(&mut self, idx: usize) -> bool {
        if idx >= self.detached_windows.len() {
            return false;
        }
        let mut win = self.detached_windows.remove(idx);
        let old_pane = win.split.active_pane();
        let tabs: Vec<DocumentId> = win.split.tabs().to_vec();
        for doc_id in tabs {
            self.migrate_markdown_pane_mode(old_pane, WindowSlot::Root.pane_id(), doc_id);
        }
        win.split.set_pane_id(WindowSlot::Root.pane_id());
        let pos = win.last_screen_rect.map_or(win.initial_pos, |r| r.min);
        let size = win.last_screen_rect.map_or(win.initial_size, |r| r.size());
        self.split = win.split;
        self.pending_root_geometry = Some((pos, Vec2::new(size.x.max(MIN_WINDOW[0]), size.y.max(MIN_WINDOW[1]))));
        self.focused_window = WindowSlot::Root;
        if let Some(active) = self.split.active_doc_id()
            && active != crate::settings_view::SETTINGS_DOC_ID
        {
            self.sync_engine_to_doc(active);
        }
        true
    }

    /// Closes all documents uniquely owned by `det_id` and removes its secondary OS window.
    pub(crate) fn close_detached_window_by_id(&mut self, det_id: u64) {
        let Some(pos) = self.detached_windows.iter().position(|w| w.id == det_id) else {
            return;
        };
        let win = self.detached_windows.remove(pos);
        let tabs: Vec<DocumentId> = win.split.tabs().to_vec();
        for doc_id in tabs {
            if doc_id == crate::settings_view::SETTINGS_DOC_ID {
                continue;
            }
            let still_hosted = self.split.contains_doc(doc_id) || self.detached_windows.iter().any(|w| w.split.contains_doc(doc_id));
            if !still_hosted {
                if let Some(md) = self.markdown.as_mut() {
                    md.remove_doc(doc_id);
                }
                if let Some(index) = self.doc_index(doc_id) {
                    let _ = self.engine.execute(textcraft_engine::Command::CloseTab { index });
                }
            }
        }
        if self.focused_window == WindowSlot::Detached(det_id) {
            self.focused_window = WindowSlot::Root;
        }
        if let Some(active) = self.split.active_doc_id()
            && active != crate::settings_view::SETTINGS_DOC_ID
        {
            self.sync_engine_to_doc(active);
        }
        self.session_dirty = true;
    }

    /// Closes all documents uniquely owned by Root when Root is closed while secondary windows exist.
    pub(crate) fn close_root_and_promote_detached(&mut self) -> bool {
        let Some(next_idx) = self.detached_windows.iter().position(|w| !w.hidden_capture_holder && w.split.tab_count() > 0) else {
            return false;
        };
        let root_tabs: Vec<DocumentId> = self.split.tabs().to_vec();
        for doc_id in root_tabs {
            if doc_id == crate::settings_view::SETTINGS_DOC_ID {
                continue;
            }
            let hosted_elsewhere = self.detached_windows.iter().any(|w| w.split.contains_doc(doc_id));
            if !hosted_elsewhere {
                if let Some(md) = self.markdown.as_mut() {
                    md.remove_doc(doc_id);
                }
                if let Some(index) = self.doc_index(doc_id) {
                    let _ = self.engine.execute(textcraft_engine::Command::CloseTab { index });
                }
            }
        }
        self.promote_detached_to_root(next_idx)
    }

    /// Starts a live Chrome/Win11-Notepad tab drag from `slot`'s tab bar.
    pub(crate) fn begin_live_tab_drag(&mut self, ctx: &egui::Context, slot: WindowSlot, doc_id: DocumentId, grab_offset_x: f32) {
        if let Some(ws) = self.workspace_for_slot_mut(slot) {
            ws.select_doc_in_pane(ws.active_pane(), doc_id);
        }
        if doc_id != crate::settings_view::SETTINGS_DOC_ID {
            self.sync_engine_to_doc(doc_id);
        }
        self.focused_window = slot;

        let tab_count = self.workspace_for_slot(slot).map_or(0, SplitWorkspace::tab_count);
        if tab_count <= 1 && doc_id != crate::settings_view::SETTINGS_DOC_ID && self.has_other_visible_windows(slot) {
            let win_origin = self.window_screen_rect(slot).map(|r| r.min);
            let grab_offset = match (desktop_cursor_in_egui_points(ctx), win_origin) {
                (Some(cursor), Some(origin)) => Vec2::new((cursor.x - origin.x).clamp(16.0, 320.0), (cursor.y - origin.y).clamp(6.0, 34.0)),
                _ => Vec2::new(8.0 + grab_offset_x.clamp(18.0, 220.0), 18.0),
            };
            if let WindowSlot::Detached(id) = slot
                && let Some(win) = self.detached_windows.iter_mut().find(|w| w.id == id)
            {
                win.dragging_live = true;
            }
            ctx.send_viewport_cmd_to(slot.viewport_id(), ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
            let past = Instant::now().checked_sub(DETACH_REATTACH_COOLDOWN).unwrap_or_else(Instant::now);
            self.live_tab_drag = Some(LiveTabDrag {
                doc_id,
                grab_offset_x: grab_offset_x.clamp(16.0, 220.0),
                grab_offset,
                capture_window: slot,
                mode: LiveTabDragMode::FloatingWindow { window: slot, detached_at: past },
            });
            return;
        }

        let clamped_grab_x = grab_offset_x.clamp(16.0, 220.0);
        let grab_offset = Vec2::new(10.0 + clamped_grab_x, 18.0);
        self.live_tab_drag = Some(LiveTabDrag {
            doc_id,
            grab_offset_x: clamped_grab_x,
            grab_offset,
            capture_window: slot,
            mode: LiveTabDragMode::InStrip { host: slot },
        });
    }

    /// Returns the active live-strip drag position for `slot` so the dragged tab glides 1:1 under
    /// the pointer while sibling tabs animate smoothly out of the way.
    #[must_use]
    pub(crate) fn active_strip_drag_for_slot(&self, ctx: &egui::Context, slot: WindowSlot) -> Option<crate::split::ActiveStripDrag> {
        let drag = self.live_tab_drag?;
        let LiveTabDragMode::InStrip { host } = drag.mode else {
            return None;
        };
        if host != slot {
            return None;
        }
        let cursor_local_x = match (desktop_cursor_in_egui_points(ctx), self.window_screen_rect(slot)) {
            (Some(cursor), Some(win_rect)) => cursor.x - win_rect.min.x,
            _ => ctx.pointer_latest_pos()?.x,
        };
        Some(crate::split::ActiveStripDrag { doc_id: drag.doc_id, desired_local_x: cursor_local_x - drag.grab_offset_x })
    }

    /// Runs one frame of the Chrome/Win11-Notepad seamless tab drag state machine.
    pub(crate) fn step_live_tab_drag(&mut self, ctx: &egui::Context) {
        let Some(drag) = self.live_tab_drag else {
            return;
        };
        let still_down = self.is_capture_pointer_down(drag.capture_window);
        if !still_down {
            self.finish_live_tab_drag(ctx, drag);
            return;
        }
        let Some(cursor) = desktop_cursor_in_egui_points(ctx) else {
            ctx.request_repaint();
            return;
        };
        match drag.mode {
            LiveTabDragMode::InStrip { host } => self.step_drag_in_strip(ctx, drag, host, cursor),
            LiveTabDragMode::FloatingWindow { window, detached_at } => self.step_drag_floating_window(ctx, drag, window, detached_at, cursor),
        }
        ctx.request_repaint();
        if let Some(active) = self.live_tab_drag {
            ctx.request_repaint_of(active.capture_window.viewport_id());
            if let LiveTabDragMode::FloatingWindow { window, .. } = active.mode {
                ctx.request_repaint_of(window.viewport_id());
            } else if let LiveTabDragMode::InStrip { host } = active.mode {
                ctx.request_repaint_of(host.viewport_id());
            }
        }
    }

    fn is_capture_pointer_down(&self, capture: WindowSlot) -> bool {
        let primary = match capture {
            WindowSlot::Root => self.root_primary_down,
            WindowSlot::Detached(id) => self.detached_windows.iter().find(|w| w.id == id).is_some_and(|w| w.last_primary_down),
        };
        primary || self.root_primary_down || self.detached_windows.iter().any(|w| w.last_primary_down)
    }

    fn window_screen_rect(&self, slot: WindowSlot) -> Option<Rect> {
        match slot {
            WindowSlot::Root => self.root_screen_rect,
            WindowSlot::Detached(id) => self.detached_windows.iter().find(|w| w.id == id).and_then(|w| w.last_screen_rect),
        }
    }

    fn window_tab_bar_rect(&self, slot: WindowSlot) -> Option<Rect> {
        match slot {
            WindowSlot::Root => (!self.root_parked_capture).then_some(self.root_tab_bar_screen_rect).flatten(),
            WindowSlot::Detached(id) => {
                self.detached_windows.iter().find(|w| w.id == id && !w.hidden_capture_holder).and_then(|w| w.last_tab_bar_screen_rect)
            }
        }
    }

    fn window_tab_rects(&self, slot: WindowSlot) -> Vec<(DocumentId, Rect)> {
        match slot {
            WindowSlot::Root => self.root_tab_screen_rects.clone(),
            WindowSlot::Detached(id) => self.detached_windows.iter().find(|w| w.id == id).map_or_else(Vec::new, |w| w.last_tab_screen_rects.clone()),
        }
    }

    fn visible_tab_bar_candidates(&self) -> Vec<(WindowSlot, Rect)> {
        let mut out = Vec::with_capacity(1 + self.detached_windows.len());
        if !self.root_parked_capture
            && let Some(rect) = self.root_tab_bar_screen_rect
        {
            out.push((WindowSlot::Root, rect));
        }
        for win in &self.detached_windows {
            if !win.hidden_capture_holder
                && win.split.tab_count() > 0
                && let Some(rect) = win.last_tab_bar_screen_rect
            {
                out.push((WindowSlot::Detached(win.id), rect));
            }
        }
        out
    }

    fn step_drag_in_strip(&mut self, ctx: &egui::Context, drag: LiveTabDrag, host: WindowSlot, cursor: Pos2) {
        let Some(bar_rect) = self.window_tab_bar_rect(host) else {
            return;
        };
        if is_cursor_outside_strip_band(cursor, bar_rect) {
            self.detach_from_strip(ctx, drag, host, cursor);
            return;
        }
        let tab_rects = self.window_tab_rects(host);
        let dragged_w = tab_rects.iter().find(|&&(id, _)| id == drag.doc_id).map_or(128.0, |(_, r)| r.width());
        let dragged_center_x = cursor.x - drag.grab_offset_x + dragged_w * 0.5;
        let insert_before = compute_tab_insertion_before(dragged_center_x, &tab_rects, drag.doc_id);
        if let Some(ws) = self.workspace_for_slot_mut(host) {
            ws.insert_tab_before(drag.doc_id, insert_before, true);
        }
    }

    fn detach_from_strip(&mut self, ctx: &egui::Context, drag: LiveTabDrag, host: WindowSlot, cursor: Pos2) {
        if drag.doc_id == crate::settings_view::SETTINGS_DOC_ID {
            return;
        }
        let target_pos = Pos2::new(cursor.x - drag.grab_offset.x, cursor.y - drag.grab_offset.y);
        let host_count = self.workspace_for_slot(host).map_or(0, SplitWorkspace::tab_count);
        if host_count <= 1 {
            if !self.has_other_visible_windows(host) {
                return;
            }
            if let WindowSlot::Detached(id) = host
                && let Some(win) = self.detached_windows.iter_mut().find(|w| w.id == id)
            {
                win.dragging_live = true;
            }
            ctx.send_viewport_cmd_to(host.viewport_id(), ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
            ctx.send_viewport_cmd_to(host.viewport_id(), ViewportCommand::OuterPosition(target_pos));
            self.live_tab_drag = Some(LiveTabDrag { mode: LiveTabDragMode::FloatingWindow { window: host, detached_at: Instant::now() }, ..drag });
            return;
        }

        // Reuse an existing off-screen capture-holder window if the user pulled the tab right back out
        // during the same drag gesture, avoiding any extra OS window allocation.
        if let WindowSlot::Detached(cap_id) = drag.capture_window
            && self.detached_windows.iter().any(|w| w.id == cap_id && w.hidden_capture_holder)
        {
            let cap_slot = WindowSlot::Detached(cap_id);
            if self.transfer_tab_between_windows(host, cap_slot, drag.doc_id, None) {
                if let Some(win) = self.detached_windows.iter_mut().find(|w| w.id == cap_id) {
                    win.hidden_capture_holder = false;
                    win.dragging_live = true;
                    let restore_size = win.last_screen_rect.map_or(win.initial_size, |r| r.size());
                    win.last_screen_rect = Some(Rect::from_min_size(target_pos, restore_size));
                    ctx.send_viewport_cmd_to(win.viewport_id, ViewportCommand::OuterPosition(target_pos));
                    ctx.send_viewport_cmd_to(win.viewport_id, ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                }
                self.live_tab_drag =
                    Some(LiveTabDrag { mode: LiveTabDragMode::FloatingWindow { window: cap_slot, detached_at: Instant::now() }, ..drag });
            }
            return;
        }

        let source_maximized = match host {
            WindowSlot::Root => ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
            WindowSlot::Detached(id) => self.detached_windows.iter().find(|w| w.id == id).is_some_and(|w| w.maximized),
        };
        let size = detached_window_size_from_source(self.window_screen_rect(host), source_maximized);
        if let Some(new_id) = self.spawn_detached_window(host, drag.doc_id, target_pos, size, true) {
            let new_slot = WindowSlot::Detached(new_id);
            self.live_tab_drag =
                Some(LiveTabDrag { mode: LiveTabDragMode::FloatingWindow { window: new_slot, detached_at: Instant::now() }, ..drag });
        }
    }

    fn step_drag_floating_window(&mut self, ctx: &egui::Context, drag: LiveTabDrag, window: WindowSlot, detached_at: Instant, cursor: Pos2) {
        let target_pos = Pos2::new(cursor.x - drag.grab_offset.x, cursor.y - drag.grab_offset.y);
        ctx.send_viewport_cmd_to(window.viewport_id(), ViewportCommand::OuterPosition(target_pos));
        ctx.send_viewport_cmd_to(window.viewport_id(), ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        if let WindowSlot::Detached(id) = window
            && let Some(win) = self.detached_windows.iter_mut().find(|w| w.id == id)
        {
            let size = win.last_screen_rect.map_or(win.initial_size, |r| r.size());
            win.last_screen_rect = Some(Rect::from_min_size(target_pos, size));
        }

        if detached_at.elapsed() < DETACH_REATTACH_COOLDOWN {
            return;
        }
        let candidates = self.visible_tab_bar_candidates();
        let Some(target_slot) = find_merge_target_window(cursor, &candidates, window) else {
            return;
        };

        let target_tab_rects = self.window_tab_rects(target_slot);
        let insert_before = compute_tab_insertion_before(cursor.x, &target_tab_rects, drag.doc_id);
        if !self.transfer_tab_between_windows(window, target_slot, drag.doc_id, insert_before) {
            return;
        }
        if let Some(target_rect) = self.window_screen_rect(target_slot) {
            let local_x = cursor.x - target_rect.min.x - drag.grab_offset_x;
            if let Some(dst) = self.workspace_for_slot_mut(target_slot) {
                dst.seed_tab_local_x(drag.doc_id, local_x);
            }
        }

        // Handle the now-empty floating window without breaking Win32 mouse capture or thrashing its swapchain.
        if window == drag.capture_window {
            match window {
                WindowSlot::Root => {
                    self.root_parked_capture = true;
                    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
                    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::OuterPosition(PARKED_CAPTURE_POS));
                }
                WindowSlot::Detached(id) => {
                    if let Some(win) = self.detached_windows.iter_mut().find(|w| w.id == id) {
                        win.hidden_capture_holder = true;
                        win.dragging_live = false;
                        ctx.send_viewport_cmd_to(win.viewport_id, ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
                        ctx.send_viewport_cmd_to(win.viewport_id, ViewportCommand::OuterPosition(PARKED_CAPTURE_POS));
                    }
                }
            }
        } else if let WindowSlot::Detached(id) = window {
            self.detached_windows.retain(|w| w.id != id);
        }

        self.live_tab_drag = Some(LiveTabDrag { mode: LiveTabDragMode::InStrip { host: target_slot }, ..drag });
    }

    fn finish_live_tab_drag(&mut self, ctx: &egui::Context, drag: LiveTabDrag) {
        self.live_tab_drag = None;
        let final_slot = match drag.mode {
            LiveTabDragMode::InStrip { host } => host,
            LiveTabDragMode::FloatingWindow { window, .. } => window,
        };

        for win in &mut self.detached_windows {
            if win.dragging_live {
                win.dragging_live = false;
                ctx.send_viewport_cmd_to(win.viewport_id, ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
            }
        }
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::WindowLevel(egui::WindowLevel::Normal));

        // Drop any capture-holder detached windows that emptied during live merge.
        self.detached_windows.retain(|w| !w.hidden_capture_holder && w.split.tab_count() > 0);

        if self.root_parked_capture {
            self.root_parked_capture = false;
            let promote_idx = self
                .detached_windows
                .iter()
                .position(|w| w.split.contains_doc(drag.doc_id))
                .or_else(|| (!self.detached_windows.is_empty()).then_some(0));
            if let Some(idx) = promote_idx {
                let _ = self.promote_detached_to_root(idx);
            }
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
            return;
        }

        self.focused_window = final_slot;
        match final_slot {
            WindowSlot::Root => ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus),
            WindowSlot::Detached(id) => {
                if let Some(win) = self.detached_windows.iter_mut().find(|w| w.id == id) {
                    win.pending_focus = true;
                }
                ctx.send_viewport_cmd_to(final_slot.viewport_id(), ViewportCommand::Focus);
            }
        }
    }
}

impl DetachedWindow {
    fn tab_count_or_zero(&self) -> usize {
        self.split.tab_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_insertion_index_maps_cursor_x_to_exact_slot() {
        let d1 = DocumentId(1);
        let d2 = DocumentId(2);
        let d3 = DocumentId(3);
        let rects = vec![
            (d1, Rect::from_min_size(Pos2::new(100.0, 0.0), Vec2::new(120.0, 30.0))), // center 160
            (d2, Rect::from_min_size(Pos2::new(224.0, 0.0), Vec2::new(120.0, 30.0))), // center 284
            (d3, Rect::from_min_size(Pos2::new(348.0, 0.0), Vec2::new(120.0, 30.0))), // center 408
        ];
        assert_eq!(compute_tab_insertion_before(120.0, &rects, DocumentId(99)), Some(d1));
        assert_eq!(compute_tab_insertion_before(200.0, &rects, DocumentId(99)), Some(d2));
        assert_eq!(compute_tab_insertion_before(310.0, &rects, DocumentId(99)), Some(d3));
        assert_eq!(compute_tab_insertion_before(450.0, &rects, DocumentId(99)), None);
        // Excluded tab is skipped seamlessly.
        assert_eq!(compute_tab_insertion_before(200.0, &rects, d2), Some(d3));
    }

    #[test]
    fn merge_target_window_matches_expanded_tab_bar_excluding_self() {
        let root_bar = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(600.0, 36.0));
        let det_bar = Rect::from_min_size(Pos2::new(800.0, 120.0), Vec2::new(500.0, 36.0));
        let candidates = vec![(WindowSlot::Root, root_bar), (WindowSlot::Detached(1), det_bar)];

        assert_eq!(find_merge_target_window(Pos2::new(250.0, 68.0), &candidates, WindowSlot::Detached(1)), Some(WindowSlot::Root));
        assert_eq!(find_merge_target_window(Pos2::new(250.0, 68.0), &candidates, WindowSlot::Root), None);
        assert_eq!(find_merge_target_window(Pos2::new(250.0, 300.0), &candidates, WindowSlot::Detached(1)), None);
        assert_eq!(find_merge_target_window(Pos2::new(900.0, 140.0), &candidates, WindowSlot::Root), Some(WindowSlot::Detached(1)));
    }

    #[test]
    fn strip_detach_band_distinguishes_horizontal_reorder_from_vertical_tear_off() {
        let bar = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(500.0, 36.0));
        assert!(!is_cursor_outside_strip_band(Pos2::new(250.0, 118.0), bar));
        assert!(!is_cursor_outside_strip_band(Pos2::new(250.0, 156.0), bar));
        assert!(is_cursor_outside_strip_band(Pos2::new(250.0, 170.0), bar));
        assert!(is_cursor_outside_strip_band(Pos2::new(250.0, 72.0), bar));
    }

    #[test]
    fn in_process_detach_reattach_and_root_promotion_preserve_tabs_and_markdown_mode() {
        let mut app = crate::TextCraftApp::open_with_options(crate::LaunchOptions {
            initial_files: Vec::new(),
            no_session: true,
            new_window: true,
            managed_by: None,
        });
        app.run_command(textcraft_engine::Command::NewTab);
        app.run_command(textcraft_engine::Command::NewTab);
        assert_eq!(app.split.tab_count(), 3);
        let d1 = app.split.tabs()[0];
        let d2 = app.split.tabs()[1];
        let d3 = app.split.tabs()[2];

        // Put d2 into Live Markdown mode on Root, then tear it off into a live detached window.
        app.ensure_markdown_workbench().set_mode_for_pane(WindowSlot::Root.pane_id().0, d2, crate::markdown::MarkdownViewMode::Live);
        let det_id = app.spawn_detached_window(WindowSlot::Root, d2, Pos2::new(320.0, 180.0), Vec2::new(980.0, 680.0), false);
        assert_eq!(det_id, Some(1));
        assert_eq!(app.split.tabs(), &[d1, d3]);
        assert_eq!(app.detached_windows.len(), 1);
        assert_eq!(app.detached_windows[0].split.tabs(), &[d2]);
        assert_eq!(
            app.markdown.as_deref().map(|m| m.mode_for_pane(WindowSlot::Detached(1).pane_id().0, d2)),
            Some(crate::markdown::MarkdownViewMode::Live)
        );

        // Creating a new tab in Root must NOT pull d2 back from Detached(1).
        app.focused_window = WindowSlot::Root;
        app.run_command(textcraft_engine::Command::NewTab);
        assert_eq!(app.split.tab_count(), 3);
        assert_eq!(app.detached_windows[0].split.tabs(), &[d2]);

        // Re-attach d2 live into Root right before d3!
        assert!(app.transfer_tab_between_windows(WindowSlot::Detached(1), WindowSlot::Root, d2, Some(d3)));
        assert_eq!(app.split.tabs()[0], d1);
        assert_eq!(app.split.tabs()[1], d2);
        assert_eq!(app.split.tabs()[2], d3);

        // Detach d2 again, then close Root — Detached(2) promotes cleanly into Root!
        app.detached_windows.clear();
        let det2 = app.spawn_detached_window(WindowSlot::Root, d2, Pos2::new(400.0, 200.0), Vec2::new(900.0, 620.0), false);
        assert!(det2.is_some());
        assert!(app.close_root_and_promote_detached());
        assert!(app.detached_windows.is_empty());
        assert_eq!(app.split.tabs(), &[d2]);
        assert_eq!(app.split.active_pane(), WindowSlot::Root.pane_id());
        assert!(app.pending_root_geometry.is_some());
    }

    #[test]
    fn viewport_builder_never_triggers_window_recreation_after_drag_release() {
        let mut win = DetachedWindow::new(1, DocumentId(2), Pos2::new(220.0, 140.0), Vec2::new(960.0, 640.0), true);
        let mut live_builder = win.viewport_builder(String::from("Untitled 2 — TextCraft"), None);

        // First rendered pass marks the viewport as opened; later drag release drops AlwaysOnTop.
        win.opened = true;
        let during_drag = win.viewport_builder(String::from("Untitled 2 — TextCraft"), None);
        let (_, recreate_mid) = live_builder.patch(during_drag);
        assert!(!recreate_mid, "opening a detached viewport must never trigger window recreation");

        win.dragging_live = false;
        let after_drop = win.viewport_builder(String::from("• Untitled 2 — TextCraft"), None);
        let (cmds, recreate_drop) = live_builder.patch(after_drop);
        assert!(!recreate_drop, "releasing a live tab drag must never recreate the wgpu window");
        assert!(cmds.iter().any(|c| matches!(c, ViewportCommand::WindowLevel(egui::WindowLevel::Normal))));
    }
}
