//! Single-pane Win11-Notepad-style Top Tab Strip and unified Editor / Markdown / Settings viewport.
//!
//! Renders the window's single tab strip directly in the top TitleBar (with the pure-white Active
//! Tab fusing seamlessly into the pure-white Menu Bar below) and hosts the active document canvas
//! cleanly at full width with zero multi-pane splits or sidebars.

use std::collections::{HashMap, HashSet};

use craft_behavior::{Cursor, CursorIcon, CursorPriority};
use egui::{Align2, Color32, FontId, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2};
use textcraft_engine::{Document, DocumentId};
use textcraft_search::MatchSpan;

use crate::context_menus::{TabBarContextAction, TabContextAction, TabContextInfo, show_tab_bar_context_menu, show_tab_context_menu};
use crate::dropdown::{DropdownConfig, DropdownEntry, PopupPlacement, RowHighlight, is_dropdown_open, show_dropdown_popup, toggle_dropdown};
use crate::editor_view::{EditorAction, EditorConfig, EditorFrame, EditorViewState, show_editor_view};
use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::markdown::{MarkdownViewMode, MarkdownWorkbench, MarkdownWorkbenchEvent, SplitPreviewSpec};
use crate::palette::{EditorPalette, blend_rgb};
use crate::settings_view::{SETTINGS_DOC_ID, SettingsAction, SettingsSnapshot, show_settings_view};
use crate::storage::MarkdownStylePreset;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed, show_codex_tooltip_rect};
use crate::ui_kit::{UiRadius, paint_down_chevron, paint_smooth_rounded_rect};

/// Stable identifier for a window's document viewport (`PaneId(1)` = Root, `PaneId(100 + id)` = Detached).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneId(pub u64);

const MAIN_PANE_ID: PaneId = PaneId(1);
const ACTIVE_PRIMARY_TAB_BRIDGE_KEY: &str = "textcraft_active_primary_tab_bridge";

/// Exact screen span of the top TitleBar's active tab that fuses seamlessly into the Menu Bar below.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TopActiveTabBridge {
    /// Left X coordinate of the active tab.
    pub x0: f32,
    /// Right X coordinate of the active tab.
    pub x1: f32,
    /// Bottom Y coordinate of the active tab's allocated rect (bridges any DPI/TitleBar gap).
    pub tab_bottom_y: f32,
}

/// Returns the active tab bridge rendered inside the current viewport's top TitleBar so the seam
/// between the Tab Bar and pure-white Menu Bar fuses cleanly with zero horizontal line.
#[must_use]
pub(crate) fn active_primary_tab_bridge(ctx: &egui::Context) -> Option<TopActiveTabBridge> {
    ctx.data(|d| d.get_temp::<TopActiveTabBridge>(egui::Id::NULL.with((ACTIVE_PRIMARY_TAB_BRIDGE_KEY, ctx.viewport_id()))))
}

/// Ordered open tab list and single editor viewport state.
pub struct PaneState {
    /// Ordered open tabs owned by the window.
    pub tabs: Vec<DocumentId>,
    /// Currently displayed document.
    pub active_doc: DocumentId,
    /// Virtual-scroll & syntax cache state for the active viewport.
    pub editor: EditorViewState,
    /// Last tab right-clicked inside the tab bar.
    pub tab_context_target: Option<DocumentId>,
    /// Per-tab animated horizontal offset relative to the scroll content's left edge.
    pub animated_tab_x: HashMap<DocumentId, f32>,
    /// Smooth animated horizontal offset for the trailing `+` New Tab button.
    pub animated_plus_x: Option<f32>,
    /// Last rendered scroll-content left X in local viewport coordinates (for seeding newly merged tabs).
    pub last_strip_origin_x: f32,
}

impl PaneState {
    fn new(tabs: Vec<DocumentId>, active_doc: DocumentId) -> Self {
        let mut tabs = tabs;
        if !tabs.contains(&active_doc) {
            tabs.push(active_doc);
        }
        Self {
            tabs,
            active_doc,
            editor: EditorViewState::default(),
            tab_context_target: None,
            animated_tab_x: HashMap::new(),
            animated_plus_x: None,
            last_strip_origin_x: 0.0,
        }
    }

    fn ensure_tab(&mut self, doc_id: DocumentId, activate: bool) {
        if !self.tabs.contains(&doc_id) {
            self.tabs.push(doc_id);
        }
        if activate {
            self.active_doc = doc_id;
        }
    }

    fn remove_tab(&mut self, doc_id: DocumentId) -> bool {
        let Some(pos) = self.tabs.iter().position(|&id| id == doc_id) else {
            return false;
        };
        let _ = self.tabs.remove(pos);
        if self.active_doc == doc_id
            && let Some(&replacement) = self.tabs.get(pos).or_else(|| self.tabs.last())
        {
            self.active_doc = replacement;
        }
        true
    }

    fn insert_or_reorder(&mut self, doc_id: DocumentId, before: Option<DocumentId>, activate: bool) {
        if let Some(from) = self.tabs.iter().position(|&id| id == doc_id) {
            let _ = self.tabs.remove(from);
        }
        let insert_at = before.and_then(|b| self.tabs.iter().position(|&id| id == b)).unwrap_or(self.tabs.len());
        self.tabs.insert(insert_at, doc_id);
        if activate {
            self.active_doc = doc_id;
        }
    }
}

/// Manages one window's tab strip, pinned tabs, and editor viewport state.
pub struct SplitWorkspace {
    pane_id: PaneId,
    pane: PaneState,
    pinned_tabs: HashSet<DocumentId>,
}

impl SplitWorkspace {
    /// Creates the primary window workspace populated with `initial_tabs` and `active_doc`.
    #[must_use]
    pub fn new(initial_tabs: Vec<DocumentId>, active_doc: DocumentId) -> Self {
        Self::new_for_pane(MAIN_PANE_ID, initial_tabs, active_doc)
    }

    /// Creates a window workspace bound to an explicit [`PaneId`] (for detached OS viewports).
    #[must_use]
    pub fn new_for_pane(pane_id: PaneId, initial_tabs: Vec<DocumentId>, active_doc: DocumentId) -> Self {
        Self { pane_id, pane: PaneState::new(initial_tabs, active_doc), pinned_tabs: HashSet::new() }
    }

    /// Returns the ordered slice of open tabs hosted in this window.
    #[must_use]
    pub fn tabs(&self) -> &[DocumentId] {
        &self.pane.tabs
    }

    /// Returns the number of tabs currently hosted in this window.
    #[must_use]
    pub fn tab_count(&self) -> usize {
        self.pane.tabs.len()
    }

    /// Returns `true` when this window currently hosts `doc_id`.
    #[must_use]
    pub fn contains_doc(&self, doc_id: DocumentId) -> bool {
        self.pane.tabs.contains(&doc_id)
    }

    /// Inserts or moves `doc_id` before `before` (`None` = append) and optionally activates it.
    pub fn insert_tab_before(&mut self, doc_id: DocumentId, before: Option<DocumentId>, activate: bool) {
        self.pane.insert_or_reorder(doc_id, before, activate);
        self.normalize_pinned_order();
    }

    /// Seeds `doc_id`'s visual animation left X from a local viewport X coordinate (used when a
    /// floating detached window snaps into this tab bar so sibling tabs smoothly part open).
    pub fn seed_tab_local_x(&mut self, doc_id: DocumentId, local_x: f32) {
        let rel_x = (local_x - self.pane.last_strip_origin_x).max(0.0);
        self.pane.animated_tab_x.insert(doc_id, rel_x);
    }

    /// Removes `doc_id` from this window's tab strip (leaving the underlying engine document alive).
    pub fn remove_tab_only(&mut self, doc_id: DocumentId) -> bool {
        self.pinned_tabs.remove(&doc_id);
        self.pane.remove_tab(doc_id)
    }

    /// Removes any tabs not present in `valid_ids` (keeping `SETTINGS_DOC_ID`) without pulling in tabs
    /// owned by other windows.
    pub fn retain_valid_documents(&mut self, valid_ids: &[DocumentId]) {
        self.pinned_tabs.retain(|id| *id == SETTINGS_DOC_ID || valid_ids.contains(id));
        self.pane.tabs.retain(|id| *id == SETTINGS_DOC_ID || valid_ids.contains(id));
        if !self.pane.tabs.contains(&self.pane.active_doc)
            && let Some(&first) = self.pane.tabs.first()
        {
            self.pane.active_doc = first;
        }
    }

    /// Reassigns this workspace's [`PaneId`] (used when promoting a detached window into Root).
    pub const fn set_pane_id(&mut self, pane_id: PaneId) {
        self.pane_id = pane_id;
    }

    /// Returns `true` when `doc_id` is pinned to the leading edge of the tab strip.
    #[must_use]
    pub fn is_pinned(&self, doc_id: DocumentId) -> bool {
        self.pinned_tabs.contains(&doc_id)
    }

    /// Sets whether `doc_id` is pinned and keeps pinned tabs cleanly grouped on the left.
    pub fn set_pinned(&mut self, doc_id: DocumentId, pinned: bool) {
        if pinned {
            self.pinned_tabs.insert(doc_id);
        } else {
            self.pinned_tabs.remove(&doc_id);
        }
        self.normalize_pinned_order();
    }

    /// Toggles the pinned state of `doc_id` and returns its new pinned state.
    pub fn toggle_pin(&mut self, doc_id: DocumentId) -> bool {
        let next = !self.pinned_tabs.contains(&doc_id);
        self.set_pinned(doc_id, next);
        next
    }

    fn normalize_pinned_order(&mut self) {
        let mut pinned = Vec::new();
        let mut regular = Vec::new();
        for &id in &self.pane.tabs {
            if self.pinned_tabs.contains(&id) {
                pinned.push(id);
            } else {
                regular.push(id);
            }
        }
        pinned.extend(regular);
        self.pane.tabs = pinned;
    }

    /// Always `1` in single-pane minimal mode.
    #[must_use]
    pub const fn pane_count(&self) -> usize {
        1
    }

    /// Returns this window's viewport pane ID.
    #[must_use]
    pub const fn active_pane(&self) -> PaneId {
        self.pane_id
    }

    /// Returns the [`DocumentId`] currently active in the viewport.
    #[must_use]
    pub const fn active_doc_id(&self) -> Option<DocumentId> {
        Some(self.pane.active_doc)
    }

    /// Read-only access to the active [`EditorViewState`].
    #[must_use]
    pub const fn active_editor(&self) -> Option<&EditorViewState> {
        Some(&self.pane.editor)
    }

    /// Mutable access to the active [`EditorViewState`].
    pub const fn active_editor_mut(&mut self) -> Option<&mut EditorViewState> {
        Some(&mut self.pane.editor)
    }

    /// Ensures `doc_id` is present in the tab strip and optionally activates it.
    pub fn open_doc_in_active_pane(&mut self, doc_id: DocumentId, activate: bool) {
        self.pane.ensure_tab(doc_id, activate);
    }

    /// Activates `doc_id`, adding it to the tab strip if needed.
    pub fn select_doc_in_pane(&mut self, _pane: PaneId, doc_id: DocumentId) {
        self.pane.ensure_tab(doc_id, true);
    }

    /// Closes `doc_id`. Returns `true` when the engine should close the underlying document
    /// (`false` for the virtual Settings tab).
    pub fn close_tab_in_pane(&mut self, _pane: PaneId, doc_id: DocumentId) -> bool {
        if doc_id == SETTINGS_DOC_ID {
            let _ = self.pane.remove_tab(doc_id);
            return false;
        }
        true
    }

    /// Replaces the tab list with `all_docs` and focuses `keep_active`.
    pub fn reset_single(&mut self, all_docs: &[DocumentId], keep_active: DocumentId) {
        self.pane.tabs = all_docs.to_vec();
        self.pane.ensure_tab(keep_active, true);
    }

    /// Reconciles the tab list against the engine's authoritative open `valid_ids`.
    pub fn reconcile_documents(&mut self, valid_ids: &[DocumentId], fallback: DocumentId) {
        self.pinned_tabs.retain(|id| *id == SETTINGS_DOC_ID || valid_ids.contains(id));
        self.pane.tabs.retain(|id| *id == SETTINGS_DOC_ID || valid_ids.contains(id));
        if !self.pane.tabs.contains(&self.pane.active_doc) {
            if let Some(&first) = self.pane.tabs.first() {
                self.pane.active_doc = first;
            } else {
                self.pane.ensure_tab(fallback, true);
            }
        }
        for &doc_id in valid_ids {
            if !self.pane.tabs.contains(&doc_id) {
                self.pane.ensure_tab(doc_id, false);
            }
        }
        if self.pane.tabs.is_empty() {
            self.pane.ensure_tab(fallback, true);
        }
    }
}

/// Events emitted by the Top Tab Bar and document viewport back to the application shell.
pub enum SplitUiEvent {
    /// User selected a tab in the tab bar.
    SelectTab { pane: PaneId, doc_id: DocumentId },
    /// User requested closing a tab.
    CloseTab { pane: PaneId, doc_id: DocumentId },
    /// User toggled the pinned state of a tab directly from its pin icon.
    TogglePinTab(DocumentId),
    /// User began dragging a tab pill — enters the seamless Chrome-style live tab drag state machine.
    BeginLiveTabDrag { pane: PaneId, doc_id: DocumentId, grab_offset_x: f32 },
    /// User clicked `+` or double-clicked empty space in the tab bar.
    NewTabInPane(PaneId),
    /// User triggered a right-click action on a tab.
    TabContext { pane: PaneId, action: TabContextAction },
    /// User triggered a right-click action on empty tab-bar space.
    TabBarContext { pane: PaneId, action: TabBarContextAction },
    /// Editor mutation emitted from the canvas.
    Editor { pane: PaneId, doc_id: DocumentId, action: EditorAction },
    /// Setting mutation emitted from an open Settings tab.
    Settings(SettingsAction),
    /// Markdown Live WYSIWYG or Split Preview event.
    Markdown { pane: PaneId, doc_id: DocumentId, event: MarkdownWorkbenchEvent },
    /// User dragged or reset the Markdown Split Preview divider ratio (`0.22..=0.78`).
    MdSplitRatioChanged(f32),
}

/// Optional mutable host enabling Markdown Live WYSIWYG and side-by-side Split Preview views.
pub struct SplitMarkdownHost<'a> {
    /// Lazily-allocated Markdown workbench.
    pub workbench: &'a mut MarkdownWorkbench,
    /// Active Markdown rendering style preset (`Antigravity`, `GitHub`, `MinimalProse`).
    pub style: MarkdownStylePreset,
    /// Markdown Split Preview left-pane ratio (`0.22..=0.78`).
    pub md_split_ratio: &'a mut f32,
}

/// Rendering inputs shared across the tab strip and viewport in one frame.
pub struct SplitRenderContext<'a> {
    /// All open documents in the engine.
    pub documents: &'a [Document],
    /// Resolved semantic palette for the active frame.
    pub palette: &'a EditorPalette,
    /// Shared editor display configuration.
    pub config: EditorConfig,
    /// Search matches for the active document.
    pub search_matches: &'a [MatchSpan],
    /// Currently focused match index inside `search_matches`.
    pub active_match: Option<usize>,
    /// Active engine document ID (search matches apply to this document).
    pub search_doc_id: Option<DocumentId>,
    /// Optional active non-destructive live line filter `(doc_id, visible_line_indices)`.
    pub live_filter: Option<(DocumentId, &'a [usize])>,
    /// Whether Rainbow CSV/TSV column highlighting is enabled globally (auto-applies to `.csv`/`.tsv`).
    pub rainbow_csv_enabled: bool,
    /// Live settings snapshot for rendering any open Settings tab (`None` when no Settings tab is open).
    pub settings: Option<SettingsSnapshot>,
    /// Optional live line-level Git diff for the active document (`v2.0`).
    pub git_diff: Option<&'a textcraft_engine::git::GitFileDiff>,
    /// Optional per-line Git blame annotations for the active document (`v2.0`).
    pub git_blame: &'a [Option<textcraft_engine::git::GitLineBlame>],
}

struct GroupTabEntry {
    id: DocumentId,
    title: String,
    modified: bool,
    read_only: bool,
    pinned: bool,
    tooltip: Option<String>,
    shortcut: Option<&'static str>,
}

/// Live horizontal pointer drag state inside a window's Top Tab Bar so the dragged tab glides 1:1
/// under the cursor while sibling tabs smoothly slide out of the way.
#[derive(Clone, Copy, Debug)]
pub struct ActiveStripDrag {
    /// Tab currently being dragged inside this window's tab bar.
    pub doc_id: DocumentId,
    /// Desired local left X (in this viewport's coordinates) of the dragged tab.
    pub desired_local_x: f32,
}

/// Snappy frame-rate-independent exponential smoothing (`~125ms` settle, identical across 60–240 Hz).
const TAB_SLIDE_SPEED: f32 = 24.0;
const TAB_SLIDE_SNAP_EPS: f32 = 0.35;

/// Advances an animated horizontal tab position `current` toward `target` over frame delta `dt`.
/// Returns `(next_x, still_animating)` so idle CPU/GPU usage drops cleanly to 0 FPS once settled.
#[must_use]
pub(crate) fn step_tab_slide_x(current: f32, target: f32, dt: f32) -> (f32, bool) {
    let diff = target - current;
    if diff.abs() <= TAB_SLIDE_SNAP_EPS {
        return (target, false);
    }
    let alpha = 1.0 - (-TAB_SLIDE_SPEED * dt.clamp(1.0 / 240.0, 0.05)).exp();
    let next = current + diff * alpha;
    if (target - next).abs() <= TAB_SLIDE_SNAP_EPS { (target, false) } else { (next, true) }
}

struct TabSlotLayout {
    slot_x: Vec<f32>,
    sep_x: Option<f32>,
    pinned_end_x: f32,
    unpinned_start_x: f32,
    tabs_end_x: f32,
    plus_target_x: f32,
    total_width: f32,
}

fn compute_tab_slot_layout(widths: &[f32], pinned_count: usize) -> TabSlotLayout {
    let tab_gap = 2.0_f32;
    let sep_w = 7.0_f32;
    let mut x = 0.0_f32;
    let mut slot_x = Vec::with_capacity(widths.len());
    let mut sep_x = None;
    let mut pinned_end_x = 0.0_f32;
    let mut unpinned_start_x = 0.0_f32;

    for (idx, &w) in widths.iter().enumerate() {
        if idx == pinned_count && pinned_count > 0 {
            pinned_end_x = (x - tab_gap).max(0.0);
            sep_x = Some(x + sep_w * 0.5);
            x += sep_w + tab_gap;
            unpinned_start_x = x;
        }
        slot_x.push(x);
        x += w + tab_gap;
    }
    let tabs_end_x = (x - tab_gap).max(0.0);
    if pinned_count == widths.len() {
        pinned_end_x = tabs_end_x;
        unpinned_start_x = tabs_end_x;
    }
    let plus_target_x = tabs_end_x + 6.0;
    let total_width = (plus_target_x + 30.0).max(40.0);
    TabSlotLayout { slot_x, sep_x, pinned_end_x, unpinned_start_x, tabs_end_x, plus_target_x, total_width }
}

struct TabAnimParams {
    content_origin_x: f32,
    max_track_width: f32,
    active_drag: Option<ActiveStripDrag>,
    dt: f32,
}

fn update_animated_tab_positions(
    pane: &mut PaneState,
    entries: &[GroupTabEntry],
    widths: &[f32],
    layout: &TabSlotLayout,
    params: TabAnimParams,
) -> (Vec<f32>, f32, bool) {
    let cold_start = pane.animated_tab_x.is_empty();
    let valid_set: HashSet<DocumentId> = entries.iter().map(|e| e.id).collect();
    pane.animated_tab_x.retain(|id, _| valid_set.contains(id));

    let mut visual_x = Vec::with_capacity(entries.len());
    let mut animating = false;
    for (idx, entry) in entries.iter().enumerate() {
        let target_x = layout.slot_x[idx];
        let w = widths.get(idx).copied().unwrap_or(128.0);
        if let Some(drag) = params.active_drag
            && drag.doc_id == entry.id
        {
            // Allow gliding freely across empty titlebar space on the right (Chrome/Win11 Notepad feel);
            // releasing the mouse button springs the tab smoothly back into its resting slot.
            let max_free_right = (params.max_track_width - w).max(layout.tabs_end_x - w);
            let (min_x, max_x) = if entry.pinned {
                let pinned_max = if layout.pinned_end_x >= layout.tabs_end_x { max_free_right } else { (layout.pinned_end_x - w).max(0.0) };
                (0.0, pinned_max)
            } else {
                (layout.unpinned_start_x, max_free_right.max(layout.unpinned_start_x))
            };
            let rel_x = (drag.desired_local_x - params.content_origin_x).clamp(min_x, max_x);
            pane.animated_tab_x.insert(entry.id, rel_x);
            visual_x.push(rel_x);
            animating = true;
            continue;
        }
        let next_x = if let Some(&prev_x) = pane.animated_tab_x.get(&entry.id) {
            let (nx, moved) = step_tab_slide_x(prev_x, target_x, params.dt);
            animating |= moved;
            nx
        } else if cold_start || entries.len() <= 1 {
            target_x
        } else {
            // Soft slide-in entrance for newly created tabs.
            let start_x = (target_x - 16.0).max(0.0);
            let (nx, moved) = step_tab_slide_x(start_x, target_x, params.dt);
            animating |= moved;
            nx
        };
        pane.animated_tab_x.insert(entry.id, next_x);
        visual_x.push(next_x);
    }

    let plus_x = match pane.animated_plus_x {
        Some(prev) => {
            let (nx, moved) = step_tab_slide_x(prev, layout.plus_target_x, params.dt);
            animating |= moved;
            nx
        }
        None => layout.plus_target_x,
    };
    pane.animated_plus_x = Some(plus_x);
    (visual_x, plus_x, animating)
}

struct TabBarEventCollector<'a> {
    pane_id: PaneId,
    events: &'a mut Vec<SplitUiEvent>,
    ctx_target: &'a mut Option<DocumentId>,
    tab_ctx_trigger: &'a mut Option<Pos2>,
    hovered_tab: &'a mut Option<(DocumentId, Rect)>,
}

fn record_pill_tab_outcome(ctx: &egui::Context, doc_id: DocumentId, pill_out: TabPillOutcome, out: &mut TabBarEventCollector<'_>) {
    if pill_out.hovered {
        *out.hovered_tab = Some((doc_id, pill_out.rect));
    }
    if pill_out.toggle_pin {
        out.events.push(SplitUiEvent::TogglePinTab(doc_id));
    } else if pill_out.closed {
        out.events.push(SplitUiEvent::CloseTab { pane: out.pane_id, doc_id });
    } else if pill_out.selected {
        out.events.push(SplitUiEvent::SelectTab { pane: out.pane_id, doc_id });
    }
    if let Some(pos) = pill_out.right_clicked {
        *out.ctx_target = Some(doc_id);
        *out.tab_ctx_trigger = Some(pos);
    }
    if pill_out.drag_started {
        let w = pill_out.rect.width();
        let ptr_x = ctx.pointer_latest_pos().map_or(pill_out.rect.center().x, |p| p.x);
        let grab_offset_x = (ptr_x - pill_out.rect.min.x).clamp(16.0, (w - 16.0).max(20.0));
        out.events.push(SplitUiEvent::BeginLiveTabDrag { pane: out.pane_id, doc_id, grab_offset_x });
    }
}

/// Frame output from rendering a window's Top Tab Bar, including exact local tab geometry for
/// zero-placeholder live multi-window tab tear-off and re-attach.
pub struct TabBarFrameOutput {
    /// High-level tab bar events emitted during this frame.
    pub events: Vec<SplitUiEvent>,
    /// Allocated local rect of the tab strip inside this window's TitleBar.
    pub tab_bar_rect: Rect,
    /// Ordered resting slot rects of each tab inside this window (stable for oscillation-free reorder).
    pub tab_rects: Vec<(DocumentId, Rect)>,
}

/// Renders the Win11-Notepad-style Top Tab Strip directly inside a window's top TitleBar,
/// reserving only its natural width so trailing space before captions remains draggable.
pub fn show_primary_tab_bar_in_titlebar(
    ui: &mut Ui,
    max_width: f32,
    bar_height: f32,
    workspace: &mut SplitWorkspace,
    ctx: &SplitRenderContext<'_>,
    has_other_windows: bool,
    active_drag: Option<ActiveStripDrag>,
) -> TabBarFrameOutput {
    let pane_id = workspace.pane_id;
    let doc_index: HashMap<DocumentId, usize> = ctx.documents.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
    let entries = collect_tab_entries(&workspace.pane.tabs, &workspace.pinned_tabs, &doc_index, ctx.documents);
    let show_switcher = entries.len() > 1;
    let pinned_count = entries.iter().filter(|e| e.pinned).count();
    let tab_widths = compute_pill_tab_widths(ui, &entries, (max_width - 72.0).max(80.0));
    let tabs_sum: f32 = tab_widths.iter().sum();
    let gaps = entries.len().saturating_sub(1) as f32 * 4.0;
    let pin_sep = if pinned_count > 0 && pinned_count < entries.len() { 11.0 } else { 0.0 };
    let trailing_controls = 40.0 + if show_switcher { 28.0 } else { 0.0 };
    let desired_w = (tabs_sum + gaps + pin_sep + trailing_controls + 12.0).clamp(96.0, max_width.max(96.0));

    let (tab_bar_rect, _) = ui.allocate_exact_size(Vec2::new(desired_w, bar_height), Sense::hover());
    if ui.is_sizing_pass() {
        return TabBarFrameOutput { events: Vec::new(), tab_bar_rect, tab_rects: Vec::new() };
    }
    let bridge_key = egui::Id::NULL.with((ACTIVE_PRIMARY_TAB_BRIDGE_KEY, ui.ctx().viewport_id()));
    ui.ctx().data_mut(|d| d.remove::<TopActiveTabBridge>(bridge_key));

    let palette = ctx.palette;
    let active_doc = workspace.pane.active_doc;
    let dt = ui.ctx().input(|i| i.stable_dt);
    let right_controls_total = if show_switcher { 30.0 } else { 4.0 };
    let strip_rect = Rect::from_min_max(
        Pos2::new(tab_bar_rect.min.x + 6.0, tab_bar_rect.min.y),
        Pos2::new((tab_bar_rect.max.x - right_controls_total).max(tab_bar_rect.min.x + 48.0), tab_bar_rect.max.y),
    );

    let mut events = Vec::new();
    let mut new_tab_clicked = false;
    let mut tab_rects: Vec<(DocumentId, Rect)> = Vec::with_capacity(entries.len());
    let mut ctx_target = workspace.pane.tab_context_target;
    let mut tab_ctx_trigger: Option<Pos2> = None;
    let mut hovered_tab: Option<(DocumentId, Rect)> = None;
    let mut needs_anim_repaint = false;

    let strip_widths = compute_pill_tab_widths(ui, &entries, (strip_rect.width() - 40.0).max(80.0));
    let layout = compute_tab_slot_layout(&strip_widths, pinned_count);
    let is_strip_dragging = active_drag.is_some();
    let full_track_rect = Rect::from_min_max(
        Pos2::new(strip_rect.min.x, tab_bar_rect.min.y),
        Pos2::new((tab_bar_rect.min.x + max_width).max(strip_rect.max.x), tab_bar_rect.max.y),
    );
    let max_track_width = (full_track_rect.width() - 4.0).max(layout.tabs_end_x);
    let fg_doc = active_drag.map(|d| d.doc_id).unwrap_or(active_doc);
    let mut fg_render_info: Option<(usize, Rect)> = None;
    let mut collector = TabBarEventCollector {
        pane_id,
        events: &mut events,
        ctx_target: &mut ctx_target,
        tab_ctx_trigger: &mut tab_ctx_trigger,
        hovered_tab: &mut hovered_tab,
    };

    let _ = ui.scope_builder(UiBuilder::new().max_rect(strip_rect).id_salt(("textcraft_pill_tabs", pane_id.0)), |ui| {
        ui.set_clip_rect(strip_rect);
        ScrollArea::horizontal()
            .id_salt(("textcraft_pill_tabs_scroll", pane_id.0))
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                let (canvas_rect, _) = ui.allocate_exact_size(Vec2::new(layout.total_width, strip_rect.height()), Sense::hover());
                let content_origin_x = canvas_rect.min.x;
                let tab_bottom_y = canvas_rect.max.y;
                let tab_top_y = (tab_bottom_y - 30.0).max(canvas_rect.min.y);
                workspace.pane.last_strip_origin_x = content_origin_x;

                let anim_params = TabAnimParams { content_origin_x, max_track_width, active_drag, dt };
                let (visual_x, plus_x, animating) = update_animated_tab_positions(&mut workspace.pane, &entries, &strip_widths, &layout, anim_params);
                needs_anim_repaint = animating;

                // Record stable resting slot rects for oscillation-free Chrome-style reorder hit-testing.
                for (idx, entry) in entries.iter().enumerate() {
                    let w = strip_widths.get(idx).copied().unwrap_or(128.0);
                    let rest_rect = Rect::from_min_size(Pos2::new(content_origin_x + layout.slot_x[idx], tab_top_y), Vec2::new(w, 30.0));
                    tab_rects.push((entry.id, rest_rect));
                }

                if let Some(sep_rel_x) = layout.sep_x {
                    let sx = (content_origin_x + sep_rel_x).round();
                    ui.painter()
                        .line_segment([Pos2::new(sx, tab_top_y + 7.0), Pos2::new(sx, tab_bottom_y - 7.0)], Stroke::new(1.0, palette.card_divider));
                }

                // Pass 1: Background sliding sibling tabs inside the scroll clip rect.
                for (idx, entry) in entries.iter().enumerate() {
                    let w = strip_widths.get(idx).copied().unwrap_or(128.0);
                    let visual_rect = Rect::from_min_size(Pos2::new(content_origin_x + visual_x[idx], tab_top_y), Vec2::new(w, 30.0));
                    if entry.id == fg_doc {
                        fg_render_info = Some((idx, visual_rect));
                        continue;
                    }
                    let pill_out = paint_pill_tab(ui, pane_id, entry, visual_rect, false, is_strip_dragging, palette);
                    record_pill_tab_outcome(ui.ctx(), entry.id, pill_out, &mut collector);
                }

                // Inline `+` New Tab button smoothly tracks the trailing edge of the tab strip.
                let plus_slot = Rect::from_min_size(Pos2::new(content_origin_x + plus_x, tab_top_y), Vec2::new(28.0, 30.0));
                let plus_rect = Rect::from_center_size(plus_slot.center(), Vec2::splat(24.0));
                let plus_resp = ui.interact(plus_rect, ui.make_persistent_id(("tab_new_btn", pane_id.0)), Sense::click());
                plus_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("New Tab")));
                if !is_strip_dragging && plus_resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    paint_smooth_rounded_rect(ui.painter(), plus_rect, UiRadius::CONTROL, palette.card_row_hover_bg, Stroke::NONE);
                }
                let ink = if !is_strip_dragging && plus_resp.hovered() { palette.text_normal } else { palette.text_muted };
                paint_lucide_icon(ui.ctx(), ui.painter(), plus_rect.center(), 14.0, LucideIcon::Plus, ink);
                if !is_strip_dragging {
                    show_codex_tooltip_placed(ui, &plus_resp, tr("New Tab"), Some("Ctrl+N"), TooltipPlacement::Below, palette);
                }
                if plus_resp.clicked() {
                    new_tab_clicked = true;
                }
            });
    });

    if show_switcher && let Some(picked_doc) = render_open_tabs_switcher(ui, pane_id, tab_bar_rect, &entries, active_doc, palette) {
        collector.events.push(SplitUiEvent::SelectTab { pane: pane_id, doc_id: picked_doc });
    }

    // Pass 2: Active / dragged foreground tab rendered LAST across the full empty-titlebar track
    // so dragging past the rightmost tab glides freely over `+`/`v` & empty space, then springs back on release.
    if let Some((idx, visual_rect)) = fg_render_info {
        let entry = &entries[idx];
        let is_active = entry.id == active_doc;
        let pill_out = ui
            .scope_builder(UiBuilder::new().max_rect(full_track_rect).id_salt(("textcraft_fg_tab_track", pane_id.0)), |ui| {
                ui.set_clip_rect(full_track_rect);
                paint_pill_tab(ui, pane_id, entry, visual_rect, is_active, false, palette)
            })
            .inner;
        if is_active {
            let vis_x0 = pill_out.rect.min.x.max(full_track_rect.min.x);
            let vis_x1 = pill_out.rect.max.x.min(full_track_rect.max.x);
            if vis_x1 > vis_x0 + 8.0 {
                let bridge = TopActiveTabBridge { x0: vis_x0, x1: vis_x1, tab_bottom_y: pill_out.rect.max.y };
                ui.ctx().data_mut(|d| d.insert_temp(bridge_key, bridge));
            }
        }
        record_pill_tab_outcome(ui.ctx(), entry.id, pill_out, &mut collector);
    }

    if needs_anim_repaint {
        ui.ctx().request_repaint();
    }

    if !ui.ctx().input(|i| i.pointer.primary_down())
        && let Some((doc_id, tab_rect)) = hovered_tab
        && let Some(entry) = entries.iter().find(|e| e.id == doc_id)
        && let Some(tip) = &entry.tooltip
    {
        let tip_id = ui.make_persistent_id(("textcraft_tab_tooltip", pane_id.0, doc_id.0));
        show_codex_tooltip_rect(ui, tip_id, tab_rect, tip, entry.shortcut, TooltipPlacement::Below, palette);
    }

    if new_tab_clicked {
        events.push(SplitUiEvent::NewTabInPane(pane_id));
    }

    workspace.pane.tab_context_target = ctx_target;
    if let Some(target_id) = ctx_target
        && let Some(pos_in_group) = workspace.pane.tabs.iter().position(|&id| id == target_id)
        && let Some(doc) = ctx.documents.iter().find(|d| d.id == target_id)
    {
        let info = TabContextInfo {
            doc_id: target_id,
            is_active: ctx.search_doc_id == Some(target_id),
            is_pinned: workspace.pinned_tabs.contains(&target_id),
            has_path: doc.path.is_some(),
            read_only: doc.read_only,
            has_others: workspace.pane.tabs.len() > 1,
            has_tabs_to_right: pos_in_group + 1 < workspace.pane.tabs.len(),
            has_peer_window: has_other_windows,
        };
        if let Some(action) = show_tab_context_menu(ui, tab_ctx_trigger, &info, palette) {
            events.push(SplitUiEvent::TabContext { pane: pane_id, action });
        }
    } else if let Some(action) = show_tab_bar_context_menu(ui, None, palette) {
        events.push(SplitUiEvent::TabBarContext { pane: pane_id, action });
    }

    TabBarFrameOutput { events, tab_bar_rect, tab_rects }
}

/// Renders the single full-width document viewport (Editor, Markdown Live WYSIWYG / Split Preview, or Settings).
pub fn show_split_workspace(
    ui: &mut Ui,
    workspace: &mut SplitWorkspace,
    ctx: &SplitRenderContext<'_>,
    md_host: Option<&mut SplitMarkdownHost<'_>>,
) -> Vec<SplitUiEvent> {
    let editor_rect = ui.available_rect_before_wrap();
    if ui.is_sizing_pass() || editor_rect.width() <= 4.0 || editor_rect.height() <= 4.0 {
        let _ = ui.allocate_rect(editor_rect, Sense::hover());
        return Vec::new();
    }

    let pane_id = workspace.pane_id;
    let palette = ctx.palette;
    let doc_id = workspace.pane.active_doc;
    let body_fill = if doc_id == SETTINGS_DOC_ID { palette.card_bg } else { palette.editor_bg };
    ui.painter().rect_filled(editor_rect, 0.0, body_fill);

    let mut events = Vec::new();
    if doc_id == SETTINGS_DOC_ID {
        if let Some(settings_snap) = ctx.settings.as_ref() {
            let settings_actions = ui
                .scope_builder(UiBuilder::new().max_rect(editor_rect).id_salt(("textcraft_pane_settings", pane_id.0)), |ui| {
                    ui.set_clip_rect(editor_rect);
                    show_settings_view(ui, settings_snap, palette)
                })
                .inner;
            for action in settings_actions {
                events.push(SplitUiEvent::Settings(action));
            }
        }
        let _ = ui.allocate_rect(editor_rect, Sense::hover());
        return events;
    }

    let Some(doc) = ctx.documents.iter().find(|d| d.id == doc_id).or_else(|| ctx.documents.first()) else {
        let _ = ui.allocate_rect(editor_rect, Sense::hover());
        return events;
    };
    let actual_doc_id = doc.id;

    let md_mode = md_host
        .as_deref()
        .filter(|h| h.workbench.has_controls_for(doc))
        .map_or(MarkdownViewMode::Source, |h| h.workbench.mode_for_pane(pane_id.0, actual_doc_id));

    if md_mode == MarkdownViewMode::Live
        && let Some(host) = md_host
    {
        let md_style = host.style;
        let evs = ui
            .scope_builder(UiBuilder::new().max_rect(editor_rect).id_salt(("textcraft_pane_md_live", pane_id.0)), |ui| {
                ui.set_clip_rect(editor_rect);
                host.workbench.show_live_wysiwyg(ui, pane_id.0, doc, ctx.config.font_size, md_style, palette)
            })
            .inner;
        for event in evs {
            events.push(SplitUiEvent::Markdown { pane: pane_id, doc_id: actual_doc_id, event });
        }
    } else {
        let (source_rect, preview_rect_and_split) = if md_mode == MarkdownViewMode::Split && editor_rect.width() >= 340.0 {
            let ratio = md_host.as_deref().map_or(0.50, |h| h.md_split_ratio.clamp(0.22, 0.78));
            let left_w = (editor_rect.width() * ratio).round().clamp(160.0, (editor_rect.width() - 160.0).max(160.0));
            let left_r = Rect::from_min_size(editor_rect.min, Vec2::new(left_w, editor_rect.height()));
            let right_r = Rect::from_min_max(Pos2::new(left_r.max.x, editor_rect.min.y), editor_rect.max);
            (left_r, Some((left_r.max.x, right_r)))
        } else {
            (editor_rect, None)
        };

        let apply_search = ctx.search_doc_id == Some(actual_doc_id);
        let visible_line_filter = ctx.live_filter.and_then(|(fid, lines)| (fid == actual_doc_id).then_some(lines));
        let rainbow_csv_delimiter = if ctx.rainbow_csv_enabled { detect_rainbow_csv_delimiter(doc) } else { None };
        let frame = EditorFrame {
            pane_id: pane_id.0,
            is_active_pane: true,
            forced_scroll_y: None,
            doc_id: actual_doc_id,
            buffer: &doc.buffer,
            syntax_name: &doc.syntax_name,
            read_only: doc.read_only,
            bookmarks: &doc.bookmarks,
            folded_lines: &doc.folded_lines,
            palette,
            config: ctx.config,
            search_matches: if apply_search { ctx.search_matches } else { &[] },
            active_match: if apply_search { ctx.active_match } else { None },
            visible_line_filter,
            rainbow_csv_delimiter,
            git_diff: ctx.git_diff,
            git_blame: ctx.git_blame,
        };

        let output = ui
            .scope_builder(UiBuilder::new().max_rect(source_rect).id_salt(("textcraft_pane_body", pane_id.0)), |ui| {
                ui.set_clip_rect(source_rect);
                show_editor_view(ui, &frame, &mut workspace.pane.editor)
            })
            .inner;
        let source_top_line = Some(workspace.pane.editor.top_visible_line);
        for action in output.actions {
            events.push(SplitUiEvent::Editor { pane: pane_id, doc_id: actual_doc_id, action });
        }

        if let Some((div_x, preview_rect)) = preview_rect_and_split
            && let Some(host) = md_host
        {
            let md_style = host.style;
            let prev_evs = ui
                .scope_builder(UiBuilder::new().max_rect(preview_rect).id_salt(("textcraft_pane_md_preview", pane_id.0)), |ui| {
                    ui.set_clip_rect(preview_rect);
                    host.workbench.show_split_preview(
                        ui,
                        doc,
                        SplitPreviewSpec { pane_id: pane_id.0, base_font_size: ctx.config.font_size, style: md_style, source_top_line },
                        palette,
                    )
                })
                .inner;
            for event in prev_evs {
                events.push(SplitUiEvent::Markdown { pane: pane_id, doc_id: actual_doc_id, event });
            }
            if let Some(new_ratio) = handle_md_split_divider(ui, pane_id, div_x, editor_rect, *host.md_split_ratio, palette) {
                *host.md_split_ratio = new_ratio;
                events.push(SplitUiEvent::MdSplitRatioChanged(new_ratio));
            }
        }
    }

    let _ = ui.allocate_rect(editor_rect, Sense::hover());
    events
}

fn handle_md_split_divider(ui: &mut Ui, pane_id: PaneId, div_x: f32, editor_rect: Rect, cur_ratio: f32, palette: &EditorPalette) -> Option<f32> {
    let hit = Rect::from_min_max(Pos2::new(div_x - 4.0, editor_rect.min.y), Pos2::new(div_x + 4.0, editor_rect.max.y));
    let resp = ui.interact(hit, ui.make_persistent_id(("textcraft_md_split_divider", pane_id.0)), Sense::click_and_drag());
    let active = resp.hovered() || resp.dragged();
    if active {
        craft_ui::runtime::cursor::request(ui.ctx(), Cursor::System(CursorIcon::ResizeHorizontal), CursorPriority::Hover);
    }
    let stroke = if active { Stroke::new(2.0, palette.accent_solid) } else { Stroke::new(1.0, palette.card_divider) };
    ui.painter().line_segment([Pos2::new(div_x, editor_rect.min.y), Pos2::new(div_x, editor_rect.max.y)], stroke);
    if resp.double_clicked() {
        return Some(0.50);
    }
    if resp.dragged() {
        let dx = resp.drag_delta().x;
        if dx.abs() > 0.01 {
            return Some((cur_ratio + dx / editor_rect.width().max(1.0)).clamp(0.22, 0.78));
        }
    }
    None
}

fn detect_rainbow_csv_delimiter(doc: &Document) -> Option<char> {
    let lower = doc.title.to_ascii_lowercase();
    if lower.ends_with(".csv") {
        Some(',')
    } else if lower.ends_with(".tsv") {
        Some('\t')
    } else {
        None
    }
}

fn render_open_tabs_switcher(
    ui: &mut Ui,
    pane_id: PaneId,
    tab_bar_rect: Rect,
    entries: &[GroupTabEntry],
    active_doc: DocumentId,
    palette: &EditorPalette,
) -> Option<DocumentId> {
    let switcher_id = format!("textcraft_open_tabs_switcher_{}", pane_id.0);
    let sw_rect = Rect::from_center_size(Pos2::new(tab_bar_rect.max.x - 16.0, tab_bar_rect.center().y), Vec2::splat(24.0));
    let sw_resp = ui.interact(sw_rect, ui.make_persistent_id(&switcher_id), Sense::click());
    sw_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Open Tabs")));
    let is_open = is_dropdown_open(ui.ctx(), &switcher_id);
    if sw_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if is_open || sw_resp.hovered() {
        paint_smooth_rounded_rect(ui.painter(), sw_rect, UiRadius::SM, palette.hover_bg, Stroke::NONE);
    }
    let chev_ink = if is_open || sw_resp.hovered() { palette.text_normal } else { palette.text_muted };
    paint_down_chevron(ui.painter(), sw_rect.center(), chev_ink);
    if !is_open {
        show_codex_tooltip_placed(ui, &sw_resp, tr("Open Tabs"), None, TooltipPlacement::Below, palette);
    }
    if sw_resp.clicked() {
        toggle_dropdown(ui.ctx(), &switcher_id);
    }
    if !is_dropdown_open(ui.ctx(), &switcher_id) {
        return None;
    }
    let tab_entries: Vec<DropdownEntry<DocumentId>> = entries
        .iter()
        .map(|e| DropdownEntry::Item {
            label: if e.modified { format!("• {}", e.title) } else { e.title.clone() },
            value: e.id,
            checked: e.id == active_doc,
        })
        .collect();
    let cfg = DropdownConfig {
        id_salt: &switcher_id,
        anchor_rect: sw_rect,
        placement: PopupPlacement::Below,
        highlight: RowHighlight::Soft,
        min_width: 240.0,
        searchable: tab_entries.len() > 6,
        search_placeholder: tr("Switch tab…"),
    };
    show_dropdown_popup(ui.ctx(), &cfg, &tab_entries, palette)
}

fn collect_tab_entries(
    tab_ids: &[DocumentId],
    pinned_tabs: &HashSet<DocumentId>,
    doc_index: &HashMap<DocumentId, usize>,
    documents: &[Document],
) -> Vec<GroupTabEntry> {
    tab_ids
        .iter()
        .filter_map(|&id| {
            let pinned = pinned_tabs.contains(&id);
            if id == SETTINGS_DOC_ID {
                return Some(GroupTabEntry {
                    id: SETTINGS_DOC_ID,
                    title: tr("Settings").to_owned(),
                    modified: false,
                    read_only: false,
                    pinned,
                    tooltip: Some(tr("Settings").to_owned()),
                    shortcut: Some("Ctrl+,"),
                });
            }
            doc_index.get(&id).and_then(|&idx| documents.get(idx)).map(|doc| {
                let mut tip = doc.path.as_ref().map(|p| p.display().to_string());
                if doc.read_only {
                    tip = Some(match tip {
                        Some(p) => format!("{p}  [{}]", tr("Read-Only")),
                        None => tr("Read-Only").to_owned(),
                    });
                }
                GroupTabEntry {
                    id: doc.id,
                    title: doc.title.clone(),
                    modified: doc.is_dirty(),
                    read_only: doc.read_only,
                    pinned,
                    tooltip: tip,
                    shortcut: None,
                }
            })
        })
        .collect()
}

fn compute_pill_tab_widths(ui: &mut Ui, entries: &[GroupTabEntry], avail_w: f32) -> Vec<f32> {
    let font = FontId::proportional(12.5);
    let mut ideal: Vec<f32> = Vec::with_capacity(entries.len());
    ui.fonts_mut(|f| {
        for e in entries {
            let text_w = f.layout_no_wrap(e.title.clone(), font.clone(), Color32::WHITE).size().x;
            if e.pinned {
                ideal.push((text_w + 38.0).clamp(72.0, 142.0).round());
            } else {
                let lock_extra = if e.read_only { 16.0 } else { 0.0 };
                ideal.push((text_w + 46.0 + lock_extra).clamp(112.0, 188.0).round());
            }
        }
    });
    let gap_total = entries.len().saturating_sub(1) as f32 * 4.0 + 10.0;
    let sum: f32 = ideal.iter().sum::<f32>() + gap_total;
    if sum <= avail_w || entries.is_empty() {
        return ideal;
    }
    let scale = ((avail_w - gap_total) / (sum - gap_total).max(1.0)).clamp(0.55, 1.0);
    entries
        .iter()
        .zip(ideal)
        .map(|(e, w)| if e.pinned { (w * scale).clamp(64.0, 142.0).round() } else { (w * scale).clamp(96.0, 188.0).round() })
        .collect()
}

struct TabPillOutcome {
    rect: Rect,
    selected: bool,
    closed: bool,
    toggle_pin: bool,
    hovered: bool,
    right_clicked: Option<Pos2>,
    drag_started: bool,
}

fn paint_pill_tab(
    ui: &mut Ui,
    pane_id: PaneId,
    entry: &GroupTabEntry,
    rect: Rect,
    is_active: bool,
    suppress_hover: bool,
    palette: &EditorPalette,
) -> TabPillOutcome {
    let resp = ui.interact(rect, ui.make_persistent_id(("pill_tab_body", pane_id.0, entry.id.0)), Sense::click_and_drag());
    let tab_hovered = !suppress_hover && (resp.hovered() || ui.ctx().pointer_hover_pos().is_some_and(|p| rect.contains(p)));

    let close_rect = (!entry.pinned).then(|| Rect::from_center_size(Pos2::new(rect.max.x - 13.0, rect.center().y), Vec2::splat(20.0)));
    let pin_rect = entry.pinned.then(|| Rect::from_center_size(Pos2::new(rect.min.x + 14.0, rect.center().y), Vec2::splat(20.0)));

    let close_resp = close_rect.map(|r| ui.interact(r, ui.make_persistent_id(("pill_tab_close", pane_id.0, entry.id.0)), Sense::click()));
    let pin_resp = pin_rect.map(|r| ui.interact(r, ui.make_persistent_id(("pill_tab_pin", pane_id.0, entry.id.0)), Sense::click()));
    let close_hovered = !suppress_hover && close_resp.as_ref().is_some_and(egui::Response::hovered);
    let pin_hovered = !suppress_hover && pin_resp.as_ref().is_some_and(egui::Response::hovered);

    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, is_active, entry.title.as_str()));
    if tab_hovered || close_hovered || pin_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    // Windows 11 Notepad connected active tab: pure `card_bg` seamlessly fused into the Menu Bar below.
    if is_active {
        let active_fill = palette.card_bg;
        let tab_rounding = egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 };
        let connected = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.max.y + 2.0));
        ui.painter().rect_filled(connected, tab_rounding, active_fill);
        ui.painter().rect_stroke(connected, tab_rounding, Stroke::new(1.0, palette.card_border), egui::StrokeKind::Inside);
        ui.painter().rect_filled(
            Rect::from_min_max(Pos2::new(rect.min.x + 1.0, rect.max.y - 2.0), Pos2::new(rect.max.x - 1.0, rect.max.y + 3.0)),
            0.0,
            active_fill,
        );
    } else if tab_hovered {
        let hover_rect = Rect::from_min_max(Pos2::new(rect.min.x + 1.0, rect.min.y + 2.0), Pos2::new(rect.max.x - 1.0, rect.max.y - 3.0));
        paint_smooth_rounded_rect(ui.painter(), hover_rect, UiRadius::CONTROL, palette.card_row_hover_bg, Stroke::NONE);
    }

    let mut text_left = rect.min.x + 10.0;
    if let (Some(pr), Some(presp)) = (pin_rect, pin_resp.as_ref()) {
        if pin_hovered {
            paint_smooth_rounded_rect(ui.painter(), pr, UiRadius::SM, palette.accent_soft, Stroke::NONE);
        }
        let pin_ink = if is_active || pin_hovered { palette.accent_text } else { palette.text_muted };
        paint_lucide_icon(ui.ctx(), ui.painter(), pr.center(), 12.0, LucideIcon::Pin, pin_ink);
        show_codex_tooltip_placed(ui, presp, tr("Unpin Tab"), None, TooltipPlacement::Below, palette);
        text_left = pr.max.x + 3.0;
    } else if entry.read_only {
        let lock_c = Pos2::new(rect.min.x + 13.0, rect.center().y);
        let lock_ink = if is_active { palette.accent_text } else { palette.text_muted };
        paint_lucide_icon(ui.ctx(), ui.painter(), lock_c, 11.5, LucideIcon::Lock, lock_ink);
        text_left = rect.min.x + 23.0;
    }

    let text_right = close_rect.map_or(rect.max.x - 8.0, |cr| cr.min.x - 4.0);
    let title_ink = if is_active || tab_hovered { palette.text_normal } else { palette.text_muted };
    let display_title = if entry.pinned && entry.modified { format!("• {}", entry.title) } else { entry.title.clone() };
    let clip = Rect::from_min_max(Pos2::new(text_left, rect.min.y), Pos2::new(text_right.max(text_left + 8.0), rect.max.y));
    ui.painter().with_clip_rect(clip).text(
        Pos2::new(text_left, rect.center().y),
        Align2::LEFT_CENTER,
        display_title,
        FontId::proportional(12.5),
        title_ink,
    );

    if let (Some(cr), Some(cresp)) = (close_rect, close_resp.as_ref()) {
        cresp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Close Tab")));
        if close_hovered {
            let hover_bg = blend_rgb(palette.card_bg, palette.diff_del_fg, if palette.is_dark { 0.28 } else { 0.14 });
            paint_smooth_rounded_rect(ui.painter(), cr, UiRadius::SM, hover_bg, Stroke::NONE);
            paint_lucide_icon(ui.ctx(), ui.painter(), cr.center(), 11.5, LucideIcon::X, palette.diff_del_fg);
        } else if entry.modified && !tab_hovered {
            ui.painter().circle_filled(cr.center(), 3.2, palette.accent_solid);
        } else {
            let x_ink = if tab_hovered || is_active {
                palette.text_muted
            } else {
                Color32::from_rgba_unmultiplied(palette.text_muted.r(), palette.text_muted.g(), palette.text_muted.b(), 150)
            };
            paint_lucide_icon(ui.ctx(), ui.painter(), cr.center(), 11.0, LucideIcon::X, x_ink);
        }
    }

    let toggle_pin = pin_resp.as_ref().is_some_and(egui::Response::clicked);
    let closed = !entry.pinned && (close_resp.as_ref().is_some_and(egui::Response::clicked) || resp.middle_clicked());
    let selected = !toggle_pin && !closed && resp.clicked();
    let right_clicked =
        resp.secondary_clicked().then(|| ui.ctx().pointer_latest_pos().or_else(|| resp.interact_pointer_pos()).unwrap_or(rect.center()));
    let drag_started = !close_hovered && !pin_hovered && resp.drag_started();

    TabPillOutcome { rect, selected, closed, toggle_pin, hovered: tab_hovered && !close_hovered && !pin_hovered, right_clicked, drag_started }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_tabs_lock_to_leading_edge_and_toggle_cleanly() {
        let d1 = DocumentId(1);
        let d2 = DocumentId(2);
        let d3 = DocumentId(3);
        let mut ws = SplitWorkspace::new(vec![d1, d2, d3], d1);
        assert_eq!(ws.pane_count(), 1);
        assert!(!ws.is_pinned(d3));
        assert!(ws.toggle_pin(d3));
        assert!(ws.is_pinned(d3));
        assert_eq!(ws.pane.tabs, vec![d3, d1, d2]);

        assert!(ws.toggle_pin(d2));
        assert_eq!(ws.pane.tabs, vec![d3, d2, d1]);

        assert!(!ws.toggle_pin(d3));
        assert!(!ws.is_pinned(d3));
        assert_eq!(ws.pane.tabs, vec![d2, d3, d1]);
    }

    #[test]
    fn tab_slide_easing_progresses_smoothly_and_converges_to_exact_slot() {
        let mut x = 0.0_f32;
        let target = 160.0_f32;
        let mut frames = 0;
        let mut prev = x;
        loop {
            let (next, animating) = step_tab_slide_x(x, target, 1.0 / 60.0);
            assert!(next > prev && next <= target);
            prev = next;
            x = next;
            frames += 1;
            if !animating {
                break;
            }
            assert!(frames < 40, "tab slide animation should settle crisply within ~20 frames at 60Hz");
        }
        assert!((x - target).abs() < 1e-4);
        assert!(frames >= 6, "tab reorder animation must take multiple visible frames, not teleport");
    }

    #[test]
    fn dragged_tab_glides_into_empty_right_titlebar_space_and_springs_back_on_release() {
        let d1 = DocumentId(1);
        let d2 = DocumentId(2);
        let mut pane = PaneState::new(vec![d1, d2], d2);
        let entries = vec![
            GroupTabEntry {
                id: d1,
                title: String::from("Untitled 1"),
                modified: false,
                read_only: false,
                pinned: false,
                tooltip: None,
                shortcut: None,
            },
            GroupTabEntry {
                id: d2,
                title: String::from("Untitled 2"),
                modified: false,
                read_only: false,
                pinned: false,
                tooltip: None,
                shortcut: None,
            },
        ];
        let widths = vec![120.0, 120.0];
        let layout = compute_tab_slot_layout(&widths, 0);

        // Drag d2 far into empty right titlebar space (`desired_local_x = 560.0`, track width `900.0`).
        let drag = Some(ActiveStripDrag { doc_id: d2, desired_local_x: 560.0 });
        let (vis_drag, _, anim_drag) = update_animated_tab_positions(
            &mut pane,
            &entries,
            &widths,
            &layout,
            TabAnimParams { content_origin_x: 10.0, max_track_width: 900.0, active_drag: drag, dt: 1.0 / 60.0 },
        );
        assert!(anim_drag);
        assert!((vis_drag[1] - 550.0).abs() < 1e-3, "dragged tab must glide freely past rightmost slot");

        // Release mouse: tab smoothly springs back from 550.0 toward its resting slot (122.0).
        let (vis_release1, _, anim_release1) = update_animated_tab_positions(
            &mut pane,
            &entries,
            &widths,
            &layout,
            TabAnimParams { content_origin_x: 10.0, max_track_width: 900.0, active_drag: None, dt: 1.0 / 60.0 },
        );
        assert!(anim_release1);
        assert!(vis_release1[1] < 550.0 && vis_release1[1] > layout.slot_x[1]);
    }
}
