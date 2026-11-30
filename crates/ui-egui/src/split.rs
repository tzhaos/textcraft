//! Tab-strip-level split groups with active drag-to-split hover drop zones and Sync View support.
//!
//! Splitting starts directly at the tab bar: every split group owns its own [`TabStrip`], active
//! document, and [`EditorViewState`], so entering or leaving split mode never shifts the editor
//! vertically. Dragging a tab out of a tab bar highlights Left / Right / Top / Bottom split zones
//! or a target group's center/tab-bar merge zone; dropping into another group automatically
//! collapses an emptied source group to cancel split cleanly.

use std::collections::HashMap;

use craft_behavior::{Cursor, CursorIcon, CursorPriority, EditEvent, SelectionChange, keyed};
use craft_ui::contract::{CollectionEvent, ReorderRule, RowPreview, ShowCollection as _};
use craft_ui::tabs::{Tab, TabStrip};
use egui::{Align2, Area, Color32, FontId, Order, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
use textcraft_engine::{Document, DocumentId};
use textcraft_search::MatchSpan;

use crate::context_menus::{TabBarContextAction, TabContextAction, TabContextInfo, show_tab_bar_context_menu, show_tab_context_menu};
use crate::dropdown::{DropdownConfig, DropdownEntry, PopupPlacement, RowHighlight, is_dropdown_open, show_dropdown_popup, toggle_dropdown};
use crate::editor_view::{EditorAction, EditorConfig, EditorFrame, EditorViewState, show_editor_view};
use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::settings_view::{SETTINGS_DOC_ID, SettingsAction, SettingsSnapshot, show_settings_view};
use crate::storage::ToolbarPosition;
use crate::toolbar::{
    PaneViewControlEvent, PaneViewControlsSnapshot, ToolbarEvent, ToolbarStateSnapshot, measure_pane_view_controls_width, show_modern_toolbar,
    show_pane_view_controls, toolbar_band_height,
};
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed, show_codex_tooltip_rect};
use crate::ui_kit::{UiRadius, paint_down_chevron, paint_smooth_rounded_rect};

const SPLITTER_HIT_THICKNESS: f32 = 6.0;
/// Height of every split pane's tab strip header row in logical points.
pub const TAB_BAR_HEIGHT: f32 = 32.0;
const MIN_SPLIT_RATIO: f32 = 0.18;
const MAX_SPLIT_RATIO: f32 = 0.82;
const DRAG_TEAR_THRESHOLD_Y: f32 = 18.0;

/// Stable identifier for one split tab-group pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneId(pub u64);

/// Direction in which to split a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDirection {
    /// Insert the new group to the left of the target group.
    Left,
    /// Insert the new group to the right of the target group.
    Right,
    /// Insert the new group above the target group.
    Up,
    /// Insert the new group below the target group.
    Down,
}

impl SplitDirection {
    const fn axis(self) -> SplitAxis {
        match self {
            Self::Left | Self::Right => SplitAxis::Horizontal,
            Self::Up | Self::Down => SplitAxis::Vertical,
        }
    }

    const fn new_pane_first(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Left => "Split Left",
            Self::Right => "Split Right",
            Self::Up => "Split Up",
            Self::Down => "Split Down",
        }
    }
}

/// Orientation of an internal split divider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    /// Left and right children separated by a vertical divider.
    Horizontal,
    /// Top and bottom children separated by a horizontal divider.
    Vertical,
}

/// Active tab-drag gesture tracked across frames for hover split-zone previews.
#[derive(Clone, Copy, Debug)]
struct ActiveTabDrag {
    source_pane: PaneId,
    doc_id: DocumentId,
    origin: Pos2,
    torn_out: bool,
}

/// Drop zone computed under the pointer while dragging a tab across split groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropZone {
    Split { target: PaneId, dir: SplitDirection, preview: Rect },
    Merge { target: PaneId, preview: Rect },
    Cancel,
}

/// Per-group tab list and independent editor viewport state.
pub struct PaneState {
    /// Ordered open tabs owned by this split group.
    pub tabs: Vec<DocumentId>,
    /// Currently displayed document in this group.
    pub active_doc: DocumentId,
    /// Independent virtual-scroll & syntax cache state for this group.
    pub editor: EditorViewState,
    /// Last observed vertical scroll offset in logical points.
    pub last_scroll_y: f32,
    /// Pending synchronized scroll offset applied on the next frame.
    pub pending_sync_scroll_y: Option<f32>,
    /// Last tab right-clicked inside this group's tab bar.
    pub tab_context_target: Option<DocumentId>,
}

impl PaneState {
    fn new(tabs: Vec<DocumentId>, active_doc: DocumentId) -> Self {
        let mut tabs = tabs;
        if !tabs.contains(&active_doc) {
            tabs.push(active_doc);
        }
        Self { tabs, active_doc, editor: EditorViewState::default(), last_scroll_y: 0.0, pending_sync_scroll_y: None, tab_context_target: None }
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

    fn reorder_tab(&mut self, doc_id: DocumentId, before: Option<DocumentId>) {
        let Some(from) = self.tabs.iter().position(|&id| id == doc_id) else {
            return;
        };
        let _ = self.tabs.remove(from);
        let insert_at = before.and_then(|b| self.tabs.iter().position(|&id| id == b)).unwrap_or(self.tabs.len());
        self.tabs.insert(insert_at, doc_id);
    }
}

/// Recursive binary tree of tab-group split panes.
#[derive(Clone, Debug)]
pub enum SplitNode {
    /// Terminal tab-group pane hosting its own tab strip + editor viewport.
    Leaf(PaneId),
    /// Container dividing its rect between `first` and `second` at `ratio`.
    Split { id: u64, axis: SplitAxis, ratio: f32, first: Box<Self>, second: Box<Self> },
}

impl SplitNode {
    fn collect_leaves(&self, out: &mut Vec<PaneId>) {
        match self {
            Self::Leaf(id) => out.push(*id),
            Self::Split { first, second, .. } => {
                first.collect_leaves(out);
                second.collect_leaves(out);
            }
        }
    }

    fn split_leaf(&mut self, target: PaneId, new_pane: PaneId, split_id: u64, dir: SplitDirection) -> bool {
        match self {
            Self::Leaf(id) if *id == target => {
                let existing = Box::new(Self::Leaf(target));
                let created = Box::new(Self::Leaf(new_pane));
                let (first, second) = if dir.new_pane_first() { (created, existing) } else { (existing, created) };
                *self = Self::Split { id: split_id, axis: dir.axis(), ratio: 0.5, first, second };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.split_leaf(target, new_pane, split_id, dir) || second.split_leaf(target, new_pane, split_id, dir)
            }
        }
    }

    fn remove_leaf(self, target: PaneId) -> Option<Self> {
        match self {
            Self::Leaf(id) if id == target => None,
            Self::Leaf(id) => Some(Self::Leaf(id)),
            Self::Split { id, axis, ratio, first, second } => {
                let left = first.remove_leaf(target);
                let right = second.remove_leaf(target);
                match (left, right) {
                    (Some(f), Some(s)) => Some(Self::Split { id, axis, ratio, first: Box::new(f), second: Box::new(s) }),
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }
}

/// Manages the tab-group split tree, drag-to-split hover gesture, active pane focus, and sync scroll.
pub struct SplitWorkspace {
    root: SplitNode,
    active_pane: PaneId,
    panes: HashMap<PaneId, PaneState>,
    next_id: u64,
    drag: Option<ActiveTabDrag>,
    /// When `true`, scrolling one pane propagates its vertical delta to all other panes.
    pub sync_scroll: bool,
    /// When `true`, dragging a tab toward a pane edge triggers interactive drag-to-split overlays.
    pub drag_to_split: bool,
}

impl SplitWorkspace {
    /// Creates a single-group workspace populated with `initial_tabs` and `active_doc`.
    #[must_use]
    pub fn new(initial_tabs: Vec<DocumentId>, active_doc: DocumentId) -> Self {
        let first = PaneId(1);
        let mut panes = HashMap::new();
        panes.insert(first, PaneState::new(initial_tabs, active_doc));
        Self { root: SplitNode::Leaf(first), active_pane: first, panes, next_id: 2, drag: None, sync_scroll: false, drag_to_split: true }
    }

    /// Number of currently open split groups (`>= 1`).
    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.panes.len()
    }

    /// Returns `true` when more than one split group is open.
    #[must_use]
    pub fn is_split(&self) -> bool {
        self.panes.len() > 1
    }

    /// Returns the currently focused pane ID.
    #[must_use]
    pub const fn active_pane(&self) -> PaneId {
        self.active_pane
    }

    /// Returns the [`DocumentId`] currently active in the focused pane.
    #[must_use]
    pub fn active_doc_id(&self) -> Option<DocumentId> {
        self.panes.get(&self.active_pane).map(|p| p.active_doc)
    }

    /// Mutable access to the active pane's [`EditorViewState`].
    pub fn active_editor_mut(&mut self) -> Option<&mut EditorViewState> {
        self.panes.get_mut(&self.active_pane).map(|p| &mut p.editor)
    }

    /// Ensures `doc_id` is present in the active pane's tab bar and optionally activates it.
    pub fn open_doc_in_active_pane(&mut self, doc_id: DocumentId, activate: bool) {
        if let Some(pane) = self.panes.get_mut(&self.active_pane) {
            pane.ensure_tab(doc_id, activate);
        }
    }

    /// Activates `doc_id` inside `pane`, adding it to `pane` if needed.
    pub fn select_doc_in_pane(&mut self, pane: PaneId, doc_id: DocumentId) {
        if let Some(state) = self.panes.get_mut(&pane) {
            state.ensure_tab(doc_id, true);
            self.active_pane = pane;
        }
    }

    /// Focuses `pane` and returns its active [`DocumentId`].
    pub fn focus_pane(&mut self, pane: PaneId) -> Option<DocumentId> {
        let doc_id = self.panes.get(&pane)?.active_doc;
        self.active_pane = pane;
        Some(doc_id)
    }

    /// Clones `doc_id` into a newly split pane in `dir` (Sync View: both groups show `doc_id`).
    pub fn split_pane(&mut self, target: PaneId, dir: SplitDirection, doc_id: DocumentId) -> PaneId {
        let pane_id = PaneId(self.next_id);
        self.next_id += 1;
        let split_id = self.next_id;
        self.next_id += 1;
        if self.root.split_leaf(target, pane_id, split_id, dir) {
            self.panes.insert(pane_id, PaneState::new(vec![doc_id], doc_id));
            self.active_pane = pane_id;
            pane_id
        } else {
            self.active_pane
        }
    }

    /// Splits the currently active pane in `dir` displaying `doc_id`.
    pub fn split_active(&mut self, dir: SplitDirection, doc_id: DocumentId) -> PaneId {
        self.split_pane(self.active_pane, dir, doc_id)
    }

    /// Moves `doc_id` from `source` into a brand-new split next to `target` in `dir`.
    /// If `source` held only `doc_id` and `source == target`, clones `doc_id` as a Sync View instead.
    /// If `source` becomes empty and `source != target`, collapses `source` automatically.
    pub fn move_tab_to_split(&mut self, source: PaneId, doc_id: DocumentId, target: PaneId, dir: SplitDirection) -> Option<DocumentId> {
        let source_count = self.panes.get(&source).map_or(0, |p| p.tabs.len());
        if source == target && source_count <= 1 {
            let _ = self.split_pane(target, dir, doc_id);
            return Some(doc_id);
        }
        let _ = self.split_pane(target, dir, doc_id);
        if let Some(src) = self.panes.get_mut(&source) {
            let _ = src.remove_tab(doc_id);
        }
        if self.panes.get(&source).is_some_and(|p| p.tabs.is_empty()) {
            let _ = self.close_pane(source);
        }
        self.active_doc_id()
    }

    /// Moves `doc_id` from `source` into `target`'s tab strip, collapsing `source` if it empties
    /// (which seamlessly cancels split mode when dragging the last tab back together).
    pub fn move_tab_to_pane(&mut self, source: PaneId, doc_id: DocumentId, target: PaneId) -> Option<DocumentId> {
        if source == target {
            return self.active_doc_id();
        }
        if let Some(dst) = self.panes.get_mut(&target) {
            dst.ensure_tab(doc_id, true);
        }
        if let Some(src) = self.panes.get_mut(&source) {
            let _ = src.remove_tab(doc_id);
        }
        self.active_pane = target;
        if self.panes.get(&source).is_some_and(|p| p.tabs.is_empty()) {
            let _ = self.close_pane(source);
        }
        self.active_doc_id()
    }

    /// Removes `doc_id` from `pane`'s tab strip.
    /// Returns `true` if `doc_id` is NO LONGER open in any pane (so the engine should close it).
    pub fn close_tab_in_pane(&mut self, pane: PaneId, doc_id: DocumentId) -> bool {
        if doc_id == SETTINGS_DOC_ID {
            if let Some(state) = self.panes.get_mut(&pane) {
                let _ = state.remove_tab(doc_id);
            }
            if self.panes.get(&pane).is_some_and(|p| p.tabs.is_empty()) {
                let _ = self.close_pane(pane);
            }
            return false;
        }
        let still_in_other = self.panes.iter().any(|(&pid, p)| pid != pane && p.tabs.contains(&doc_id));
        if still_in_other {
            if let Some(state) = self.panes.get_mut(&pane) {
                let _ = state.remove_tab(doc_id);
            }
            if self.panes.get(&pane).is_some_and(|p| p.tabs.is_empty()) {
                let _ = self.close_pane(pane);
            }
            return false;
        }
        true
    }

    /// Closes `target` pane (merging nothing) if more than one pane is open.
    pub fn close_pane(&mut self, target: PaneId) -> Option<DocumentId> {
        if self.panes.len() <= 1 || !self.panes.contains_key(&target) {
            return None;
        }
        let dummy = SplitNode::Leaf(self.active_pane);
        let current_root = std::mem::replace(&mut self.root, dummy);
        if let Some(next_root) = current_root.remove_leaf(target) {
            self.root = next_root;
            let _ = self.panes.remove(&target);
            if self.active_pane == target {
                let mut leaves = Vec::new();
                self.root.collect_leaves(&mut leaves);
                if let Some(&first) = leaves.first() {
                    self.active_pane = first;
                }
            }
            return self.active_doc_id();
        }
        None
    }

    /// Collapses all split groups back into one single group holding all unique open tabs in order.
    pub fn reset_single(&mut self, all_docs: &[DocumentId], keep_active: DocumentId) {
        let keep_pane = self.active_pane;
        let mut kept = self.panes.remove(&keep_pane).unwrap_or_else(|| PaneState::new(all_docs.to_vec(), keep_active));
        kept.tabs = all_docs.to_vec();
        kept.ensure_tab(keep_active, true);
        kept.pending_sync_scroll_y = None;
        self.panes.clear();
        self.panes.insert(keep_pane, kept);
        self.root = SplitNode::Leaf(keep_pane);
        self.active_pane = keep_pane;
    }

    /// Cycles focus to the next (or previous) split group in layout order.
    pub fn focus_cycle(&mut self, forward: bool) -> Option<DocumentId> {
        let mut leaves = Vec::new();
        self.root.collect_leaves(&mut leaves);
        if leaves.len() <= 1 {
            return self.active_doc_id();
        }
        let cur = leaves.iter().position(|&id| id == self.active_pane).unwrap_or(0);
        let next = if forward { (cur + 1) % leaves.len() } else { (cur + leaves.len() - 1) % leaves.len() };
        if let Some(&pane) = leaves.get(next) {
            self.active_pane = pane;
        }
        self.active_doc_id()
    }

    /// Reconciles every split group's tab list against the engine's authoritative open `valid_ids`.
    /// Removes closed tabs, collapses emptied non-last groups, and ensures all valid docs exist in at least one group.
    pub fn reconcile_documents(&mut self, valid_ids: &[DocumentId], fallback: DocumentId) {
        let pane_ids: Vec<PaneId> = self.panes.keys().copied().collect();
        let mut empty_panes = Vec::new();
        for pid in pane_ids {
            if let Some(pane) = self.panes.get_mut(&pid) {
                pane.tabs.retain(|id| *id == SETTINGS_DOC_ID || valid_ids.contains(id));
                if !pane.tabs.contains(&pane.active_doc) {
                    if let Some(&first) = pane.tabs.first() {
                        pane.active_doc = first;
                    } else {
                        empty_panes.push(pid);
                    }
                }
            }
        }
        for pid in empty_panes {
            if self.panes.len() > 1 {
                let _ = self.close_pane(pid);
            } else if let Some(pane) = self.panes.get_mut(&pid) {
                pane.ensure_tab(fallback, true);
            }
        }
        // Any document not present in any pane (e.g. opened via CLI/IPC/session) joins the active pane.
        let mut unassigned = Vec::new();
        for &doc_id in valid_ids {
            if !self.panes.values().any(|p| p.tabs.contains(&doc_id)) {
                unassigned.push(doc_id);
            }
        }
        if let Some(active) = self.panes.get_mut(&self.active_pane) {
            for doc_id in unassigned {
                active.ensure_tab(doc_id, false);
            }
            if active.tabs.is_empty() {
                active.ensure_tab(fallback, true);
            }
        }
    }

    /// Counts how many split groups currently contain `doc_id`.
    #[must_use]
    pub fn doc_view_count(&self, doc_id: DocumentId) -> usize {
        self.panes.values().filter(|p| p.tabs.contains(&doc_id)).count()
    }
}

/// Events emitted by [`show_split_workspace`] back to the top-level workbench.
pub enum SplitUiEvent {
    /// Focus a pane and sync the engine's active tab to its document.
    FocusPane { pane: PaneId, doc_id: DocumentId },
    /// User selected a tab inside `pane`.
    SelectTab { pane: PaneId, doc_id: DocumentId },
    /// User requested closing a tab inside `pane`.
    CloseTab { pane: PaneId, doc_id: DocumentId },
    /// User clicked `+` or double-clicked empty space in `pane`'s tab bar.
    NewTabInPane(PaneId),
    /// User triggered a right-click action on a tab inside `pane`.
    TabContext { pane: PaneId, action: TabContextAction },
    /// User triggered a right-click action on the empty space of `pane`'s tab bar.
    TabBarContext { pane: PaneId, action: TabBarContextAction },
    /// Editor mutation emitted from a pane.
    Editor { pane: PaneId, doc_id: DocumentId, action: EditorAction },
    /// Setting mutation emitted from an open Settings tab.
    Settings(SettingsAction),
    /// Action triggered by the active editable canvas's formatting toolbox.
    Toolbar(ToolbarEvent),
    /// Document-level view control triggered from the right edge of the active tab bar.
    PaneViewControl(PaneViewControlEvent),
}

/// Rendering inputs shared across every split group in one frame.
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
    /// Optional formatting toolbox rendered strictly inside the active editable document surface.
    pub toolbar: Option<ToolbarStateSnapshot>,
    /// Optional document-level view controls anchored on the right edge of the active tab bar.
    pub pane_controls: Option<PaneViewControlsSnapshot>,
    /// Live settings snapshot for rendering any open Settings tab.
    pub settings: SettingsSnapshot,
}

struct LeafGeometry {
    pane_id: PaneId,
    full_rect: Rect,
    tab_bar_rect: Rect,
    editor_rect: Rect,
}

struct RenderPass<'a> {
    panes: &'a mut HashMap<PaneId, PaneState>,
    active_pane: PaneId,
    is_split: bool,
    ctx: &'a SplitRenderContext<'a>,
    doc_index: HashMap<DocumentId, usize>,
    events: Vec<SplitUiEvent>,
    scroll_deltas: Vec<(PaneId, f32)>,
    geometries: Vec<LeafGeometry>,
    drag_start: Option<ActiveTabDrag>,
}

/// Renders the entire tab-strip-level split workspace and interactive drag-to-split hover overlay.
pub fn show_split_workspace(ui: &mut Ui, workspace: &mut SplitWorkspace, ctx: &SplitRenderContext<'_>) -> Vec<SplitUiEvent> {
    let total_rect = ui.available_rect_before_wrap();
    if ui.is_sizing_pass() {
        let _ = ui.allocate_rect(total_rect, Sense::hover());
        return Vec::new();
    }

    let active_pane = workspace.active_pane;
    let is_split = workspace.is_split();
    let doc_index: HashMap<DocumentId, usize> = ctx.documents.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
    let mut root = std::mem::replace(&mut workspace.root, SplitNode::Leaf(active_pane));
    let mut pass = RenderPass {
        panes: &mut workspace.panes,
        active_pane,
        is_split,
        ctx,
        doc_index,
        events: Vec::new(),
        scroll_deltas: Vec::new(),
        geometries: Vec::new(),
        drag_start: None,
    };
    render_split_node(ui, total_rect, &mut root, &mut pass);
    workspace.root = root;

    let mut events = pass.events;
    let scroll_deltas = pass.scroll_deltas;
    let geometries = pass.geometries;
    if workspace.drag_to_split {
        if workspace.drag.is_none()
            && let Some(started) = pass.drag_start
        {
            workspace.drag = Some(started);
        }
        handle_tab_drag_hover_and_drop(ui, workspace, &geometries, ctx.palette, &mut events);
    } else {
        workspace.drag = None;
    }

    // Propagate vertical scroll deltas across split panes when Sync Scroll is enabled.
    if workspace.sync_scroll
        && let Some(&(source_pane, delta_y)) =
            scroll_deltas.iter().find(|(p, dy)| *p == active_pane && dy.abs() > 0.5).or_else(|| scroll_deltas.iter().find(|(_, dy)| dy.abs() > 0.5))
    {
        for (&pane_id, state) in &mut workspace.panes {
            if pane_id != source_pane {
                state.pending_sync_scroll_y = Some((state.last_scroll_y + delta_y).max(0.0));
            }
        }
        ui.ctx().request_repaint();
    }

    let _ = ui.allocate_rect(total_rect, Sense::hover());
    events
}

/// Renders ONLY the active pane's Tab Bar (used when single-canvas Live WYSIWYG owns the body
/// below the tabs, keeping tabs and right-aligned view controls flush under the Menu Bar).
pub fn show_active_tab_bar_only(ui: &mut Ui, tab_bar_rect: Rect, workspace: &mut SplitWorkspace, ctx: &SplitRenderContext<'_>) -> Vec<SplitUiEvent> {
    if ui.is_sizing_pass() {
        let _ = ui.allocate_rect(tab_bar_rect, Sense::hover());
        return Vec::new();
    }
    let active_pane = workspace.active_pane;
    let is_split = workspace.is_split();
    let doc_index: HashMap<DocumentId, usize> = ctx.documents.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
    let mut pass = RenderPass {
        panes: &mut workspace.panes,
        active_pane,
        is_split,
        ctx,
        doc_index,
        events: Vec::new(),
        scroll_deltas: Vec::new(),
        geometries: Vec::new(),
        drag_start: None,
    };
    render_pane_tab_bar(ui, tab_bar_rect, active_pane, &mut pass);
    pass.events
}

fn handle_tab_drag_hover_and_drop(
    ui: &Ui,
    workspace: &mut SplitWorkspace,
    geometries: &[LeafGeometry],
    palette: &EditorPalette,
    events: &mut Vec<SplitUiEvent>,
) {
    let Some(mut drag) = workspace.drag else {
        return;
    };
    let (primary_down, pointer) = ui.ctx().input(|i| (i.pointer.primary_down(), i.pointer.interact_pos()));

    if let Some(pos) = pointer {
        let source_bar = geometries.iter().find(|g| g.pane_id == drag.source_pane).map(|g| g.tab_bar_rect);
        let moved_out = (pos.y - drag.origin.y).abs() > DRAG_TEAR_THRESHOLD_Y || source_bar.is_some_and(|bar| !bar.expand(6.0).contains(pos));
        if moved_out {
            drag.torn_out = true;
        }
    }

    let zone = if drag.torn_out
        && let Some(pos) = pointer
    {
        compute_drop_zone(pos, drag.source_pane, geometries)
    } else {
        DropZone::Cancel
    };

    if primary_down {
        workspace.drag = Some(drag);
        if drag.torn_out {
            paint_drop_zone_preview(ui.ctx(), zone, palette);
        }
        return;
    }

    // Pointer released: commit split, merge (auto-cancelling split if empty), or cancel cleanly.
    workspace.drag = None;
    if !drag.torn_out {
        return;
    }
    match zone {
        DropZone::Split { target, dir, .. } => {
            if let Some(doc_id) = workspace.move_tab_to_split(drag.source_pane, drag.doc_id, target, dir) {
                events.push(SplitUiEvent::FocusPane { pane: workspace.active_pane(), doc_id });
            }
        }
        DropZone::Merge { target, .. } => {
            if let Some(doc_id) = workspace.move_tab_to_pane(drag.source_pane, drag.doc_id, target) {
                events.push(SplitUiEvent::FocusPane { pane: workspace.active_pane(), doc_id });
            }
        }
        DropZone::Cancel => {}
    }
}

fn compute_drop_zone(pointer: Pos2, source_pane: PaneId, geometries: &[LeafGeometry]) -> DropZone {
    let Some(leaf) = geometries.iter().find(|g| g.full_rect.contains(pointer)) else {
        return DropZone::Cancel;
    };
    if leaf.tab_bar_rect.contains(pointer) {
        return if leaf.pane_id == source_pane { DropZone::Cancel } else { DropZone::Merge { target: leaf.pane_id, preview: leaf.tab_bar_rect } };
    }

    let r = leaf.editor_rect;
    let w = r.width().max(1.0);
    let h = r.height().max(1.0);
    let rel_x = (pointer.x - r.min.x) / w;
    let rel_y = (pointer.y - r.min.y) / h;

    let edge = 0.26f32;
    let d_left = rel_x;
    let d_right = 1.0 - rel_x;
    let d_top = rel_y;
    let d_bottom = 1.0 - rel_y;
    let min_edge = d_left.min(d_right).min(d_top).min(d_bottom);

    if min_edge <= edge {
        let full = leaf.full_rect;
        let (dir, preview) = if (min_edge - d_left).abs() < 1e-4 {
            (SplitDirection::Left, Rect::from_min_max(full.min, Pos2::new(full.center().x, full.max.y)))
        } else if (min_edge - d_right).abs() < 1e-4 {
            (SplitDirection::Right, Rect::from_min_max(Pos2::new(full.center().x, full.min.y), full.max))
        } else if (min_edge - d_top).abs() < 1e-4 {
            (SplitDirection::Up, Rect::from_min_max(full.min, Pos2::new(full.max.x, full.center().y)))
        } else {
            (SplitDirection::Down, Rect::from_min_max(Pos2::new(full.min.x, full.center().y), full.max))
        };
        return DropZone::Split { target: leaf.pane_id, dir, preview };
    }

    if leaf.pane_id != source_pane { DropZone::Merge { target: leaf.pane_id, preview: leaf.full_rect } } else { DropZone::Cancel }
}

fn paint_drop_zone_preview(ctx: &egui::Context, zone: DropZone, palette: &EditorPalette) {
    let (rect, label) = match zone {
        DropZone::Split { dir, preview, .. } => (preview, tr(dir.label())),
        DropZone::Merge { preview, .. } => (preview, tr("Move Tab Here")),
        DropZone::Cancel => return,
    };
    let fill = Color32::from_rgba_unmultiplied(palette.caret.r(), palette.caret.g(), palette.caret.b(), 44);
    let badge_bg = Color32::from_rgb(palette.raised_bg.r(), palette.raised_bg.g(), palette.raised_bg.b());

    let overlay = Area::new(egui::Id::NULL.with("textcraft_split_drop_preview"))
        .order(Order::Tooltip)
        .interactable(false)
        .fade_in(false)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let painter = ui.painter();
            let inset = rect.shrink(3.0);
            paint_smooth_rounded_rect(painter, inset, UiRadius::SM, fill, Stroke::new(2.0, palette.caret));

            let badge_rect = Rect::from_center_size(inset.center(), Vec2::new(116.0, 28.0));
            paint_smooth_rounded_rect(painter, badge_rect, UiRadius::SM, badge_bg, Stroke::new(1.0, palette.caret));
            painter.text(badge_rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.0), palette.text_normal);
        });
    ctx.move_to_top(overlay.response.layer_id);
}

fn render_split_node(ui: &mut Ui, rect: Rect, node: &mut SplitNode, pass: &mut RenderPass<'_>) {
    match node {
        SplitNode::Leaf(pane_id) => render_leaf_pane(ui, rect, *pane_id, pass),
        SplitNode::Split { id, axis, ratio, first, second } => {
            let (first_rect, divider_rect, second_rect) = partition_split_rect(rect, *axis, *ratio);
            handle_splitter(ui, *id, *axis, rect, divider_rect, ratio, pass.ctx.palette);
            render_split_node(ui, first_rect, first, pass);
            render_split_node(ui, second_rect, second, pass);
        }
    }
}

fn partition_split_rect(rect: Rect, axis: SplitAxis, ratio: f32) -> (Rect, Rect, Rect) {
    let clamped = ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
    let half = SPLITTER_HIT_THICKNESS * 0.5;
    match axis {
        SplitAxis::Horizontal => {
            let split_x = (rect.min.x + rect.width() * clamped).round();
            let first = Rect::from_min_max(rect.min, Pos2::new((split_x - half).max(rect.min.x), rect.max.y));
            let divider = Rect::from_min_max(Pos2::new(split_x - half, rect.min.y), Pos2::new(split_x + half, rect.max.y));
            let second = Rect::from_min_max(Pos2::new((split_x + half).min(rect.max.x), rect.min.y), rect.max);
            (first, divider, second)
        }
        SplitAxis::Vertical => {
            let split_y = (rect.min.y + rect.height() * clamped).round();
            let first = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, (split_y - half).max(rect.min.y)));
            let divider = Rect::from_min_max(Pos2::new(rect.min.x, split_y - half), Pos2::new(rect.max.x, split_y + half));
            let second = Rect::from_min_max(Pos2::new(rect.min.x, (split_y + half).min(rect.max.y)), rect.max);
            (first, divider, second)
        }
    }
}

fn handle_splitter(ui: &mut Ui, split_id: u64, axis: SplitAxis, parent_rect: Rect, divider_rect: Rect, ratio: &mut f32, palette: &EditorPalette) {
    let id = ui.make_persistent_id(("textcraft_splitter", split_id));
    let response = ui.interact(divider_rect, id, Sense::drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Splitter, true, "Split Pane Divider"));

    if response.dragged() {
        let delta = response.drag_delta();
        let next = match axis {
            SplitAxis::Horizontal if parent_rect.width() > 1.0 => *ratio + delta.x / parent_rect.width(),
            SplitAxis::Vertical if parent_rect.height() > 1.0 => *ratio + delta.y / parent_rect.height(),
            _ => *ratio,
        };
        *ratio = next.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
    }

    let active = response.hovered() || response.dragged();
    if active {
        let icon = match axis {
            SplitAxis::Horizontal => CursorIcon::ResizeHorizontal,
            SplitAxis::Vertical => CursorIcon::ResizeVertical,
        };
        craft_ui::runtime::cursor::request(ui.ctx(), Cursor::System(icon), CursorPriority::Hover);
    }

    let painter = ui.painter();
    painter.rect_filled(divider_rect, 0.0, palette.chrome_bg);
    let line_color = if active { palette.caret } else { palette.border };
    let stroke = Stroke::new(if active { 2.0 } else { 1.0 }, line_color);
    match axis {
        SplitAxis::Horizontal => {
            let x = divider_rect.center().x;
            painter.line_segment([Pos2::new(x, divider_rect.min.y), Pos2::new(x, divider_rect.max.y)], stroke);
        }
        SplitAxis::Vertical => {
            let y = divider_rect.center().y;
            painter.line_segment([Pos2::new(divider_rect.min.x, y), Pos2::new(divider_rect.max.x, y)], stroke);
        }
    }
}

struct GroupTabEntry {
    id: DocumentId,
    title: String,
    modified: bool,
    read_only: bool,
    tooltip: Option<String>,
    shortcut: Option<&'static str>,
}

fn paint_tab_lock_icon(painter: &egui::Painter, c: Pos2, color: Color32) {
    let st = Stroke::new(1.15, color);
    let body = Rect::from_min_max(Pos2::new(c.x - 3.2, c.y - 0.8), Pos2::new(c.x + 3.2, c.y + 4.0));
    painter.rect_stroke(body, egui::CornerRadius::same(1), st, egui::StrokeKind::Inside);
    let shackle = Rect::from_min_max(Pos2::new(c.x - 2.0, c.y - 4.0), Pos2::new(c.x + 2.0, c.y - 0.6));
    painter.line_segment([Pos2::new(shackle.min.x, shackle.max.y), Pos2::new(shackle.min.x, shackle.min.y + 1.2)], st);
    painter.line_segment([Pos2::new(shackle.min.x, shackle.min.y + 1.2), Pos2::new(c.x, shackle.min.y)], st);
    painter.line_segment([Pos2::new(c.x, shackle.min.y), Pos2::new(shackle.max.x, shackle.min.y + 1.2)], st);
    painter.line_segment([Pos2::new(shackle.max.x, shackle.min.y + 1.2), Pos2::new(shackle.max.x, shackle.max.y)], st);
}

fn render_leaf_pane(ui: &mut Ui, rect: Rect, pane_id: PaneId, pass: &mut RenderPass<'_>) {
    let tab_bar_rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, (rect.min.y + TAB_BAR_HEIGHT).min(rect.max.y)));
    let editor_rect = Rect::from_min_max(Pos2::new(rect.min.x, tab_bar_rect.max.y), rect.max);
    pass.geometries.push(LeafGeometry { pane_id, full_rect: rect, tab_bar_rect, editor_rect });

    render_pane_tab_bar(ui, tab_bar_rect, pane_id, pass);

    if editor_rect.width() <= 4.0 || editor_rect.height() <= 4.0 {
        return;
    }

    let Some(pane) = pass.panes.get_mut(&pane_id) else {
        return;
    };
    let is_active = pane_id == pass.active_pane;
    let doc_id = pane.active_doc;
    if doc_id == SETTINGS_DOC_ID {
        let settings_actions = ui
            .scope_builder(UiBuilder::new().max_rect(editor_rect).id_salt(("textcraft_pane_settings", pane_id.0)), |ui| {
                ui.set_clip_rect(editor_rect);
                show_settings_view(ui, &pass.ctx.settings, pass.ctx.palette)
            })
            .inner;
        for action in settings_actions {
            pass.events.push(SplitUiEvent::Settings(action));
        }
        return;
    }
    let Some(doc) = pass.doc_index.get(&doc_id).and_then(|&idx| pass.ctx.documents.get(idx)).or_else(|| pass.ctx.documents.first()) else {
        return;
    };
    let actual_doc_id = doc.id;

    // Render the formatting toolbox strictly inside the active editable document surface
    // (never above tabs, never on Read-Only documents, never on Settings or read-only preview).
    let (canvas_rect, tb_rect_and_snap) = if is_active
        && !doc.read_only
        && let Some(tb_snap) = pass.ctx.toolbar
    {
        let tb_h = toolbar_band_height(tb_snap.config);
        if editor_rect.height() > tb_h + 48.0 {
            if tb_snap.config.position == ToolbarPosition::FloatingBottom {
                let split_y = editor_rect.max.y - tb_h;
                let canvas = Rect::from_min_max(editor_rect.min, Pos2::new(editor_rect.max.x, split_y));
                let tb = Rect::from_min_max(Pos2::new(editor_rect.min.x, split_y), editor_rect.max);
                (canvas, Some((tb, tb_snap)))
            } else {
                let split_y = editor_rect.min.y + tb_h;
                let tb = Rect::from_min_max(editor_rect.min, Pos2::new(editor_rect.max.x, split_y));
                let canvas = Rect::from_min_max(Pos2::new(editor_rect.min.x, split_y), editor_rect.max);
                (canvas, Some((tb, tb_snap)))
            }
        } else {
            (editor_rect, None)
        }
    } else {
        (editor_rect, None)
    };

    if let Some((tb_rect, tb_snap)) = tb_rect_and_snap
        && tb_snap.config.position != ToolbarPosition::FloatingBottom
    {
        let ev = ui
            .scope_builder(UiBuilder::new().max_rect(tb_rect).id_salt(("textcraft_pane_toolbar_top", pane_id.0)), |ui| {
                ui.set_clip_rect(tb_rect);
                show_modern_toolbar(ui, &tb_snap, pass.ctx.palette)
            })
            .inner;
        if let Some(tb_ev) = ev {
            pass.events.push(SplitUiEvent::Toolbar(tb_ev));
        }
    }

    let forced_scroll_y = pane.pending_sync_scroll_y.take();
    let apply_search = pass.ctx.search_doc_id == Some(actual_doc_id);
    let visible_line_filter = pass.ctx.live_filter.and_then(|(fid, lines)| (fid == actual_doc_id).then_some(lines));
    let rainbow_csv_delimiter = if pass.ctx.rainbow_csv_enabled { detect_rainbow_csv_delimiter(doc) } else { None };
    let frame = EditorFrame {
        pane_id: pane_id.0,
        is_active_pane: is_active,
        forced_scroll_y,
        doc_id: actual_doc_id,
        buffer: &doc.buffer,
        syntax_name: &doc.syntax_name,
        read_only: doc.read_only,
        bookmarks: &doc.bookmarks,
        folded_lines: &doc.folded_lines,
        palette: pass.ctx.palette,
        config: pass.ctx.config,
        search_matches: if apply_search { pass.ctx.search_matches } else { &[] },
        active_match: if apply_search { pass.ctx.active_match } else { None },
        visible_line_filter,
        rainbow_csv_delimiter,
    };

    let output = ui
        .scope_builder(UiBuilder::new().max_rect(canvas_rect).id_salt(("textcraft_pane_body", pane_id.0)), |ui| {
            ui.set_clip_rect(canvas_rect);
            show_editor_view(ui, &frame, &mut pane.editor)
        })
        .inner;

    if let Some((tb_rect, tb_snap)) = tb_rect_and_snap
        && tb_snap.config.position == ToolbarPosition::FloatingBottom
    {
        let ev = ui
            .scope_builder(UiBuilder::new().max_rect(tb_rect).id_salt(("textcraft_pane_toolbar_bot", pane_id.0)), |ui| {
                ui.set_clip_rect(tb_rect);
                show_modern_toolbar(ui, &tb_snap, pass.ctx.palette)
            })
            .inner;
        if let Some(tb_ev) = ev {
            pass.events.push(SplitUiEvent::Toolbar(tb_ev));
        }
    }

    let prev_scroll_y = pane.last_scroll_y;
    pane.last_scroll_y = output.scroll_y;
    if forced_scroll_y.is_none() {
        let delta = output.scroll_y - prev_scroll_y;
        if delta.abs() > 0.5 {
            pass.scroll_deltas.push((pane_id, delta));
        }
    }

    if output.activated && !is_active {
        pass.events.push(SplitUiEvent::FocusPane { pane: pane_id, doc_id: actual_doc_id });
    }
    for action in output.actions {
        pass.events.push(SplitUiEvent::Editor { pane: pane_id, doc_id: actual_doc_id, action });
    }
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
    tab_bar_rect: Rect,
    pane_id: PaneId,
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

fn render_pane_tab_bar(ui: &mut Ui, tab_bar_rect: Rect, pane_id: PaneId, pass: &mut RenderPass<'_>) {
    let Some((tab_ids, active_doc, saved_ctx_target)) = pass.panes.get(&pane_id).map(|p| (p.tabs.clone(), p.active_doc, p.tab_context_target)) else {
        return;
    };
    let is_active_pane = pane_id == pass.active_pane;
    let palette = pass.ctx.palette;

    let painter = ui.painter();
    painter.rect_filled(tab_bar_rect, 0.0, palette.chrome_bg);
    painter.line_segment(
        [Pos2::new(tab_bar_rect.min.x, tab_bar_rect.max.y - 0.5), Pos2::new(tab_bar_rect.max.x, tab_bar_rect.max.y - 0.5)],
        Stroke::new(1.0, palette.border),
    );

    let entries: Vec<GroupTabEntry> = tab_ids
        .iter()
        .filter_map(|&id| {
            if id == SETTINGS_DOC_ID {
                return Some(GroupTabEntry {
                    id: SETTINGS_DOC_ID,
                    title: tr("Settings").to_owned(),
                    modified: false,
                    read_only: false,
                    tooltip: Some(tr("Settings").to_owned()),
                    shortcut: Some("Ctrl+,"),
                });
            }
            pass.doc_index.get(&id).and_then(|&idx| pass.ctx.documents.get(idx)).map(|doc| {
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
                    tooltip: tip,
                    shortcut: None,
                }
            })
        })
        .collect();
    let source = keyed(&entries, |entry: &GroupTabEntry| entry.id).with_text(|entry| std::borrow::Cow::Borrowed(entry.title.as_str()));

    let mut new_tab_clicked = false;
    let mut strip_out = None;
    let show_switcher = entries.len() > 1;
    let active_controls = if is_active_pane && active_doc != SETTINGS_DOC_ID { pass.ctx.pane_controls } else { None };
    let controls_w = active_controls.as_ref().map_or(0.0, measure_pane_view_controls_width);
    let right_controls_total = (if show_switcher { 32.0 } else { 6.0 }) + if controls_w > 0.0 { controls_w + 8.0 } else { 0.0 };
    let trailing_reserve = right_controls_total + 28.0;
    let strip_rect =
        Rect::from_min_max(tab_bar_rect.min, Pos2::new((tab_bar_rect.max.x - trailing_reserve).max(tab_bar_rect.min.x + 48.0), tab_bar_rect.max.y));
    let _ = ui.scope_builder(UiBuilder::new().max_rect(strip_rect).id_salt(("textcraft_pane_tabs", pane_id.0)), |ui| {
        ui.set_clip_rect(strip_rect);
        let mut strip =
            TabStrip::new(format!("Documents {}", pane_id.0)).can_close(|_| true).reorder(ReorderRule::new()).drag_preview(RowPreview::None);
        if entries.iter().any(|e| e.id == active_doc) {
            strip = strip.shown(active_doc);
        }
        let out = strip.show_items(ui, &source, &mut |key, _| {
            let Some(entry) = entries.iter().find(|e| e.id == *key) else {
                return Tab::new("").closable(false);
            };
            let mut tab = Tab::new(entry.title.clone()).closable(true);
            if entry.modified {
                tab = tab.modified();
            }
            tab
        });

        // Paint a crisp 2px ArtCraft accent top bar on the active tab (unified accent_solid on
        // active pane, muted divider on inactive split panes), plus a subtle 10px monochrome lock
        // badge directly on any read-only tab (replacing the displaced bottom-left Read-Only tag).
        if let Some((_, tab_rect)) = out.tab_rects.iter().find(|(id, _)| *id == active_doc) {
            let accent = if is_active_pane || !pass.is_split { palette.accent_solid } else { palette.border };
            let bar = Rect::from_min_size(tab_rect.min, Vec2::new(tab_rect.width(), 2.0));
            ui.painter().rect_filled(bar, 0.0, accent);
        }
        for (doc_id, tab_rect) in &out.tab_rects {
            if entries.iter().any(|e| e.id == *doc_id && e.read_only) {
                let lock_center = Pos2::new(tab_rect.min.x + 8.5, tab_rect.center().y + 0.5);
                let lock_color = if *doc_id == active_doc { palette.accent_text } else { palette.text_muted };
                paint_tab_lock_icon(ui.painter(), lock_center, lock_color);
            }
        }

        strip_out = Some(out);
    });

    // Show Codex dark pill tooltip on hovered tab (full file path or Settings shortcut),
    // replacing craft-ui's legacy light tooltip bubble completely.
    if let Some(out) = strip_out.as_ref()
        && pass.drag_start.is_none()
        && let Some(hover_pos) = ui.ctx().pointer_hover_pos()
        && let Some((doc_id, tab_rect)) = out.tab_rects.iter().find(|(_, r)| r.contains(hover_pos))
        && let Some(entry) = entries.iter().find(|e| e.id == *doc_id)
        && let Some(tip) = &entry.tooltip
    {
        let tip_id = ui.make_persistent_id(("textcraft_tab_tooltip", pane_id.0, doc_id.0));
        show_codex_tooltip_rect(ui, tip_id, *tab_rect, tip, entry.shortcut, TooltipPlacement::Below, palette);
    }

    // Place the `+` New Tab button immediately after the last tab (like browsers / VS Code),
    // clamped cleanly before the right-aligned pane view controls & Open Tabs switcher chevron.
    if let Some(out) = strip_out.as_ref() {
        let plus_clamp_right = tab_bar_rect.max.x - right_controls_total - 26.0;
        let plus_left =
            out.tab_rects.last().map_or(tab_bar_rect.min.x + 6.0, |(_, r)| r.max.x + 5.0).min(plus_clamp_right.max(tab_bar_rect.min.x + 4.0));
        let plus_rect = Rect::from_center_size(Pos2::new(plus_left + 12.0, tab_bar_rect.center().y), Vec2::splat(24.0));
        let plus_id = ui.make_persistent_id(("textcraft_new_tab_btn", pane_id.0));
        let plus_resp = ui.interact(plus_rect, plus_id, Sense::click());
        plus_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("New Tab")));
        if plus_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            paint_smooth_rounded_rect(ui.painter(), plus_rect, UiRadius::SM, palette.hover_bg, Stroke::NONE);
        }
        let ink = if plus_resp.hovered() { palette.text_normal } else { palette.text_muted };
        let c = plus_rect.center();
        let stroke = Stroke::new(1.45, ink);
        ui.painter().line_segment([Pos2::new(c.x - 4.8, c.y), Pos2::new(c.x + 4.8, c.y)], stroke);
        ui.painter().line_segment([Pos2::new(c.x, c.y - 4.8), Pos2::new(c.x, c.y + 4.8)], stroke);
        show_codex_tooltip_placed(ui, &plus_resp, tr("New Tab"), Some("Ctrl+N"), TooltipPlacement::Below, palette);
        if plus_resp.clicked() {
            new_tab_clicked = true;
        }
    }

    // Document-level view controls (`Source | Split | Live`, `Focus`, `Outline`) anchored on the right of the active tab bar.
    if let Some(ctrl) = active_controls
        && controls_w > 0.0
    {
        let ctrl_right = if show_switcher { tab_bar_rect.max.x - 34.0 } else { tab_bar_rect.max.x - 8.0 };
        if let Some(ev) = show_pane_view_controls(ui, ctrl_right, tab_bar_rect.center().y, &ctrl, palette) {
            pass.events.push(SplitUiEvent::PaneViewControl(ev));
        }
    }

    // Searchable Open Tabs quick switcher (`▾`) anchored cleanly at the right edge of the tab bar.
    if show_switcher && let Some(picked_doc) = render_open_tabs_switcher(ui, tab_bar_rect, pane_id, &entries, active_doc, palette) {
        pass.events.push(SplitUiEvent::SelectTab { pane: pane_id, doc_id: picked_doc });
    }

    if new_tab_clicked {
        pass.events.push(SplitUiEvent::NewTabInPane(pane_id));
    }

    let Some(out) = strip_out else {
        return;
    };

    // Detect pointer press on any tab rect to drive active drag-to-split hover previews.
    let (primary_pressed, press_pos) = ui.ctx().input(|i| (i.pointer.primary_pressed(), i.pointer.interact_pos()));
    if primary_pressed
        && let Some(pos) = press_pos
        && let Some((doc_id, _)) = out.tab_rects.iter().find(|(_, r)| r.contains(pos))
    {
        pass.drag_start = Some(ActiveTabDrag { source_pane: pane_id, doc_id: *doc_id, origin: pos, torn_out: false });
    }

    // Track per-group tab right-click context menu target and unified edge-aware trigger position.
    let mut ctx_target = saved_ctx_target;
    let mut tab_ctx_trigger: Option<Pos2> = None;
    let mut bar_ctx_trigger: Option<Pos2> = None;
    let click_pos = ui.ctx().pointer_latest_pos().or_else(|| out.response.response.interact_pointer_pos()).unwrap_or(tab_bar_rect.center());
    if let Some(req) = &out.menu {
        ctx_target = Some(req.key);
        tab_ctx_trigger = Some(click_pos);
    } else if out.response.response.secondary_clicked() {
        ctx_target = None;
        bar_ctx_trigger = Some(click_pos);
    }
    if let Some(pane) = pass.panes.get_mut(&pane_id) {
        pane.tab_context_target = ctx_target;
    }

    if let Some(target_id) = ctx_target
        && let Some(pos_in_group) = tab_ids.iter().position(|&id| id == target_id)
        && let Some(doc) = pass.ctx.documents.iter().find(|d| d.id == target_id)
    {
        let info = TabContextInfo {
            doc_id: target_id,
            is_active: pass.ctx.search_doc_id == Some(target_id),
            has_path: doc.path.is_some(),
            read_only: doc.read_only,
            has_others: pass.ctx.documents.len() > 1,
            has_tabs_to_right: pos_in_group + 1 < tab_ids.len(),
        };
        if let Some(action) = show_tab_context_menu(ui, tab_ctx_trigger, &info, palette) {
            pass.events.push(SplitUiEvent::TabContext { pane: pane_id, action });
        }
    } else if let Some(action) = show_tab_bar_context_menu(ui, bar_ctx_trigger, palette) {
        pass.events.push(SplitUiEvent::TabBarContext { pane: pane_id, action });
    }

    for event in out.response.events {
        match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                if let Some(&id) = keys.last() {
                    pass.events.push(SplitUiEvent::SelectTab { pane: pane_id, doc_id: id });
                }
            }
            CollectionEvent::Reorder(edit) => {
                if let (Some(moved), true) = (edit.value(), matches!(edit, EditEvent::Set { .. } | EditEvent::Commit { .. })) {
                    let remaining: Vec<DocumentId> = entries.iter().map(|e| e.id).filter(|id| !moved.keys.contains(id)).collect();
                    let before = remaining.get(moved.to).copied();
                    if let Some(pane) = pass.panes.get_mut(&pane_id) {
                        for &doc_id in &moved.keys {
                            pane.reorder_tab(doc_id, before);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    for id in out.closed {
        pass.events.push(SplitUiEvent::CloseTab { pane: pane_id, doc_id: id });
    }
    if let Some(id) = out.picked {
        pass.events.push(SplitUiEvent::SelectTab { pane: pane_id, doc_id: id });
    }
    if out.empty_double {
        pass.events.push(SplitUiEvent::NewTabInPane(pane_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_all_four_directions_and_collapse_cleanly() {
        let d1 = DocumentId(1);
        let d2 = DocumentId(2);
        let d3 = DocumentId(3);
        let mut ws = SplitWorkspace::new(vec![d1, d2, d3], d1);
        assert!(!ws.is_split());
        assert_eq!(ws.pane_count(), 1);

        let p_right = ws.split_active(SplitDirection::Right, d2);
        let p_down = ws.split_active(SplitDirection::Down, d1);
        let p_left = ws.split_active(SplitDirection::Left, d3);
        let p_up = ws.split_active(SplitDirection::Up, d2);
        assert_eq!(ws.pane_count(), 5);
        assert_eq!(ws.active_pane(), p_up);

        assert!(ws.close_pane(p_up).is_some());
        assert!(ws.close_pane(p_left).is_some());
        assert!(ws.close_pane(p_down).is_some());
        assert!(ws.close_pane(p_right).is_some());
        assert_eq!(ws.pane_count(), 1);
        assert!(!ws.is_split());
        assert!(ws.close_pane(ws.active_pane()).is_none());
    }

    #[test]
    fn drag_move_tab_creates_split_and_merge_cancels_split() {
        let d1 = DocumentId(10);
        let d2 = DocumentId(20);
        let mut ws = SplitWorkspace::new(vec![d1, d2], d1);
        let p1 = ws.active_pane();

        // Dragging d2 to the right edge moves d2 out of p1 into a new split group p2.
        let _ = ws.move_tab_to_split(p1, d2, p1, SplitDirection::Right);
        assert_eq!(ws.pane_count(), 2);
        let p2 = ws.active_pane();
        assert_ne!(p1, p2);
        assert_eq!(ws.doc_view_count(d1), 1);
        assert_eq!(ws.doc_view_count(d2), 1);

        // Dragging d2 back into p1 empties p2 and automatically cancels split mode!
        let _ = ws.move_tab_to_pane(p2, d2, p1);
        assert_eq!(ws.pane_count(), 1);
        assert!(!ws.is_split());
        assert_eq!(ws.active_doc_id(), Some(d2));
    }

    #[test]
    fn sync_view_closing_one_pane_keeps_sibling_open() {
        let d1 = DocumentId(100);
        let mut ws = SplitWorkspace::new(vec![d1], d1);
        let p1 = ws.active_pane();
        let p2 = ws.split_active(SplitDirection::Right, d1);
        assert_eq!(ws.doc_view_count(d1), 2);

        // Closing d1 in p2 removes the sync view and collapses p2 without closing d1 in the engine.
        assert!(!ws.close_tab_in_pane(p2, d1));
        assert_eq!(ws.pane_count(), 1);
        assert_eq!(ws.active_pane(), p1);
        // Closing d1 in the final remaining pane signals the engine to close the document.
        assert!(ws.close_tab_in_pane(p1, d1));
    }
}
