//! Recursive multi-directional split-pane layout (`Up` / `Down` / `Left` / `Right`) for TextCraft.
//!
//! Each leaf pane owns an independent [`EditorViewState`] and may display either the **same**
//! [`DocumentId`] as another pane (live dual-viewport editing) or any **different** open tab,
//! with optional synchronized scrolling across panes.

use std::collections::HashMap;

use craft_behavior::{Cursor, CursorIcon, CursorPriority};
use craft_theme::Variant;
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _, Trigger};
use craft_ui::display::{Badge, Elide, Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::menu::{Menu, MenuItem};
use egui::{Align, Layout, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
use textcraft_engine::{Document, DocumentId};
use textcraft_search::MatchSpan;

use crate::editor_view::{EditorAction, EditorConfig, EditorFrame, EditorViewState, show_editor_view};
use crate::palette::EditorPalette;

const SPLITTER_HIT_THICKNESS: f32 = 6.0;
const PANE_HEADER_HEIGHT: f32 = 30.0;
const MIN_SPLIT_RATIO: f32 = 0.15;
const MAX_SPLIT_RATIO: f32 = 0.85;

/// Stable identifier for one split pane leaf.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneId(pub u64);

/// Direction in which to split the active pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDirection {
    /// Insert the new pane to the left of the active pane.
    Left,
    /// Insert the new pane to the right of the active pane.
    Right,
    /// Insert the new pane above the active pane.
    Up,
    /// Insert the new pane below the active pane.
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
}

/// Orientation of an internal split divider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    /// Left and right children separated by a vertical divider.
    Horizontal,
    /// Top and bottom children separated by a horizontal divider.
    Vertical,
}

/// Per-pane editor viewport state.
pub struct PaneState {
    /// Open document currently displayed by this pane.
    pub doc_id: DocumentId,
    /// Independent virtual-scroll & syntax cache state for this pane.
    pub editor: EditorViewState,
    /// Last observed vertical scroll offset in logical points.
    pub last_scroll_y: f32,
    /// Pending synchronized scroll offset applied on the next frame.
    pub pending_sync_scroll_y: Option<f32>,
}

impl PaneState {
    fn new(doc_id: DocumentId) -> Self {
        Self { doc_id, editor: EditorViewState::default(), last_scroll_y: 0.0, pending_sync_scroll_y: None }
    }
}

/// Recursive binary tree of split editor panes.
#[derive(Clone, Debug)]
pub enum SplitNode {
    /// Terminal pane hosting one editor viewport.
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

/// Manages the split tree, active pane focus, and optional scroll synchronization.
pub struct SplitWorkspace {
    root: SplitNode,
    active_pane: PaneId,
    panes: HashMap<PaneId, PaneState>,
    next_id: u64,
    /// When `true`, scrolling one pane propagates its vertical delta to all other panes.
    pub sync_scroll: bool,
}

impl SplitWorkspace {
    /// Creates a single-pane workspace showing `initial_doc`.
    #[must_use]
    pub fn new(initial_doc: DocumentId) -> Self {
        let first = PaneId(1);
        let mut panes = HashMap::new();
        panes.insert(first, PaneState::new(initial_doc));
        Self { root: SplitNode::Leaf(first), active_pane: first, panes, next_id: 2, sync_scroll: false }
    }

    /// Number of currently open split panes (`>= 1`).
    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.panes.len()
    }

    /// Returns `true` when more than one pane is open.
    #[must_use]
    pub fn is_split(&self) -> bool {
        self.panes.len() > 1
    }

    /// Returns the currently focused pane ID.
    #[must_use]
    pub const fn active_pane(&self) -> PaneId {
        self.active_pane
    }

    /// Returns the [`DocumentId`] currently assigned to the active pane.
    #[must_use]
    pub fn active_doc_id(&self) -> Option<DocumentId> {
        self.panes.get(&self.active_pane).map(|p| p.doc_id)
    }

    /// Mutable access to the active pane's [`EditorViewState`].
    pub fn active_editor_mut(&mut self) -> Option<&mut EditorViewState> {
        self.panes.get_mut(&self.active_pane).map(|p| &mut p.editor)
    }

    /// Assigns `doc_id` to `pane`.
    pub fn set_pane_doc(&mut self, pane: PaneId, doc_id: DocumentId) {
        if let Some(state) = self.panes.get_mut(&pane) {
            state.doc_id = doc_id;
        }
    }

    /// Assigns `doc_id` to the active pane.
    pub fn set_active_doc(&mut self, doc_id: DocumentId) {
        self.set_pane_doc(self.active_pane, doc_id);
    }

    /// Focuses `pane` if it exists.
    pub fn focus_pane(&mut self, pane: PaneId) -> Option<DocumentId> {
        let doc_id = self.panes.get(&pane)?.doc_id;
        self.active_pane = pane;
        Some(doc_id)
    }

    /// Splits `target` pane in `dir`, placing `new_doc` inside the newly created pane and focusing it.
    pub fn split_pane(&mut self, target: PaneId, dir: SplitDirection, new_doc: DocumentId) -> PaneId {
        let pane_id = PaneId(self.next_id);
        self.next_id += 1;
        let split_id = self.next_id;
        self.next_id += 1;
        if self.root.split_leaf(target, pane_id, split_id, dir) {
            self.panes.insert(pane_id, PaneState::new(new_doc));
            self.active_pane = pane_id;
            pane_id
        } else {
            self.active_pane
        }
    }

    /// Splits the currently active pane in `dir` displaying `new_doc`.
    pub fn split_active(&mut self, dir: SplitDirection, new_doc: DocumentId) -> PaneId {
        self.split_pane(self.active_pane, dir, new_doc)
    }

    /// Closes `target` pane if more than one pane is open, returning the newly focused [`DocumentId`].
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

    /// Collapses all splits back into a single pane displaying `keep_doc`.
    pub fn reset_single(&mut self, keep_doc: DocumentId) {
        let keep_pane = self.active_pane;
        let mut kept = self.panes.remove(&keep_pane).unwrap_or_else(|| PaneState::new(keep_doc));
        kept.doc_id = keep_doc;
        kept.pending_sync_scroll_y = None;
        self.panes.clear();
        self.panes.insert(keep_pane, kept);
        self.root = SplitNode::Leaf(keep_pane);
        self.active_pane = keep_pane;
    }

    /// Cycles focus to the next (or previous) pane in tree order and returns its [`DocumentId`].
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

    /// Ensures every pane points to a still-open document, falling back to `fallback` if a tab closed.
    pub fn reconcile_documents(&mut self, valid_ids: &[DocumentId], fallback: DocumentId) {
        for pane in self.panes.values_mut() {
            if !valid_ids.contains(&pane.doc_id) {
                pane.doc_id = fallback;
            }
        }
    }

    /// Counts how many panes are currently showing `doc_id` (used to surface the `Same File` badge).
    #[must_use]
    pub fn doc_view_count(&self, doc_id: DocumentId) -> usize {
        self.panes.values().filter(|p| p.doc_id == doc_id).count()
    }
}

/// Events emitted by [`show_split_workspace`] back to the top-level workbench.
pub enum SplitUiEvent {
    /// Focus a pane and sync the engine's active tab to its document.
    FocusPane { pane: PaneId, doc_id: DocumentId },
    /// Assign a chosen open document to `pane` and focus it.
    AssignDocument { pane: PaneId, doc_id: DocumentId },
    /// Split `pane` in `dir`.
    Split { pane: PaneId, dir: SplitDirection },
    /// Close `pane`.
    ClosePane(PaneId),
    /// Toggle scroll synchronization across split panes.
    ToggleSyncScroll,
    /// Editor mutation emitted from the active pane.
    Editor { pane: PaneId, doc_id: DocumentId, action: EditorAction },
}

/// Rendering inputs shared across every pane in a split layout frame.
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
}

struct RenderPass<'a> {
    panes: &'a mut HashMap<PaneId, PaneState>,
    active_pane: PaneId,
    show_headers: bool,
    sync_scroll: bool,
    doc_counts: HashMap<DocumentId, usize>,
    ctx: &'a SplitRenderContext<'a>,
    events: Vec<SplitUiEvent>,
    scroll_deltas: Vec<(PaneId, f32)>,
}

/// Renders the entire recursive split workspace inside `ui`'s remaining rect and returns events.
pub fn show_split_workspace(ui: &mut Ui, workspace: &mut SplitWorkspace, ctx: &SplitRenderContext<'_>) -> Vec<SplitUiEvent> {
    let total_rect = ui.available_rect_before_wrap();
    if ui.is_sizing_pass() {
        let _ = ui.allocate_rect(total_rect, Sense::hover());
        return Vec::new();
    }

    let show_headers = workspace.is_split();
    let sync_scroll = workspace.sync_scroll;
    let active_pane = workspace.active_pane;
    let doc_counts: HashMap<DocumentId, usize> = {
        let mut counts = HashMap::new();
        for pane in workspace.panes.values() {
            *counts.entry(pane.doc_id).or_insert(0) += 1;
        }
        counts
    };

    let mut root = std::mem::replace(&mut workspace.root, SplitNode::Leaf(active_pane));
    let mut pass = RenderPass {
        panes: &mut workspace.panes,
        active_pane,
        show_headers,
        sync_scroll,
        doc_counts,
        ctx,
        events: Vec::new(),
        scroll_deltas: Vec::new(),
    };
    render_split_node(ui, total_rect, &mut root, &mut pass);
    workspace.root = root;
    let events = pass.events;
    let scroll_deltas = pass.scroll_deltas;

    // Propagate scroll deltas to sibling panes when Sync Scroll is enabled.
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

    // Reserve the full workspace rect so parent containers track layout height properly.
    let _ = ui.allocate_rect(total_rect, Sense::hover());
    events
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

fn render_leaf_pane(ui: &mut Ui, rect: Rect, pane_id: PaneId, pass: &mut RenderPass<'_>) {
    let Some(doc_id) = pass.panes.get(&pane_id).map(|p| p.doc_id) else {
        return;
    };
    let is_active = pane_id == pass.active_pane;
    let Some(doc) = pass.ctx.documents.iter().find(|d| d.id == doc_id).or_else(|| pass.ctx.documents.first()) else {
        return;
    };
    let actual_doc_id = doc.id;
    let same_file_shared = pass.doc_counts.get(&actual_doc_id).copied().unwrap_or(0) > 1;

    let editor_rect = if pass.show_headers {
        let header_rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, (rect.min.y + PANE_HEADER_HEIGHT).min(rect.max.y)));
        render_pane_header(ui, header_rect, pane_id, doc, is_active, same_file_shared, pass);
        Rect::from_min_max(Pos2::new(rect.min.x, header_rect.max.y), rect.max)
    } else {
        rect
    };

    if editor_rect.width() <= 4.0 || editor_rect.height() <= 4.0 {
        return;
    }

    let Some(pane) = pass.panes.get_mut(&pane_id) else {
        return;
    };

    let forced_scroll_y = pane.pending_sync_scroll_y.take();
    let apply_search = pass.ctx.search_doc_id == Some(actual_doc_id);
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

fn render_pane_header(
    ui: &mut Ui,
    header_rect: Rect,
    pane_id: PaneId,
    doc: &Document,
    is_active: bool,
    same_file_shared: bool,
    pass: &mut RenderPass<'_>,
) {
    let ctx = pass.ctx;
    let sync_scroll = pass.sync_scroll;
    let events = &mut pass.events;
    let painter = ui.painter();
    painter.rect_filled(header_rect, 0.0, ctx.palette.chrome_bg);
    painter.line_segment(
        [Pos2::new(header_rect.min.x, header_rect.max.y), Pos2::new(header_rect.max.x, header_rect.max.y)],
        Stroke::new(1.0, ctx.palette.border),
    );
    if is_active {
        painter.rect_filled(Rect::from_min_size(header_rect.min, Vec2::new(header_rect.width(), 2.0)), 0.0, ctx.palette.caret);
    }

    let inner = header_rect.shrink2(Vec2::new(8.0, 2.0));
    let _ = ui.scope_builder(UiBuilder::new().max_rect(inner).id_salt(("textcraft_pane_hdr", pane_id.0)), |ui| {
        ui.set_clip_rect(header_rect);
        ui.horizontal_centered(|ui| {
            let label = if doc.is_dirty() { format!("• {}", doc.title) } else { doc.title.clone() };
            let doc_btn = Button::new(label).variant(Variant::GHOST).tooltip("Switch document shown in this pane").show(ui);
            let _ = Menu::new(format!("Pane {} Document", pane_id.0)).values().opened_by(&doc_btn.response, Trigger::Press).show(ui, |ui, _| {
                let _ = MenuItem::heading("Show Document in Pane").show(ui);
                for candidate in ctx.documents {
                    let title = if candidate.is_dirty() { format!("• {}", candidate.title) } else { candidate.title.clone() };
                    if MenuItem::new(title).radio_mark(candidate.id == doc.id).show(ui).ran {
                        events.push(SplitUiEvent::AssignDocument { pane: pane_id, doc_id: candidate.id });
                    }
                }
            });

            if same_file_shared {
                let _ = Badge::new("Same File").show(ui);
            } else if !is_active {
                let _ = Text::new("Inactive").shade(Shade::Faint).elide(Elide::End).show(ui);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let _ = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                    let mut sync_flag = sync_scroll;
                    let _ = ToggleButton::new("Sync", Bind::bound(&mut sync_flag)).tooltip("Synchronize scrolling across split panes").show(ui);
                    if sync_flag != sync_scroll {
                        events.push(SplitUiEvent::ToggleSyncScroll);
                    }
                    if Button::new("→").variant(Variant::GHOST).tooltip("Split Right").show(ui).clicked() {
                        events.push(SplitUiEvent::Split { pane: pane_id, dir: SplitDirection::Right });
                    }
                    if Button::new("↓").variant(Variant::GHOST).tooltip("Split Down").show(ui).clicked() {
                        events.push(SplitUiEvent::Split { pane: pane_id, dir: SplitDirection::Down });
                    }
                    if Button::new("×").variant(Variant::GHOST).tooltip("Close Pane").show(ui).clicked() {
                        events.push(SplitUiEvent::ClosePane(pane_id));
                    }
                });
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_all_four_directions_and_collapse_cleanly() {
        let d1 = DocumentId(1);
        let d2 = DocumentId(2);
        let d3 = DocumentId(3);
        let mut ws = SplitWorkspace::new(d1);
        assert!(!ws.is_split());
        assert_eq!(ws.pane_count(), 1);

        let p_right = ws.split_active(SplitDirection::Right, d2);
        let p_down = ws.split_active(SplitDirection::Down, d1);
        let p_left = ws.split_active(SplitDirection::Left, d3);
        let p_up = ws.split_active(SplitDirection::Up, d2);
        assert_eq!(ws.pane_count(), 5);
        assert_eq!(ws.active_pane(), p_up);
        assert_eq!(ws.doc_view_count(d1), 2);
        assert_eq!(ws.doc_view_count(d2), 2);

        assert!(ws.close_pane(p_up).is_some());
        assert!(ws.close_pane(p_left).is_some());
        assert!(ws.close_pane(p_down).is_some());
        assert!(ws.close_pane(p_right).is_some());
        assert_eq!(ws.pane_count(), 1);
        assert!(!ws.is_split());
        assert!(ws.close_pane(ws.active_pane()).is_none());
    }

    #[test]
    fn reconcile_documents_and_cycle_focus() {
        let d1 = DocumentId(10);
        let d2 = DocumentId(20);
        let mut ws = SplitWorkspace::new(d1);
        let p1 = ws.active_pane();
        let p2 = ws.split_active(SplitDirection::Down, d2);
        assert_eq!(ws.active_pane(), p2);
        assert_eq!(ws.focus_cycle(true), Some(d1));
        assert_eq!(ws.active_pane(), p1);

        // Close d2 in the engine: pane 2 must fall back cleanly to d1.
        ws.reconcile_documents(&[d1], d1);
        assert_eq!(ws.doc_view_count(d1), 2);

        ws.reset_single(d1);
        assert_eq!(ws.pane_count(), 1);
        assert_eq!(ws.active_doc_id(), Some(d1));
    }
}
