//! Tab-strip-level split groups with active drag-to-split hover drop zones and Sync View support.
//!
//! Splitting starts directly at the tab bar: every split group owns its own [`TabStrip`], active
//! document, and [`EditorViewState`], so entering or leaving split mode never shifts the editor
//! vertically. Dragging a tab out of a tab bar highlights Left / Right / Top / Bottom split zones
//! or a target group's center/tab-bar merge zone; dropping into another group automatically
//! collapses an emptied source group to cancel split cleanly.

use std::collections::{HashMap, HashSet};

use craft_behavior::{Cursor, CursorIcon, CursorPriority};
use egui::{Align2, Area, Color32, FontId, Order, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2};
use textcraft_engine::{Document, DocumentId};
use textcraft_search::MatchSpan;

use crate::context_menus::{TabBarContextAction, TabContextAction, TabContextInfo, show_tab_bar_context_menu, show_tab_context_menu};
use crate::dropdown::{DropdownConfig, DropdownEntry, PopupPlacement, RowHighlight, is_dropdown_open, show_dropdown_popup, toggle_dropdown};
use crate::editor_view::{EditorAction, EditorConfig, EditorFrame, EditorViewState, show_editor_view};
use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::{EditorPalette, blend_rgb};
use crate::settings_view::{SETTINGS_DOC_ID, SettingsAction, SettingsSnapshot, show_settings_view};
use crate::toolbar::ToolbarEvent;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed, show_codex_tooltip_rect};
use crate::ui_kit::{UiRadius, paint_down_chevron, paint_smooth_rounded_rect};

const SPLITTER_HIT_THICKNESS: f32 = 6.0;
/// Height of every split pane's Search-Studio-styled pill tab header row in logical points.
pub const TAB_BAR_HEIGHT: f32 = 36.0;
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
    pinned_tabs: HashSet<DocumentId>,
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
        Self {
            root: SplitNode::Leaf(first),
            active_pane: first,
            panes,
            pinned_tabs: HashSet::new(),
            next_id: 2,
            drag: None,
            sync_scroll: false,
            drag_to_split: true,
        }
    }

    /// Returns `true` when `doc_id` is pinned to the leading edge of tab strips.
    #[must_use]
    pub fn is_pinned(&self, doc_id: DocumentId) -> bool {
        self.pinned_tabs.contains(&doc_id)
    }

    /// Sets whether `doc_id` is pinned and re-partitions all pane tab lists so pinned tabs always
    /// remain cleanly grouped on the left.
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
        for pane in self.panes.values_mut() {
            let mut pinned = Vec::new();
            let mut regular = Vec::new();
            for &id in &pane.tabs {
                if self.pinned_tabs.contains(&id) {
                    pinned.push(id);
                } else {
                    regular.push(id);
                }
            }
            pinned.extend(regular);
            pane.tabs = pinned;
        }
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

    /// Returns the primary (first/leading) leaf [`PaneId`] whose tab strip lives in the top TitleBar.
    #[must_use]
    pub fn primary_pane(&self) -> PaneId {
        let mut leaves = Vec::new();
        self.root.collect_leaves(&mut leaves);
        leaves.first().copied().unwrap_or(self.active_pane)
    }

    /// Returns the [`DocumentId`] currently active in the focused pane.
    #[must_use]
    pub fn active_doc_id(&self) -> Option<DocumentId> {
        self.panes.get(&self.active_pane).map(|p| p.active_doc)
    }

    /// Read-only access to the active pane's [`EditorViewState`].
    #[must_use]
    pub fn active_editor(&self) -> Option<&EditorViewState> {
        self.panes.get(&self.active_pane).map(|p| &p.editor)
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
        self.pinned_tabs.retain(|id| *id == SETTINGS_DOC_ID || valid_ids.contains(id));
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
    /// User toggled the pinned state of a tab directly from its pin icon.
    TogglePinTab(DocumentId),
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
    /// Live settings snapshot for rendering any open Settings tab (`None` when no Settings tab is open).
    pub settings: Option<SettingsSnapshot>,
}

struct LeafGeometry {
    pane_id: PaneId,
    full_rect: Rect,
    tab_bar_rect: Rect,
    editor_rect: Rect,
}

struct RenderPass<'a> {
    panes: &'a mut HashMap<PaneId, PaneState>,
    pinned_tabs: &'a HashSet<DocumentId>,
    active_pane: PaneId,
    primary_pane: PaneId,
    primary_tab_bar_rect: Option<Rect>,
    is_split: bool,
    ctx: &'a SplitRenderContext<'a>,
    doc_index: HashMap<DocumentId, usize>,
    events: Vec<SplitUiEvent>,
    scroll_deltas: Vec<(PaneId, f32)>,
    geometries: Vec<LeafGeometry>,
    drag_start: Option<ActiveTabDrag>,
}

const PRIMARY_TAB_BAR_RECT_KEY: &str = "textcraft_primary_tab_bar_rect";

/// Renders the entire tab-strip-level split workspace and interactive drag-to-split hover overlay.
pub fn show_split_workspace(ui: &mut Ui, workspace: &mut SplitWorkspace, ctx: &SplitRenderContext<'_>) -> Vec<SplitUiEvent> {
    let total_rect = ui.available_rect_before_wrap();
    if ui.is_sizing_pass() {
        let _ = ui.allocate_rect(total_rect, Sense::hover());
        return Vec::new();
    }

    let active_pane = workspace.active_pane;
    let primary_pane = workspace.primary_pane();
    let primary_tab_bar_rect = ui.ctx().data(|d| d.get_temp::<Rect>(egui::Id::NULL.with(PRIMARY_TAB_BAR_RECT_KEY)));
    let is_split = workspace.is_split();
    let doc_index: HashMap<DocumentId, usize> = ctx.documents.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
    let mut root = std::mem::replace(&mut workspace.root, SplitNode::Leaf(active_pane));
    let mut pass = RenderPass {
        panes: &mut workspace.panes,
        pinned_tabs: &workspace.pinned_tabs,
        active_pane,
        primary_pane,
        primary_tab_bar_rect,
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

/// Renders the primary pane's Pill Tab Bar compactly inline inside the top window TitleBar,
/// allocating only the natural width of its tabs + `+` + switcher (capped at `max_width`) so the
/// remaining top bar stays free for native window dragging and caption buttons.
pub fn show_primary_tab_bar_in_titlebar(
    ui: &mut Ui,
    max_width: f32,
    bar_height: f32,
    workspace: &mut SplitWorkspace,
    ctx: &SplitRenderContext<'_>,
) -> Vec<SplitUiEvent> {
    let primary_pane = workspace.primary_pane();
    let active_pane = workspace.active_pane;
    let is_split = workspace.is_split();
    let doc_index: HashMap<DocumentId, usize> = ctx.documents.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
    let mut pass = RenderPass {
        panes: &mut workspace.panes,
        pinned_tabs: &workspace.pinned_tabs,
        active_pane,
        primary_pane,
        primary_tab_bar_rect: None,
        is_split,
        ctx,
        doc_index,
        events: Vec::new(),
        scroll_deltas: Vec::new(),
        geometries: Vec::new(),
        drag_start: None,
    };

    let tab_ids = pass.panes.get(&primary_pane).map(|p| p.tabs.clone()).unwrap_or_default();
    let entries = collect_tab_entries(&tab_ids, &pass);
    let show_switcher = entries.len() > 1;
    let pinned_count = entries.iter().filter(|e| e.pinned).count();
    let tab_widths = compute_pill_tab_widths(ui, &entries, (max_width - 72.0).max(110.0));
    let tabs_sum: f32 = tab_widths.iter().sum();
    let gaps = entries.len().saturating_sub(1) as f32 * 4.0;
    let pin_sep = if pinned_count > 0 && pinned_count < entries.len() { 11.0 } else { 0.0 };
    let trailing_controls = 34.0 + if show_switcher { 28.0 } else { 0.0 };
    let desired_w = (tabs_sum + gaps + pin_sep + trailing_controls + 12.0).clamp(120.0, max_width.max(120.0));

    let (tab_bar_rect, _) = ui.allocate_exact_size(Vec2::new(desired_w, bar_height), Sense::hover());
    if ui.is_sizing_pass() {
        return Vec::new();
    }
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with(PRIMARY_TAB_BAR_RECT_KEY), tab_bar_rect));
    render_pane_tab_bar(ui, tab_bar_rect, primary_pane, true, &mut pass);
    if workspace.drag_to_split
        && workspace.drag.is_none()
        && let Some(started) = pass.drag_start
    {
        workspace.drag = Some(started);
    }
    pass.events
}

/// Renders ONLY the active pane's editor body inside `editor_rect` (used by unified single-pane
/// Markdown Split Preview so Source Editor and Live Preview sit evenly beneath the shared top Tab Bar).
pub fn show_active_editor_body_only(
    ui: &mut Ui,
    editor_rect: Rect,
    workspace: &mut SplitWorkspace,
    ctx: &SplitRenderContext<'_>,
) -> Vec<SplitUiEvent> {
    if ui.is_sizing_pass() || editor_rect.width() <= 4.0 || editor_rect.height() <= 4.0 {
        let _ = ui.allocate_rect(editor_rect, Sense::hover());
        return Vec::new();
    }
    let active_pane = workspace.active_pane;
    let primary_pane = workspace.primary_pane();
    let is_split = workspace.is_split();
    let doc_index: HashMap<DocumentId, usize> = ctx.documents.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
    let mut pass = RenderPass {
        panes: &mut workspace.panes,
        pinned_tabs: &workspace.pinned_tabs,
        active_pane,
        primary_pane,
        primary_tab_bar_rect: None,
        is_split,
        ctx,
        doc_index,
        events: Vec::new(),
        scroll_deltas: Vec::new(),
        geometries: Vec::new(),
        drag_start: None,
    };
    render_leaf_body(ui, editor_rect, active_pane, &mut pass);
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

    // Crisp 1px internal divider separating flush split panes inside the unified rounded sheet;
    // widens to a 2px accent line on hover/drag.
    let painter = ui.painter();
    let stroke = if active { Stroke::new(2.0, palette.accent_solid) } else { Stroke::new(1.0, palette.card_divider) };
    match axis {
        SplitAxis::Horizontal => {
            let x = divider_rect.center().x.round();
            painter.line_segment([Pos2::new(x, divider_rect.min.y), Pos2::new(x, divider_rect.max.y)], stroke);
        }
        SplitAxis::Vertical => {
            let y = divider_rect.center().y.round();
            painter.line_segment([Pos2::new(divider_rect.min.x, y), Pos2::new(divider_rect.max.x, y)], stroke);
        }
    }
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

const SUB_TAB_BAR_HEIGHT: f32 = 34.0;

fn render_leaf_pane(ui: &mut Ui, rect: Rect, pane_id: PaneId, pass: &mut RenderPass<'_>) {
    let palette = pass.ctx.palette;
    let body_fill = if pass.panes.get(&pane_id).is_some_and(|p| p.active_doc == SETTINGS_DOC_ID) { palette.card_bg } else { palette.editor_bg };
    ui.painter().rect_filled(rect, 0.0, body_fill);

    if pane_id == pass.primary_pane {
        // Primary pane's tab strip already lives at the very top of the unified sheet (TitleBar).
        let tab_bar_rect = pass.primary_tab_bar_rect.unwrap_or(Rect::NOTHING);
        pass.geometries.push(LeafGeometry { pane_id, full_rect: rect, tab_bar_rect, editor_rect: rect });
        render_leaf_body(ui, rect, pane_id, pass);
        return;
    }

    // Secondary split pane: sleek flush sub-tab strip directly at the top of its own region.
    let tab_bar_rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, (rect.min.y + SUB_TAB_BAR_HEIGHT).min(rect.max.y)));
    ui.painter().rect_filled(tab_bar_rect, 0.0, palette.island_header_bg);
    ui.painter().line_segment(
        [Pos2::new(tab_bar_rect.min.x, tab_bar_rect.max.y - 0.5), Pos2::new(tab_bar_rect.max.x, tab_bar_rect.max.y - 0.5)],
        Stroke::new(1.0, palette.card_divider),
    );
    let editor_rect = Rect::from_min_max(Pos2::new(rect.min.x, tab_bar_rect.max.y), rect.max);
    pass.geometries.push(LeafGeometry { pane_id, full_rect: rect, tab_bar_rect, editor_rect });

    render_pane_tab_bar(ui, tab_bar_rect, pane_id, false, pass);
    render_leaf_body(ui, editor_rect, pane_id, pass);
}

fn render_leaf_body(ui: &mut Ui, editor_rect: Rect, pane_id: PaneId, pass: &mut RenderPass<'_>) {
    if editor_rect.width() <= 4.0 || editor_rect.height() <= 4.0 {
        return;
    }

    let Some(pane) = pass.panes.get_mut(&pane_id) else {
        return;
    };
    let is_active = pane_id == pass.active_pane;
    let doc_id = pane.active_doc;
    if doc_id == SETTINGS_DOC_ID {
        if let Some(settings_snap) = pass.ctx.settings.as_ref() {
            let settings_actions = ui
                .scope_builder(UiBuilder::new().max_rect(editor_rect).id_salt(("textcraft_pane_settings", pane_id.0)), |ui| {
                    ui.set_clip_rect(editor_rect);
                    show_settings_view(ui, settings_snap, pass.ctx.palette)
                })
                .inner;
            for action in settings_actions {
                pass.events.push(SplitUiEvent::Settings(action));
            }
        }
        return;
    }
    let Some(doc) = pass.doc_index.get(&doc_id).and_then(|&idx| pass.ctx.documents.get(idx)).or_else(|| pass.ctx.documents.first()) else {
        return;
    };
    let actual_doc_id = doc.id;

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
        .scope_builder(UiBuilder::new().max_rect(editor_rect).id_salt(("textcraft_pane_body", pane_id.0)), |ui| {
            ui.set_clip_rect(editor_rect);
            show_editor_view(ui, &frame, &mut pane.editor)
        })
        .inner;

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

fn render_pane_tab_bar(ui: &mut Ui, tab_bar_rect: Rect, pane_id: PaneId, in_titlebar: bool, pass: &mut RenderPass<'_>) {
    let Some((tab_ids, active_doc, saved_ctx_target)) = pass.panes.get(&pane_id).map(|p| (p.tabs.clone(), p.active_doc, p.tab_context_target)) else {
        return;
    };
    let is_active_pane = pane_id == pass.active_pane;
    let palette = pass.ctx.palette;

    let entries = collect_tab_entries(&tab_ids, pass);
    let show_switcher = entries.len() > 1;
    let right_controls_total = if show_switcher { 30.0 } else { 4.0 };
    let left_pad = if in_titlebar { 4.0 } else { 6.0 };
    let strip_rect = Rect::from_min_max(
        Pos2::new(tab_bar_rect.min.x + left_pad, tab_bar_rect.min.y),
        Pos2::new((tab_bar_rect.max.x - right_controls_total).max(tab_bar_rect.min.x + 48.0), tab_bar_rect.max.y),
    );

    let mut new_tab_clicked = false;
    let mut tab_rects: Vec<(DocumentId, Rect)> = Vec::with_capacity(entries.len());
    let mut ctx_target = saved_ctx_target;
    let mut tab_ctx_trigger: Option<Pos2> = None;
    let mut bar_ctx_trigger: Option<Pos2> = None;
    let mut hovered_tab: Option<(DocumentId, Rect)> = None;
    let mut reorder_req: Option<(DocumentId, Option<DocumentId>)> = None;

    let tab_widths = compute_pill_tab_widths(ui, &entries, (strip_rect.width() - 34.0).max(80.0));
    let pinned_count = entries.iter().filter(|e| e.pinned).count();

    let _ = ui.scope_builder(UiBuilder::new().max_rect(strip_rect).id_salt(("textcraft_pill_tabs", pane_id.0)), |ui| {
        ui.set_clip_rect(strip_rect);
        ScrollArea::horizontal()
            .id_salt(("textcraft_pill_tabs_scroll", pane_id.0))
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (idx, entry) in entries.iter().enumerate() {
                        if idx == pinned_count && pinned_count > 0 {
                            let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(7.0, 22.0), Sense::hover());
                            let x = sep_rect.center().x.round();
                            ui.painter().line_segment(
                                [Pos2::new(x, sep_rect.min.y + 3.0), Pos2::new(x, sep_rect.max.y - 3.0)],
                                Stroke::new(1.0, palette.card_divider),
                            );
                        }
                        let w = tab_widths.get(idx).copied().unwrap_or(128.0);
                        let is_active = entry.id == active_doc;
                        let pill_out = paint_pill_tab(ui, pane_id, entry, w, is_active, is_active_pane || !pass.is_split, palette);
                        tab_rects.push((entry.id, pill_out.rect));
                        if pill_out.hovered {
                            hovered_tab = Some((entry.id, pill_out.rect));
                        }
                        if pill_out.toggle_pin {
                            pass.events.push(SplitUiEvent::TogglePinTab(entry.id));
                        } else if pill_out.closed {
                            pass.events.push(SplitUiEvent::CloseTab { pane: pane_id, doc_id: entry.id });
                        } else if pill_out.selected {
                            pass.events.push(SplitUiEvent::SelectTab { pane: pane_id, doc_id: entry.id });
                        }
                        if let Some(pos) = pill_out.right_clicked {
                            ctx_target = Some(entry.id);
                            tab_ctx_trigger = Some(pos);
                        }
                        if let Some(origin) = pill_out.drag_started {
                            pass.drag_start = Some(ActiveTabDrag { source_pane: pane_id, doc_id: entry.id, origin, torn_out: false });
                        }
                    }

                    // Inline `+` New Tab pill right after the last tab.
                    let (plus_rect, plus_resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                    plus_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("New Tab")));
                    if plus_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        paint_smooth_rounded_rect(ui.painter(), plus_rect, UiRadius::CONTROL, palette.card_row_hover_bg, Stroke::NONE);
                    }
                    let ink = if plus_resp.hovered() { palette.text_normal } else { palette.text_muted };
                    paint_lucide_icon(ui.ctx(), ui.painter(), plus_rect.center(), 14.0, LucideIcon::Plus, ink);
                    show_codex_tooltip_placed(ui, &plus_resp, tr("New Tab"), Some("Ctrl+N"), TooltipPlacement::Below, palette);
                    if plus_resp.clicked() {
                        new_tab_clicked = true;
                    }
                });
            });
    });

    // Empty-strip double-click opens a new tab; right-click opens the tab bar menu (sub-tab bars only,
    // since the top TitleBar owns empty-space window dragging).
    let empty_left = tab_rects.last().map_or(strip_rect.min.x, |(_, r)| r.max.x + 32.0).min(strip_rect.max.x);
    if !in_titlebar && strip_rect.max.x - empty_left > 8.0 {
        let empty_rect = Rect::from_min_max(Pos2::new(empty_left, tab_bar_rect.min.y), Pos2::new(strip_rect.max.x, tab_bar_rect.max.y));
        let empty_resp = ui.interact(empty_rect, ui.make_persistent_id(("textcraft_tabbar_empty", pane_id.0)), Sense::click());
        if empty_resp.double_clicked() {
            new_tab_clicked = true;
        } else if empty_resp.secondary_clicked() {
            ctx_target = None;
            bar_ctx_trigger = ui.ctx().pointer_latest_pos().or(Some(empty_rect.center()));
        }
    }

    // Horizontal in-strip drag-to-reorder (respects pinned/unpinned partition boundary).
    if let Some(drag) = pass.drag_start
        && drag.source_pane == pane_id
        && let Some(ptr) = ui.ctx().pointer_interact_pos()
        && tab_bar_rect.contains(ptr)
    {
        let drag_pinned = pass.pinned_tabs.contains(&drag.doc_id);
        for &(other_id, other_rect) in &tab_rects {
            if other_id != drag.doc_id && pass.pinned_tabs.contains(&other_id) == drag_pinned && other_rect.contains(ptr) {
                let before =
                    if ptr.x < other_rect.center().x { Some(other_id) } else { tab_ids.iter().skip_while(|&&id| id != other_id).nth(1).copied() };
                reorder_req = Some((drag.doc_id, before));
                break;
            }
        }
    }
    if let Some((doc_id, before)) = reorder_req
        && let Some(pane) = pass.panes.get_mut(&pane_id)
    {
        pane.reorder_tab(doc_id, before);
    }

    // Show Codex dark pill tooltip on hovered tab (full path or Settings shortcut).
    if pass.drag_start.is_none()
        && let Some((doc_id, tab_rect)) = hovered_tab
        && let Some(entry) = entries.iter().find(|e| e.id == doc_id)
        && let Some(tip) = &entry.tooltip
    {
        let tip_id = ui.make_persistent_id(("textcraft_tab_tooltip", pane_id.0, doc_id.0));
        show_codex_tooltip_rect(ui, tip_id, tab_rect, tip, entry.shortcut, TooltipPlacement::Below, palette);
    }

    // Searchable Open Tabs quick switcher (`▾`) anchored cleanly at the right edge of the header.
    if show_switcher && let Some(picked_doc) = render_open_tabs_switcher(ui, tab_bar_rect, pane_id, &entries, active_doc, palette) {
        pass.events.push(SplitUiEvent::SelectTab { pane: pane_id, doc_id: picked_doc });
    }

    if new_tab_clicked {
        pass.events.push(SplitUiEvent::NewTabInPane(pane_id));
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
            is_pinned: pass.pinned_tabs.contains(&target_id),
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
}

fn collect_tab_entries(tab_ids: &[DocumentId], pass: &RenderPass<'_>) -> Vec<GroupTabEntry> {
    tab_ids
        .iter()
        .filter_map(|&id| {
            let pinned = pass.pinned_tabs.contains(&id);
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
    drag_started: Option<Pos2>,
}

fn paint_pill_tab(
    ui: &mut Ui,
    pane_id: PaneId,
    entry: &GroupTabEntry,
    width: f32,
    is_active: bool,
    pane_focused: bool,
    palette: &EditorPalette,
) -> TabPillOutcome {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::click_and_drag());
    let tab_hovered = resp.hovered() || ui.ctx().pointer_hover_pos().is_some_and(|p| rect.contains(p));

    // Reserve dedicated right-aligned hit zone for Close (`×`) on unpinned tabs, or left Pin zone on pinned tabs.
    let close_rect = (!entry.pinned).then(|| Rect::from_center_size(Pos2::new(rect.max.x - 13.0, rect.center().y), Vec2::splat(20.0)));
    let pin_rect = entry.pinned.then(|| Rect::from_center_size(Pos2::new(rect.min.x + 14.0, rect.center().y), Vec2::splat(20.0)));

    let close_resp = close_rect.map(|r| ui.interact(r, ui.make_persistent_id(("pill_tab_close", pane_id.0, entry.id.0)), Sense::click()));
    let pin_resp = pin_rect.map(|r| ui.interact(r, ui.make_persistent_id(("pill_tab_pin", pane_id.0, entry.id.0)), Sense::click()));
    let close_hovered = close_resp.as_ref().is_some_and(egui::Response::hovered);
    let pin_hovered = pin_resp.as_ref().is_some_and(egui::Response::hovered);

    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, is_active, entry.title.as_str()));
    if tab_hovered || close_hovered || pin_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    // Elevated Search-Studio pill surface: pure white card pill (Light) or lifted slate pill (Dark) when active.
    if is_active {
        let active_fill = if palette.is_dark { blend_rgb(palette.card_bg, Color32::WHITE, 0.08) } else { palette.card_bg };
        let active_border = if pane_focused { palette.control_border } else { palette.card_divider };
        if !palette.is_dark {
            paint_smooth_rounded_rect(
                ui.painter(),
                rect.translate(Vec2::new(0.0, 1.0)),
                UiRadius::CONTROL,
                Color32::from_black_alpha(9),
                Stroke::NONE,
            );
        }
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, active_fill, Stroke::new(1.0, active_border));
    } else if tab_hovered {
        paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, palette.card_row_hover_bg, Stroke::NONE);
    }

    // Left leading indicator: clickable Pin icon (pinned tab) or subtle Lock icon (read-only tab).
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

    // Title text cleanly clipped before right-aligned close button (or right edge on pinned tabs).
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

    // Strictly right-aligned close button (`×`) with crisp rounded hover background pill!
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
    let drag_started = (!close_hovered && !pin_hovered && resp.drag_started()).then(|| ui.ctx().pointer_interact_pos().unwrap_or(rect.center()));

    TabPillOutcome { rect, selected, closed, toggle_pin, hovered: tab_hovered && !close_hovered && !pin_hovered, right_clicked, drag_started }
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

    #[test]
    fn pin_tabs_lock_to_leading_edge_and_toggle_cleanly() {
        let d1 = DocumentId(1);
        let d2 = DocumentId(2);
        let d3 = DocumentId(3);
        let mut ws = SplitWorkspace::new(vec![d1, d2, d3], d1);
        assert!(!ws.is_pinned(d3));
        assert!(ws.toggle_pin(d3));
        assert!(ws.is_pinned(d3));
        assert_eq!(ws.panes.get(&ws.active_pane()).map(|p| p.tabs.clone()), Some(vec![d3, d1, d2]));

        assert!(ws.toggle_pin(d2));
        assert_eq!(ws.panes.get(&ws.active_pane()).map(|p| p.tabs.clone()), Some(vec![d3, d2, d1]));

        assert!(!ws.toggle_pin(d3));
        assert!(!ws.is_pinned(d3));
        assert_eq!(ws.panes.get(&ws.active_pane()).map(|p| p.tabs.clone()), Some(vec![d2, d3, d1]));
    }
}
